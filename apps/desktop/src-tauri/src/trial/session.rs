//! 单进程仅保留当前一次受管会话。令牌不传给 WebView、不落盘、不进子进程。
use super::{ManagedSkillPolicy, Path, PathBuf, is_managed, now, paired_root, transport};
use crate::{
    policy::{RolePolicy, verify_policy},
    store::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Mutex;
mod declines;
pub(super) use declines::verified_decline;
mod lease;
#[cfg(test)]
#[path = "../planner/managed_test.rs"]
mod managed_schedule;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_authority_and_device_are_required() {
        let info = Pairing {
            tenant_id: "firm".into(),
            subject: "alice".into(),
            device_id: "pc".into(),
            pairing_code: "short-lived".into(),
            public_key_hex: "a".repeat(64),
            port: 8787,
        };
        let mut issued = json!({"mode":"trial","tenant_id":"firm","subject":"alice","device_id":"pc","role":"工程","public_key_hex":"a".repeat(64),"credential_token":"private","expires_at":now()+10000});
        assert!(validate_binding(&info, &issued).is_ok());
        issued["device_id"] = json!("other");
        assert!(validate_binding(&info, &issued).is_err());
        issued["device_id"] = json!("pc");
        issued["public_key_hex"] = json!("b".repeat(64));
        assert!(validate_binding(&info, &issued).is_err());
        issued["public_key_hex"] = json!("a".repeat(64));
        issued["mode"] = json!("demo");
        assert!(validate_binding(&info, &issued).is_err());
    }

    #[test]
    fn confidential_model_matches_signed_role_sequence_and_private_endpoint() {
        let (private, public) = crate::crypto::generate_ed25519_keypair();
        let policy = |ids: &[&str]| {
            let sig = crate::crypto::ed25519_sign_hex(
                &private,
                format!("rh-model-policy-v1|工程|9|{}", ids.join(",")).as_bytes(),
            );
            json!({"role":"工程","revocation_seq":9,"allowed_models":ids,"signature":sig})
        };
        let one = policy(&["local-llama"]);
        assert_eq!(
            private_model(&public, "工程", 9, one.clone()).unwrap(),
            "local-llama"
        );
        assert_eq!(
            private_model(
                &public,
                "工程",
                9,
                policy(&["intranet-qwen", "local-llama"])
            )
            .unwrap(),
            "intranet-qwen"
        );
        assert!(private_model(&public, "工程", 10, one.clone()).is_err());
        assert!(private_model(&public, "财务", 9, one.clone()).is_err());
        assert!(private_model(&public, "工程", 9, policy(&["cloud-approved"])).is_err());
        assert!(private_model(&public, "工程", 9, policy(&[])).is_err());
        let mut changed = one;
        changed["allowed_models"] = json!(["intranet-qwen"]);
        assert!(private_model(&public, "工程", 9, changed).is_err());
    }

    #[test]
    fn reject_older_policy_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (sk, key) = crate::crypto::generate_ed25519_keypair();
        let mut p = RolePolicy {
            policy_version: "v1".into(),
            role: "工程".into(),
            allowed_skills: vec!["s-weekly".into()],
            allowed_tools: vec![],
            valid_until: now() + 10000,
            offline_lease_until: now() + 9000,
            revocation_seq: 2,
            signature: String::new(),
        };
        for seq in [2, 2, 1] {
            p.revocation_seq = seq;
            p.signature = crate::crypto::ed25519_sign_hex(
                &sk,
                format!(
                    "rh-policy-v1|v1|工程||s-weekly|{}|{}|{}",
                    p.valid_until, seq, p.offline_lease_until
                )
                .as_bytes(),
            );
            assert_eq!(
                verify_and_remember(dir.path(), &key, "工程", &p).is_ok(),
                seq == 2
            );
        }
        assert!(verify_and_remember(dir.path(), &key, "财务", &p).is_err());
    }
}

const SESSION_ERR: &str = "企业会话已变更或失效，请重新配对";
const BIND_ERR: &str = "配对信息与企业服务不一致，请向管理员核对";
const DEFAULT_PORT: u16 = 8787;
fn default_port() -> u16 {
    DEFAULT_PORT
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pairing {
    tenant_id: String,
    subject: String,
    device_id: String,
    pairing_code: String,
    public_key_hex: String,
    #[serde(default = "default_port")]
    port: u16,
}

#[derive(Clone, Serialize)]
pub struct Identity {
    pub tenant_id: String,
    pub subject: String,
    pub device_id: String,
    pub role: String,
    expires_at: u64,
    port: u16,
    pub scope: String,
    pub offline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isolated: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Clone)]
struct Session {
    root: PathBuf,
    identity: Identity,
    token: String,
    key: String,
    lease: Option<lease::Lease>,
}

static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);
static POLICY_WRITE: Mutex<()> = Mutex::new(());

pub(crate) fn planner_target() -> Result<Option<(PathBuf, Identity)>, String> {
    let state = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    match state.as_ref() {
        None => Ok(None),
        Some(s) if s.valid() && s.lease.is_none() && !s.identity.offline => {
            Ok(Some((s.root.clone(), s.identity.clone())))
        }
        _ => Err(SESSION_ERR.into()),
    }
}

pub(super) fn active_root(local: PathBuf) -> Result<PathBuf, String> {
    let result = ACTIVE
        .lock()
        .map_err(|_| SESSION_ERR)?
        .as_ref()
        .map(|s| s.root.clone());
    if let Some(path) = result {
        managed_skill_policy(&path)?;
        return Ok(path);
    }
    Ok(local)
}

pub(crate) fn scope(root: &Path) -> Result<String, String> {
    let state = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    match state.as_ref() {
        Some(s) if s.root == root && s.valid() => Ok(s.identity.scope.clone()),
        None if !is_managed(root) => Ok("local".into()),
        _ => Err(SESSION_ERR.into()),
    }
}

/// 仅在最终本机事务期间持锁，防止注销后旧会话继续完成发布。
pub(crate) fn with_current<T>(
    root: &Path,
    expected: &str,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let state = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    let ok = match state.as_ref() {
        Some(s) => {
            if s.root != root || s.identity.scope != expected || !s.valid() {
                return Err(SESSION_ERR.into());
            }
            if s.lease.is_some() {
                s.policy()?;
            }
            true
        }
        None => !is_managed(root) && expected == "local",
    };
    if !ok {
        return Err(SESSION_ERR.into());
    }
    action()
}

fn required<'a>(obj: &'a Value, key: &str) -> Result<&'a str, String> {
    obj[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| BIND_ERR.to_owned())
}

fn validate_binding(info: &Pairing, issued: &Value) -> Result<(), String> {
    if issued["mode"] != "trial"
        || issued["tenant_id"] != info.tenant_id
        || issued["subject"] != info.subject
        || issued["device_id"] != info.device_id
        || issued["public_key_hex"] != info.public_key_hex
        || issued["expires_at"].as_u64().unwrap_or_default() <= now()
    {
        return Err(BIND_ERR.into());
    }
    required(issued, "credential_token")?;
    required(issued, "role")?;
    Ok(())
}

fn verify_and_remember(root: &Path, key: &str, role: &str, p: &RolePolicy) -> Result<(), String> {
    if role != p.role || p.valid_until <= now() {
        return Err(SESSION_ERR.into());
    }
    verify_policy(key, p, now(), 0)?;
    remember_sequence(root, p.revocation_seq, false)
}

fn remember_sequence(root: &Path, seq: u64, strict: bool) -> Result<(), String> {
    use rusqlite::{OptionalExtension, TransactionBehavior};
    let _write = POLICY_WRITE.lock().map_err(|_| SESSION_ERR)?;
    let mut store = Store::open(&root.join("db"), "local", "default").map_err(|_| SESSION_ERR)?;
    let tx = store
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SESSION_ERR)?;
    let old = tx
        .query_row(
            "SELECT value FROM meta WHERE key='trusted_sequence'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(|_| SESSION_ERR)?
        .map(|s| s.parse::<u64>())
        .transpose()
        .map_err(|_| SESSION_ERR)?;
    if old.is_some_and(|v| v > seq || (strict && v == seq)) {
        return Err("已收到更新的企业策略，旧授权不能继续使用".into());
    }
    if old != Some(seq) {
        tx.execute("INSERT INTO meta(key,value) VALUES('trusted_sequence',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[seq.to_string()]).map_err(|_|SESSION_ERR)?;
    }
    tx.commit().map_err(|_| SESSION_ERR.into())
}

fn session_for(root: &Path) -> Result<Session, String> {
    ACTIVE
        .lock()
        .map_err(|_| SESSION_ERR)?
        .as_ref()
        .filter(|s| s.root == root && s.valid())
        .cloned()
        .ok_or_else(|| SESSION_ERR.into())
}

impl Session {
    fn valid(&self) -> bool {
        let wall = now();
        wall < self.identity.expires_at
            && self.lease.as_ref().is_none_or(|lease| lease.valid_at(wall))
    }
    fn fetch(&self, path: &str, body: Option<&Value>) -> Result<Value, String> {
        if self.lease.is_some() {
            return Err(lease::OFFLINE.into());
        }
        transport::request(self.identity.port, path, Some(&self.token), body, 6, || {
            false
        })
    }
    fn policy(&self) -> Result<RolePolicy, String> {
        if let Some(lease) = &self.lease {
            if !self.valid() {
                return Err(SESSION_ERR.into());
            }
            verify_and_remember(&self.root, &self.key, &self.identity.role, &lease.policy)?;
            if let Some(device) = &lease.device {
                device.recheck(&self.root)?;
            }
            return Ok(lease.policy.clone());
        }
        let mut body = self.fetch("/v1/policy", None)?;
        let p: RolePolicy =
            serde_json::from_value(body["policy"].take()).map_err(|_| SESSION_ERR)?;
        verify_and_remember(&self.root, &self.key, &self.identity.role, &p)?;
        Ok(p)
    }
}

pub fn managed_skill_policy(root: &Path) -> Result<Option<ManagedSkillPolicy>, String> {
    if !is_managed(root) {
        return Ok(None);
    }
    let s = session_for(root)?;
    let p = s.policy()?;
    if scope(root)? != s.identity.scope {
        return Err(SESSION_ERR.into());
    }
    Ok(Some(skill_policy(&s, &p)?))
}

fn skill_policy(s: &Session, p: &RolePolicy) -> Result<ManagedSkillPolicy, String> {
    Ok(ManagedSkillPolicy {
        isolated: s.identity.isolated.clone(),
        public_key_hex: s.key.clone(),
        role: p.role.clone(),
        allowed_skills: p.allowed_skills.clone(),
        mandatory_skills: crate::skill_runtime::mandatory_from_policy(p)?,
        allowed_tools: p.allowed_tools.clone(),
        revocation_seq: p.revocation_seq,
        expires_at_ms: p.valid_until.min(s.identity.expires_at),
    })
}

pub(super) fn require_task(root: &Path, skill: &str, port: Option<u16>) -> Result<(), String> {
    if !is_managed(root) {
        return Ok(());
    }
    let s = session_for(root)?;
    if s.identity.isolated.is_some() {
        let policy = s.policy()?;
        crate::isolated::check_offline_scope(
            &policy.allowed_skills,
            skill,
            s.identity.expires_at,
            now(),
            s.valid(),
            port.is_some(),
        )?;
    }
    Ok(())
}

pub(super) fn check_tool(root: &Path, tool: &str) -> Result<(), String> {
    if !is_managed(root) {
        return Ok(());
    }
    let s = session_for(root)?;
    let p = s.policy()?;
    if !p.allowed_tools.iter().any(|t| t == tool) || scope(root)? != s.identity.scope {
        return Err("当前岗位不允许使用所需工具".into());
    }
    Ok(())
}

pub fn fetch_skill_packages(root: &Path) -> Result<Vec<Value>, String> {
    let session = session_for(root)?;
    let policy = session.policy()?;
    let raw = session.fetch("/v1/skills/catalog", None)?;
    let entries = raw["entries"]
        .as_array()
        .filter(|e| e.len() <= 64)
        .ok_or(BIND_ERR)?;
    let mut packs = Vec::new();
    for entry in entries {
        let id = required(entry, "skill_id")?;
        let digest = required(entry, "digest")?;
        if !policy.allowed_skills.iter().any(|x| x == id)
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !digest
                .strip_prefix("sha256:")
                .is_some_and(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(BIND_ERR.into());
        }
        let pack = session.fetch(
            &format!("/v1/skills/package?skill_id={id}&digest={digest}"),
            None,
        )?;
        if pack["entry"] != *entry {
            return Err("企业技能包与目录版本不一致".into());
        }
        packs.push(pack);
    }
    if session.policy()?.revocation_seq != policy.revocation_seq
        || scope(root)? != session.identity.scope
    {
        return Err(SESSION_ERR.into());
    }
    Ok(packs)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelPolicy {
    allowed_models: Vec<String>,
    role: String,
    revocation_seq: u64,
    signature: String,
}

fn private_model(key: &str, role: &str, seq: u64, value: Value) -> Result<String, String> {
    use crate::routing::{Endpoint, EndpointKind, TaskClass, route};
    let policy: ModelPolicy = serde_json::from_value(value).map_err(|_| BIND_ERR)?;
    if policy.role != role
        || policy.revocation_seq != seq
        || policy.allowed_models.len() > 3
        || policy
            .allowed_models
            .windows(2)
            .any(|pair| pair[0] >= pair[1])
    {
        return Err(BIND_ERR.into());
    }
    let endpoints = policy
        .allowed_models
        .iter()
        .map(|id| {
            let kind = match id.as_str() {
                "local-llama" => EndpointKind::LocalModel,
                "intranet-qwen" => EndpointKind::IntranetModel,
                "cloud-approved" => EndpointKind::CloudModel,
                _ => return Err(BIND_ERR),
            };
            Ok(Endpoint {
                kind,
                available: true,
                version: seq.to_string(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let signed = format!(
        "rh-model-policy-v1|{role}|{seq}|{}",
        policy.allowed_models.join(",")
    );
    crate::crypto::ed25519_verify_hex(key, signed.as_bytes(), &policy.signature)
        .map_err(|_| BIND_ERR)?;
    let selected = route(
        TaskClass::Confidential,
        Some(EndpointKind::IntranetModel),
        &endpoints,
    );
    match selected.endpoint {
        Some(EndpointKind::IntranetModel) => Ok("intranet-qwen".to_owned()),
        Some(EndpointKind::LocalModel) => Ok("local-llama".to_owned()),
        _ => Err("岗位没有可用的私有模型。未发送汇总，请联系管理员".into()),
    }
}

pub(super) fn choose_model(root: &Path) -> Result<String, String> {
    let s = session_for(root)?;
    let p = s.policy()?;
    let names = s.fetch("/v1/model-policy", None)?;
    if scope(root)? != s.identity.scope {
        return Err(SESSION_ERR.into());
    }
    private_model(&s.key, &p.role, p.revocation_seq, names)
}

pub(super) fn infer(
    root: &Path,
    id: &str,
    model: &str,
    fields: &Value,
    cancelled: impl Fn() -> bool,
) -> Result<Value, String> {
    let s = session_for(root)?;
    s.policy()?;
    if s.lease.is_some() {
        return Err(lease::OFFLINE.into());
    }
    let body = json!({"request_id":id,"model":model,"confidential":true,"summary_fields":fields});
    let result = transport::request(
        s.identity.port,
        "/v1/gateway/infer",
        Some(&s.token),
        Some(&body),
        90,
        || cancelled() || scope(root).ok().as_deref() != Some(s.identity.scope.as_str()),
    )?;
    s.policy()?;
    Ok(result)
}

pub(super) fn query(root: &Path, id: &str) -> Result<Value, String> {
    let s = session_for(root)?;
    s.policy()?;
    s.fetch(&format!("/v1/budget/query?request_id={id}"), None)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn pair(local: &Path, info: Pairing) -> Result<Identity, String> {
    if ACTIVE.lock().map_err(|_| SESSION_ERR)?.is_some() {
        return Err("请先退出当前企业".into());
    }
    for id in [&info.tenant_id, &info.subject, &info.device_id] {
        if !valid_id(id) {
            return Err(BIND_ERR.into());
        }
    }
    if info.public_key_hex.len() != 64
        || !info.public_key_hex.bytes().all(|b| b.is_ascii_hexdigit())
        || info.pairing_code.is_empty()
        || info.pairing_code.len() > 256
    {
        return Err(BIND_ERR.into());
    }
    let payload = json!({"tenant_id":info.tenant_id,"subject":info.subject,"device_id":info.device_id,"pairing_code":info.pairing_code});
    let issued = transport::request(info.port, "/v1/auth/issue", None, Some(&payload), 6, || {
        false
    })?;
    validate_binding(&info, &issued)?;
    let root = paired_root(local, &info.tenant_id, &info.subject, &info.public_key_hex)?;
    let identity = Identity {
        tenant_id: info.tenant_id,
        subject: info.subject,
        device_id: info.device_id,
        role: required(&issued, "role")?.into(),
        expires_at: issued["expires_at"].as_u64().ok_or(BIND_ERR)?,
        port: info.port,
        scope: crate::crypto::random_token("workspace")?,
        offline: false,
        isolated: None,
    };
    let session = Session {
        identity: identity.clone(),
        root,
        token: required(&issued, "credential_token")?.into(),
        key: info.public_key_hex,
        lease: None,
    };
    session.policy()?;
    let mut active = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    if active.is_some() {
        return Err(SESSION_ERR.into());
    }
    *active = Some(session);
    Ok(identity)
}

#[tauri::command]
pub async fn pair_workspace(app: tauri::AppHandle, info: Pairing) -> Result<Identity, String> {
    super::blocking(move || pair(&super::root(&app)?, info)).await
}

// 到期或本机时间异常时，使失效授权和内存凭据一同退出。这里不请求企业网关。
fn live_identity(state: &mut Option<Session>) -> Option<Identity> {
    if state.as_ref().is_some_and(|s| !s.valid()) {
        *state = None;
    }
    state.as_ref().map(|s| s.identity.clone())
}

#[tauri::command]
pub fn current_identity() -> Result<Option<Identity>, String> {
    let mut state = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    Ok(live_identity(&mut state))
}

pub(super) fn sign_out() -> Result<(), String> {
    let active = ACTIVE.lock().map_err(|_| SESSION_ERR)?.take();
    if let Some(s) = active.filter(|s| s.lease.is_none()) {
        s.fetch("/v1/auth/logout", Some(&json!({})))
            .map_err(|_| "本机已退出。企业服务未确认注销，请管理员核对该设备会话".to_owned())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn logout_workspace() -> Result<(), String> {
    super::blocking(sign_out).await
}

#[tauri::command]
pub async fn enter_offline_workspace(scope: String) -> Result<Identity, String> {
    super::blocking(move || lease::enter(&scope)).await
}

#[tauri::command]
pub async fn import_revocation(scope: String, media: String) -> Result<u64, String> {
    super::blocking(move || apply_media(&scope, &media)).await
}

pub(super) fn apply_media(scope: &str, media: &str) -> Result<u64, String> {
    lease::apply(scope, media)
}

pub(in crate::trial) use lease::kit;

#[tauri::command]
pub async fn register_isolated_device(
    app: tauri::AppHandle,
    tenant_id: String,
    subject: String,
    device_id: String,
    public_key: String,
) -> Result<kit::Registration, String> {
    super::blocking(move || {
        kit::register(
            &super::local_root(&app)?,
            &tenant_id,
            &subject,
            &device_id,
            &public_key,
        )
    })
    .await
}

#[tauri::command]
pub async fn open_isolated_workspace(
    app: tauri::AppHandle,
    public_key: String,
    content: String,
) -> Result<Identity, String> {
    super::blocking(move || kit::enter(&super::local_root(&app)?, &public_key, &content)).await
}
