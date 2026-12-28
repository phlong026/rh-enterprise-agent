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

const LOCKED: &str = "企业岗位要求保留此技能，员工不可停用。需要调整请联系管理员。";
const INVALID_LOCK: &str = "企业强制技能声明无效，请联系管理员重新签发。";

/// 仅供已通过原有 Ed25519 验签、时限和撤权序号检查的岗位策略调用。
/// 沿用签名覆盖的版本字段，技能文件与同版原包摘要不因岗位约束而变化。
pub(crate) fn mandatory_from_policy(
    policy: &crate::policy::RolePolicy,
) -> Result<Vec<String>, String> {
    let version = &policy.policy_version;
    if !version.starts_with("trial-2") {
        if version.contains("-required") {
            return Err(INVALID_LOCK.into());
        }
        return Ok(Vec::new());
    }
    let prefix = format!("trial-2-{}-r{}-", policy.role, policy.revocation_seq);
    let (bound, list) = version
        .strip_prefix(&prefix)
        .and_then(|rest| rest.split_once("-required:"))
        .ok_or(INVALID_LOCK)?;
    if bound.len() != 16
        || !bound
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(INVALID_LOCK.into());
    }
    let mut selected = Vec::new();
    for id in list.split(',') {
        if !matches!(
            (policy.role.as_str(), id),
            ("工程", "s-weekly" | "s-minutes") | ("财务", "s-recon")
        ) || !policy.allowed_skills.iter().any(|v| v == id)
            || selected
                .last()
                .is_some_and(|prior: &String| prior.as_str() >= id)
        {
            return Err(INVALID_LOCK.into());
        }
        selected.push(id.to_owned());
    }
    Ok(selected)
}

fn mandatory(item: &TrialSkill, policy: Option<&ManagedSkillPolicy>) -> bool {
    item.source == "enterprise"
        && allowed(item, policy)
        && policy.is_some_and(|p| p.mandatory_skills.contains(&item.skill.skill_id))
}

/// 不能信任本地目录里的上一次布尔值。被停用过的技能要重新检验，不能直接获得生效回执。
pub(super) fn apply_policy(item: &mut TrialSkill, policy: Option<&ManagedSkillPolicy>) {
    item.mandatory = mandatory(item, policy);
    if item.mandatory && item.state == "disabled" {
        super::clear_receipt(item);
        item.state = "installed".into();
    }
}

pub(super) fn ensure_optional(
    item: &TrialSkill,
    policy: Option<&ManagedSkillPolicy>,
) -> Result<(), String> {
    if !allowed(item, policy) {
        return Err("当前技能授权已变化，请刷新企业目录。".into());
    }
    if mandatory(item, policy) {
        return Err(LOCKED.into());
    }
    Ok(())
}

pub(super) fn present(item: &mut TrialSkill, policy: Option<&ManagedSkillPolicy>) {
    apply_policy(item, policy);
    if item.mandatory {
        item.reason = if item.reason.is_empty() {
            LOCKED.to_owned()
        } else {
            format!("{} {LOCKED}", item.reason)
        };
    }
}

pub(super) fn allowed(item: &TrialSkill, policy: Option<&ManagedSkillPolicy>) -> bool {
    // 文件身份分域。即使本地记录被改写，个人行也不能冒用企业 ID 批量停用同名技能。
    match item.source.as_str() {
        "enterprise" if item.skill.skill_id == format!("s-{}", item.skill.kind) => {}
        "personal" if item.skill.skill_id.starts_with("personal-") => {}
        "builtin" if item.skill.skill_id == format!("builtin-{}", item.skill.kind) => {}
        _ => return false,
    }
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
    apply_policy(&mut item, Some(policy));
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
            mandatory_skills: vec![],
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

#[cfg(test)]
mod mandatory_tests {
    use super::*;
    use crate::crypto::{ed25519_sign_hex, generate_ed25519_keypair};
    use crate::skill_runtime::{Catalog, disable_in_catalog, receipt, sync_packages};
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn signed_weekly() -> (ManagedSkillPolicy, serde_json::Value) {
        let (key, public_key_hex) = generate_ed25519_keypair();
        let policy = ManagedSkillPolicy {
            isolated: None,
            mandatory_skills: vec!["s-weekly".into()],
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
        let bytes = "---\nname: 工程周报\nkind: weekly\nid: s-weekly\nsource: enterprise\nlicense: 内部自用\nversion: 1.0.0\n---\n".as_bytes();
        let digest = crate::publish::content_digest(bytes);
        let d = package::parse("enterprise", "SKILL.md", bytes)
            .unwrap()
            .skill
            .digest;
        let sign = |s: String| ed25519_sign_hex(&key, s.as_bytes());
        (
            policy,
            serde_json::json!({
                "entry":{"skill_id":"s-weekly","roles":["工程"],"version":"1.0.0","digest":digest,
                         "signature":sign(format!("rh-dist-catalog-v1|s-weekly|1.0.0|{digest}|工程"))},
                "pack_digest":d,"pack_signature":sign(format!("rh-enterprise-skill-v1|{d}")),
                "package_base64":STANDARD.encode(bytes)
            }),
        )
    }

    #[test]
    fn ac08b_only_canonical_mandatory_subsets_of_verified_role_policies_are_accepted() {
        use crate::policy::{RolePolicy, verify_policy};
        let (key, public) = generate_ed25519_keypair();
        let mut policy = RolePolicy {
            policy_version: "trial-2-工程-r7-0123456789abcdef-required:s-minutes,s-weekly".into(),
            role: "工程".into(),
            allowed_tools: vec![],
            allowed_skills: vec!["s-weekly".into(), "s-minutes".into()],
            valid_until: 3000,
            revocation_seq: 7,
            offline_lease_until: 2000,
            signature: String::new(),
        };
        let msg = format!(
            "rh-policy-v1|{}|工程||s-minutes,s-weekly|3000|7|2000",
            policy.policy_version
        );
        policy.signature = ed25519_sign_hex(&key, msg.as_bytes());
        verify_policy(&public, &policy, 1000, 7).unwrap();
        assert_eq!(
            mandatory_from_policy(&policy).unwrap(),
            ["s-minutes", "s-weekly"]
        );
        assert!(verify_policy(&public, &policy, 1000, 8).is_err());
        policy.policy_version = "trial-1-工程-r7-0123456789abcdef".into();
        assert!(verify_policy(&public, &policy, 1000, 7).is_err());
        assert!(mandatory_from_policy(&policy).unwrap().is_empty());
        for bad in [
            "trial-2-工程-r7-0123456789abcdef",
            "trial-2-工程-r6-0123456789abcdef-required:s-weekly",
            "trial-2-工程-r7-xyz-required:s-weekly",
            "trial-2-工程-r7-0123456789abcdef-required:",
            "trial-2-工程-r7-0123456789abcdef-required:s-weekly,s-weekly",
            "trial-2-工程-r7-0123456789abcdef-required:s-weekly,s-minutes",
            "trial-2-工程-r7-0123456789abcdef-required:s-recon",
            "trial-2-工程-r7-0123456789abcdef-required:personal-weekly",
            "trial-1-工程-r7-0123456789abcdef-required:s-weekly",
            "trial-2-财务-r7-0123456789abcdef-required:s-weekly",
        ] {
            policy.policy_version = bad.into();
            assert!(mandatory_from_policy(&policy).is_err(), "{bad}");
        }
        policy.policy_version = "trial-2-工程-r7-0123456789abcdef-required:s-weekly".into();
        policy.allowed_skills = vec!["s-minutes".into()];
        assert!(mandatory_from_policy(&policy).is_err());
    }

    #[test]
    #[ignore = "由 node scripts/verify-mandatory.mjs 传入临时服务签出的合成材料"]
    fn ac08b_node_issued_skills() {
        use crate::policy::{RolePolicy, verify_policy};
        let value: serde_json::Value =
            serde_json::from_str(&std::env::var("RH_TEST_SIGNED_SKILLS").unwrap()).unwrap();
        let key = value["public_key_hex"].as_str().unwrap();
        let read_policy = |field: &str| {
            let p: RolePolicy = serde_json::from_value(value[field].clone()).unwrap();
            verify_policy(key, &p, now_ms(), 0).unwrap();
            let mandatory_skills = mandatory_from_policy(&p).unwrap();
            assert_eq!(mandatory_skills, ["s-weekly"]);
            ManagedSkillPolicy {
                public_key_hex: key.to_owned(),
                role: p.role,
                revocation_seq: p.revocation_seq,
                expires_at_ms: p.valid_until,
                allowed_skills: p.allowed_skills,
                allowed_tools: p.allowed_tools,
                mandatory_skills,
                isolated: None,
            }
        };
        let policy = read_policy("policy");
        let isolated = read_policy("isolated");
        assert_eq!(isolated.allowed_skills, ["s-weekly"]);
        assert_eq!(isolated.revocation_seq, policy.revocation_seq);
        let root = tempfile::tempdir().unwrap();
        let open = || Catalog::open_with(root.path(), || Ok(Some(policy.clone()))).unwrap();
        let packets = value["packages"].as_array().unwrap().clone();
        sync_packages(root.path(), packets, open(), || Ok(())).unwrap();
        set_active(open());
        let before = open().items;
        let get = |id: &str| before.iter().find(|row| row.skill.skill_id == id).unwrap();
        let weekly = get("s-weekly");
        let minutes = get("s-minutes");
        assert!(weekly.mandatory && !minutes.mandatory);
        let blocked = disable_in_catalog(open(), "s-weekly", &weekly.skill.digest).unwrap_err();
        assert!(blocked.contains("不可停用"));
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            serde_json::to_value(open().items).unwrap()
        );
        let list = disable_in_catalog(open(), "s-minutes", &minutes.skill.digest).unwrap();
        assert!(list.iter().any(|row| row.skill.skill_id == "s-weekly"
            && row.state == "active"
            && row.reason.contains("不可停用")));
        assert!(
            list.iter()
                .any(|row| row.skill.skill_id == "s-minutes" && row.state == "disabled")
        );
    }

    fn set_active(mut db: Catalog) {
        for row in db.items.iter_mut().filter(|row| row.source == "enterprise") {
            row.state = "active".into();
            row.skill.activation_id = format!("act-{}", row.skill.skill_id);
            let mut loaded = receipt(&row.skill);
            loaded.revocation_seq = db.policy.as_ref().map(|p| p.revocation_seq);
            row.receipt = Some(loaded);
        }
        db.save().unwrap();
    }

    #[test]
    fn ac08b_mandatory_survives_restart_and_rejects_disable_without_other_changes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (mut policy, pack) = signed_weekly();
        let open =
            |p: &ManagedSkillPolicy| Catalog::open_with(root, || Ok(Some(p.clone()))).unwrap();
        let visible = sync_packages(root, vec![pack.clone()], open(&policy), || Ok(())).unwrap();
        let item = visible
            .iter()
            .find(|row| row.source == "enterprise")
            .unwrap();
        assert!(
            item.mandatory && item.reason.contains("不可停用"),
            "签发后应明确展示强制原因"
        );
        let id = &item.skill.skill_id;
        let digest = &item.skill.digest;
        set_active(open(&policy));
        let before = serde_json::to_value(open(&policy).items).unwrap();
        let mut edited = open(&policy);
        edited
            .items
            .iter_mut()
            .find(|row| row.source == "enterprise")
            .unwrap()
            .mandatory = false;
        let err = disable_in_catalog(edited, id, digest).unwrap_err();
        assert!(err.contains("不可停用"));
        assert_eq!(serde_json::to_value(open(&policy).items).unwrap(), before);
        // 伪造磁盘里的布尔值不会解锁；活动状态与回执不被同步抹去。
        let mut edited = open(&policy);
        edited
            .items
            .iter_mut()
            .find(|row| row.source == "enterprise")
            .unwrap()
            .mandatory = false;
        edited.save().unwrap();
        drop(edited);
        let rows = sync_packages(root, vec![pack.clone()], open(&policy), || Ok(())).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.mandatory && row.state == "active" && row.receipt.is_some())
        );
        policy.revocation_seq += 1;
        policy.mandatory_skills.clear();
        assert!(open(&policy).locate(id, digest).is_err());
        sync_packages(root, vec![pack.clone()], open(&policy), || Ok(())).unwrap();
        set_active(open(&policy));
        let rows = disable_in_catalog(open(&policy), id, digest).unwrap();
        assert!(rows.iter().any(|row| row.source == "enterprise"
            && !row.mandatory
            && row.state == "disabled"
            && row.receipt.is_none()));
        policy.revocation_seq += 1;
        policy.mandatory_skills.push("s-weekly".into());
        let rows = sync_packages(root, vec![pack], open(&policy), || Ok(())).unwrap();
        let row = rows.iter().find(|row| row.source == "enterprise").unwrap();
        assert_eq!(row.state, "installed");
        assert!(row.mandatory && row.receipt.is_none() && row.skill.activation_id.is_empty());
        policy.allowed_skills.clear();
        assert!(open(&policy).visible().is_empty());
    }

    #[test]
    fn ac08b_local_claims_cannot_force_skills_or_bypass_an_isolated_grant() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (mut policy, pack) = signed_weekly();
        let digest = pack["pack_digest"].as_str().unwrap().to_owned();
        policy.isolated = Some([("s-weekly".to_owned(), digest)].into_iter().collect());
        let db = Catalog::open_with(root, || Ok(Some(policy.clone()))).unwrap();
        let rows = sync_packages(root, vec![pack], db, || Ok(())).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].mandatory);
        let mut local = Catalog::open(root).unwrap();
        let doc = "---\nname: 周报\nkind: weekly\nversion: 1.0.0\nlicense: 自用\n---\n";
        let fake = doc.replace("kind: weekly", "kind: weekly\nmandatory: true");
        assert!(package::parse("personal", "SKILL.md", fake.as_bytes()).is_err());
        let mut personal = package::parse("personal", "SKILL.md", doc.as_bytes()).unwrap();
        personal.mandatory = true;
        local.items.push(personal);
        for row in &mut local.items {
            row.mandatory = true;
        }
        local.save().unwrap();
        drop(local);
        let visible = Catalog::open(root).unwrap().visible();
        assert!(visible.iter().any(|r| r.source == "personal"));
        assert!(visible.iter().all(|r| !r.mandatory));
    }
}
