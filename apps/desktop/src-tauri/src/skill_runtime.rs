//! 试用版技能中心。个人包仅声明本机办公动作、受控工作流和文本参数，不装载用户程序。
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::path::Path;

pub(crate) mod body;
mod folder;
mod inspection;
#[cfg(test)]
pub(crate) mod inspection_tests;
pub(crate) mod lifecycle;
mod managed;
pub(crate) use managed::mandatory_from_policy;
mod package;
#[cfg(test)]
pub(crate) mod resource_tests;
mod workflow;
pub use workflow::WorkflowStep;
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_millis() as u64)
}

#[derive(Debug, Clone)]
pub struct ManagedSkillPolicy {
    pub isolated: Option<std::collections::BTreeMap<String, String>>,
    pub public_key_hex: String,
    pub role: String,
    pub allowed_skills: Vec<String>,
    pub mandatory_skills: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub revocation_seq: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedSkill {
    pub skill_id: String,
    pub name: String,
    pub version: String,
    pub digest: String,
    pub kind: String,
    pub title: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(default)]
    pub activation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrialSkill {
    #[serde(flatten)]
    skill: ResolvedSkill,
    source: String,
    state: String,
    description: String,
    license: String,
    files: Vec<(String, u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resource_rights: Vec<crate::skillpack::ResourceRight>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    master: String,
    #[serde(default)]
    workflow: Vec<WorkflowStep>,
    mandatory: bool,
    pinned: bool,
    receipt: Option<LoadReceipt>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    is_zip: bool,
    #[serde(default)]
    pending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof: Option<managed::Proof>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LoadReceipt {
    request_id: String,
    executor: String,
    digest: String,
    skill_id: String,
    version: String,
    policy: String,
    #[serde(default)]
    scan_policy: String,
    #[serde(default)]
    revocation_seq: Option<u64>,
    loaded_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    item: TrialSkill,
    current_version: Option<String>,
    duplicate: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    existing: Option<ExistingCopy>,
}

#[derive(Debug, Clone, Serialize)]
struct ExistingCopy {
    state: String,
    verification: &'static str,
    activation_id: String,
}

mod catalog;
use catalog::Catalog;
use package::decode;

pub(crate) fn start_inspection() {
    inspection::start();
}

#[tauri::command]
pub async fn trial_skill_scan_health() -> Result<inspection::Health, String> {
    tauri::async_runtime::spawn_blocking(inspection::health)
        .await
        .map_err(|_| inspection::UNAVAILABLE.to_owned())
}

const POLICY: &str = "office-data-only-v1";
const EXECUTOR: &str = "ronghe-office-rust";

async fn on_worker<T: Send + 'static>(
    app: tauri::AppHandle,
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(&crate::trial::root(&app)?))
        .await
        .map_err(|_| "技能操作没有完成，请刷新后重试".to_owned())?
}

#[tauri::command]
pub async fn list_trial_skills(app: tauri::AppHandle) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, list).await
}

#[tauri::command]
pub async fn inspect_trial_skill_folder(
    app: tauri::AppHandle,
    scope: String,
) -> Result<Option<folder::Review>, String> {
    on_worker(app, move |root| folder::pick(root, &scope)).await
}

#[tauri::command]
pub async fn install_trial_skill_folder(
    app: tauri::AppHandle,
    scope: String,
    ticket: String,
    digest: String,
) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, move |root| {
        folder::confirm(root, &scope, &ticket, &digest)
    })
    .await
}

#[tauri::command]
pub async fn open_trial_skill_root(app: tauri::AppHandle, scope: String) -> Result<(), String> {
    on_worker(app, move |root| folder::reveal(root, &scope)).await
}

#[tauri::command]
pub async fn inspect_trial_skill(
    app: tauri::AppHandle,
    filename: String,
    payload: String,
) -> Result<Inspection, String> {
    on_worker(app, move |root| {
        inspect(root, &filename, &decode(&payload)?)
    })
    .await
}

#[tauri::command]
pub async fn install_trial_skill(
    app: tauri::AppHandle,
    filename: String,
    payload: String,
    digest: String,
) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, move |root| {
        install(root, &filename, &decode(&payload)?, &digest)
    })
    .await
}

#[tauri::command]
pub async fn activate_trial_skill(
    app: tauri::AppHandle,
    skill_id: String,
    digest: String,
    rollback: bool,
) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, move |root| {
        activate(root, &skill_id, &digest, rollback)
    })
    .await
}

#[tauri::command]
pub async fn disable_trial_skill(
    app: tauri::AppHandle,
    skill_id: String,
    digest: String,
) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, move |root| disable(root, &skill_id, &digest)).await
}

#[tauri::command]
pub async fn pin_trial_skill(
    app: tauri::AppHandle,
    skill_id: String,
    pinned: bool,
) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, move |root| pin(root, &skill_id, pinned)).await
}

#[tauri::command]
pub async fn sync_enterprise_skills(app: tauri::AppHandle) -> Result<Vec<TrialSkill>, String> {
    on_worker(app, sync).await
}

fn receipt(skill: &ResolvedSkill) -> LoadReceipt {
    LoadReceipt {
        request_id: skill.activation_id.clone(),
        executor: EXECUTOR.into(),
        digest: skill.digest.clone(),
        skill_id: skill.skill_id.clone(),
        version: skill.version.clone(),
        policy: POLICY.into(),
        scan_policy: inspection::policy_digest(),
        revocation_seq: None,
        loaded_at: now_ms(),
    }
}

fn check_receipt(row: &TrialSkill) -> Result<(), String> {
    let r = row.receipt.as_ref().ok_or("技能未取得执行器回执")?;
    if r.scan_policy != inspection::policy_digest() {
        return Err("扫描规则已更新，请重新核验并申请生效".into());
    }
    if r.request_id.is_empty()
        || r.request_id != row.skill.activation_id
        || r.skill_id != row.skill.skill_id
        || r.version != row.skill.version
        || r.digest != row.skill.digest
        || r.policy != POLICY
        || r.executor != EXECUTOR
        || r.loaded_at == 0
        || r.loaded_at > now_ms()
        || row.pending.is_some()
    {
        return Err("执行器回执与版本、摘要或生效请求不符".into());
    }
    Ok(())
}

fn list(root: &Path) -> Result<Vec<TrialSkill>, String> {
    Ok(Catalog::open(root)?.visible())
}

// 预检只描述目录原状态和本次核验结果，不用选中的原包代替已存副本。
fn verify_copy(
    root: &Path,
    row: &TrialSkill,
    policy: Option<&ManagedSkillPolicy>,
) -> Result<(), (&'static str, String)> {
    let loaded =
        row.state == "active" || row.receipt.is_some() || !row.skill.activation_id.is_empty();
    let stage = if loaded {
        inspection::RUNTIME
    } else {
        inspection::BEFORE
    };
    catalog::verify(root, row, policy, stage).map_err(|reason| {
        let code = if reason == inspection::UNAVAILABLE {
            "scan_unavailable"
        } else {
            "copy_invalid"
        };
        (code, reason)
    })?;
    if row.pending.is_some() || row.state == "pending_activation" {
        return Err(("unconfirmed", "上次生效未确认，请刷新目录后重新核对".into()));
    }
    if loaded {
        if !matches!(row.state.as_str(), "active" | "standby") {
            return Err(("receipt_invalid", "技能状态与原回执不符，请重新核对".into()));
        }
        check_receipt(row).map_err(|reason| ("receipt_invalid", reason))?;
    }
    Ok(())
}

fn inspect(root: &Path, filename: &str, bytes: &[u8]) -> Result<Inspection, String> {
    let db = catalog::Preview::open(root)?;
    let item = inspection::candidate("personal", filename, bytes, db.policy.as_ref())?;
    let existing = if let Some(stored) = db.existing(&item)? {
        let verification = match verify_copy(root, stored, db.policy.as_ref()) {
            Err((code, _)) => code,
            Ok(()) if !db.locked() => "unconfirmed",
            Ok(()) if item.state == "quarantined" => "scan_unavailable",
            Ok(()) => "verified",
        };
        Some(ExistingCopy {
            state: stored.state.clone(),
            verification,
            activation_id: stored.skill.activation_id.clone(),
        })
    } else {
        None
    };
    let current_version = db
        .items
        .iter()
        .find(|row| {
            row.skill.skill_id == item.skill.skill_id
                && row.state == "active"
                && managed::allowed(row, db.policy.as_ref())
                && (row.skill.digest != item.skill.digest
                    || existing
                        .as_ref()
                        .is_some_and(|e| e.verification == "verified"))
        })
        .map(|row| row.skill.version.clone());
    Ok(Inspection {
        item,
        current_version,
        duplicate: existing.is_some(),
        existing,
    })
}

fn install(
    root: &Path,
    filename: &str,
    bytes: &[u8],
    digest: &str,
) -> Result<Vec<TrialSkill>, String> {
    let db = Catalog::open(root)?;
    let row = inspection::candidate("personal", filename, bytes, db.policy.as_ref())?;
    install_checked(root, db, row, bytes, digest)
}

fn install_checked(
    root: &Path,
    mut db: Catalog,
    mut row: TrialSkill,
    bytes: &[u8],
    digest: &str,
) -> Result<Vec<TrialSkill>, String> {
    if row.skill.digest != digest {
        return Err("文件与预检摘要不符，请重新选择文件".into());
    }
    if db.check_version(&row)? {
        // 同摘要重装也要核查已落盘的副本，不能用新传入的原包替它背书。
        let i = db.locate(&row.skill.skill_id, digest)?;
        let checked = verify_copy(root, &db.items[i], db.policy.as_ref());
        if db.items[i].state == "quarantined" {
            return Err("该版本已隔离，请到我的技能核对原因并手动重新核验".into());
        }
        if let Err((_, reason)) = checked {
            quarantine(&mut db, i, &reason)?;
            return Err(reason);
        }
        return Ok(db.visible());
    }
    catalog::persist(root, &row, bytes)?;
    if row.state == "quarantined" {
        if catalog::read(root, &row)? != bytes {
            return Err("隔离副本与选定文件不符".into());
        }
    } else if let Err(reason) = catalog::verify(root, &row, db.policy.as_ref(), inspection::BEFORE)
    {
        row.state = "quarantined".into();
        row.reason = reason;
    }
    row.pinned = db
        .items
        .iter()
        .any(|other| other.skill.skill_id == row.skill.skill_id && other.pinned);
    let blocked = (row.state == "quarantined").then(|| row.reason.clone());
    db.items.push(row);
    db.save()?;
    db.audit(
        inspection::BEFORE,
        digest,
        if blocked.is_some() {
            "quarantined"
        } else {
            "installed"
        },
    )?;
    if let Some(reason) = blocked {
        return Err(reason);
    }
    Ok(db.visible())
}

fn pin(root: &Path, id: &str, pinned: bool) -> Result<Vec<TrialSkill>, String> {
    let mut db = Catalog::open(root)?;
    if !db
        .items
        .iter()
        .any(|r| r.skill.skill_id == id && managed::allowed(r, db.policy.as_ref()))
    {
        return Err("没有可固定的获准技能".into());
    }
    for row in db.items.iter_mut().filter(|row| row.skill.skill_id == id) {
        row.pinned = pinned;
    }
    db.save()?;
    Ok(db.visible())
}

fn clear_receipt(row: &mut TrialSkill) {
    row.receipt = None;
    row.skill.activation_id.clear();
    row.pending = None;
}

fn disable(root: &Path, id: &str, digest: &str) -> Result<Vec<TrialSkill>, String> {
    disable_in_catalog(Catalog::open(root)?, id, digest)
}

fn disable_in_catalog(mut db: Catalog, id: &str, digest: &str) -> Result<Vec<TrialSkill>, String> {
    let i = db.locate(id, digest)?;
    managed::ensure_optional(&db.items[i], db.policy.as_ref())?;
    if db.items[i].state != "active" {
        return Err("生效版本已变化，请刷新技能列表".into());
    }
    for row in db.items.iter_mut().filter(|row| row.skill.skill_id == id) {
        clear_receipt(row);
        if row.state == "active" {
            row.state = "disabled".into();
        }
    }
    db.save()?;
    Ok(db.visible())
}

fn quarantine(db: &mut Catalog, i: usize, reason: &str) -> Result<(), String> {
    let row = &mut db.items[i];
    clear_receipt(row);
    row.state = "quarantined".into();
    row.reason = reason.into();
    let digest = row.skill.digest.clone();
    db.save()?;
    db.audit(
        "quarantine",
        &digest,
        if reason == inspection::UNAVAILABLE {
            "scanner_unavailable"
        } else {
            "rejected"
        },
    )
}

fn activate(
    root: &Path,
    id: &str,
    digest: &str,
    rollback: bool,
) -> Result<Vec<TrialSkill>, String> {
    let mut db = Catalog::open(root)?;
    let i = db.locate(id, digest)?;
    if db.items[i].state == "active" {
        let row = &db.items[i];
        if let Err(reason) = check_receipt(row)
            .and_then(|_| catalog::verify(root, row, db.policy.as_ref(), inspection::RUNTIME))
        {
            quarantine(&mut db, i, &reason)?;
            return Err(reason);
        }
        return Ok(db.visible());
    }
    let current = db
        .items
        .iter()
        .find(|row| row.skill.skill_id == id && (row.state == "active" || row.state == "disabled"));
    let downgrade = current.is_some_and(|active| {
        crate::upgrade::version_cmp(&db.items[i].skill.version, &active.skill.version).is_lt()
    });
    if downgrade != rollback {
        return Err("生效版本变化或回退未确认，请重新核对".into());
    }
    let request = crate::crypto::random_token("act")?;
    db.items[i].pending = Some(request.clone());
    db.save()?;
    // 不向 WebView 暴露确认接口。只有本机固定动作解析器重读通过，才能签发生效回执。
    if let Err(reason) = catalog::verify(root, &db.items[i], db.policy.as_ref(), inspection::BEFORE)
    {
        quarantine(&mut db, i, &reason)?;
        return Err(reason);
    }
    let current_policy = crate::trial::managed_skill_policy(root)?;
    if !managed::allowed(&db.items[i], current_policy.as_ref())
        || current_policy.as_ref().map(|p| p.revocation_seq)
            != db.policy.as_ref().map(|p| p.revocation_seq)
    {
        return Err("技能授权已变化，请刷新目录".into());
    }
    for row in db.items.iter_mut().filter(|row| {
        row.skill.skill_id == id && matches!(row.state.as_str(), "active" | "disabled")
    }) {
        row.state = "standby".into();
    }
    let row = &mut db.items[i];
    row.skill.activation_id = request;
    let mut loaded = receipt(&row.skill);
    loaded.revocation_seq = current_policy.as_ref().map(|p| p.revocation_seq);
    row.receipt = Some(loaded);
    row.state = "active".into();
    row.pending = None;
    row.reason.clear();
    check_receipt(row)?;
    db.audit("activation", digest, "rescan_approved")?;
    db.save()?;
    Ok(db.visible())
}

/// 只允许从受信的任务快照取回工作流。调用方不提供步骤，模型回复也无法改写步骤。
pub fn workflow(root: &Path, expected: &ResolvedSkill) -> Result<Vec<WorkflowStep>, String> {
    Ok(resolve_inner(root, &expected.skill_id, Some(expected))?.workflow)
}

pub fn resolve(root: &Path, skill_id: &str) -> Result<ResolvedSkill, String> {
    Ok(resolve_inner(root, skill_id, None)?.skill)
}

pub fn resolve_pinned(root: &Path, expected: &ResolvedSkill) -> Result<ResolvedSkill, String> {
    Ok(resolve_inner(root, &expected.skill_id, Some(expected))?.skill)
}

fn resolve_inner(
    root: &Path,
    id: &str,
    pinned: Option<&ResolvedSkill>,
) -> Result<TrialSkill, String> {
    let mut db = Catalog::open(root)?;
    let i = db.items.iter().position(|row| {
        row.skill.skill_id == id
            && managed::allowed(row, db.policy.as_ref())
            && match pinned {
                Some(expected) => {
                    matches!(row.state.as_str(), "active" | "standby") && &row.skill == expected
                }
                None => row.state == "active",
            }
    });
    let Some(i) = i else {
        let digest = pinned.map(|s| s.digest.as_str()).unwrap_or_default();
        db.audit(inspection::RUNTIME, digest, "not_authorized")?;
        return Err("技能未生效、版本已撤销或未获授权，请重新选择".into());
    };
    let row = &db.items[i];
    if let Err(reason) = check_receipt(row)
        .and_then(|_| catalog::verify(root, row, db.policy.as_ref(), inspection::RUNTIME))
    {
        quarantine(&mut db, i, &reason)?;
        return Err(reason);
    }
    let current = crate::trial::managed_skill_policy(root)?;
    if !managed::allowed(row, current.as_ref())
        || current.as_ref().map(|p| p.revocation_seq)
            != db.policy.as_ref().map(|p| p.revocation_seq)
    {
        db.audit(inspection::RUNTIME, &row.skill.digest, "not_authorized")?;
        return Err("技能授权已变化，已中止本次调用".into());
    }
    Ok(row.clone())
}

fn sync(root: &Path) -> Result<Vec<TrialSkill>, String> {
    let data = crate::trial::fetch_skill_packages(root)?;
    sync_packages(root, data, Catalog::open(root)?, || Ok(()))
}

pub(crate) fn import_medium(
    root: &Path,
    policy: ManagedSkillPolicy,
    data: Vec<serde_json::Value>,
    admit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if policy
        .isolated
        .as_ref()
        .is_none_or(|p| p.is_empty() || p.len() != data.len())
    {
        return Err("隔离授权与包清单不匹配".into());
    }
    let db = Catalog::open_with(root, || Ok(Some(policy)))?;
    sync_packages(root, data, db, admit).map(|_| ())
}

fn sync_packages(
    root: &Path,
    data: Vec<serde_json::Value>,
    mut db: Catalog,
    admit: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<TrialSkill>, String> {
    let policy = db.policy.as_ref().ok_or("请先配对企业服务")?;
    if data.len() > package::KINDS.len() {
        return Err("企业目录包含重复或未知技能".into());
    }
    let mut packages = Vec::new();
    let mut keys = std::collections::HashSet::new();
    for envelope in data {
        let (item, bytes) = managed::verify_package(envelope, policy)?;
        if !keys.insert(item.skill.skill_id.clone()) {
            return Err("企业目录包含重复版本，请联系管理员".into());
        }
        db.check_version(&item)?;
        packages.push((item, bytes));
    }
    // 隔离授权的登记摘要与撤权下限应在所有内层包验签通过后才接受。
    admit()?;
    // 只有完整目录验签通过后才更新可见性。已暂停和撤下的版本保留磁盘数据，撤销原回执。
    for row in db.items.iter_mut().filter(|s| s.source == "enterprise") {
        let current = packages
            .iter()
            .any(|(item, _)| item.skill.digest == row.skill.digest);
        if !current || !managed::allowed(row, Some(policy)) {
            clear_receipt(row);
            if row.state == "active" {
                row.state = "installed".into();
            }
        }
        if let Some(proof) = &mut row.proof {
            proof.published = current;
        }
    }
    for (mut item, bytes) in packages {
        catalog::persist(root, &item, &bytes)?;
        catalog::verify(root, &item, Some(policy), inspection::BEFORE)?;
        if let Some(row) = db
            .items
            .iter_mut()
            .find(|s| s.source == "enterprise" && s.skill.digest == item.skill.digest)
        {
            row.proof = item.proof;
            managed::apply_policy(row, Some(policy));
        } else {
            item.pinned = db
                .items
                .iter()
                .any(|r| r.skill.skill_id == item.skill.skill_id && r.pinned);
            db.items.push(item);
        }
    }
    db.save()?;
    Ok(db.visible())
}

#[tauri::command]
pub async fn match_trial_skills(
    app: tauri::AppHandle,
    query: String,
    project: Option<String>,
) -> Result<crate::skill_match::MatchResult, String> {
    on_worker(app, move |root| {
        matching(root, &query, project.as_deref().unwrap_or_default())
    })
    .await
}

pub(crate) fn matching(
    root: &Path,
    query: &str,
    project: &str,
) -> Result<crate::skill_match::MatchResult, String> {
    use crate::skill_match::{MatchContext, SkillCandidate, match_skills};
    if project.chars().count() > 80 || project.chars().any(char::is_control) {
        return Err("请填写有效的项目名称".into());
    }
    let mut db = Catalog::open(root)?;
    let mut candidates = Vec::new();
    for i in 0..db.items.len() {
        let row = &db.items[i];
        if row.state != "active" || !managed::allowed(row, db.policy.as_ref()) {
            continue;
        }
        if let Err(reason) = check_receipt(row)
            .and_then(|_| catalog::verify(root, row, db.policy.as_ref(), inspection::RUNTIME))
        {
            if reason == inspection::UNAVAILABLE {
                db.audit("matching", &row.skill.digest, "scanner_unavailable")?;
                return Err(reason);
            }
            quarantine(&mut db, i, &reason)?;
            continue;
        }
        candidates.push(SkillCandidate {
            skill_id: row.skill.skill_id.clone(),
            name: row.skill.name.clone(),
            description: row.description.clone(),
            source: row.source.clone(),
            version: row.skill.version.clone(),
            state: crate::skills::STATE_USABLE.into(),
            owner: "current".into(),
            required_role: None,
            projects: if row.skill.project.is_empty() {
                vec![]
            } else {
                vec![row.skill.project.clone()]
            },
            mandatory: row.mandatory,
        });
    }
    let ctx = MatchContext {
        subject: "current".into(),
        role: db
            .policy
            .as_ref()
            .map(|p| p.role.clone())
            .unwrap_or_default(),
        project: project.trim().into(),
        query: query.chars().take(512).collect(),
        revoked: vec![],
    };
    Ok(match_skills(&candidates, &ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, bytes) in files {
            z.start_file(*path, SimpleFileOptions::default()).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn md(version: &str, extra: &str) -> String {
        format!(
            "---\nname: 工程周报\nversion: {version}\nkind: weekly\nlicense: 内部自用\ndescription: 核对进度资料\n{extra}\n---\n这里只是本地说明。"
        )
    }

    fn add(root: &Path, version: &str) -> ResolvedSkill {
        let text = md(version, &format!("title: 本周研判 {version}"));
        let info = inspect(root, "SKILL.md", text.as_bytes())
            .unwrap()
            .item
            .skill;
        install(root, "SKILL.md", text.as_bytes(), &info.digest).unwrap();
        info
    }

    #[test]
    fn builtins_are_available_without_a_model_and_can_be_pinned() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert_eq!(list(root).unwrap().len(), 3);
        for kind in ["weekly", "recon", "minutes"] {
            assert_eq!(
                resolve(root, &format!("builtin-{kind}")).unwrap().kind,
                kind
            );
        }
        pin(root, "builtin-minutes", true).unwrap();
        let rows = list(root).unwrap();
        assert_eq!(rows[0].skill.skill_id, "builtin-minutes");
        assert!(rows[0].pinned);
        let old = resolve(root, "builtin-minutes").unwrap();
        disable(root, &old.skill_id, &old.digest).unwrap();
        assert!(resolve(root, &old.skill_id).is_err());
        activate(root, &old.skill_id, &old.digest, false).unwrap();
        assert!(resolve_pinned(root, &old).is_err());
    }

    #[test]
    fn inspection_install_activation_and_rollback_are_distinct() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let one = add(root, "1.0.0");
        let id = &one.skill_id;
        assert_ne!(id, "builtin-weekly");
        assert!(resolve(root, id).is_err());
        add(root, "1.0.0");
        assert_eq!(list(root).unwrap().len(), 4);
        activate(root, id, &one.digest, false).unwrap();
        let locked = resolve(root, id).unwrap();
        assert!(!locked.activation_id.is_empty());
        assert_eq!(locked.title, "本周研判 1.0.0");
        let two = add(root, "2.0.0");
        assert_eq!(id, &two.skill_id);
        assert_eq!(resolve(root, id).unwrap(), locked);
        assert!(activate(root, id, &two.digest, false).is_ok());
        assert_eq!(resolve(root, id).unwrap().version, "2.0.0");
        assert_eq!(resolve_pinned(root, &locked).unwrap(), locked);
        assert!(activate(root, id, &one.digest, false).is_err());
        activate(root, id, &one.digest, true).unwrap();
        assert_eq!(resolve(root, id).unwrap().version, "1.0.0");
        disable(root, id, &one.digest).unwrap();
        assert!(resolve(root, id).is_err());
        assert!(resolve_pinned(root, &locked).is_err());
        assert!(resolve(root, "builtin-weekly").is_ok());
    }

    #[test]
    fn no_unapproved_scope_or_unavailable_runtime_is_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (extra, reason) in [
            ("source: enterprise", "来源"),
            ("source: builtin", "来源"),
            ("script: deploy.sh", "禁止"),
            ("tools: shell", "禁止"),
            ("note: https://example.invalid/logo.png", "禁止"),
            ("template: templates/missing.md", "缺少"),
            ("requires: never-installed", "依赖"),
            ("kind: recon", "重复"),
            ("unknown: stuff", "适配"),
        ] {
            let err = inspect(root, "SKILL.md", md("1.0.0", extra).as_bytes()).unwrap_err();
            assert!(err.contains(reason), "{extra}: {err}");
        }
        let text = md("1.0.0", "title: 盘点");
        for file in [
            "scripts/setup.sh",
            "assets/x.exe",
            "../outside.md",
            "refs/a.vbs",
        ] {
            let bytes = pack(&[("SKILL.md", text.as_bytes()), (file, b"sample")]);
            assert!(inspect(root, "trial.zip", &bytes).is_err(), "{file}");
        }
        assert_eq!(list(root).unwrap().len(), 3);
    }

    #[test]
    fn root_license_requires_a_concrete_grant_before_inspecting_or_installing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let planned = inspect(root, "SKILL.md", md("1.0.0", "").as_bytes())
            .unwrap()
            .item
            .skill;
        for license in [
            "未授权",
            "未知",
            "无许可",
            "待确认",
            "UnKnOwN",
            "unlicensed",
            "NONE",
            "N/A",
            "\"  未授权  \"",
            "' unknown '",
            "''",
            "“  待确认  ”",
            "\u{200b}",
            "未\u{2060}授权",
            "自用\t待确认",
        ] {
            let plain = md("1.0.0", "").replace("内部自用", license);
            let packaged =
                md("1.0.0", "template: templates/short.txt").replace("内部自用", license);
            let zip = pack(&[
                ("SKILL.md", packaged.as_bytes()),
                ("templates/short.txt", b"note"),
                ("references/info.txt", b"reference"),
            ]);
            for (name, data) in [
                ("SKILL.md", plain.as_bytes()),
                ("weekly.zip", zip.as_slice()),
            ] {
                let reason = inspect(root, name, data)
                    .err()
                    .expect("预检不得接受占位许可");
                assert!(reason.contains("license"), "{name} {license} {reason}");
                let reason = install(root, name, data, &planned.digest).unwrap_err();
                assert!(reason.contains("license"), "{name} {license} {reason}");
            }
        }
        assert!(!root.join("skills/personal").exists());
        assert_eq!(list(root).unwrap().len(), 3);
        assert!(resolve(root, &planned.skill_id).is_err());
        let good = add(root, "1.0.0");
        activate(root, &good.skill_id, &good.digest, false).unwrap();
        assert_eq!(resolve(root, &good.skill_id).unwrap().digest, good.digest);
    }

    #[test]
    fn resource_changes_invalidate_approval_and_same_version_is_immutable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let text = md("1.0.0", "template: templates/summary.txt");
        let bundle = |data: &[u8]| {
            pack(&[
                ("包/SKILL.md", text.as_bytes()),
                ("包/templates/summary.txt", data),
            ])
        };
        let a = bundle("原始备注".as_bytes());
        let b = bundle("变化".as_bytes());
        let info = inspect(root, "个人.zip", &a).unwrap().item.skill;
        assert_eq!(info.note, "原始备注");
        assert!(install(root, "个人.zip", &b, &info.digest).is_err());
        install(root, "个人.zip", &a, &info.digest).unwrap();
        assert!(inspect(root, "个人.zip", &b).is_err());
        activate(root, &info.skill_id, &info.digest, false).unwrap();
        let locked = resolve(root, &info.skill_id).unwrap();
        let dir = root.join("skills/personal").join(&info.skill_id);
        let file = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
        fs::write(file, b).unwrap();
        assert!(resolve_pinned(root, &locked).is_err());
        assert!(resolve(root, &info.skill_id).is_err());
        let rows = list(root).unwrap();
        assert_eq!(
            rows.iter()
                .find(|row| row.skill.skill_id == info.skill_id)
                .unwrap()
                .state,
            "quarantined"
        );
    }
    #[test]
    fn zip_duplicate_names_fail_before_extraction() {
        let mut bytes = pack(&[("a.txt", b"A"), ("b.txt", b"B")]);
        for idx in 0..bytes.len() - 5 {
            if &bytes[idx..idx + 5] == b"b.txt" {
                bytes[idx] = b'a';
            }
        }
        assert!(crate::skillpack::extract_zip_entries(&bytes, 1024).is_err());
    }

    #[test]
    fn untrusted_zip_directories_rejected_before_extracting_any_files() {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.add_directory("/", SimpleFileOptions::default()).unwrap();
        z.start_file("SKILL.md", SimpleFileOptions::default())
            .unwrap();
        z.write_all(md("1.0.0", "").as_bytes()).unwrap();
        let bytes = z.finish().unwrap().into_inner();
        assert!(crate::skillpack::extract_zip_entries(&bytes, 1024).is_err());
    }
    #[test]
    fn task_matching_uses_only_effective_and_verified_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let text = md("1.0.0", "id: project-summary").replace("工程周报", "项目周报");
        let id = inspect(root, "SKILL.md", text.as_bytes())
            .unwrap()
            .item
            .skill;
        install(root, "SKILL.md", text.as_bytes(), &id.digest).unwrap();
        let matched = || matching(root, "生成项目周报", "").unwrap();
        assert_eq!(matched().candidates[0].skill_id, "builtin-weekly");
        assert!(
            !matched()
                .candidates
                .iter()
                .any(|c| c.skill_id == id.skill_id)
        );
        activate(root, &id.skill_id, &id.digest, false).unwrap();
        let both = matched();
        assert_eq!(
            both.candidates.iter().filter(|c| c.name_conflict).count(),
            2
        );
        assert!(both.local_only);
        assert!(both.notice.unwrap().contains("显式"));
        disable(root, &id.skill_id, &id.digest).unwrap();
        assert!(
            !matched()
                .candidates
                .iter()
                .any(|c| c.skill_id == id.skill_id)
        );
    }

    #[test]
    fn interrupted_or_modified_activation_preserves_previously_loaded_version() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let one = add(root, "1.0.0");
        let id = &one.skill_id;
        activate(root, id, &one.digest, false).unwrap();
        let two = add(root, "2.0.0");
        let mut db = Catalog::open(root).unwrap();
        let second = db.locate(id, &two.digest).unwrap();
        db.items[second].pending = Some("interrupted".into());
        db.save().unwrap();
        drop(db);
        assert_eq!(resolve(root, id).unwrap().version, "1.0.0");
        let target = root.join("skills/personal").join(id).join(format!(
            "{}.md",
            crate::skillpack::digest_hex(&two.digest).unwrap()
        ));
        fs::write(target, md("2.0.0", "title: changed")).unwrap();
        assert!(activate(root, id, &two.digest, false).is_err());
        assert_eq!(resolve(root, id).unwrap().version, "1.0.0");
    }

    #[test]
    fn direct_write_to_the_catalog_cannot_skip_receipt_verification() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let one = add(root, "1.0.0");
        let id = &one.skill_id;
        activate(root, id, &one.digest, false).unwrap();
        let mut db = Catalog::open(root).unwrap();
        let i = db.locate(id, &one.digest).unwrap();
        db.items[i].receipt.as_mut().unwrap().digest = "wrong".into();
        db.save().unwrap();
        drop(db);
        assert!(resolve(root, id).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_install_directory_never_receives_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let outside = tempfile::tempdir().unwrap();
        let text = md("1.0.0", "id: weekly");
        let one = inspect(root, "SKILL.md", text.as_bytes())
            .unwrap()
            .item
            .skill;
        // 首次预检不再建立安装目录，测试自行准备父目录。
        fs::create_dir(root.join("skills")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("skills/personal")).unwrap();
        assert!(install(root, "SKILL.md", text.as_bytes(), &one.digest).is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
    #[test]
    fn bundled_synthetic_examples_reach_the_real_local_resolver() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../samples/trial-skills");
        let mut weekly_id = String::new();
        for (file, expected) in [
            ("weekly-v1/SKILL.md", "weekly"),
            ("weekly-v2.zip", "weekly"),
            ("minutes/SKILL.md", "minutes"),
            ("recon/SKILL.md", "recon"),
        ] {
            let path = samples.join(file);
            let name = path.file_name().unwrap().to_str().unwrap();
            let bytes = fs::read(&path).unwrap();
            let skill = inspect(root, name, &bytes).unwrap().item.skill;
            install(root, name, &bytes, &skill.digest).unwrap();
            activate(root, &skill.skill_id, &skill.digest, false).unwrap();
            let loaded = resolve(root, &skill.skill_id).unwrap();
            assert_eq!(loaded.kind, expected);
            assert!(!loaded.note.is_empty());
            assert!(!loaded.title.is_empty());
            if file == "weekly-v1/SKILL.md" {
                weekly_id = loaded.skill_id.clone();
            }
            if file == "weekly-v2.zip" {
                assert_eq!(loaded.skill_id, weekly_id);
                assert!(loaded.note.contains("纠偏"));
                assert!(!loaded.note.contains("本地参考说明"));
            }
        }
        let bytes = fs::read(samples.join("needs-adaptation.zip")).unwrap();
        assert!(
            inspect(root, "needs-adaptation.zip", &bytes)
                .unwrap_err()
                .contains("缺少依赖")
        );
    }
}

#[cfg(test)]
pub(crate) fn smoke_personal(root: &Path) -> Result<ResolvedSkill, String> {
    let bytes = include_bytes!("../../../../samples/trial-skills/weekly-v1/SKILL.md");
    smoke_import(root, bytes)
}

/// 仅由隔离的安装自检使用，实际重走预检、写入、激活和回执检查。
pub(crate) fn smoke_import(root: &Path, bytes: &[u8]) -> Result<ResolvedSkill, String> {
    let item = inspect(root, "SKILL.md", bytes)?.item;
    install(root, "SKILL.md", bytes, &item.skill.digest)?;
    activate(root, &item.skill.skill_id, &item.skill.digest, false)?;
    resolve(root, &item.skill.skill_id)
}

pub(crate) fn smoke_enterprise(root: &Path, id: &str) -> Result<ResolvedSkill, String> {
    sync(root)?;
    smoke_authorized(root, id)
}

pub(crate) fn smoke_authorized(root: &Path, id: &str) -> Result<ResolvedSkill, String> {
    let item = list(root)?
        .into_iter()
        .find(|it| it.skill.skill_id == id)
        .ok_or("同步后缺少授权技能")?;
    activate(root, id, &item.skill.digest, false)?;
    resolve(root, id)
}
