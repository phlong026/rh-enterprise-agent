//! 合成受许可的周报文本母版。真实 ZIP、个人目录、启用及任务核验均使用生产入口。
use super::*;
use crate::{
    publish::content_digest,
    skillpack::{EntryKind, MAX_TEMPLATE_BYTES, extract_zip_entries},
};
use serde_json::{Value, json};
use std::io::{Cursor, Write};

const MASTER: &str = "templates/proprietary/周报.master.txt";
const REVIEW: &str = "resources.json";

fn document(version: &str) -> String {
    format!(
        "---\nid: field-weekly\nname: 项目周报\nversion: {version}\nkind: weekly\nlicense: MIT\nmaster: {MASTER}\n---\n本机项目进度。\n"
    )
}

fn template(length: usize, title: &str) -> Vec<u8> {
    let base = json!({"format":"ronghe-weekly-v1","pages":[{"page":5,"title":title,"note":"核对施工现场。"}],"reference":""});
    let mut value = base.clone();
    let bytes = length - serde_json::to_vec(&base).unwrap().len();
    let line = "合成现场核对要点，参照项目阶段计划。";
    let body = line.repeat(bytes / line.len()) + &"x".repeat(bytes % line.len());
    value["reference"] = json!(body);
    let result = serde_json::to_vec(&value).unwrap();
    assert_eq!(result.len(), length);
    result
}

fn license(path: &str, data: &[u8]) -> Value {
    json!({"path":path,"bytes":data.len(),"sha256":content_digest(data),"scope":"personal-readonly",
    "owner":"合成样例组","license":"专有，限内部功能验收","distribution":"internal-only","evidence":"RH-SAMPLE-02"})
}

fn reviewed(files: &[(&str, &[u8])]) -> Value {
    json!({"version":1,"resources":files.iter().map(|(path,bytes)|license(path,bytes)).collect::<Vec<_>>()})
}

fn zip(doc: &str, rights: Option<&Value>, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut write = |path: &str, bytes: &[u8]| {
        writer
            .start_file(
                format!("周报/{path}"),
                zip::write::SimpleFileOptions::default()
                    .last_modified_time(zip::DateTime::default())
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(bytes).unwrap();
    };
    write("SKILL.md", doc.as_bytes());
    if let Some(rights) = rights {
        write(REVIEW, &serde_json::to_vec(rights).unwrap());
    }
    for (path, data) in files {
        write(path, data);
    }
    writer.finish().unwrap().into_inner()
}

fn bundle(version: &str, data: &[u8]) -> Vec<u8> {
    let files = [(MASTER, data)];
    zip(&document(version), Some(&reviewed(&files)), &files)
}

fn path(root: &Path, skill: &ResolvedSkill) -> std::path::PathBuf {
    root.join("skills/personal")
        .join(&skill.skill_id)
        .join(format!(
            "{}.zip",
            crate::skillpack::digest_hex(&skill.digest).unwrap()
        ))
}

fn add(root: &Path, bytes: &[u8]) -> ResolvedSkill {
    let info = inspect(root, "周报.zip", bytes).unwrap();
    let s = info.item.skill;
    install(root, "周报.zip", bytes, &s.digest).unwrap();
    s
}

#[test]
fn v2_02_real_six_mib_master_survives_upgrade_reopen_and_late_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let one = add(root, &bundle("1.0.0", &template(512, "旧版措施")));
    let id = &one.skill_id;
    activate(root, id, &one.digest, false).unwrap();
    let locked = resolve(root, id).unwrap();

    let raw = template(6 * 1024 * 1024, "新版措施");
    let bytes = bundle("2.0.0", &raw);
    let info = inspect(root, "周报.zip", &bytes).unwrap();
    assert_eq!(info.current_version.as_deref(), Some("1.0.0"));
    assert!(!info.duplicate);
    let metadata = serde_json::to_value(&info.item).unwrap();
    assert_eq!(metadata["license"], "MIT");
    assert_eq!(metadata["resource_rights"][0]["owner"], "合成样例组");
    assert_eq!(
        metadata["resource_rights"][0]["distribution"],
        "internal-only"
    );
    assert_eq!(
        metadata["resource_rights"][0]["sha256"],
        content_digest(&raw)
    );
    assert!(!metadata.to_string().contains("合成现场核对要点"));
    let two = info.item.skill;
    assert_eq!(two.skill_id, *id);
    install(root, "周报.zip", &bytes, &two.digest).unwrap();
    assert_eq!(resolve(root, id).unwrap(), locked);
    assert!(resolve_pinned(root, &two).is_err());
    let stored = fs::read(path(root, &two)).unwrap();
    assert!(stored == bytes, "原始 ZIP 必须逐字节保留");
    let entries = extract_zip_entries(&stored, MAX_TEMPLATE_BYTES).unwrap();
    let original = entries
        .iter()
        .find(|row| row.path == format!("周报/{MASTER}"))
        .unwrap();
    assert!(matches!(&original.kind,EntryKind::File(data) if data == &raw));
    assert_eq!(
        fs::read_dir(path(root, &two).parent().unwrap())
            .unwrap()
            .count(),
        2
    );
    activate(root, id, &two.digest, false).unwrap();
    let active = resolve(root, id).unwrap();
    assert_eq!(active.digest, two.digest);
    assert_eq!(resolve_pinned(root, &locked).unwrap(), locked);
    assert_eq!(
        workflow(root, &active).unwrap(),
        vec![WorkflowStep::SetSlide {
            page: 5,
            title: "新版措施".into(),
            note: "核对施工现场。".into()
        }]
    );
    assert!(inspect(root, "周报.zip", &bytes).unwrap().duplicate);
    activate(root, id, &one.digest, true).unwrap();
    assert_eq!(resolve(root, id).unwrap().version, "1.0.0");
    println!(
        "V2-02 bytes={} resource={} pack={} stored={} rollback=1.0.0",
        raw.len(),
        content_digest(&raw),
        two.digest,
        content_digest(&stored)
    );
}

#[test]
fn v2_02_missing_oversize_and_substituted_master_reject_entire_upgrade() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let one = add(root, &bundle("1.0.0", &template(512, "上周")));
    let id = &one.skill_id;
    activate(root, id, &one.digest, false).unwrap();
    let current = resolve(root, id).unwrap();
    let doc = document("2.0.0");
    let raw = template(512, "本周");
    let files = [(MASTER, &raw[..])];
    let rights = reviewed(&files);
    for (bytes, marker) in [
        (zip(&doc, Some(&rights), &[]), "缺少"),
        (
            bundle("2.0.0", &template(MAX_TEMPLATE_BYTES + 1, "本周")),
            "限",
        ),
        (
            zip(&doc, Some(&rights), &[(MASTER, &template(512, "下周"))]),
            "摘要",
        ),
        (zip(&doc, None, &files), "许可"),
    ] {
        let err = inspect(root, "周报.zip", &bytes).unwrap_err();
        assert!(err.contains(marker), "{err}");
        assert!(install(root, "周报.zip", &bytes, &one.digest).is_err());
        assert_eq!(resolve(root, id).unwrap(), current);
        assert_eq!(
            fs::read_dir(path(root, &one).parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }
}

#[test]
fn v2_03_each_resource_needs_its_own_license_and_in_scope_provenance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let raw = template(512, "复核");
    let doc = document("1.0.0");
    let files = [
        (MASTER, &raw[..]),
        ("references/摘录.md", "内部说明".as_bytes()),
    ];
    let mut accepted = reviewed(&files);
    accepted["resources"][1]["derived_from"] = json!(MASTER);
    let verified = zip(&doc, Some(&accepted), &files);
    assert!(inspect(root, "周报.zip", &verified).is_ok());
    let reject = |rights: &Value| {
        let bytes = zip(&doc, Some(rights), &files);
        assert!(inspect(root, "周报.zip", &bytes).is_err(), "{rights:?}");
        assert!(install(root, "周报.zip", &bytes, "old").is_err());
        assert!(!root.join("skills/personal").exists());
    };
    reject(&reviewed(&files[0..1]));
    reject(&reviewed(&files[1..]));
    for (key, value) in [
        ("owner", json!("")),
        ("license", json!("未授权")),
        ("license", json!("' UNLICENSED '")),
        ("owner", json!("\u{feff}")),
        ("evidence", json!("\" 待确认 \"")),
        ("evidence", json!("unknown")),
        ("license", json!(" ")),
        ("evidence", json!("")),
        ("distribution", json!("unlicensed")),
        ("scope", json!("enterprise")),
        ("path", json!("templates/other.master.txt")),
        ("bytes", json!(511)),
        ("sha256", json!("unset")),
        ("script", json!("import.sh")),
        ("derived_from", json!("references/摘录.md")),
    ] {
        let mut wrong = accepted.clone();
        wrong["resources"][0][key] = value;
        reject(&wrong);
    }
    let mut derivative = accepted.clone();
    derivative["resources"][1]["derived_from"] = json!("absent.md");
    reject(&derivative);
    derivative["resources"][1]["derived_from"] = json!(MASTER);
    derivative["resources"][1]["distribution"] = json!("granted");
    reject(&derivative);
    let mut duplicate = accepted.clone();
    duplicate["resources"][1] = accepted["resources"][0].clone();
    reject(&duplicate);
}

#[test]
fn v2_05_replacement_after_approval_invalidates_receipt_even_with_fresh_license() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = bundle("1.0.0", &template(512, "原版"));
    let changed = bundle("1.0.0", &template(512, "替换"));
    let skill = add(root, &first);
    let id = &skill.skill_id;
    activate(root, id, &skill.digest, false).unwrap();
    let locked = resolve(root, id).unwrap();
    fs::write(path(root, &skill), &changed).unwrap();
    assert!(activate(root, id, &skill.digest, false).is_err());
    assert!(resolve_pinned(root, &locked).is_err());
    let affected = list(root)
        .unwrap()
        .into_iter()
        .find(|row| row.skill.skill_id == *id)
        .unwrap();
    assert_eq!(affected.state, "quarantined");
    assert!(affected.receipt.is_none() && affected.skill.activation_id.is_empty());
    fs::write(path(root, &skill), &first).unwrap();
    assert!(resolve_pinned(root, &locked).is_err());
    activate(root, id, &skill.digest, false).unwrap();
    assert_ne!(
        resolve(root, id).unwrap().activation_id,
        locked.activation_id
    );
}

pub(crate) fn master_fixture(root: &Path) -> (ResolvedSkill, std::path::PathBuf, Vec<u8>) {
    let original = template(512, "现场措施");
    let skill = add(root, &bundle("1.0.0", &original));
    activate(root, &skill.skill_id, &skill.digest, false).unwrap();
    let replacement = zip(
        &document("1.0.0"),
        Some(&reviewed(&[(MASTER, &original)])),
        &[(MASTER, &template(512, "替换措施"))],
    );
    let file = path(root, &skill);
    (resolve(root, &skill.skill_id).unwrap(), file, replacement)
}

#[test]
fn master_cannot_expand_scope_or_replace_an_existing_step() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let raw = template(512, "现场措施");
    let files = [(MASTER, &raw[..])];
    let rights = reviewed(&files);
    let doc = document("1.0.0");
    let duplicate = format!(
        "{doc}\n{}ronghe-workflow\n[{{\"tool\":\"set_slide\",\"page\":5,\"title\":\"重复\",\"note\":\"\"}}]\n{}\n",
        "\x60\x60\x60", "\x60\x60\x60"
    );
    for invalid in [
        doc.replace("kind: weekly", "kind: minutes"),
        duplicate,
        doc.replace(&format!("master: {MASTER}"), "".into()),
    ] {
        assert!(inspect(root, "周报.zip", &zip(&invalid, Some(&rights), &files)).is_err());
    }
    for content in [
        br#"{"format":"ronghe-weekly-v1","pages":[{"page":7,"title":"invalid","note":""}]}"#.as_slice(),
        br#"{"format":"ronghe-weekly-v1","pages":[{"page":2,"title":"a","note":"","scripts":"run"}]}"#,
        br#"{"format":"ronghe-weekly-v1","pages":[{"page":2,"title":"\u0068ttps://invalid.example","note":""}]}"#,
        br#"{"format":"ronghe-weekly-v1","pages":[]}"#,
        b"PK\x03\x04invalid",
        b"not a template",
    ] {
        assert!(inspect(root,"weekly.zip",&bundle("1.0.0",content)).is_err());
    }
}

#[test]
fn project_is_personal_explicit_and_reverified_from_the_installed_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plain = document("1.0.0").replace(&format!("master: {MASTER}"), "project: 云栖庭院 一期");
    let skill = smoke_import(root, plain.as_bytes()).unwrap();
    assert_eq!(
        serde_json::to_value(&skill).unwrap()["project"],
        "云栖庭院 一期"
    );
    let original = serde_json::to_value(&skill).unwrap();
    let mut legacy = original.clone();
    legacy.as_object_mut().unwrap().remove("project");
    let prior: ResolvedSkill = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(prior).unwrap(), legacy);
    for value in [
        "*",
        "a?b",
        "a[b]",
        "a\u{200b}b",
        "a\u{feff}b",
        "a\u{2028}b",
        "a\u{3000}b",
        "a  b",
        "a\tb",
        "A\u{00a0}B",
        "\" 云栖庭院\"",
        &"院".repeat(81),
    ] {
        assert!(
            inspect(
                root,
                "SKILL.md",
                plain.replace("云栖庭院 一期", value).as_bytes()
            )
            .is_err(),
            "{value:?}"
        );
    }
    let foreign = plain.replace("id: field-weekly", "id: s-weekly\nsource: enterprise");
    assert!(package::parse("enterprise", "SKILL.md", foreign.as_bytes()).is_err());
    let store = crate::store::Store::open(&root.join("db"), "local", "default").unwrap();
    let key = "trial.skills.v1";
    let raw = store.get_meta(key).unwrap().unwrap();
    store
        .set_meta(key, &raw.replace("云栖庭院 一期", "明月城"))
        .unwrap();
    assert!(resolve(root, &skill.skill_id).is_err());
}

#[test]
fn v2_02_duplicate_install_rechecks_stored_candidate_and_keeps_current_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = add(root, &bundle("1.0.0", &template(512, "原始")));
    let id = &original.skill_id;
    activate(root, id, &original.digest, false).unwrap();
    let active = resolve(root, id).unwrap();
    let bytes = bundle("2.0.0", &template(512, "候选"));
    let candidate = add(root, &bytes);
    let replacement = bundle("2.0.0", &template(512, "替换"));
    fs::write(path(root, &candidate), &replacement).unwrap();
    let inspection = serde_json::to_value(inspect(root, "周报.zip", &bytes).unwrap()).unwrap();
    assert_eq!(inspection["existing"]["verification"], "copy_invalid");
    assert_eq!(inspection["existing"]["state"], "installed");
    assert_eq!(inspection["current_version"], "1.0.0");
    assert_eq!(fs::read(path(root, &candidate)).unwrap(), replacement);
    assert!(
        list(root)
            .unwrap()
            .iter()
            .any(|row| row.skill.digest == candidate.digest && row.state == "installed")
    );
    assert!(install(root, "周报.zip", &bytes, &candidate.digest).is_err());
    assert!(activate(root, id, &candidate.digest, false).is_err());
    assert_eq!(resolve(root, id).unwrap(), active);
    assert!(
        list(root)
            .unwrap()
            .iter()
            .any(|row| row.skill.digest == candidate.digest
                && row.state == "quarantined"
                && row.receipt.is_none())
    );
}

fn duplicate_check(root: &Path, bytes: &[u8]) -> Value {
    let db = crate::store::Store::open(&root.join("db"), "local", "default").unwrap();
    let before = db.get_meta("trial.skills.v1").unwrap();
    let audit = db.get_meta("trial.skills.inspection.v1").unwrap();
    let result = serde_json::to_value(inspect(root, "原包.zip", bytes).unwrap()).unwrap();
    assert_eq!(db.get_meta("trial.skills.v1").unwrap(), before);
    assert_eq!(db.get_meta("trial.skills.inspection.v1").unwrap(), audit);
    assert_eq!(result["duplicate"], true);
    assert!(result["existing"].get("receipt").is_none());
    result
}

#[test]
fn t12_duplicate_result_identifies_current_activation_without_exposing_receipt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = bundle("1.0.0", &template(512, "合成"));
    let skill = add(root, &bytes);
    let check = || duplicate_check(root, &bytes)["existing"].clone();
    assert_eq!(check()["activation_id"], "");
    activate(root, &skill.skill_id, &skill.digest, false).unwrap();
    let first = resolve(root, &skill.skill_id).unwrap();
    assert_eq!(check()["activation_id"], first.activation_id);
    let save = path(root, &skill);
    fs::rename(&save, root.join("暂移")).unwrap();
    let failed = check();
    assert_eq!(failed["activation_id"], first.activation_id);
    assert_eq!(failed["verification"], "copy_invalid");
    fs::rename(root.join("暂移"), &save).unwrap();
    assert_eq!(check()["verification"], "verified");
    disable(root, &skill.skill_id, &skill.digest).unwrap();
    activate(root, &skill.skill_id, &skill.digest, false).unwrap();
    let second = resolve(root, &skill.skill_id).unwrap();
    assert_ne!(first.activation_id, second.activation_id);
    assert_eq!(check()["activation_id"], second.activation_id);
    assert!(check().get("receipt").is_none());
}

#[test]
fn t12_preflight_does_not_initialize_storage_or_recreate_a_missing_skill_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = bundle("1.0.0", &template(512, "原包"));
    assert!(!inspect(root, "原包.zip", &bytes).unwrap().duplicate);
    assert!(!root.join("skills").exists());
    assert!(!root.join("db").exists());
    let skill = add(root, &bytes);
    fs::rename(root.join("skills"), root.join("暂移技能目录")).unwrap();
    let row = duplicate_check(root, &bytes);
    assert_eq!(row["existing"]["verification"], "copy_invalid");
    assert!(!root.join("skills").exists());
    fs::rename(root.join("暂移技能目录"), root.join("skills")).unwrap();
    assert_eq!(fs::read(path(root, &skill)).unwrap(), bytes);
}

#[test]
fn t12_duplicate_preview_reports_activation_disable_standby_and_missing_files_without_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = bundle("1.0.0", &template(512, "甲"));
    let one = add(root, &bytes);
    let id = &one.skill_id;
    let status = |state: &str| {
        let row = duplicate_check(root, &bytes);
        assert_eq!(row["existing"]["state"], state);
        assert_eq!(row["existing"]["verification"], "verified");
    };
    status("installed");
    activate(root, id, &one.digest, false).unwrap();
    status("active");
    disable(root, id, &one.digest).unwrap();
    status("disabled");
    assert!(resolve(root, id).is_err());
    activate(root, id, &one.digest, false).unwrap();
    let two = add(root, &bundle("2.0.0", &template(512, "乙")));
    activate(root, id, &two.digest, false).unwrap();
    status("standby");
    assert_eq!(resolve(root, id).unwrap().digest, two.digest);
    let saved = path(root, &one);
    let folder = saved.parent().unwrap();
    fs::rename(folder, root.join("临时移走")).unwrap();
    let row = duplicate_check(root, &bytes);
    assert_eq!(row["existing"]["verification"], "copy_invalid");
    assert!(!folder.exists(), "预检不得重新创建已缺失的目录");
}

#[test]
fn t16_duplicate_preview_distinguishes_invalid_receipts_interrupted_activation_and_quarantine() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = bundle("1.0.0", &template(512, "甲"));
    let one = add(root, &bytes);
    activate(root, &one.skill_id, &one.digest, false).unwrap();
    let change = |update: fn(&mut TrialSkill)| {
        let mut db = Catalog::open(root).unwrap();
        let n = db.locate(&one.skill_id, &one.digest).unwrap();
        update(&mut db.items[n]);
        db.save().unwrap();
    };
    change(|row| row.receipt.as_mut().unwrap().digest = "旧回执".into());
    let bad = duplicate_check(root, &bytes);
    assert_eq!(bad["existing"]["verification"], "receipt_invalid");
    assert!(bad["current_version"].is_null());
    assert!(install(root, "原包.zip", &bytes, &one.digest).is_err());
    let isolated = duplicate_check(root, &bytes);
    assert_eq!(isolated["existing"]["state"], "quarantined");
    assert_eq!(isolated["existing"]["verification"], "verified");
    assert!(install(root, "原包.zip", &bytes, &one.digest).is_err());
    assert!(resolve(root, &one.skill_id).is_err());
    change(|row| row.pending = Some("等待执行器确认".into()));
    let interrupted = duplicate_check(root, &bytes);
    assert_eq!(interrupted["existing"]["state"], "quarantined");
    assert_eq!(interrupted["existing"]["verification"], "unconfirmed");
}
