//! 只接受受管客户端取得的签名目录。身份、公钥、岗位和下载位置均来自 Rust 宿主。
use serde::{Deserialize, Serialize};

use super::{ManagedSkillPolicy, TrialSkill, now_ms, package};
use crate::distribution::CatalogEntry;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Proof {
    pub roles: Vec<String>,
    pub entry_digest: String,
    pub signature: String,
    pub pack_signature: String,
    pub sequence: u64,
    pub published: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    entry: Entry,
    package_base64: String,
    pack_digest: String,
    pack_signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    skill_id: String,
    version: String,
    digest: String,
    roles: Vec<String>,
    signature: String,
}

pub(super) fn allowed(item: &TrialSkill, policy: Option<&ManagedSkillPolicy>) -> bool {
    let Some(p) = policy else {
        return item.source != "enterprise";
    };
    if p.expires_at_ms <= now_ms() || !p.allowed_skills.contains(&format!("s-{}", item.skill.kind))
    {
        return false;
    }
    if let Some(digests) = &p.isolated {
        if item.source != "enterprise"
            || digests.get(&item.skill.skill_id) != Some(&item.skill.digest)
        {
            return false;
        }
    }
    if item.source != "enterprise" {
        return true;
    }
    item.proof.as_ref().is_some_and(|proof| {
        proof.published
            && proof.sequence == p.revocation_seq
            && proof.roles.contains(&p.role)
            && p.allowed_skills.contains(&item.skill.skill_id)
    })
}

pub(super) fn check(
    item: &TrialSkill,
    bytes: &[u8],
    policy: Option<&ManagedSkillPolicy>,
) -> Result<(), String> {
    if item.source != "enterprise" {
        return Ok(());
    }
    let p = policy.ok_or("需配对后才能使用企业技能")?;
    let proof = item.proof.as_ref().ok_or("企业目录签名缺失")?;
    if !allowed(item, policy) {
        return Err("企业技能未授权或已暂停，请同步企业目录".into());
    }
    let hex = |value: &str, n| value.len() == n && value.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex(&p.public_key_hex, 64)
        || !hex(&proof.signature, 128)
        || !hex(&proof.pack_signature, 128)
        || proof
            .roles
            .iter()
            .any(|r| r.is_empty() || r.contains(['|', ',']) || r.chars().any(char::is_control))
        || crate::publish::content_digest(bytes) != proof.entry_digest
    {
        return Err("企业目录签名格式或文件摘要无效".into());
    }
    let entry = CatalogEntry {
        skill_id: item.skill.skill_id.clone(),
        version: item.skill.version.clone(),
        digest: proof.entry_digest.clone(),
        roles: proof.roles.clone(),
        signature: proof.signature.clone(),
    };
    if !crate::distribution::verify_entry(&p.public_key_hex, &entry) {
        return Err("企业目录验签失败，已保留本机版本".into());
    }
    crate::source_isolation::verify_enterprise_claim(
        &p.public_key_hex,
        &item.skill.digest,
        &proof.pack_signature,
    )
}

pub(super) fn verify_package(
    raw: serde_json::Value,
    policy: &ManagedSkillPolicy,
) -> Result<(TrialSkill, Vec<u8>), String> {
    let envelope: Package = serde_json::from_value(raw).map_err(|_| "企业技能响应不完整")?;
    let entry = envelope.entry;
    let bytes = package::decode(&envelope.package_base64)?;
    let mut item = super::inspection::candidate("enterprise", "SKILL.md", &bytes, Some(policy))?;
    if entry.skill_id != item.skill.skill_id
        || entry.version != item.skill.version
        || item.skill.digest != envelope.pack_digest
    {
        return Err("企业清单与文件的技能、版本或整包摘要不一致".into());
    }
    item.proof = Some(Proof {
        roles: entry.roles,
        entry_digest: entry.digest,
        signature: entry.signature,
        pack_signature: envelope.pack_signature,
        sequence: policy.revocation_seq,
        published: true,
    });
    check(&item, &bytes, Some(policy))?;
    Ok((item, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{ed25519_sign_hex, generate_ed25519_keypair};
    use base64::{Engine, engine::general_purpose::STANDARD};
    #[test]
    fn policy_roles_content_signatures_and_revocation_are_bound() {
        let (key, public_key_hex) = generate_ed25519_keypair();
        let mut policy = ManagedSkillPolicy {
            isolated: None,
            public_key_hex,
            role: "工程".into(),
            allowed_skills: vec!["s-weekly".into()],
            allowed_tools: vec![
                "inspect_table_header".into(),
                "validate_office_result".into(),
            ],
            revocation_seq: 7,
            expires_at_ms: u64::MAX,
        };
        let bytes="---\nname: 工程周报\nkind: weekly\nid: s-weekly\nsource: enterprise\nlicense: 内部自用\nversion: 1.0.0\n---\n".as_bytes();
        let digest = crate::publish::content_digest(bytes);
        let d = package::parse("enterprise", "SKILL.md", bytes)
            .unwrap()
            .skill
            .digest;
        let sign = |s: String| ed25519_sign_hex(&key, s.as_bytes());
        let mut json = serde_json::json!({
            "entry":{"skill_id":"s-weekly","roles":["工程"],"version":"1.0.0","digest":digest,
                     "signature":sign(format!("rh-dist-catalog-v1|s-weekly|1.0.0|{digest}|工程"))},
            "pack_digest":d,"pack_signature":sign(format!("rh-enterprise-skill-v1|{d}")),
            "package_base64":STANDARD.encode(bytes)
        });
        let (item, _) = verify_package(json.clone(), &policy).unwrap();
        assert!(check(&item, bytes, None).is_err());
        assert!(check(&item, b"changed", Some(&policy)).is_err());
        assert!(package::parse("personal", "SKILL.md", bytes).is_err());
        policy.role = "财务".into();
        assert!(verify_package(json.clone(), &policy).is_err());
        policy.role = "工程".into();
        policy.revocation_seq += 1;
        assert!(check(&item, bytes, Some(&policy)).is_err());
        json["pack_signature"] = serde_json::json!("错误签名");
        assert!(verify_package(json, &policy).is_err());
    }
}
