//! 仅在当前进程保留本次企业离线授权。签发时服务端回收在线令牌。
use super::*;
pub(crate) mod kit;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{ed25519_sign_hex, generate_ed25519_keypair};
    use ed25519_dalek::SigningKey;

    fn online(base: &Path) -> (Session, SigningKey) {
        let (sk, key) = generate_ed25519_keypair();
        let root = paired_root(base, "company", "staff", &key).unwrap();
        let identity = Identity {
            tenant_id: "company".into(),
            subject: "staff".into(),
            device_id: "pc".into(),
            role: "工程".into(),
            expires_at: now() + 600_000,
            port: 1,
            scope: "old".into(),
            offline: false,
            isolated: None,
        };
        (
            Session {
                identity,
                root,
                token: "test-only".into(),
                key,
                lease: None,
            },
            sk,
        )
    }
    fn grant(sk: &SigningKey, since: u64, until: u64, seq: u64) -> Value {
        let sig = ed25519_sign_hex(
            sk,
            format!("rh-policy-v1|v1|工程|validate_office_result|s-weekly|{until}|{seq}|{until}")
                .as_bytes(),
        );
        let signature = ed25519_sign_hex(
            sk,
            format!("rh-offline-v1|company|staff|pc|{since}|{sig}").as_bytes(),
        );
        json!({"tenant_id":"company","subject":"staff","device_id":"pc","issued_at":since,
            "policy":{"policy_version":"v1","role":"工程","allowed_tools":["validate_office_result"],
            "allowed_skills":["s-weekly"],"valid_until":until,"offline_lease_until":until,
            "revocation_seq":seq,"signature":sig},"signature":signature})
    }
    fn media(sk: &SigningKey, seq: u64, since: u64, until: u64) -> String {
        let signature = ed25519_sign_hex(
            sk,
            format!("rh-revocation-v1|company|{seq}|{since}|{until}").as_bytes(),
        );
        json!({"tenant_id":"company","issued_at":since,"expires_at":until,
            "revocation_seq":seq,"signature":signature})
        .to_string()
    }
    #[test]
    fn local_identity_check_removes_expired_online_and_offline_sessions() {
        let base = tempfile::tempdir().unwrap();
        let (s, key) = online(base.path());
        let mut state = Some(s.clone());
        assert_eq!(live_identity(&mut state).unwrap().scope, "old");
        state.as_mut().unwrap().identity.expires_at = now().saturating_sub(1);
        assert!(live_identity(&mut state).is_none() && state.is_none());
        let t = now();
        let mut off = admit(&s, grant(&key, t, t + 60_000, 4)).unwrap();
        off.lease.as_mut().unwrap().anchor = t + 10_000;
        state = Some(off);
        assert!(live_identity(&mut state).is_none() && state.is_none());
    }
    #[test]
    fn explicit_grant_drops_online_credentials_changes_scope_and_never_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let (s, key) = online(dir.path());
        let t = now();
        let out = admit(&s, grant(&key, t, t + 60_000, 5)).unwrap();
        assert!(out.identity.offline && out.token.is_empty());
        assert_ne!(out.identity.scope, s.identity.scope);
        assert_eq!(out.identity.expires_at, t + 60_000);
        assert_eq!(out.policy().unwrap().revocation_seq, 5);
        assert_eq!(out.fetch("/v1/policy", None).unwrap_err(), OFFLINE);
        assert!(admit(&out, grant(&key, t, t + 60_000, 6)).is_err());
        let lease = out.lease.as_ref().unwrap();
        assert!(!lease.valid_at(t + 60_000));
        assert!(!lease.valid_at(t - 10_000));
    }
    #[test]
    fn signed_lease_rejects_another_device_tamper_zero_duration_and_clock_anomaly() {
        let dir = tempfile::tempdir().unwrap();
        let (s, key) = online(dir.path());
        let t = now();
        for mut bad in [
            grant(&key, t, t, 5),
            grant(&key, t + 50_000, t + 60_000, 5),
            grant(&key, t, t + 1_800_001, 5),
        ] {
            assert!(admit(&s, bad.take()).is_err());
        }
        for field in ["tenant_id", "subject", "device_id", "signature"] {
            let mut changed = grant(&key, t, t + 60_000, 5);
            changed[field] = json!("wrong");
            assert!(admit(&s, changed).is_err());
        }
        let mut changed = grant(&key, t, t + 60_000, 5);
        changed["policy"]["allowed_skills"][0] = json!("s-recon");
        assert!(admit(&s, changed).is_err());
    }
    #[test]
    fn only_fresh_signed_media_advances_the_persistent_revocation_floor() {
        let dir = tempfile::tempdir().unwrap();
        let (s, key) = online(dir.path());
        let (other, _) = generate_ed25519_keypair();
        let t = now();
        let out = admit(&s, grant(&key, t, t + 60_000, 5)).unwrap();
        for bad in [
            media(&key, 6, t - 15_000, t - 1),
            media(&key, 6, t + 60_000, t + 62_000),
            media(&key, 5, t, t + 60_000),
            media(&key, 3, t, t + 60_000),
            media(&other, 6, t, t + 60_000),
            media(&key, 6, t, t + 60_000).replace("company", "elsewhere"),
            "{}".into(),
        ] {
            assert!(revoke(&out, &bad).is_err());
            assert!(out.policy().is_ok());
        }
        let ok = media(&key, 7, t, t + 60_000);
        assert_eq!(revoke(&out, &ok).unwrap(), 7);
        assert!(out.policy().is_err());
        assert!(revoke(&out, &ok).is_err());
        assert!(admit(&s, grant(&key, t, t + 60_000, 6)).is_err());
        assert!(admit(&s, grant(&key, t, t + 60_000, 7)).is_ok());
    }
}

use std::time::Instant;

const WINDOW: u64 = 1_800_000;
const INVALID: &str = "企业离线许可无效、已过期或本机时间异常，请重新配对";
const INVALID_MEDIA: &str = "撤权介质无效、过期或序号未更新，原授权未变";
pub(super) const OFFLINE: &str = "离线期间不能连接企业服务、调用模型或同步技能";

// 只缓存通过双重验签的岗位策略。没有自动降级、磁盘令牌或重新激活入口。
#[derive(Clone)]
pub(super) struct Lease {
    pub(super) policy: RolePolicy,
    // 仅独立隔离介质持有登记锁，阻止另一进程使用同一份登记或提前覆盖它。
    pub(super) device: Option<std::sync::Arc<kit::Device>>,
    anchor: u64,
    start: Instant,
}
impl Lease {
    pub(super) fn valid_at(&self, wall: u64) -> bool {
        let elapsed = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let expected = self.anchor.saturating_add(elapsed);
        wall.abs_diff(expected) <= 2_000 && wall.max(expected) < self.policy.offline_lease_until
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedLease {
    tenant_id: String,
    subject: String,
    device_id: String,
    issued_at: u64,
    policy: RolePolicy,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Media {
    tenant_id: String,
    revocation_seq: u64,
    issued_at: u64,
    expires_at: u64,
    signature: String,
}

impl SignedLease {
    fn authenticate(&self, key: &str) -> Result<(), String> {
        let message = format!(
            "rh-offline-v1|{}|{}|{}|{}|{}",
            self.tenant_id, self.subject, self.device_id, self.issued_at, self.policy.signature
        );
        crate::crypto::ed25519_verify_hex(key, message.as_bytes(), &self.signature)
            .map_err(|_| INVALID.into())
    }
}
impl Media {
    fn authenticate(&self, key: &str) -> Result<(), String> {
        let message = format!(
            "rh-revocation-v1|{}|{}|{}|{}",
            self.tenant_id, self.revocation_seq, self.issued_at, self.expires_at
        );
        crate::crypto::ed25519_verify_hex(key, message.as_bytes(), &self.signature)
            .map_err(|_| INVALID_MEDIA.into())
    }
}

fn admit(s: &Session, value: Value) -> Result<Session, String> {
    let grant: SignedLease = serde_json::from_value(value).map_err(|_| INVALID)?;
    grant.authenticate(&s.key)?;
    let p = grant.policy;
    let current = now();
    if s.lease.is_some()
        || s.identity.tenant_id != grant.tenant_id
        || s.identity.subject != grant.subject
        || s.identity.device_id != grant.device_id
        || grant.issued_at > current
        || current.saturating_sub(grant.issued_at) > 15_000
        || p.offline_lease_until <= current
        || p.offline_lease_until > p.valid_until
        || p.valid_until > s.identity.expires_at
        || p.offline_lease_until - grant.issued_at > WINDOW
    {
        return Err(INVALID.into());
    }
    verify_and_remember(&s.root, &s.key, &s.identity.role, &p)?;
    let mut identity = s.identity.clone();
    identity.offline = true;
    identity.expires_at = p.offline_lease_until;
    identity.scope = crate::crypto::random_token("workspace")?;
    Ok(Session {
        identity,
        root: s.root.clone(),
        token: String::new(),
        key: s.key.clone(),
        lease: Some(Lease {
            device: None,
            policy: p,
            anchor: current,
            start: Instant::now(),
        }),
    })
}

fn revoke(s: &Session, text: &str) -> Result<u64, String> {
    let lease = s.lease.as_ref().ok_or(INVALID_MEDIA)?;
    if text.len() > 2048 {
        return Err(INVALID_MEDIA.into());
    }
    let m: Media = serde_json::from_str(text).map_err(|_| INVALID_MEDIA)?;
    let current = now();
    if m.tenant_id != s.identity.tenant_id
        || m.revocation_seq <= lease.policy.revocation_seq
        || m.issued_at > current
        || m.expires_at <= current
        || m.expires_at - m.issued_at > WINDOW
        || !lease.valid_at(current)
    {
        return Err(INVALID_MEDIA.into());
    }
    m.authenticate(&s.key)?;
    remember_sequence(&s.root, m.revocation_seq, true)?;
    Ok(m.revocation_seq)
}

pub(super) fn enter(scope: &str) -> Result<Identity, String> {
    let old = ACTIVE
        .lock()
        .map_err(|_| SESSION_ERR)?
        .as_ref()
        .filter(|s| s.identity.scope == scope && s.lease.is_none() && s.valid())
        .cloned()
        .ok_or(SESSION_ERR)?;
    let value = old.fetch("/v1/auth/offline", Some(&json!({})))?;
    let mut guard = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    if guard.as_ref().is_none_or(|s| s.identity.scope != scope) {
        return Err(SESSION_ERR.into());
    }
    let result = admit(&old, value)?;
    let identity = result.identity.clone();
    *guard = Some(result);
    Ok(identity)
}

pub(super) fn apply(scope: &str, text: &str) -> Result<u64, String> {
    let mut state = ACTIVE.lock().map_err(|_| SESSION_ERR)?;
    let current = state
        .as_ref()
        .filter(|s| s.identity.scope == scope)
        .ok_or(SESSION_ERR)?;
    let seq = revoke(current, text)?;
    // 与另存提交共用会话锁，序号落盘后不再放行旧授权。
    *state = None;
    Ok(seq)
}
