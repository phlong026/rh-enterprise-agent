//! 独立线程真实停机、签名风险包和恢复后的授权回归。仅使用临时目录及合成材料。
use super::*;

fn source(version: &str) -> String {
    format!(
        "---\nname: 项目核验\nid: scan-sample\nkind: weekly\nversion: {version}\nlicense: 仅供内部测试\n---\n合成测试。\n"
    )
}

#[test]
fn approved_personal_activation_binds_inspection_to_the_loaded_digest() {
    let root = tempfile::tempdir().unwrap();
    let active = smoke_import(root.path(), source("1.0.0").as_bytes()).unwrap();
    let row = list(root.path())
        .unwrap()
        .into_iter()
        .find(|s| s.skill == active)
        .unwrap();
    let receipt = serde_json::to_value(row.receipt.unwrap()).unwrap();
    assert_eq!(receipt["digest"], active.digest);
    assert!(
        receipt["scan_policy"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:"))
    );
}

#[test]
fn local_screening_rejects_active_markup_even_in_plain_text_packages() {
    let root = tempfile::tempdir().unwrap();
    for unsafe_body in [
        "<img src='//assets.invalid/photo.png'>",
        "<object data='//files.invalid/item'>",
        "<script>alert(1)</script>",
    ] {
        let doc = source("1.0.0") + unsafe_body;
        assert!(
            inspect(root.path(), "SKILL.md", doc.as_bytes()).is_err(),
            "{unsafe_body}"
        );
    }
    assert!(!root.path().join("skills/personal").exists());
}

#[test]
fn v2_07_stopped_worker_quarantines_upgrade_and_recovery_requires_a_new_activation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prior = smoke_import(root, source("1.0.0").as_bytes()).unwrap();
    assert!(inspection::health().ready);
    let upgrade = source("2.0.0");
    let fresh = inspect(root, "SKILL.md", upgrade.as_bytes())
        .unwrap()
        .item
        .skill;
    inspection::stop();
    assert!(!inspection::health().ready);
    let pending = inspect(root, "SKILL.md", upgrade.as_bytes()).unwrap();
    assert_eq!(pending.item.state, "quarantined");
    assert!(pending.item.reason.contains("隔离待审"));
    let denied = install(root, "SKILL.md", upgrade.as_bytes(), &fresh.digest).unwrap_err();
    assert!(denied.contains("隔离待审"), "{denied}");
    assert!(activate(root, &fresh.skill_id, &fresh.digest, false).is_err());
    let down = list(root).unwrap();
    assert!(
        down.iter()
            .any(|row| row.skill == prior && row.state == "active")
    );
    assert!(
        down.iter()
            .any(|row| row.skill == fresh && row.state == "quarantined" && row.receipt.is_none())
    );
    inspection::restart();
    assert!(inspection::health().ready);
    assert_eq!(resolve(root, &prior.skill_id).unwrap(), prior);
    assert!(resolve_pinned(root, &fresh).is_err());
    let check =
        serde_json::to_value(inspect(root, "SKILL.md", upgrade.as_bytes()).unwrap()).unwrap();
    assert_eq!(check["existing"]["state"], "quarantined");
    assert_eq!(check["existing"]["verification"], "verified");
    assert!(install(root, "SKILL.md", upgrade.as_bytes(), &fresh.digest).is_err());
    assert_eq!(resolve(root, &prior.skill_id).unwrap(), prior);
    activate(root, &fresh.skill_id, &fresh.digest, false).unwrap();
    let enabled = resolve(root, &fresh.skill_id).unwrap();
    assert_eq!(enabled.version, "2.0.0");
    assert!(!enabled.activation_id.is_empty());
    inspection::stop();
    assert!(
        resolve_pinned(root, &enabled)
            .unwrap_err()
            .contains("隔离待审")
    );
    inspection::restart();
    assert!(resolve_pinned(root, &enabled).is_err());
    activate(root, &enabled.skill_id, &enabled.digest, false).unwrap();
    assert_ne!(
        resolve(root, &enabled.skill_id).unwrap().activation_id,
        enabled.activation_id
    );
}

#[test]
fn v2_07_scan_outage_does_not_accept_risky_or_replaced_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    inspection::stop();
    let doc = source("1.0.0");
    let risky = doc.replace("kind: weekly", "kind: weekly\nscript: unsupported");
    assert!(inspect(root, "SKILL.md", risky.as_bytes()).is_err());
    let pending = doc.replace("仅供内部测试", "无许可");
    assert!(inspect(root, "SKILL.md", pending.as_bytes()).is_err_and(|e| e.contains("license")));
    let original = inspect(root, "SKILL.md", doc.as_bytes()).unwrap().item;
    assert!(install(root, "SKILL.md", doc.as_bytes(), &original.skill.digest).is_err());
    let dir = root.join("skills/personal").join(&original.skill.skill_id);
    let file = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    fs::write(file, doc.replace("合成测试", "替换后")).unwrap();
    inspection::restart();
    assert!(
        activate(
            root,
            &original.skill.skill_id,
            &original.skill.digest,
            false
        )
        .is_err()
    );
    assert!(resolve(root, &original.skill.skill_id).is_err());
}

/// 仅供一次性企业服务联调，与桌面 IPC 使用相同的导入、启用和最终解析入口。
pub(crate) fn exercise_managed_outage(root: &Path, active: &ResolvedSkill) -> ResolvedSkill {
    assert!(inspection::health().ready);
    inspection::stop();
    assert!(!inspection::health().ready);
    assert!(
        resolve_pinned(root, active)
            .unwrap_err()
            .contains("隔离待审")
    );
    let doc = source("1.0.0");
    let pending = inspect(root, "SKILL.md", doc.as_bytes()).unwrap();
    assert_eq!(pending.item.state, "quarantined");
    let candidate = &pending.item.skill;
    assert!(
        install(root, "SKILL.md", doc.as_bytes(), &candidate.digest)
            .unwrap_err()
            .contains("隔离待审")
    );
    assert!(activate(root, &candidate.skill_id, &candidate.digest, false).is_err());
    inspection::restart();
    assert!(inspection::health().ready);
    assert!(resolve_pinned(root, active).is_err());
    assert!(resolve(root, &candidate.skill_id).is_err());
    activate(root, &candidate.skill_id, &candidate.digest, false).unwrap();
    assert!(
        !resolve(root, &candidate.skill_id)
            .unwrap()
            .activation_id
            .is_empty()
    );
    activate(root, &active.skill_id, &active.digest, false).unwrap();
    let recovered = resolve(root, &active.skill_id).unwrap();
    assert_ne!(active.activation_id, recovered.activation_id);
    assert_eq!(active.digest, recovered.digest);
    assert!(resolve_pinned(root, active).is_err());
    let store = crate::store::Store::open(&root.join("db"), "local", "default").unwrap();
    let events = store
        .get_meta("trial.skills.inspection.v1")
        .unwrap()
        .unwrap();
    let log: Vec<serde_json::Value> = serde_json::from_str(&events).unwrap();
    for outcome in ["scanner_unavailable", "not_authorized", "rescan_approved"] {
        assert!(
            log.iter()
                .any(|v| v["result"] == outcome && v["digest"] == active.digest),
            "{outcome}"
        );
    }
    assert!(!events.contains("合成测试"));
    recovered
}

#[test]
fn ac15b_valid_issuer_signatures_do_not_authorize_scripts_or_online_images() {
    use crate::{
        crypto::{ed25519_sign_hex, generate_ed25519_keypair},
        distribution::{CatalogEntry, verify_entry},
        skillpack,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (key, public_key_hex) = generate_ed25519_keypair();
    let policy = ManagedSkillPolicy {
        isolated: None,
        mandatory_skills: vec![],
        public_key_hex,
        role: "工程".into(),
        allowed_skills: vec!["s-weekly".into()],
        allowed_tools: vec![
            "inspect_table_header".into(),
            "validate_office_result".into(),
        ],
        revocation_seq: 12,
        expires_at_ms: u64::MAX,
    };
    let valid = source("1.0.0").replace("id: scan-sample", "id: s-weekly\nsource: enterprise");
    for (doc, reason) in [
        (valid.replace("仅供内部测试", "待确认"), "license"),
        (
            valid.replace("kind: weekly", "kind: weekly\nscript: local-script"),
            "禁止声明 script",
        ),
        (
            valid.clone() + "![合成图片](https://assets.invalid/photo.png)",
            "禁止联网",
        ),
        (
            valid.clone() + "<img src='//assets.invalid/photo.png'>",
            "禁止联网",
        ),
    ] {
        let digest = crate::publish::content_digest(doc.as_bytes());
        let signed = CatalogEntry {
            skill_id: "s-weekly".into(),
            version: "1.0.0".into(),
            roles: vec!["工程".into()],
            signature: ed25519_sign_hex(
                &key,
                format!("rh-dist-catalog-v1|s-weekly|1.0.0|{digest}|工程").as_bytes(),
            ),
            digest,
        };
        assert!(verify_entry(&policy.public_key_hex, &signed));
        let pack = skillpack::validate(
            &[skillpack::PackEntry {
                path: "SKILL.md".into(),
                kind: skillpack::EntryKind::File(doc.as_bytes().to_vec()),
            }],
            skillpack::MAX_TEMPLATE_BYTES,
        )
        .unwrap();
        let signature = ed25519_sign_hex(
            &key,
            format!("rh-enterprise-skill-v1|{}", pack.digest).as_bytes(),
        );
        crate::source_isolation::verify_enterprise_claim(
            &policy.public_key_hex,
            &pack.digest,
            &signature,
        )
        .unwrap();
        let envelope = serde_json::json!({"entry":signed,"package_base64":STANDARD.encode(doc.as_bytes()),"pack_digest":pack.digest,"pack_signature":signature});
        let err = managed::verify_package(envelope, &policy).unwrap_err();
        assert!(err.contains(reason), "{err}");
        assert!(!err.contains("assets.invalid"));
    }
}

#[test]
fn legacy_import_with_placeholder_license_is_quarantined_before_activation() {
    use crate::skillpack::{EntryKind, MAX_TEMPLATE_BYTES, PackEntry, validate};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let active = smoke_import(root, source("1.0.0").as_bytes()).unwrap();
    // 模拟旧版本已安装但尚未启用的副本，目录与原件摘要均匹配。
    let doc = source("2.0.0");
    let mut row = inspect(root, "SKILL.md", doc.as_bytes()).unwrap().item;
    let original = doc.replace("仅供内部测试", "未知").into_bytes();
    let plan = validate(
        &[PackEntry {
            path: "SKILL.md".into(),
            kind: EntryKind::File(original.clone()),
        }],
        MAX_TEMPLATE_BYTES,
    )
    .unwrap();
    row.license = "未知".into();
    row.files = plan.files;
    row.skill.digest = plan.digest;
    let digest = row.skill.digest.clone();
    {
        let mut db = Catalog::open(root).unwrap();
        catalog::persist(root, &row, &original).unwrap();
        db.items.push(row);
        db.save().unwrap();
    }
    assert!(activate(root, &active.skill_id, &digest, false).is_err_and(|e| e.contains("license")));
    assert_eq!(resolve(root, &active.skill_id).unwrap(), active);
    let rejected = list(root)
        .unwrap()
        .into_iter()
        .find(|r| r.skill.digest == digest)
        .unwrap();
    assert_eq!(rejected.state, "quarantined");
    assert!(rejected.receipt.is_none() && rejected.pending.is_none());
    assert_eq!(catalog::read(root, &rejected).unwrap(), original);
}

#[test]
fn scan_receipt_cannot_be_reused_after_rules_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prior = smoke_import(root, source("1.0.0").as_bytes()).unwrap();
    let mut db = Catalog::open(root).unwrap();
    let idx = db.locate(&prior.skill_id, &prior.digest).unwrap();
    db.items[idx].receipt.as_mut().unwrap().scan_policy = "superseded".into();
    db.save().unwrap();
    drop(db);
    assert!(
        resolve_pinned(root, &prior)
            .unwrap_err()
            .contains("扫描规则")
    );
    activate(root, &prior.skill_id, &prior.digest, false).unwrap();
    assert_ne!(
        resolve(root, &prior.skill_id).unwrap().activation_id,
        prior.activation_id
    );
}

#[test]
fn inspection_audit_uses_only_approved_tool_names_and_hashes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let active = smoke_import(root, source("1.0.0").as_bytes()).unwrap();
    let mut changed = active.clone();
    changed.digest = "SKILL.md".into();
    assert!(resolve_pinned(root, &changed).is_err());
    let store = crate::store::Store::open(&root.join("db"), "local", "default").unwrap();
    let events = store
        .get_meta("trial.skills.inspection.v1")
        .unwrap()
        .unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_str(&events).unwrap();
    let activated = rows
        .iter()
        .find(|v| v["result"] == "rescan_approved")
        .unwrap();
    assert_eq!(activated["digest"], active.digest);
    assert_eq!(
        activated["tools"],
        serde_json::json!(["validate_office_result", "inspect_table_header"])
    );
    assert!(!events.contains("SKILL.md") && !events.contains("项目核验"));
}
