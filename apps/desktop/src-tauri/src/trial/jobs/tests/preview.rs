use super::*;
use std::fs;

fn scratch(root: &Path, rt: &Runtime, which: &str) -> (PathBuf, Vec<Source>) {
    let mut inputs = sample(rt, which);
    let path = root.join("tmp").join(&inputs[0].info.name);
    fs::copy(&inputs[0].path, &path).unwrap();
    inputs[0] = Source::open(path.clone()).unwrap();
    (path, inputs)
}

#[test]
fn replaced_sources_hide_stale_fields_and_allow_explicit_reselection() {
    let (_temp, root, rt) = demo();
    let (path, inputs) = scratch(&root, &rt, "A");
    let job = create(&root, &rt, req("recon"), inputs).unwrap();
    let id = &job.head.id;
    let generation = job.head.generation;
    assert!(read_view(&root, id, None).unwrap().can_finalize);
    fs::write(path, "已替换").unwrap();
    let blocked = read_view(&root, id, None).unwrap();
    assert!(blocked.preview.is_null());
    assert!(blocked.approved_fields.is_none() && !blocked.can_finalize);
    assert!(blocked.error.contains("重新选择"));
    assert_eq!(blocked.head.files.len(), 2);
    assert!(read_view(&root, id, Some(1)).is_err());
    let next = revise(
        &root,
        &rt,
        id,
        generation,
        "builtin-recon",
        job.options,
        Some(sample(&rt, "A")),
        None,
    )
    .unwrap();
    assert_eq!(next.head.revision, 2);
    assert!(next.can_finalize);
    assert_eq!(
        read_view(&root, id, None).unwrap().preview["net_difference_cents"],
        -8000
    );
}

#[test]
fn changed_source_blocks_tickets_and_model_intent_before_any_call() {
    let (_temp, root, rt) = demo();
    let (path, inputs) = scratch(&root, &rt, "A");
    let job = create(&root, &rt, req("recon"), inputs).unwrap();
    fs::remove_file(path).unwrap();
    let id = &job.head.id;
    let dest = root.join("artifacts/不应生成.xlsx");
    assert!(prepare(&root, id, job.head.generation, &job.sha256, dest.clone()).is_err());
    assert!(review_model(&root, id, job.head.generation, &job.sha256, Some(12345)).is_err());
    let db = open(&root).unwrap();
    let stored = load(&db, id).unwrap().job;
    assert!(stored.inference.is_none());
    assert_eq!(stored.head.generation, job.head.generation);
    assert!(!dest.exists());
}

#[test]
fn stale_weekly_images_do_not_bypass_the_preview_gate_or_confirm_a_checklist() {
    let (_temp, root, rt) = demo();
    let mut request = req("weekly");
    request.skill_id = skill_runtime::smoke_personal(&root).unwrap().skill_id;
    request.options = weekly_options();
    let (path, inputs) = scratch(&root, &rt, "C");
    let j = create(&root, &rt, request, inputs).unwrap();
    let id = &j.head.id;
    assert_eq!(photos(&root, id, 1, &j.sha256).unwrap().len(), 2);
    fs::write(path, "已替换").unwrap();
    assert!(photos(&root, id, 1, &j.sha256).is_err());
    assert!(workflow::acknowledge(&root, id, j.head.generation).is_err());
    let blocked = read_view(&root, id, None).unwrap();
    assert!(blocked.batch.is_none() && blocked.warnings.is_empty());
    assert!(blocked.options.next_week.is_empty() && blocked.options.page_titles.is_empty());
}

#[test]
fn draft_corruption_and_replaced_skill_cannot_return_cached_business_content() {
    let (_temp, root, rt) = demo();
    let j = create(&root, &rt, req("minutes"), sample(&rt, "D")).unwrap();
    let db = open(&root).unwrap();
    db.conn
        .execute(
            "UPDATE office_drafts SET payload=x'01' WHERE task_id=?1",
            [&j.head.id],
        )
        .unwrap();
    let hidden = read_view(&root, &j.head.id, None).unwrap();
    assert!(hidden.preview.is_null() && !hidden.can_finalize);
    assert!(hidden.approved_fields.is_none());
    let mut request = req("weekly");
    let s = skill_runtime::smoke_personal(&root).unwrap();
    request.skill_id = s.skill_id.clone();
    request.options = weekly_options();
    let weekly = create(&root, &rt, request, sample(&rt, "C")).unwrap();
    let file = root
        .join("skills/personal")
        .join(&s.skill_id)
        .join(format!("{}.md", s.digest.trim_start_matches("sha256:")));
    assert!(file.is_file());
    fs::write(file, "原包已被替换").unwrap();
    let hidden = read_view(&root, &weekly.head.id, None).unwrap();
    assert!(hidden.preview.is_null() && !hidden.can_finalize);
    assert!(photos(&root, &weekly.head.id, 1, &weekly.sha256).is_err());
}
