//! 工作台命令（R05 / T05 / AC05A、AC05B）。
//!
//! 文件选择只经宿主桥（`list_samples` 返回受控样本），前端不接触磁盘路径；
//! 任务提交落 T03 分库，任务号用 T04 的稳定摘要生成（开发期标识，T07 换请求号体系）。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::Manager;

/// 受控样本文件：文件选择的唯一来源（"先接受控样本"）。
#[derive(Serialize)]
pub struct SampleFile {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    pub note: &'static str,
}

/// 受控样本清单：与业务验收样例同源（R24–R29 的输入素材占位）。
pub fn sample_catalog() -> Vec<SampleFile> {
    vec![
        SampleFile {
            id: "sample-progress",
            name: "工程进度.xlsx",
            kind: "xlsx",
            note: "分项权重与计划/实际进度（样例 C 输入）",
        },
        SampleFile {
            id: "sample-photos",
            name: "现场照片.zip",
            kind: "zip",
            note: "已批准本地图像包（样例 C 图片占位）",
        },
        SampleFile {
            id: "sample-meeting",
            name: "会议记录.txt",
            kind: "txt",
            note: "会议文字记录（样例 D 输入）",
        },
    ]
}

#[tauri::command]
pub fn list_samples() -> Vec<SampleFile> {
    sample_catalog()
}

/// 任务提交回执：前端展示与后续订阅使用。
#[derive(Serialize)]
pub struct TaskSubmission {
    pub task_id: String,
    pub title: String,
}

fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 提交任务核心逻辑（可测）：写入 local/default 分库，返回任务号。
/// 空描述拒绝；任务号 = 稳定摘要(标题|纳秒) 避免同标题覆盖。
pub fn submit_task_in(db_root: &Path, title: &str) -> Result<String, String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("任务描述不能为空".to_string());
    }
    let salt = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let digest = crate::task_state::stable_digest64(
        format!("{trimmed}|{salt}|{}", now_unix_ms()).as_bytes(),
    );
    let task_id = format!("t-{digest:016x}");
    let store = crate::store::Store::open(db_root, "local", "default")
        .map_err(|e| e.to_string())?;
    store.create_task(&task_id, trimmed).map_err(|e| e.to_string())?;
    Ok(task_id)
}

#[tauri::command]
pub fn submit_task(app: tauri::AppHandle, title: String) -> Result<TaskSubmission, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    let trimmed = title.trim().to_string();
    let task_id = submit_task_in(&root.join("db"), &title)?;
    Ok(TaskSubmission { task_id, title: trimmed })
}

// ---- 搜索与项目（R06 / T06）----

/// 全局可变状态：撤销授权记录跨查询保留（AC06B）；预览缓存与工件版本（T09）。
pub struct AppState {
    pub index: std::sync::Mutex<crate::index::SearchIndex>,
    pub preview_cache: std::sync::Mutex<crate::preview::PreviewCache>,
    pub artifacts: std::sync::Mutex<crate::preview::ArtifactRegistry>,
}

/// 单机身份的租户标识（受管身份在 T31 接入后替换）。
const LOCAL_TENANT: &str = "local";

/// 从本机分库与受控样本构建索引条目（只索引获准数据）。
fn current_entries(db_root: &Path) -> Vec<crate::index::IndexEntry> {
    let mut entries = Vec::new();
    if let Ok(store) = crate::store::Store::open(db_root, LOCAL_TENANT, "default") {
        for task in store.list_tasks().unwrap_or_default() {
            entries.push(crate::index::IndexEntry {
                tenant: LOCAL_TENANT.to_string(),
                project: "本地任务".to_string(),
                title: task.title,
                file_name: String::new(),
            });
        }
    }
    for sample in sample_catalog() {
        entries.push(crate::index::IndexEntry {
            tenant: LOCAL_TENANT.to_string(),
            project: "验收样例".to_string(),
            title: sample.note.to_string(),
            file_name: sample.name.to_string(),
        });
    }
    entries
}

fn db_root_from(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    Ok(root.join("db"))
}

#[tauri::command]
pub fn list_projects(
    state: tauri::State<AppState>,
    app: tauri::AppHandle,
) -> Result<Vec<String>, String> {
    let db_root = db_root_from(&app)?;
    let mut idx = state.index.lock().map_err(|_| "索引状态不可用".to_string())?;
    idx.rebuild(current_entries(&db_root));
    Ok(idx.projects(LOCAL_TENANT))
}

#[tauri::command]
pub fn search_local(
    state: tauri::State<AppState>,
    app: tauri::AppHandle,
    query: String,
    project: Option<String>,
) -> Result<crate::index::SearchOutcome, String> {
    let db_root = db_root_from(&app)?;
    let mut idx = state.index.lock().map_err(|_| "索引状态不可用".to_string())?;
    idx.rebuild(current_entries(&db_root));
    Ok(idx.search(LOCAL_TENANT, &query, project.as_deref()))
}

// ---- 今日任务看板（R07 / T07）----

/// 打开本地库并构建 (标题, 事件流) 列表，供看板投影。
fn load_task_streams(db_root: &Path) -> Vec<(String, Vec<crate::task_state::TaskEvent>)> {
    let Ok(store) = crate::store::Store::open(db_root, LOCAL_TENANT, "default") else {
        return Vec::new();
    };
    let tasks = store.list_tasks().unwrap_or_default();
    tasks
        .into_iter()
        .map(|t| {
            let events = store
                .list_events(&t.task_id)
                .unwrap_or_default()
                .into_iter()
                .map(|e| crate::task_state::TaskEvent {
                    task_id: e.task_id,
                    seq: e.seq as u64,
                    kind: e.kind,
                    protocol_major: e.protocol_major,
                    payload_digest: e.payload,
                    payload: serde_json::json!({}),
                })
                .collect();
            (t.title, events)
        })
        .collect()
}

#[tauri::command]
pub fn today_board(app: tauri::AppHandle) -> Result<crate::progress::TodayBoard, String> {
    let db_root = db_root_from(&app)?;
    let streams = load_task_streams(&db_root);
    Ok(crate::progress::board_from(&streams))
}

/// 推进任务一步（核验驱动演示入口）：写核验事件并返回更新后的看板。
/// 未知任务或非法推进返回 Err；重复请求幂等。
#[tauri::command]
pub fn advance_task(
    app: tauri::AppHandle,
    task_title: String,
    kind: String,
) -> Result<crate::progress::TodayBoard, String> {
    const ALLOWED: &[&str] = &[
        "task.started",
        "step.started",
        "draft.ready",
        "task.done",
        "task.failed",
        "task.cancelled",
    ];
    if !ALLOWED.contains(&kind.as_str()) {
        return Err(format!("未知推进种类 {kind}"));
    }
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;

    // 任务以标题为业务键（开发期；T17 请求号体系后切换为 task_id 主键）
    let tasks = store.list_tasks().map_err(|e| e.to_string())?;
    let task = tasks
        .iter()
        .find(|t| t.title == task_title)
        .ok_or_else(|| format!("任务不存在: {task_title}"))?;
    let task_id = task.task_id.clone();

    let mut events: Vec<crate::task_state::TaskEvent> = store
        .list_events(&task_id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|e| crate::task_state::TaskEvent {
            task_id: e.task_id,
            seq: e.seq as u64,
            kind: e.kind,
            protocol_major: e.protocol_major,
            payload_digest: e.payload,
            payload: serde_json::json!({}),
        })
        .collect();

    let mut projector = crate::task_state::TaskProjector::new(&task_id);
    for ev in &events {
        let _ = projector.apply(ev);
    }
    let last = projector.view().last_seq;
    let ev = crate::progress::next_event(&task_id, last, &kind, last + 1);
    // 同种类推进视为幂等重放；序号由主键保证唯一
    store
        .append_event(&task_id, ev.seq as i64, &ev.kind, ev.protocol_major, ev.seq as i64, &ev.payload_digest)
        .map_err(|e| e.to_string())?;
    events.push(ev);

    let streams = load_task_streams(&db_root);
    Ok(crate::progress::board_from(&streams))
}

// ---- 本地技能中心（R08 / T08）----

fn open_skill_store(app: &tauri::AppHandle) -> Result<crate::store::Store, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    let store = crate::store::Store::open(&root.join("db"), LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    crate::skills::ensure_seeded(&store)?;
    Ok(store)
}

#[tauri::command]
pub fn skill_center(app: tauri::AppHandle) -> Result<Vec<crate::store::SkillRow>, String> {
    let store = open_skill_store(&app)?;
    crate::skills::search(&store, None, "")
}

#[tauri::command]
pub fn search_skills(
    app: tauri::AppHandle,
    source: Option<String>,
    query: String,
) -> Result<Vec<crate::store::SkillRow>, String> {
    let store = open_skill_store(&app)?;
    crate::skills::search(&store, source.as_deref(), &query)
}

#[tauri::command]
pub fn set_skill_enabled(
    app: tauri::AppHandle,
    skill_id: String,
    enabled: bool,
) -> Result<Vec<crate::store::SkillRow>, String> {
    let store = open_skill_store(&app)?;
    crate::skills::set_enabled(&store, &skill_id, enabled)?;
    crate::skills::search(&store, None, "")
}

#[tauri::command]
pub fn request_skill_activation(
    app: tauri::AppHandle,
    skill_id: String,
) -> Result<Vec<crate::store::SkillRow>, String> {
    let store = open_skill_store(&app)?;
    crate::skills::request_activation(&store, &skill_id)?;
    crate::skills::search(&store, None, "")
}

#[tauri::command]
pub fn confirm_skill_receipt(
    app: tauri::AppHandle,
    skill_id: String,
    request_id: String,
    digest: String,
) -> Result<Vec<crate::store::SkillRow>, String> {
    let store = open_skill_store(&app)?;
    crate::skills::confirm_receipt(&store, &skill_id, &request_id, &digest)?;
    crate::skills::search(&store, None, "")
}

// ---- 预览框架与请求隔离（R09 / T09）----

/// 打开受控样例预览页：请求绑定主体/任务/工件/版本/页，返回带请求号的渲染结果。
#[tauri::command]
pub fn preview_page(
    state: tauri::State<AppState>,
    task_id: String,
    page: u32,
) -> Result<crate::preview::RenderedPage, String> {
    let mut cache = state.preview_cache.lock().map_err(|_| "预览缓存不可用".to_string())?;
    let registry = state.artifacts.lock().map_err(|_| "工件注册表不可用".to_string())?;
    let req = crate::preview::issue_request(
        LOCAL_TENANT,
        &task_id,
        crate::preview::SAMPLE_ARTIFACT,
        registry.revision_of(crate::preview::SAMPLE_ARTIFACT),
        page,
        page as u64,
    );
    cache.fetch_or_render(&registry, &req, crate::preview::SAMPLE_PAGES)
}

/// 定稿校验：呈现版本与当前版本一致才放行（AC09B）。
#[tauri::command]
pub fn finalize_preview(
    state: tauri::State<AppState>,
    presented_revision: u32,
) -> Result<String, String> {
    let registry = state.artifacts.lock().map_err(|_| "工件注册表不可用".to_string())?;
    crate::preview::check_finalize(&registry, crate::preview::SAMPLE_ARTIFACT, presented_revision)?;
    Ok(format!("定稿通过（v{presented_revision}）"))
}

/// 演示入口：模拟文件被替换（版本 +1），旧预览即刻失效（AC09B 场景）。
#[tauri::command]
pub fn replace_sample_file(state: tauri::State<AppState>) -> Result<u32, String> {
    let mut registry = state.artifacts.lock().map_err(|_| "工件注册表不可用".to_string())?;
    Ok(registry.replace(crate::preview::SAMPLE_ARTIFACT))
}

// ---- 账号与使用设置（R10 / T10）----

fn open_settings_store(app: &tauri::AppHandle) -> Result<crate::store::Store, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    crate::store::Store::open(&root.join("db"), LOCAL_TENANT, "default").map_err(|e| e.to_string())
}

#[tauri::command]
pub fn usage_settings(app: tauri::AppHandle) -> Result<crate::settings::UsageSettings, String> {
    let store = open_settings_store(&app)?;
    crate::settings::load(&store)
}

#[tauri::command]
pub fn switch_identity_mode(
    app: tauri::AppHandle,
    mode: String,
) -> Result<crate::settings::UsageSettings, String> {
    let store = open_settings_store(&app)?;
    crate::settings::switch_mode(&store, &mode)
}

/// 拒绝时返回 Err：前端保留旧配置展示（AC10B）。
#[tauri::command]
pub fn set_gateway_url(
    app: tauri::AppHandle,
    url: String,
) -> Result<crate::settings::UsageSettings, String> {
    let store = open_settings_store(&app)?;
    crate::settings::set_gateway_url(&store, &url)
}

#[tauri::command]
pub fn sign_out(app: tauri::AppHandle) -> Result<crate::settings::UsageSettings, String> {
    let store = open_settings_store(&app)?;
    crate::settings::sign_out(&store)
}

// ---- 技能包离线导入（R11 / T11）----

/// 导入请求条目（JSON 反序列化）：path + kind("file"/"link") + content_b64。
#[derive(serde::Deserialize)]
pub struct PackEntryDto {
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub content_b64: String,
    #[serde(default)]
    pub link_target: String,
}

fn parse_entries(dtos: Vec<PackEntryDto>) -> Result<Vec<crate::skillpack::PackEntry>, String> {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    dtos.into_iter()
        .map(|d| {
            let kind = match d.kind.as_str() {
                "file" => {
                    let bytes = engine
                        .decode(d.content_b64.as_bytes())
                        .map_err(|e| format!("base64 解码失败（{}）: {e}", d.path))?;
                    crate::skillpack::EntryKind::File(bytes)
                }
                "link" => crate::skillpack::EntryKind::Link(d.link_target),
                other => return Err(format!("未知条目类型: {other}")),
            };
            Ok(crate::skillpack::PackEntry { path: d.path, kind })
        })
        .collect()
}

/// 逐包许可登记（T12 / V2-03）。
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct LicenseRecordDto {
    #[serde(default)]
    pub root_license: String,
    #[serde(default)]
    pub local_clauses: Vec<String>,
    #[serde(default)]
    pub fonts: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub distribution: String,
    #[serde(default)]
    pub evidence: String,
}

/// 离线导入技能包：来源验签 → 许可准入 → 整包校验-暂存-原子安装（AC11A/B、AC12A/B、V2-02/03）。
#[tauri::command]
pub fn import_skill_pack(
    app: tauri::AppHandle,
    entries: Vec<PackEntryDto>,
    source: String,
    signature: Option<String>,
    license: Option<LicenseRecordDto>,
) -> Result<crate::skillpack::ImportReceipt, String> {
    use tauri::Manager;
    let parsed = parse_entries(entries)?;
    let license_record = license
        .map(|l| crate::source_isolation::LicenseRecord {
            root_license: l.root_license,
            local_clauses: l.local_clauses,
            fonts: l.fonts,
            dependencies: l.dependencies,
            distribution: l.distribution,
            evidence: l.evidence,
            unlicensed_paths: Vec::new(),
        })
        .unwrap_or_else(|| crate::source_isolation::LicenseRecord {
            root_license: String::new(),
            local_clauses: Vec::new(),
            fonts: Vec::new(),
            dependencies: Vec::new(),
            distribution: "internal-only".into(),
            evidence: String::new(),
            unlicensed_paths: Vec::new(),
        });

    // 许可准入（V2-03）：无许可归属的资源不入包
    let partition = crate::source_isolation::partition_by_license(&parsed, &license_record);
    let included: Vec<crate::skillpack::PackEntry> = parsed
        .into_iter()
        .filter(|e| partition.included_paths.contains(&e.path))
        .collect();

    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    let store = crate::store::Store::open(&root.join("db"), LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;

    // 企业来源验签（AC12B）：必须先于安装
    let plan = crate::skillpack::validate(
        &included,
        crate::skillpack::MAX_TEMPLATE_BYTES,
    )
    .map_err(|e| e.to_string())?;
    crate::source_isolation::guard_source_claim(&source, &plan.digest, signature.as_deref())
        .map_err(|e| e.to_string())?;

    let receipt = crate::skillpack::import(
        &store,
        &root.join("skills"),
        &root.join("tmp").join("skillpack-staging"),
        &included,
        crate::skillpack::MAX_TEMPLATE_BYTES,
        &source,
    )
    .map_err(|e| e.to_string())?;

    // 逐包许可登记（V2-03）：归属与分发权留档
    let license_json = serde_json::to_string(&license_record).map_err(|e| e.to_string())?;
    store
        .set_meta(&format!("license:{}", receipt.skill_id), &license_json)
        .map_err(|e| e.to_string())?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac05b_提交有效任务落库且重启可找回() {
        let root = tempfile::tempdir().unwrap();
        let id = submit_task_in(root.path(), "整理项目周报").unwrap();
        assert!(id.starts_with("t-"));

        // 重启（重新打开）后仍能查到
        let store = crate::store::Store::open(root.path(), "local", "default").unwrap();
        let tasks = store.list_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].task_id, id);
        assert_eq!(tasks[0].title, "整理项目周报");
    }

    #[test]
    fn ac05b_空描述与纯空白被拒绝() {
        let root = tempfile::tempdir().unwrap();
        assert!(submit_task_in(root.path(), "").is_err());
        assert!(submit_task_in(root.path(), "   \n\t ").is_err());
        assert_eq!(
            crate::store::Store::open(root.path(), "local", "default")
                .unwrap()
                .list_tasks()
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn list_samples_受控样本固定三条且标识唯一() {
        let samples = sample_catalog();
        assert_eq!(samples.len(), 3);
        let mut ids: Vec<_> = samples.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }
}
