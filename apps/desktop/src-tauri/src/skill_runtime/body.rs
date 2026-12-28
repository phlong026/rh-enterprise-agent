//! 按工作区、来源和版本读取技能声明，仅返回原件纯文本。
use super::{
    Catalog, ManagedSkillPolicy, TrialSkill, catalog, check_receipt, inspection, managed,
    on_worker, package,
};
use crate::{skillpack::EntryKind, trial::session};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillSelection {
    skill_id: String,
    source: String,
    version: String,
    digest: String,
    state: String,
}

#[derive(Debug, Serialize)]
pub struct SkillBody {
    format: &'static str,
    text: String,
    valid_until: Option<u64>,
}

#[tauri::command]
pub async fn read_trial_skill_body(
    app: tauri::AppHandle,
    scope: String,
    selection: SkillSelection,
) -> Result<SkillBody, String> {
    on_worker(app, move |root| read(root, &scope, &selection)).await
}

const CHANGED: &str = "技能版本或授权已变化，请刷新列表后重新选择。";
const INVALID: &str = "无法核验此版本的原件，请重新核对技能包。";

fn read(root: &Path, scope: &str, selection: &SkillSelection) -> Result<SkillBody, String> {
    read_checked(root, scope, selection, || {
        crate::trial::managed_skill_policy(root)
    })
}

fn read_checked(
    root: &Path,
    scope: &str,
    selection: &SkillSelection,
    mut policy: impl FnMut() -> Result<Option<ManagedSkillPolicy>, String>,
) -> Result<SkillBody, String> {
    if session::scope(root)? != scope {
        return Err(CHANGED.into());
    }
    let db = Catalog::open_with(root, &mut policy)?;
    let mut matches = db.items.iter().filter(|row| {
        row.skill.skill_id == selection.skill_id
            && row.source == selection.source
            && row.skill.version == selection.version
            && row.skill.digest == selection.digest
    });
    let row = matches.next().ok_or(CHANGED)?;
    if matches.next().is_some()
        || row.state != selection.state
        || row.pending.is_some()
        || !matches!(row.state.as_str(), "installed" | "active" | "standby")
        || !managed::allowed(row, db.policy.as_ref())
    {
        return Err(CHANGED.into());
    }
    let mut body = original(root, row, db.policy.as_ref()).map_err(|why| {
        if why == inspection::UNAVAILABLE {
            why
        } else {
            INVALID.into()
        }
    })?;
    // 再查岗位、设备和撤权序号，网络请求及扫描都在会话锁外完成。
    let current = policy()?;
    if !managed::allowed(row, current.as_ref()) {
        return Err(CHANGED.into());
    }
    body.valid_until = match (db.policy.as_ref(), current.as_ref()) {
        (None, None) => None,
        (Some(a), Some(b))
            if a.revocation_seq == b.revocation_seq
                && a.public_key_hex == b.public_key_hex
                && a.role == b.role
                && a.isolated == b.isolated
                && inspection::tools(row)
                    .iter()
                    .all(|tool| b.allowed_tools.contains(tool)) =>
        {
            Some(a.expires_at_ms.min(b.expires_at_ms))
        }
        _ => return Err(CHANGED.into()),
    };
    session::with_current(root, scope, || {
        if body
            .valid_until
            .is_some_and(|until| until <= super::now_ms())
        {
            return Err(CHANGED.into());
        }
        Ok(body)
    })
}

fn original(
    root: &Path,
    row: &TrialSkill,
    policy: Option<&ManagedSkillPolicy>,
) -> Result<SkillBody, String> {
    let stage = if row.state == "active" {
        check_receipt(row)?;
        inspection::RUNTIME
    } else {
        inspection::BEFORE
    };
    // 只读一次磁盘。提取和扫描使用同一份字节，不接受前端传入的路径、文件或正文。
    let (bytes, text) = if row.source == "builtin" {
        (None, None)
    } else {
        let bytes = catalog::read(root, row)?;
        managed::check(row, &bytes, policy)?;
        let filename = if row.is_zip { "skill.zip" } else { "SKILL.md" };
        let (entries, _) = package::entries(filename, &bytes)?;
        let entry = entries
            .into_iter()
            .find(|entry| entry.path == "SKILL.md")
            .ok_or(INVALID)?;
        let EntryKind::File(content) = entry.kind else {
            return Err(INVALID.into());
        };
        if content.len() > 64 * 1024 {
            return Err(INVALID.into());
        }
        let text = String::from_utf8(content).map_err(|_| INVALID)?;
        (Some(bytes), Some(text))
    };
    let mut checked = inspection::installed(row, bytes, policy, stage)?;
    checked
        .skill
        .activation_id
        .clone_from(&row.skill.activation_id);
    if checked.skill != row.skill
        || checked.source != row.source
        || checked.description != row.description
        || checked.license != row.license
        || checked.files != row.files
        || checked.workflow != row.workflow
        || checked.master != row.master
        || checked.resource_rights != row.resource_rights
    {
        return Err(INVALID.into());
    }
    let (format, text) = match text {
        Some(text) => ("markdown", text),
        None => (
            "builtin",
            format!(
                "{} · v{}\n{}\n{} · {}\n{}",
                checked.skill.name,
                checked.skill.version,
                checked.description,
                checked.skill.skill_id,
                checked.skill.kind,
                checked.license
            ),
        ),
    };
    Ok(SkillBody {
        format,
        text,
        valid_until: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_runtime::{activate, inspect, install};

    fn select(row: &TrialSkill) -> SkillSelection {
        SkillSelection {
            skill_id: row.skill.skill_id.clone(),
            source: row.source.clone(),
            version: row.skill.version.clone(),
            digest: row.skill.digest.clone(),
            state: row.state.clone(),
        }
    }

    fn document(version: &str, text: &str) -> String {
        format!(
            "---\nname: 项目周报\nkind: weekly\nversion: {version}\nlicense: 内部自用\n---\n{text}\n"
        )
    }

    fn add(root: &Path, file: &str, bytes: &[u8]) -> TrialSkill {
        let row = inspect(root, file, bytes).unwrap().item;
        install(root, file, bytes, &row.skill.digest).unwrap();
        row
    }

    #[test]
    fn same_name_and_different_sources_do_not_share_text() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let text = document("1.0.0", "个人版本的整理说明");
        let personal = add(root, "SKILL.md", text.as_bytes());
        let builtin = Catalog::open(root)
            .unwrap()
            .visible()
            .into_iter()
            .find(|r| r.skill.skill_id == "builtin-weekly")
            .unwrap();
        let original = read(root, "local", &select(&personal)).unwrap();
        assert_eq!(original.format, "markdown");
        assert_eq!(original.text, text);
        let compiled = read(root, "local", &select(&builtin)).unwrap();
        assert_eq!(compiled.format, "builtin");
        assert!(compiled.text.contains(&builtin.description));
        assert!(!compiled.text.contains("个人版本"));
    }

    #[test]
    fn activation_and_upgrade_require_the_current_version_state() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let first = add(root, "SKILL.md", document("1.0.0", "旧版").as_bytes());
        let id = &first.skill.skill_id;
        activate(root, id, &first.skill.digest, false).unwrap();
        assert!(read(root, "local", &select(&first)).is_err());
        let active = Catalog::open(root)
            .unwrap()
            .visible()
            .into_iter()
            .find(|r| r.skill.skill_id == *id)
            .unwrap();
        assert!(
            read(root, "local", &select(&active))
                .unwrap()
                .text
                .contains("旧版")
        );
        let second = add(root, "SKILL.md", document("2.0.0", "新版").as_bytes());
        activate(root, id, &second.skill.digest, false).unwrap();
        assert!(read(root, "local", &select(&active)).is_err());
        let rows = Catalog::open(root).unwrap().visible();
        for row in rows.iter().filter(|r| r.skill.skill_id == *id) {
            let body = read(root, "local", &select(row)).unwrap();
            assert!(body.text.contains(if row.state == "active" {
                "新版"
            } else {
                "旧版"
            }));
        }
    }

    fn install_enterprise(root: &Path) -> (ManagedSkillPolicy, TrialSkill) {
        use crate::crypto::{ed25519_sign_hex, generate_ed25519_keypair};
        use base64::{Engine, engine::general_purpose::STANDARD};
        let (key, public_key_hex) = generate_ed25519_keypair();
        let policy = ManagedSkillPolicy {
            isolated: None,
            public_key_hex,
            role: "工程".into(),
            allowed_skills: vec!["s-weekly".into()],
            mandatory_skills: vec![],
            allowed_tools: vec![
                "inspect_table_header".into(),
                "validate_office_result".into(),
            ],
            revocation_seq: 7,
            expires_at_ms: crate::skill_runtime::now_ms() + 120_000,
        };
        let source = document("1.0.0", "仅企业说明").replacen(
            "name:",
            "id: s-weekly\nsource: enterprise\nname:",
            1,
        );
        let bytes = source.as_bytes();
        let digest = crate::publish::content_digest(bytes);
        let d = package::parse("enterprise", "SKILL.md", bytes)
            .unwrap()
            .skill
            .digest;
        let sign = |s: String| ed25519_sign_hex(&key, s.as_bytes());
        let bundle = serde_json::json!({
            "entry":{"skill_id":"s-weekly","roles":["工程"],"version":"1.0.0","digest":digest,
                 "signature":sign(format!("rh-dist-catalog-v1|s-weekly|1.0.0|{digest}|工程"))},
            "pack_digest":d,"pack_signature":sign(format!("rh-enterprise-skill-v1|{d}")),
            "package_base64":STANDARD.encode(bytes)
        });
        let db = Catalog::open_with(root, || Ok(Some(policy.clone()))).unwrap();
        let rows = crate::skill_runtime::sync_packages(root, vec![bundle], db, || Ok(())).unwrap();
        let item = rows.into_iter().find(|s| s.source == "enterprise").unwrap();
        (policy, item)
    }

    fn package_file(root: &Path, item: &TrialSkill) -> std::path::PathBuf {
        let dir = crate::source_isolation::source_install_dir(
            &root.join("skills"),
            &item.source,
            &item.skill.skill_id,
        )
        .unwrap();
        let hex = crate::skillpack::digest_hex(&item.skill.digest).unwrap();
        dir.join(format!("{hex}.md"))
    }

    #[test]
    fn ac12a_three_sources_same_name_signed_enterprise_and_scoped_offline_grant() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let personal = add(root, "SKILL.md", document("1.0.0", "仅个人说明").as_bytes());
        let builtin = catalog::builtin("weekly").unwrap();
        let (policy, company) = install_enterprise(root);
        assert_eq!(personal.skill.name, builtin.skill.name);
        assert_eq!(company.skill.name, builtin.skill.name);
        let with = |row: &TrialSkill, p: &ManagedSkillPolicy| {
            read_checked(root, "local", &select(row), || Ok(Some(p.clone())))
        };
        let enterprise = with(&company, &policy).unwrap();
        assert_eq!(enterprise.valid_until, Some(policy.expires_at_ms));
        assert!(enterprise.text.contains("仅企业说明"));
        assert!(!enterprise.text.contains("仅个人说明"));
        assert!(
            with(&personal, &policy)
                .unwrap()
                .text
                .contains("仅个人说明")
        );
        assert_eq!(with(&builtin, &policy).unwrap().format, "builtin");
        assert!(read(root, "local", &select(&company)).is_err());
        let mut isolated = policy.clone();
        isolated.isolated =
            Some([(company.skill.skill_id.clone(), company.skill.digest.clone())].into());
        assert!(with(&company, &isolated).is_ok());
        assert!(with(&personal, &isolated).is_err());
        assert!(with(&builtin, &isolated).is_err());
        isolated.isolated = Some([(company.skill.skill_id.clone(), "old".into())].into());
        assert!(with(&company, &isolated).is_err());
        std::fs::write(
            package_file(root, &company),
            enterprise.text.replace("仅企业", "已修改"),
        )
        .unwrap();
        assert_eq!(with(&company, &policy).unwrap_err(), INVALID);
    }

    #[test]
    fn stale_scope_or_permission_change_before_return_never_discloses_the_document() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (policy, row) = install_enterprise(root);
        let request = select(&row);
        assert!(read_checked(root, "other", &request, || panic!("不得查旧工作区")).is_err());
        for change in ["expired", "role", "tool", "authority", "revoked", "skill"] {
            let mut changed = policy.clone();
            match change {
                "expired" => changed.expires_at_ms = 0,
                "role" => changed.role = "财务".into(),
                "tool" => changed.allowed_tools.clear(),
                "authority" => changed.public_key_hex.clear(),
                "revoked" => changed.revocation_seq += 1,
                "skill" => changed.allowed_skills.clear(),
                _ => unreachable!(),
            }
            let mut sequence = [policy.clone(), changed].into_iter();
            assert!(
                read_checked(root, "local", &request, || Ok(sequence.next())).is_err(),
                "{change}"
            );
            assert_eq!(sequence.len(), 0);
        }
    }

    #[test]
    fn refuses_wrong_selector_modified_personal_package_or_unreadable_state() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let doc = document("1.0.0", "禁止泄露");
        let row = add(root, "SKILL.md", doc.as_bytes());
        for change in ["source", "version", "id", "digest", "state"] {
            let mut request = select(&row);
            match change {
                "source" => request.source = "enterprise".into(),
                "version" => request.version = "1.1.1".into(),
                "id" => request.skill_id = "s-weekly".into(),
                "digest" => request.digest.clear(),
                "state" => request.state = "active".into(),
                _ => unreachable!(),
            }
            assert!(read(root, "local", &request).is_err());
        }
        let file = package_file(root, &row);
        std::fs::write(&file, doc.replace("泄露", "篡改")).unwrap();
        assert_eq!(read(root, "local", &select(&row)).unwrap_err(), INVALID);
        std::fs::write(&file, "z".repeat(64 * 1024 + 1)).unwrap();
        assert_eq!(read(root, "local", &select(&row)).unwrap_err(), INVALID);
        std::fs::write(&file, doc).unwrap();
        for state in ["disabled", "quarantined", "pending_activation"] {
            let mut db = Catalog::open(root).unwrap();
            let i = db.locate(&row.skill.skill_id, &row.skill.digest).unwrap();
            db.items[i].state = state.into();
            let selected = select(&db.items[i]);
            db.save().unwrap();
            drop(db);
            assert!(read(root, "local", &selected).is_err());
        }
    }

    #[test]
    fn only_the_root_manifest_is_returned_from_a_wrapped_zip() {
        use std::io::{Cursor, Write};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let doc = document("1.0.0", "合成正文");
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, value) in [
            ("sample/SKILL.md", doc.as_str()),
            ("sample/references/说明.md", "参考原件不展示"),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(value.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let row = add(root, "sample.zip", &bytes);
        let body = read(root, "local", &select(&row)).unwrap();
        assert_eq!(body.text, doc);
        assert_eq!(body.valid_until, None);
        assert!(
            !serde_json::to_string(&body)
                .unwrap()
                .contains("参考原件不展示")
        );
    }
}
