//! 隔离机先登记、独立核对公钥，再导入管理员签发的限时办公包。
//! 不持久化令牌或完整许可。重新启动后仍须交验原件和独立公钥。
use super::*;
use crate::{
    crypto::{ed25519_verify_hex, random_token, sha256_hex},
    skill_runtime,
};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    sync::Arc,
};

#[cfg(test)]
mod tests;

const META: &str = "trial.isolated.registration.v1";
const BAD: &str = "离线介质未通过核验。请核对登记、公钥、签发时间和完整文件";
const REREGISTER: &str = "本机登记不匹配或原介质已失效，请核对公钥和登记后重新签发";
const BUSY: &str = "该设备登记正在使用，请先退出其他试用窗口";
const MAX: usize = 96 * 1024;

#[derive(Serialize)]
pub struct Registration {
    tenant_id: String,
    subject: String,
    device_id: String,
    challenge: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    challenge: String,
    registered_at: u64,
    latest_wall: u64,
    accepted: Option<String>,
}

impl Binding {
    fn check(
        &self,
        challenge: &str,
        issued: u64,
        wall: u64,
        signature_hash: &str,
    ) -> Result<(), String> {
        if self.challenge != challenge
            || issued < self.registered_at
            || issued > wall
            || wall.saturating_add(2_000) < self.latest_wall
            || self
                .accepted
                .as_deref()
                .is_some_and(|v| v != signature_hash)
        {
            return Err(REREGISTER.into());
        }
        Ok(())
    }

    fn save(&self, db: &Store) -> Result<(), String> {
        db.set_meta(META, &serde_json::to_string(self).map_err(|_| BAD)?)
            .map_err(|_| BAD.into())
    }
}

fn read_binding(db: &Store) -> Result<Binding, String> {
    let raw = db.get_meta(META).map_err(|_| BAD)?.ok_or(REREGISTER)?;
    serde_json::from_str(&raw).map_err(|_| BAD.into())
}

fn open_store(root: &Path) -> Result<Store, String> {
    Store::open(&root.join("db"), "local", "default").map_err(|_| BAD.into())
}

fn claim(root: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("db").join(".isolated.lock"))
        .map_err(|_| BUSY)?;
    file.try_lock().map_err(|_| BUSY)?;
    Ok(file)
}

pub(in crate::trial::session) struct Device {
    _guard: File,
    accepted: String,
}

impl Device {
    pub(in crate::trial::session) fn recheck(&self, root: &Path) -> Result<(), String> {
        let _writer = POLICY_WRITE.lock().map_err(|_| SESSION_ERR)?;
        let db = open_store(root)?;
        let mut state = read_binding(&db)?;
        let wall = now();
        if state.accepted.as_deref() != Some(self.accepted.as_str())
            || wall.saturating_add(2_000) < state.latest_wall
        {
            return Err(REREGISTER.into());
        }
        if wall.saturating_sub(state.latest_wall) >= 1_000 {
            state.latest_wall = wall;
            state.save(&db)?;
        }
        Ok(())
    }
}

fn canonical_hex(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn workspace(
    local: &Path,
    tenant: &str,
    subject: &str,
    device: &str,
    key: &str,
) -> Result<PathBuf, String> {
    if is_managed(local)
        || ![tenant, subject, device].into_iter().all(valid_id)
        || !canonical_hex(key, 64)
    {
        return Err(BIND_ERR.into());
    }
    crate::crypto::validating_key(key)?;
    // 离线单机不继承联网企业区的历史或令牌。设备和公钥均锁定在本次登记中。
    paired_root(
        local,
        tenant,
        subject,
        &format!("isolated-v1/{device}/{key}"),
    )
}

pub(in crate::trial) fn register(
    local: &Path,
    tenant: &str,
    subject: &str,
    device: &str,
    key: &str,
) -> Result<Registration, String> {
    let challenge = sha256_hex(random_token("registration")?.as_bytes());
    record(local, tenant, subject, device, key, challenge, now())
}

fn record(
    local: &Path,
    tenant: &str,
    subject: &str,
    device: &str,
    key: &str,
    challenge: String,
    wall: u64,
) -> Result<Registration, String> {
    let root = workspace(local, tenant, subject, device, key)?;
    let _guard = claim(&root)?;
    let db = open_store(&root)?;
    let state = Binding {
        challenge: challenge.clone(),
        registered_at: wall,
        latest_wall: wall,
        accepted: None,
    };
    with_current(local, "local", || state.save(&db))?;
    Ok(Registration {
        tenant_id: tenant.into(),
        subject: subject.into(),
        device_id: device.into(),
        challenge,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Medium {
    edition: String,
    mode: String,
    challenge: String,
    grant: SignedLease,
    revocation: Media,
    packages: Vec<Value>,
    signature: String,
}

impl Medium {
    fn verify(&self, key: &str, t: u64) -> Result<BTreeMap<String, String>, String> {
        let grant = &self.grant;
        let media = &self.revocation;
        let p = &grant.policy;
        if self.edition != "air_gapped"
            || self.mode != "rules_only"
            || !canonical_hex(&self.challenge, 64)
            || !canonical_hex(&self.signature, 128)
            || !canonical_hex(key, 64)
            || ![&grant.tenant_id, &grant.subject, &grant.device_id]
                .iter()
                .all(|s| valid_id(s))
            || grant.issued_at > t
            || p.offline_lease_until <= t
            || p.offline_lease_until != p.valid_until
            || p.offline_lease_until - grant.issued_at > WINDOW
            || media.tenant_id != grant.tenant_id
            || media.issued_at != grant.issued_at
            || media.expires_at < p.offline_lease_until
            || media.expires_at - media.issued_at > WINDOW
            || media.revocation_seq != p.revocation_seq
            || !(1..=3).contains(&self.packages.len())
            || self.packages.len() != p.allowed_skills.len()
            || p.policy_version.is_empty()
            || p.policy_version.contains('|')
            || p.policy_version.chars().any(char::is_control)
        {
            return Err(BAD.into());
        }
        let needs_table = p.allowed_skills.iter().any(|id| id != "s-minutes");
        if p.allowed_tools != ["inspect_table_header", "validate_office_result"]
            && (needs_table || p.allowed_tools != ["validate_office_result"])
        {
            return Err(BAD.into());
        }
        let mut selected = BTreeMap::new();
        let mut signed = Vec::new();
        for (pack, id) in self.packages.iter().zip(&p.allowed_skills) {
            let entry = &pack["entry"];
            let signature = required(entry, "signature")?;
            let pack_signature = required(pack, "pack_signature")?;
            let digest = required(pack, "pack_digest")?;
            if !matches!(
                (p.role.as_str(), id.as_str()),
                ("工程", "s-weekly" | "s-minutes") | ("财务", "s-recon")
            ) || !canonical_hex(signature, 128)
                || !canonical_hex(pack_signature, 128)
                || required(entry, "skill_id")? != id
                || entry["roles"] != json!([p.role])
                || selected.insert(id.clone(), digest.to_owned()).is_some()
            {
                return Err(BAD.into());
            }
            signed.push(format!("{signature}:{pack_signature}"));
        }
        if selected.keys().ne(p.allowed_skills.iter()) {
            return Err(BAD.into());
        }
        let canonical = format!(
            "rh-isolated-kit-v1|air_gapped|rules_only|{}|{}|{}|{}",
            self.challenge,
            grant.signature,
            media.signature,
            signed.join(",")
        );
        ed25519_verify_hex(key, canonical.as_bytes(), &self.signature).map_err(|_| BAD)?;
        grant.authenticate(key)?;
        media.authenticate(key)?;
        verify_policy(key, p, t, 0).map_err(|_| BAD)?;
        Ok(selected)
    }
}

pub(in crate::trial) fn enter(local: &Path, key: &str, content: &str) -> Result<Identity, String> {
    if content.len() > MAX {
        return Err(BAD.into());
    }
    if ACTIVE.lock().map_err(|_| SESSION_ERR)?.is_some() {
        return Err(SESSION_ERR.into());
    }
    let kit: Medium = serde_json::from_str(content).map_err(|_| BAD)?;
    let started = Instant::now();
    let wall = now();
    let selected = kit.verify(key, wall)?;
    let grant = kit.grant;
    let root = workspace(
        local,
        &grant.tenant_id,
        &grant.subject,
        &grant.device_id,
        key,
    )?;
    let lock = claim(&root)?;
    let store = open_store(&root)?;
    let mut binding = read_binding(&store)?;
    let accepted = sha256_hex(kit.signature.as_bytes());
    binding.check(&kit.challenge, grant.issued_at, wall, &accepted)?;
    let identity = Identity {
        tenant_id: grant.tenant_id,
        subject: grant.subject,
        device_id: grant.device_id,
        role: grant.policy.role.clone(),
        expires_at: grant.policy.offline_lease_until,
        port: 0,
        scope: random_token("workspace")?,
        offline: true,
        isolated: Some(selected),
    };
    let lease = Lease {
        policy: grant.policy,
        anchor: wall,
        start: started,
        device: Some(Arc::new(Device {
            _guard: lock,
            accepted: accepted.clone(),
        })),
    };
    let session = Session {
        root,
        identity: identity.clone(),
        token: String::new(),
        key: key.into(),
        lease: Some(lease),
    };
    let p = &session.lease.as_ref().ok_or(BAD)?.policy;
    skill_runtime::import_medium(
        &session.root,
        skill_policy(&session, p)?,
        kit.packages,
        || {
            if !session.valid() {
                return Err(BAD.into());
            }
            verify_and_remember(&session.root, key, &identity.role, p)?;
            binding.accepted = Some(accepted);
            binding.latest_wall = binding.latest_wall.max(now());
            binding.save(&store)
        },
    )?;
    let mut active = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    if active.is_some() || !session.valid() {
        return Err(SESSION_ERR.into());
    }
    session.policy()?;
    *active = Some(session);
    Ok(identity)
}
