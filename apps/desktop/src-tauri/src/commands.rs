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

/// 打开本地库并构建 (task_id, 标题, 事件流) 列表，供看板投影。
/// 存储打开或读取失败时如实向上透传错误，不再静默伪装为空看板（修复 PR#7 P2）。
fn load_task_streams(
    db_root: &Path,
) -> Result<Vec<(String, String, Vec<crate::task_state::TaskEvent>)>, String> {
    let store = crate::store::Store::open(db_root, LOCAL_TENANT, "default")
        .map_err(|e| format!("打开任务库失败: {e}"))?;
    let tasks = store
        .list_tasks()
        .map_err(|e| format!("读取任务列表失败: {e}"))?;
    let mut out = Vec::with_capacity(tasks.len());
    for t in tasks {
        let events = store
            .list_events(&t.task_id)
            .map_err(|e| format!("读取任务事件失败 ({}): {e}", t.task_id))?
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
        out.push((t.task_id, t.title, events));
    }
    Ok(out)
}

#[tauri::command]
pub fn today_board(app: tauri::AppHandle) -> Result<crate::progress::TodayBoard, String> {
    let db_root = db_root_from(&app)?;
    let streams = load_task_streams(&db_root)?;
    Ok(crate::progress::board_from(&streams))
}

/// 按唯一 task_id 推进任务一步（可测核心逻辑）。
pub fn advance_task_in(
    db_root: &Path,
    task_id: &str,
    kind: &str,
) -> Result<crate::progress::TodayBoard, String> {
    const ALLOWED: &[&str] = &[
        "task.started",
        "step.started",
        "draft.ready",
        "task.done",
        "task.failed",
        "task.cancelled",
    ];
    if !ALLOWED.contains(&kind) {
        return Err(format!("未知推进种类 {kind}"));
    }
    let store = crate::store::Store::open(db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;

    let tasks = store.list_tasks().map_err(|e| e.to_string())?;
    let task = tasks
        .iter()
        .find(|t| t.task_id == task_id)
        .ok_or_else(|| format!("任务不存在: {task_id}"))?;
    let found_id = task.task_id.clone();

    let events: Vec<crate::task_state::TaskEvent> = store
        .list_events(&found_id)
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

    let mut projector = crate::task_state::TaskProjector::new(&found_id);
    for ev in &events {
        let _ = projector.apply(ev);
    }
    let last = projector.view().last_seq;
    let ev = crate::progress::next_event(&found_id, last, kind, last + 1);
    store
        .append_event(&found_id, ev.seq as i64, &ev.kind, ev.protocol_major, ev.seq as i64, &ev.payload_digest)
        .map_err(|e| e.to_string())?;

    let streams = load_task_streams(db_root)?;
    Ok(crate::progress::board_from(&streams))
}

/// 推进任务一步（核验驱动演示入口）：按唯一 task_id 写核验事件并返回更新后的看板。
#[tauri::command]
pub fn advance_task(
    app: tauri::AppHandle,
    task_id: String,
    kind: String,
) -> Result<crate::progress::TodayBoard, String> {
    let db_root = db_root_from(&app)?;
    advance_task_in(&db_root, &task_id, &kind)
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

    // 企业来源验签（AC12B）：从分库 meta 读取受信 Ed25519 公钥，未配置则 fail-closed
    let trusted_pubkey = store
        .get_meta("trusted_enterprise_pubkey")
        .map_err(|e| e.to_string())?;
    let plan = crate::skillpack::validate(
        &included,
        crate::skillpack::MAX_TEMPLATE_BYTES,
    )
    .map_err(|e| e.to_string())?;
    crate::source_isolation::guard_source_claim(
        &source,
        &plan.digest,
        signature.as_deref(),
        trusted_pubkey.as_deref(),
    )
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

// ---- T02 子进程宿主端到端探测 & T24–T25 真实样例解析与对账 ----

#[derive(Serialize)]
pub struct SidecarProbeResult {
    pub role: String,
    pub allowed_tools: Vec<String>,
    pub exit_code: Option<i32>,
    pub tool_called: String,
    pub tool_output: serde_json::Value,
}

fn dev_repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
}

fn resolve_agent_host_script(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    if let Ok(res_dir) = app.path().resource_dir() {
        let bundled = res_dir.join("agent-host").join("agent-host.mjs");
        if bundled.is_file() {
            return Ok(bundled);
        }
    }
    let dev = dev_repo_root()
        .join("packages")
        .join("agent-host")
        .join("agent-host.mjs");
    if dev.is_file() {
        return Ok(dev);
    }
    Err("未找到 agent-host.mjs（打包资源与开发工作区均缺失）".into())
}

fn resolve_samples_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    if let Ok(res_dir) = app.path().resource_dir() {
        let bundled = res_dir.join("samples");
        if bundled.is_dir() {
            return Ok(bundled);
        }
    }
    let dev = dev_repo_root().join("samples");
    if dev.is_dir() {
        return Ok(dev);
    }
    Err("未找到验收样例目录 samples/".into())
}

/// T02 端到端探测核心逻辑（可测）：按角色启动 agent-host，执行只读工具并验证退出码 0。
pub fn sidecar_probe_in(
    script: &Path,
    workdir: &Path,
    role_name: &str,
    model_enabled: bool,
) -> Result<SidecarProbeResult, String> {
    let role = match role_name {
        "pi" => {
            if !crate::sidecar::should_spawn_pi(model_enabled, crate::sidecar::TaskKind::Inference) {
                return Err("模型已关闭：按 V2-01 约定不启动 Pi 子进程（本地功能仍正常可用）".into());
            }
            crate::sidecar::SidecarRole::Pi
        }
        "office" => crate::sidecar::SidecarRole::Office,
        other => return Err(format!("不支持的宿主角色: {other}")),
    };

    let program = crate::sidecar::resolve_node_program(None).map_err(|e| format!("{e:?}"))?;
    let cfg = crate::sidecar::SidecarConfig {
        program,
        script: script.to_path_buf(),
        workdir: crate::sidecar::normalize_path(workdir.to_path_buf()),
        role,
        handshake_timeout: std::time::Duration::from_secs(10),
    };
    let mut session = crate::sidecar::SidecarSession::start(cfg).map_err(|e| format!("{e:?}"))?;
    let declared = session.declared_tools().to_vec();

    let (tool_called, args) = match role {
        crate::sidecar::SidecarRole::Pi => ("list_local_files", serde_json::json!({})),
        crate::sidecar::SidecarRole::Office => (
            "inspect_table_header",
            serde_json::json!({ "path": "A_流水.csv" }),
        ),
        crate::sidecar::SidecarRole::Test => unreachable!(),
    };

    let out = session
        .call_tool("probe-1", tool_called, args, std::time::Duration::from_secs(10))
        .map_err(|e| format!("{e:?}"))?;
    let exit_code = session.shutdown().map_err(|e| format!("{e:?}"))?;
    if !out.ok {
        return Err(out.error.unwrap_or_else(|| "子进程工具返回失败".into()));
    }
    Ok(SidecarProbeResult {
        role: role.as_str().to_string(),
        allowed_tools: declared,
        exit_code,
        tool_called: tool_called.to_string(),
        tool_output: out.result.unwrap_or(serde_json::Value::Null),
    })
}

#[tauri::command]
pub fn sidecar_probe(
    app: tauri::AppHandle,
    role: String,
    model_enabled: bool,
) -> Result<SidecarProbeResult, String> {
    let script = resolve_agent_host_script(&app)?;
    let workdir = resolve_samples_dir(&app)?;
    sidecar_probe_in(&script, &workdir, &role, model_enabled)
}

fn safe_sample_path(samples_dir: &Path, file_name: &str) -> Result<std::path::PathBuf, String> {
    let trimmed = file_name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(format!("非法样例文件名: {file_name}"));
    }
    let path = samples_dir.join(trimmed);
    if !path.is_file() {
        return Err(format!("样例文件不存在: {trimmed}"));
    }
    Ok(path)
}

pub fn list_real_samples_in(samples_dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(samples_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file()
            && (name.ends_with(".csv") || name.ends_with(".xlsx"))
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

#[tauri::command]
pub fn list_real_samples(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let dir = resolve_samples_dir(&app)?;
    list_real_samples_in(&dir)
}

pub fn parse_real_sample_in(
    samples_dir: &Path,
    file_name: &str,
) -> Result<crate::table::ParsedTable, String> {
    let path = safe_sample_path(samples_dir, file_name)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("读取样例失败: {e}"))?;
    if file_name.ends_with(".xlsx") {
        crate::table::parse_xlsx(file_name, &bytes).map_err(|e| e.to_string())
    } else {
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| format!("表 {file_name} 非有效 UTF-8 编码"))?;
        crate::table::parse_csv(file_name, text).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn parse_real_sample(
    app: tauri::AppHandle,
    file_name: String,
) -> Result<crate::table::ParsedTable, String> {
    let dir = resolve_samples_dir(&app)?;
    parse_real_sample_in(&dir, &file_name)
}

pub fn reconcile_real_sample_in(
    samples_dir: &Path,
    case_id: &str,
) -> Result<crate::recon::ReconResult, String> {
    let (flow_name, ledger_name) = match case_id {
        "A" | "a" => ("A_流水.csv", "A_台账.csv"),
        "B" | "b" => ("B_流水.csv", "B_台账.csv"),
        other => return Err(format!("未知对账样例: {other}（支持 A 或 B）")),
    };
    let flow = parse_real_sample_in(samples_dir, flow_name)?;
    let ledger = parse_real_sample_in(samples_dir, ledger_name)?;
    Ok(crate::recon::reconcile(&flow, &ledger))
}

#[tauri::command]
pub fn reconcile_real_sample(
    app: tauri::AppHandle,
    case_id: String,
) -> Result<crate::recon::ReconResult, String> {
    let dir = resolve_samples_dir(&app)?;
    reconcile_real_sample_in(&dir, &case_id)
}

// ---- T11 真实 ZIP 技能包导入 & T14 本机技能匹配 & T21/T25–T29 真实 OOXML 导出 ----

#[tauri::command]
pub fn import_skill_zip(
    app: tauri::AppHandle,
    zip_base64: String,
    source: String,
    signature: Option<String>,
    license: Option<LicenseRecordDto>,
) -> Result<crate::skillpack::ImportReceipt, String> {
    use base64::Engine;
    use tauri::Manager;
    let zip_bytes = base64::engine::general_purpose::STANDARD
        .decode(zip_base64.trim())
        .map_err(|e| format!("ZIP base64 解码失败: {e}"))?;
    let parsed = crate::skillpack::extract_zip_entries(
        &zip_bytes,
        crate::skillpack::MAX_TEMPLATE_BYTES,
    )
    .map_err(|e| e.to_string())?;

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
    let partition = crate::source_isolation::partition_by_license(&parsed, &license_record);
    let included: Vec<crate::skillpack::PackEntry> = parsed
        .into_iter()
        .filter(|e| partition.included_paths.contains(&e.path))
        .collect();

    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    let store = crate::store::Store::open(&root.join("db"), LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    let trusted_pubkey = store
        .get_meta("trusted_enterprise_pubkey")
        .map_err(|e| e.to_string())?;
    let plan = crate::skillpack::validate(&included, crate::skillpack::MAX_TEMPLATE_BYTES)
        .map_err(|e| e.to_string())?;
    crate::source_isolation::guard_source_claim(
        &source,
        &plan.digest,
        signature.as_deref(),
        trusted_pubkey.as_deref(),
    )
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
    let license_json = serde_json::to_string(&license_record).map_err(|e| e.to_string())?;
    store
        .set_meta(&format!("license:{}", receipt.skill_id), &license_json)
        .map_err(|e| e.to_string())?;
    Ok(receipt)
}

/// T14 本机技能匹配：仅读 SQLite 技能库，名称与描述留本机不送云。
#[tauri::command]
pub fn match_skills_local(
    app: tauri::AppHandle,
    query: String,
    role: Option<String>,
    project: Option<String>,
) -> Result<crate::skill_match::MatchResult, String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    crate::skills::ensure_seeded(&store)?;
    let rows = store.list_skills().map_err(|e| e.to_string())?;
    let candidates: Vec<crate::skill_match::SkillCandidate> = rows
        .into_iter()
        .map(|s| crate::skill_match::SkillCandidate {
            skill_id: s.skill_id,
            name: s.name,
            description: String::new(),
            source: s.source,
            version: s.version,
            state: s.state,
            owner: "shared".into(),
            required_role: None,
            projects: Vec::new(),
            mandatory: s.mandatory,
        })
        .collect();
    let ctx = crate::skill_match::MatchContext {
        subject: "default".into(),
        role: role.unwrap_or_else(|| "通用".into()),
        project: project.unwrap_or_default(),
        query,
        revoked: Vec::new(),
    };
    Ok(crate::skill_match::match_skills(&candidates, &ctx))
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportedArtifact {
    pub kind: String,
    pub format: String,
    pub path: String,
    pub byte_size: usize,
    pub sha256: String,
    pub receipt_id: String,
    pub request_id: String,
}

fn parse_progress_csv_for_sample_c(samples_dir: &Path) -> Result<crate::weekly::WeeklyInput, String> {
    let path = samples_dir.join("C_进度表.csv");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("读取 C_进度表.csv 失败: {e}"))?;
    let mut items = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || idx == 0 {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').map(|s| s.trim()).collect();
        if cols.len() >= 3 {
            let name = cols[0].to_string();
            let weight_pct = cols[1].trim_end_matches('%').parse::<u32>().unwrap_or(0);
            let completion_pct = cols[2].trim_end_matches('%').parse::<u32>().unwrap_or(0);
            items.push(crate::weekly::ProgressItem {
                name,
                weight_pct,
                completion_pct,
            });
        }
    }
    let photos: Vec<crate::weekly::PhotoRef> = ["现场照片-1.png", "现场照片-2.png"]
        .into_iter()
        .map(|name| crate::weekly::PhotoRef::Local {
            name: name.into(),
            exists: samples_dir.join(name).is_file(),
        })
        .collect();
    Ok(crate::weekly::WeeklyInput {
        project: "云栖庭院".into(),
        period: "2026 年第 52 周".into(),
        items,
        previous_pct: 60,
        planned_pct: 79,
        photos,
        next_week: vec!["推进装饰装修".into()],
    })
}

/// 真实生成 OOXML 二进制成果（.xlsx / .pptx / .docx），原子写入 artifacts 目录，
/// 并在 SQLite `recovery_intents` 记录意图与回执（T21 + T25–T29）。
pub fn export_office_artifact_in(
    samples_dir: &Path,
    db_root: &Path,
    artifacts_dir: &Path,
    kind: &str,
) -> Result<ExportedArtifact, String> {
    std::fs::create_dir_all(artifacts_dir).map_err(|e| format!("创建成果目录失败: {e}"))?;
    let (file_name, format, bytes) = match kind {
        "recon_a" => {
            let recon = reconcile_real_sample_in(samples_dir, "A")?;
            ("收款差异对账_样例A.xlsx", "xlsx", crate::ooxml::build_recon_xlsx(&recon)?)
        }
        "recon_b" => {
            let recon = reconcile_real_sample_in(samples_dir, "B")?;
            ("收款差异对账_样例B_待复核.xlsx", "xlsx", crate::ooxml::build_recon_xlsx(&recon)?)
        }
        "weekly_c" => {
            let input = parse_progress_csv_for_sample_c(samples_dir)?;
            let report = crate::weekly::build_report(&input)?;
            let mut media = Vec::new();
            for name in ["现场照片-1.png", "现场照片-2.png"] {
                let p = samples_dir.join(name);
                if p.is_file() {
                    if let Ok(b) = std::fs::read(&p) {
                        media.push((name.to_string(), b));
                    }
                }
            }
            (
                "工程周报_样例C_六页.pptx",
                "pptx",
                crate::ooxml::build_weekly_pptx_with_media(&report.pages, &media)?,
            )
        }
        "minutes_d" => {
            let text = std::fs::read_to_string(samples_dir.join("D_会议记录.txt"))
                .map_err(|e| format!("读取 D_会议记录.txt 失败: {e}"))?;
            let doc = crate::minutes::build_minutes("云栖庭院周例会纪要", &text);
            let rendered = crate::minutes::render_minutes(&doc);
            ("会议纪要_样例D.docx", "docx", crate::ooxml::build_minutes_docx(&rendered)?)
        }
        other => return Err(format!("不支持的导出类型: {other}")),
    };

    if !crate::ooxml::is_zip_ooxml(&bytes) {
        return Err("生成产物非合法 OOXML ZIP 容器".into());
    }
    let sha256 = crate::crypto::sha256_hex(&bytes);
    let request_id = format!("exp-{kind}-{}", &sha256[..16]);
    let target_path = artifacts_dir.join(file_name);
    let target_str = target_path.display().to_string();

    let store = crate::store::Store::open(db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    let intent = store
        .record_intent(&request_id, &format!("task-{kind}"), "export_ooxml", &sha256, &target_str)
        .map_err(|e| e.to_string())?;

    // 幂等：若已执行且目标文件摘要一致，直接复用回执不重复写盘
    if intent.status == "executed" && target_path.is_file() {
        if let Ok(existing) = std::fs::read(&target_path) {
            if crate::crypto::sha256_hex(&existing) == sha256 {
                return Ok(ExportedArtifact {
                    kind: kind.to_string(),
                    format: format.to_string(),
                    path: target_str,
                    byte_size: existing.len(),
                    sha256,
                    receipt_id: intent.receipt_id.unwrap_or_else(|| request_id.clone()),
                    request_id,
                });
            }
        }
    }

    // 同卷临时文件写入 + 原子换名（若已存在同名且非本次幂等成果，则另存时间戳避免误覆盖）
    let final_path = if target_path.exists() {
        let stem = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        let ext = target_path.extension().and_then(|s| s.to_str()).unwrap_or(format);
        artifacts_dir.join(format!("{stem}_{}.{ext}", &sha256[..8]))
    } else {
        target_path
    };
    let tmp_path = final_path.with_extension(format!("{format}.tmp"));
    std::fs::write(&tmp_path, &bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    std::fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("原子换名失败: {e}")
    })?;

    let receipt_id = format!("rcpt-{}", &crate::crypto::sha256_hex(format!("{request_id}|{sha256}").as_bytes())[..24]);
    store
        .update_intent_status(&request_id, "executed", Some(&receipt_id))
        .map_err(|e| e.to_string())?;

    Ok(ExportedArtifact {
        kind: kind.to_string(),
        format: format.to_string(),
        path: final_path.display().to_string(),
        byte_size: bytes.len(),
        sha256,
        receipt_id,
        request_id,
    })
}

#[tauri::command]
pub fn export_office_artifact(
    app: tauri::AppHandle,
    kind: String,
) -> Result<ExportedArtifact, String> {
    use tauri::Manager;
    let samples_dir = resolve_samples_dir(&app)?;
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    export_office_artifact_in(&samples_dir, &root.join("db"), &root.join("artifacts"), &kind)
}

// ---- W2: T13 不可变版本目录校验 & T15 技能执行复核 ----

#[tauri::command]
pub fn check_skill_immutable_dir(
    app: tauri::AppHandle,
    source: String,
    skill_id: String,
    version: String,
    expected_digest: String,
) -> Result<(), String> {
    use tauri::Manager;
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = crate::paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    let skills = root.join("skills");
    let dir = crate::upgrade::version_dir(&skills, &source, &skill_id, &version)?;
    if dir.ancestors().take(4).any(|p| p.is_symlink()) || dir.join(".manifest").is_symlink() {
        return Err("版本目录不允许链接".into());
    }
    crate::upgrade::verify_immutable_version(&dir, &expected_digest)
}

#[derive(serde::Deserialize)]
pub struct SkillGuardCheckDto {
    pub skill_id: String,
    pub tools: Vec<String>,
    pub scripts: Vec<String>,
    pub network_resources: Vec<String>,
    pub resource_roots: Vec<String>,
    pub revocation_seq: u64,
}

#[tauri::command]
pub fn verify_skill_guard(
    check: SkillGuardCheckDto,
    current_revocation_seq: u64,
    lease_expires_at: u64,
) -> Result<crate::skill_guard::GuardRecord, String> {
    let caps = crate::skill_guard::SkillCapabilities {
        skill_id: check.skill_id,
        tools: check.tools,
        scripts: check.scripts,
        network_resources: check.network_resources,
        resource_roots: check.resource_roots,
        revocation_seq: check.revocation_seq,
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let policy = crate::skill_guard::ExecutionPolicy {
        approved_tools: vec![
            "list_local_files".into(),
            "read_template_summary".into(),
            "inspect_table_header".into(),
        ],
        allowed_roots: vec!["samples/".into(), "artifacts/".into()],
        revocation_seq: current_revocation_seq,
        lease_expires_at,
        now_ms,
    };
    let mut log = crate::skill_guard::GuardAuditLog::default();
    crate::skill_guard::verify_capabilities(&caps, &policy, "runtime", &mut log)?;
    Ok(log.records.remove(0))
}

// ---- W3: T37 项目资料检索 & T38 可控记忆（SQLite SCHEMA_V4 持久化）----

#[tauri::command]
pub fn upsert_project_doc(
    app: tauri::AppHandle,
    doc_id: String,
    project: String,
    title: String,
    content: String,
    version: String,
) -> Result<(), String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    store
        .upsert_project_doc(&doc_id, &project, &title, &content, &version)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn revoke_project_doc(app: tauri::AppHandle, doc_id: String) -> Result<usize, String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    store.revoke_project_doc(&doc_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search_project_docs(
    app: tauri::AppHandle,
    keyword: String,
    project: Option<String>,
) -> Result<Vec<crate::store::ProjectDocHit>, String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    store
        .search_project_docs(&keyword, project.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_memory(app: tauri::AppHandle, memory: crate::store::MemoryRow) -> Result<(), String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    store.upsert_memory(&memory).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_memory(app: tauri::AppHandle, memory_id: String) -> Result<usize, String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    store.delete_memory(&memory_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_memories(
    app: tauri::AppHandle,
    project: String,
) -> Result<Vec<crate::store::MemoryRow>, String> {
    let db_root = db_root_from(&app)?;
    let store = crate::store::Store::open(&db_root, LOCAL_TENANT, "default")
        .map_err(|e| e.to_string())?;
    let now = now_unix_ms() as i64;
    store
        .list_effective_memories(&project, now)
        .map_err(|e| e.to_string())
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

    #[test]
    fn codex_p1_同名任务按唯一task_id独立推进() {
        let root = tempfile::tempdir().unwrap();
        let id1 = submit_task_in(root.path(), "整理周报").unwrap();
        let id2 = submit_task_in(root.path(), "整理周报").unwrap();
        assert_ne!(id1, id2);

        let board = advance_task_in(root.path(), &id2, "draft.ready").unwrap();
        assert_eq!(board.waiting_confirm.len(), 1);
        assert_eq!(board.waiting_confirm[0].task_id, id2);
        assert_eq!(board.running.len(), 1);
        assert_eq!(board.running[0].task_id, id1);
    }

    #[test]
    fn codex_p2_库损坏或版本更高时透传错误不伪装为空看板() {
        let root = tempfile::tempdir().unwrap();
        let db_path = crate::store::db_path(root.path(), "local", "default").unwrap();
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta (key, value) VALUES ('schema_version', '999');",
        )
        .unwrap();
        drop(conn);

        let err = load_task_streams(root.path()).unwrap_err();
        assert!(err.contains("打开任务库失败"), "实际: {err}");
    }

    #[test]
    fn t02_端到端探测_pi与office角色及v2_01关模型拦截() {
        let root = dev_repo_root();
        let script = root.join("packages/agent-host/agent-host.mjs");
        let samples = root.join("samples");

        // V2-01：模型关闭时拒绝启动 Pi 子进程
        let denied = sidecar_probe_in(&script, &samples, "pi", false).err().unwrap();
        assert!(denied.contains("模型已关闭"), "实际: {denied}");

        // Pi 开启：握手 + list_local_files + 干净退出码 0
        let pi = sidecar_probe_in(&script, &samples, "pi", true).unwrap();
        assert_eq!(pi.role, "pi");
        assert_eq!(pi.exit_code, Some(0));
        assert!(pi.allowed_tools.contains(&"list_local_files".to_string()));

        // Office：握手 + 读取真实 samples/A_流水.csv 表头 + 干净退出码 0
        let office = sidecar_probe_in(&script, &samples, "office", false).unwrap();
        assert_eq!(office.role, "office");
        assert_eq!(office.exit_code, Some(0));
        assert_eq!(
            office.tool_output.get("headers").unwrap(),
            &serde_json::json!(["门店", "日期", "单据号", "币种", "金额"])
        );
    }

    #[test]
    fn t24_t25_真实读取samples目录验证样例a_b_e1至e5() {
        let samples = dev_repo_root().join("samples");
        let files = list_real_samples_in(&samples).unwrap();
        assert!(files.contains(&"A_流水.csv".to_string()));
        assert!(files.contains(&"E1_缺金额列.csv".to_string()));

        // 样例 A：净差 -80.00 元（-8000 分）
        let recon_a = reconcile_real_sample_in(&samples, "A").unwrap();
        assert!(!recon_a.needs_review);
        assert_eq!(recon_a.net_difference_cents, Some(-8000));

        // 样例 B：重复单号 -> 待复核、净差留空
        let recon_b = reconcile_real_sample_in(&samples, "B").unwrap();
        assert!(recon_b.needs_review);
        assert_eq!(recon_b.net_difference_cents, None);

        // 异常表 E1–E5 逐一阻断并定位
        for bad in [
            "E1_缺金额列.csv",
            "E2_混合币种.csv",
            "E3_空单据号.csv",
            "E4_错误金额精度.csv",
            "E5_无效日期.csv",
        ] {
            let err = parse_real_sample_in(&samples, bad).unwrap_err();
            assert!(err.contains(bad), "{bad} 错误应带表名，实际: {err}");
        }

        // 防路径穿越
        assert!(parse_real_sample_in(&samples, "../README.md").is_err());
    }

    #[test]
    fn t21_t25_t26_t29_真实导出三种ooxml文件且幂等落库() {
        let samples = dev_repo_root().join("samples");
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("db");
        let artifacts = tmp.path().join("artifacts");

        for (kind, ext) in [
            ("recon_a", "xlsx"),
            ("recon_b", "xlsx"),
            ("weekly_c", "pptx"),
            ("minutes_d", "docx"),
        ] {
            let out = export_office_artifact_in(&samples, &db, &artifacts, kind).unwrap();
            assert_eq!(out.format, ext);
            assert!(out.path.ends_with(&format!(".{ext}")));
            let bytes = std::fs::read(&out.path).unwrap();
            assert!(crate::ooxml::is_zip_ooxml(&bytes));
            assert_eq!(crate::crypto::sha256_hex(&bytes), out.sha256);
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            for i in 0..zip.len() {
                let part = zip.by_index(i).unwrap();
                assert_eq!(part.last_modified(), Some(zip::DateTime::default()), "{kind}");
            }
            if kind == "weekly_c" {
                assert!(zip.by_name("ppt/media/image1.png").is_ok());
                assert!(zip.by_name("ppt/media/image2.png").is_ok());
            }

            // 再次导出同内容：幂等复用同一回执与路径
            let out2 = export_office_artifact_in(&samples, &db, &artifacts, kind).unwrap();
            assert_eq!(out2.receipt_id, out.receipt_id);
            assert_eq!(out2.path, out.path);
        }

        // 验证 SQLite 持久化了 4 条已执行意图
        let store = crate::store::Store::open(&db, LOCAL_TENANT, "default").unwrap();
        let intents = store.list_intents(None).unwrap();
        assert_eq!(intents.len(), 4);
        assert!(intents.iter().all(|i| i.status == "executed"));
    }
}
