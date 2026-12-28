use super::native::selection;
use super::*;
use crate::skill_runtime::{activate, inspect, list, resolve};
use std::fs;

const DOC: &str = "---\nid: folder-weekly\nname: 现场周报\nversion: 1.0.0\nkind: weekly\nlicense: 内部自用\ntemplate: templates/备注.txt\n---\n合成测试。\n";

fn sample() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("local");
    let src = base.join("源文件夹不应外传");
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(src.join("templates")).unwrap();
    fs::create_dir_all(src.join("references/计划")).unwrap();
    fs::write(src.join("SKILL.md"), DOC).unwrap();
    fs::write(src.join("templates/备注.txt"), "复核现场").unwrap();
    fs::write(src.join("references/计划/摘要.md"), "不展示参考正文").unwrap();
    (tmp, root, src)
}

fn preview(shelf: &Shelf, root: &Path, src: &Path) -> Review {
    shelf
        .inspect(root, "local", || Ok(Some(src.to_owned())))
        .unwrap()
        .unwrap()
}

#[test]
fn folder_with_unconfirmed_root_license_gets_no_ticket_or_installed_copy() {
    let (_tmp, root, src) = sample();
    fs::write(src.join("SKILL.md"), DOC.replace("内部自用", "待确认")).unwrap();
    let reason = Shelf::default()
        .inspect(&root, "local", || Ok(Some(src)))
        .err()
        .expect("许可未确认时不应签发目录票据");
    assert!(reason.contains("license"), "{reason}");
    assert!(!root.join("skills/personal").exists());
}

#[test]
fn folder_and_zip_share_digest_install_and_receipt_without_leaking_source() {
    let (_tmp, root, src) = sample();
    let shelf = Shelf::default();
    let review = preview(&shelf, &root, &src);
    let shown = serde_json::to_string(&review).unwrap();
    for private in ["源文件夹不应外传", "不展示参考正文", "payload"] {
        assert!(!shown.contains(private));
    }
    let row = &review.inspection.item;
    assert_eq!(row.files.len(), 3);
    assert_eq!(row.skill.note, "复核现场");
    assert!(!review.inspection.duplicate);
    assert!(!root.join("skills/personal").exists());
    let id = &row.skill.skill_id;
    let digest = &row.skill.digest;
    let ticket = review.ticket.as_deref().unwrap();
    let bytes = snapshot(&src).unwrap();
    assert_eq!(bytes, snapshot(&src).unwrap());
    let imported = shelf.install(&root, "local", ticket, digest).unwrap();
    assert!(
        imported
            .iter()
            .any(|v| v.skill.skill_id == *id && v.state == "installed")
    );
    assert!(resolve(&root, id).is_err());
    assert!(shelf.install(&root, "local", ticket, digest).is_err());
    let zip = inspect(&root, "现有.zip", &bytes).unwrap();
    assert!(zip.duplicate);
    assert_eq!(&zip.item.skill.digest, digest);
    let duplicate = preview(&shelf, &root, &src);
    assert!(duplicate.inspection.duplicate && duplicate.ticket.is_none());
    let row = serde_json::to_value(&duplicate).unwrap();
    assert_eq!(row["existing"]["state"], "installed");
    assert_eq!(row["existing"]["verification"], "verified");
    fs::remove_dir_all(&src).unwrap();
    activate(&root, id, digest, false).unwrap();
    assert_eq!(resolve(&root, id).unwrap().note, "复核现场");
}

#[test]
fn cancelled_replaced_wrong_scope_and_source_changes_never_write() {
    let (_tmp, root, src) = sample();
    let shelf = Shelf::default();
    assert!(
        shelf
            .inspect(&root, "local", || Ok(None))
            .unwrap()
            .is_none()
    );
    assert!(
        shelf
            .inspect(&root, "stale", || panic!("错误工作区不得调起选择器"))
            .is_err()
    );
    let first = preview(&shelf, &root, &src);
    let next = preview(&shelf, &root, &src);
    let digest = &next.inspection.item.skill.digest;
    assert!(
        shelf
            .install(&root, "local", first.ticket.as_deref().unwrap(), digest)
            .is_err()
    );
    let ticket = next.ticket.as_deref().unwrap();
    assert!(shelf.install(&root, "old-login", ticket, digest).is_err());
    let other = src.parent().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    assert!(shelf.install(&other, "local", ticket, digest).is_err());
    assert!(shelf.install(&root, "local", ticket, "other").is_err());
    let review = preview(&shelf, &root, &src);
    fs::write(src.join("templates/备注.txt"), "改稿另存").unwrap();
    let error = shelf
        .install(&root, "local", review.ticket.as_deref().unwrap(), digest)
        .unwrap_err();
    assert!(error.contains("摘要") || error.contains("变化"), "{error}");
    assert!(!root.join("skills/personal").exists());
    assert!(!other.join("skills").exists());
    assert!(list(&root).unwrap().iter().all(|v| v.source == "builtin"));
}

#[test]
fn missing_template_unknown_scripts_or_invalid_revisions_keep_prior_active() {
    let (_tmp, root, src) = sample();
    let shelf = Shelf::default();
    let check = preview(&shelf, &root, &src);
    let skill = &check.inspection.item.skill;
    shelf
        .install(
            &root,
            "local",
            check.ticket.as_deref().unwrap(),
            &skill.digest,
        )
        .unwrap();
    activate(&root, &skill.skill_id, &skill.digest, false).unwrap();
    let original = resolve(&root, &skill.skill_id).unwrap();
    let deny = |reason: &str| {
        let failure = shelf
            .inspect(&root, "local", || Ok(Some(src.clone())))
            .unwrap_err();
        assert!(failure.contains(reason), "{failure}");
        assert!(!failure.contains("源文件夹不应外传"));
        assert_eq!(resolve(&root, &skill.skill_id).unwrap(), original);
    };
    fs::write(src.join("templates/备注.txt"), "改稿").unwrap();
    deny("版本");
    fs::write(src.join("SKILL.md"), DOC.replace("1.0.0", "2.0.0")).unwrap();
    assert_eq!(
        preview(&shelf, &root, &src)
            .inspection
            .current_version
            .as_deref(),
        Some("1.0.0")
    );
    fs::write(src.join("references/危险.ps1"), "合成无效脚本").unwrap();
    deny("禁止");
    fs::remove_file(src.join("references/危险.ps1")).unwrap();
    fs::remove_file(src.join("templates/备注.txt")).unwrap();
    deny("缺少");
    fs::remove_file(src.join("SKILL.md")).unwrap();
    deny("SKILL.md");
}

#[test]
fn no_links_special_files_or_ancestors_outside_the_chosen_tree() {
    let (_tmp, root, src) = sample();
    let outside = root.join("外部.md");
    fs::write(&outside, DOC).unwrap();
    let linked = src.join("references/链接.md");
    fs::hard_link(&outside, &linked).unwrap();
    assert!(snapshot(&src).is_err());
    fs::remove_file(&linked).unwrap();
    // Windows 的 canonicalize 生成扩展长度前缀，此时 join 会提前消解点段。
    // 拼装原始输入并断言确实给了被测入口一个尚未归一化的路径。
    let sep = std::path::MAIN_SEPARATOR_STR;
    let mut raw = src.as_os_str().to_owned();
    raw.push(format!("{sep}..{sep}源文件夹不应外传"));
    let parent = Path::new(&raw);
    assert!(
        parent
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    );
    assert!(snapshot(parent).is_err());
    let mut dot = src.as_os_str().to_owned();
    dot.push(format!("{sep}."));
    assert!(snapshot(Path::new(&dot)).is_err());
    assert!(snapshot(Path::new("relative")).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside, &linked).unwrap();
        assert!(snapshot(&src).is_err());
        fs::remove_file(&linked).unwrap();
        // 具名管道不是普通文件，应在尝试读取前直接拒绝。
        assert!(
            std::process::Command::new("/usr/bin/mkfifo")
                .arg(&linked)
                .status()
                .unwrap()
                .success()
        );
        assert!(snapshot(&src).is_err());
        fs::remove_file(&linked).unwrap();
        symlink(&root, src.join("references/目录")).unwrap();
        assert!(snapshot(&src).is_err());
        fs::remove_file(src.join("references/目录")).unwrap();
        let alias = root.join("alias");
        symlink(&src, &alias).unwrap();
        assert!(snapshot(&alias).is_err());
        let ancestor = root.join("parent");
        symlink(src.parent().unwrap(), &ancestor).unwrap();
        assert!(snapshot(&ancestor.join(src.file_name().unwrap())).is_err());
        fs::write(src.join(r"references/..\outside.md"), "仅合成").unwrap();
        assert!(snapshot(&src).is_err());
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), DOC);
}

#[test]
fn file_and_entry_limits_fail_without_loading_a_large_tree() {
    let (_tmp, _root, src) = sample();
    let template = src.join("templates/备注.txt");
    fs::File::create(&template)
        .unwrap()
        .set_len(crate::skillpack::MAX_TEMPLATE_BYTES as u64 + 1)
        .unwrap();
    assert!(snapshot(&src).unwrap_err().contains("超"));
    fs::write(&template, "已恢复").unwrap();
    for index in 0..crate::skillpack::MAX_ENTRIES {
        fs::write(src.join(format!("references/{index}.md")), "合成").unwrap();
    }
    assert!(snapshot(&src).unwrap_err().contains("500"));
}

#[test]
fn bundled_zip_and_extracted_folder_use_the_same_resource_paths_and_digest() {
    let (_tmp, root, src) = sample();
    let zip = include_bytes!("../../../../../samples/trial-skills/weekly-v2.zip");
    let expected = inspect(&root, "weekly-v2.zip", zip).unwrap();
    let selected = src.parent().unwrap().join("独立目录");
    for entry in
        crate::skillpack::extract_zip_entries(zip, crate::skillpack::MAX_TEMPLATE_BYTES).unwrap()
    {
        let crate::skillpack::EntryKind::File(data) = entry.kind else {
            panic!("样例不得包含链接")
        };
        let path = selected.join(entry.path.strip_prefix("weekly-v2/").unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fs::write(selected.join(".DS_Store"), b"synthetic").unwrap();
    fs::write(selected.join("references/Thumbs.db"), b"synthetic").unwrap();
    let shelf = Shelf::default();
    let actual = preview(&shelf, &root, &selected);
    assert_eq!(actual.inspection.item.skill, expected.item.skill);
    assert_eq!(actual.inspection.item.files, expected.item.files);
    assert_eq!(actual.inspection.item.workflow, expected.item.workflow);
    let digest = &expected.item.skill.digest;
    shelf
        .install(&root, "local", actual.ticket.as_deref().unwrap(), digest)
        .unwrap();
    assert!(inspect(&root, "weekly-v2.zip", zip).unwrap().duplicate);
}

#[test]
fn an_expired_or_cancelled_ticket_cannot_be_reused() {
    let (_tmp, root, src) = sample();
    let shelf = Shelf::default();
    let review = preview(&shelf, &root, &src);
    let digest = &review.inspection.item.skill.digest;
    let ticket = review.ticket.as_deref().unwrap();
    shelf.0.lock().unwrap().as_mut().unwrap().expires = Instant::now();
    assert_eq!(
        shelf.install(&root, "local", ticket, digest).unwrap_err(),
        EXPIRED
    );
    let review = preview(&shelf, &root, &src);
    assert!(
        shelf
            .inspect(&root, "local", || Ok(None))
            .unwrap()
            .is_none()
    );
    assert!(
        shelf
            .install(&root, "local", review.ticket.as_deref().unwrap(), digest)
            .is_err()
    );
    assert!(!root.join("skills/personal").exists());
}

#[test]
fn archive_limits_apply_to_the_manifest_total_size_and_nesting() {
    let (_tmp, _root, src) = sample();
    let manifest = src.join("SKILL.md");
    fs::File::create(&manifest)
        .unwrap()
        .set_len(64 * 1024 + 1)
        .unwrap();
    assert!(snapshot(&src).unwrap_err().contains("64 KiB"));
    fs::write(manifest, DOC).unwrap();
    let huge = src.join("references/合成.md");
    fs::File::create(&huge)
        .unwrap()
        .set_len(crate::skillpack::MAX_PACK_BYTES as u64)
        .unwrap();
    assert!(snapshot(&src).unwrap_err().contains("100 MiB"));
    fs::remove_file(huge).unwrap();
    fs::create_dir_all(src.join("references").join("a/".repeat(16))).unwrap();
    assert!(snapshot(&src).unwrap_err().contains("16 层"));
}

#[test]
fn picker_cancellation_and_invalid_multiple_selection_are_not_file_grants() {
    let (_tmp, _root, src) = sample();
    assert_eq!(selection(b"[]").unwrap(), None);
    let encoded = serde_json::to_vec(&[&src]).unwrap();
    assert_eq!(selection(&encoded).unwrap(), Some(src.clone()));
    assert!(selection(&serde_json::to_vec(&[&src, &src]).unwrap()).is_err());
    assert!(selection(br#"["relative"]"#).is_err());
    assert!(selection(br#"{"file":"not-a-folder"}"#).is_err());
}

#[test]
fn opens_only_the_personal_catalog_even_if_the_ui_supplies_stale_scope() {
    let (_tmp, root, _src) = sample();
    assert!(open_root(&root, "stale", |_| panic!("禁止定位其他空间")).is_err());
    open_root(&root, "local", |path| {
        assert_eq!(path, root.join("skills/personal"));
        assert!(path.is_dir());
        Ok(())
    })
    .unwrap();
    #[cfg(unix)]
    {
        let personal = root.join("skills/personal");
        fs::remove_dir(&personal).unwrap();
        std::os::unix::fs::symlink(&root, &personal).unwrap();
        assert!(open_root(&root, "local", |_| panic!("目录已替换")).is_err());
    }
}
