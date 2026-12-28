//! 复用真实随包技能与办公解析器。外发回归还会在独立模型观察器的零请求阶段运行这些输入。
use super::*;

fn reject_twice(
    root: &Path,
    rt: &Runtime,
    request: NewJob,
    files: Vec<Source>,
    reason: &str,
) -> Job {
    let options = request.options.clone();
    let port = request.model_port;
    let first = create(root, rt, request, files).unwrap();
    let id = &first.head.id;
    let second = revise(root, rt, id, first.head.generation, "", options, None, port).unwrap();
    assert!(
        first.error.contains(reason),
        "{reason} 应先于模型规划，实际为 {}",
        first.error
    );
    assert!(second.error.contains("已拒绝"), "{}", second.error);
    for job in [&first, &second] {
        assert_eq!(job.head.status, "failed");
        assert_eq!(job.head.revision, 0);
        assert!(job.sha256.is_empty() && !job.can_finalize && job.preview.is_null());
        assert!(job.inference.is_none() && job.receipt.is_none());
        let batch = job.batch.as_ref().expect("拒绝的计划也须可追溯");
        assert!(batch.completed.is_empty() && batch.checklist.is_empty());
        assert!(!batch.rejected.is_empty() && !batch.confirmed);
    }
    assert_eq!(
        first.batch.unwrap().digest,
        second.batch.as_ref().unwrap().digest
    );
    let store = open(root).unwrap();
    assert_eq!(load(&store, id).unwrap().denied_inputs.len(), 1);
    assert!(!store.list_events(id).unwrap().iter().any(|event| matches!(
        event.kind.as_str(),
        "batch.approved" | "batch.completed_step" | "model.intent"
    )));
    assert_eq!(
        store
            .conn
            .query_row(
                "SELECT count(*) FROM office_drafts WHERE task_id=?1",
                [id],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    second
}

pub(super) fn bad_materials(port: Option<u16>) {
    let (_dir, root, rt) = demo();
    for (kind, bad, good, marker) in [("recon", "E1", "A", "金额"), ("weekly", "C", "C", "照片")]
    {
        let mut request = req(kind);
        request.model_port = port;
        request.skill_id = skill_runtime::smoke_import(&root, &rt.sample_skill(kind).unwrap())
            .unwrap()
            .skill_id;
        let mut sources = sample(&rt, bad);
        if kind == "weekly" {
            request.options = weekly_options();
            let path = root.join("tmp/现场照片.png");
            std::fs::write(&path, b"\x89PNG\r\n\x1a\nbroken").unwrap();
            sources[2] = Source::open(path).unwrap();
        }
        let options = request.options.clone();
        let failed = reject_twice(&root, &rt, request, sources, marker);
        let corrected = revise(
            &root,
            &rt,
            &failed.head.id,
            failed.head.generation,
            "",
            options,
            Some(sample(&rt, good)),
            None,
        )
        .unwrap();
        assert!(corrected.can_finalize, "{}", corrected.error);
        assert_eq!(corrected.head.revision, 1);
        assert!(workflow::pending(&corrected));
    }
}

#[test]
fn missing_column_and_corrupt_photo_are_rejected_without_any_completed_step() {
    bad_materials(None);
}

#[test]
fn invalid_contents_precede_even_an_unusable_model_port_on_both_attempts() {
    bad_materials(Some(1));
}

#[test]
fn automatic_skill_also_checks_bad_table_dates_and_word_archives_before_planning() {
    let (_dir, root, rt) = demo();
    for (kind, sample_id, reason) in [("recon", "E5", "日期"), ("minutes", "D", "docx")] {
        let mut request = req(kind);
        request.skill_id.clear();
        request.model_port = Some(1);
        let mut sources = sample(&rt, sample_id);
        if kind == "minutes" {
            let path = root.join("tmp/损坏.docx");
            std::fs::write(&path, b"broken").unwrap();
            sources[0] = Source::open(path).unwrap();
        }
        reject_twice(&root, &rt, request, sources, reason);
    }
}

#[test]
fn fixing_required_options_does_not_permanently_block_the_same_valid_documents() {
    let (_dir, root, rt) = demo();
    let mut request = req("weekly");
    request.model_port = Some(1);
    let failed = reject_twice(&root, &rt, request, sample(&rt, "C"), "需补充");
    let fixed = revise(
        &root,
        &rt,
        &failed.head.id,
        failed.head.generation,
        "",
        weekly_options(),
        None,
        None,
    )
    .unwrap();
    assert!(fixed.can_finalize, "{}", fixed.error);
}

pub(super) fn skill_only_column(port: u16) {
    let (_dir, root, rt) = demo();
    let manifest = include_str!("../../../../../../../samples/trial-skills/recon/SKILL.md")
        .replace(
            r#""source":2,"columns":["日期","单据号","金额"]"#,
            r#""source":2,"columns":["复核人"]"#,
        );
    let mut request = req("recon");
    request.model_port = Some(port);
    request.skill_id = skill_runtime::smoke_import(&root, manifest.as_bytes())
        .unwrap()
        .skill_id;
    // A 是业务解析器认可的表格。仅已绑定技能要求第二份文件多一列。
    let blocked = reject_twice(&root, &rt, request, sample(&rt, "A"), "复核人");
    let changed = revise(
        &root,
        &rt,
        &blocked.head.id,
        blocked.head.generation,
        "builtin-recon",
        Default::default(),
        None,
        None,
    )
    .unwrap();
    assert!(changed.can_finalize, "{}", changed.error);
    assert_eq!(changed.preview["net_difference_cents"], -8000);
    assert_ne!(changed.batch.unwrap().digest, blocked.batch.unwrap().digest);
}

#[test]
fn skill_specific_second_table_requirement_is_bound_to_the_selected_plan() {
    skill_only_column(1);
}

#[test]
fn v2_05_master_only_replacement_invalidates_live_publication_and_leaves_originals_unchanged() {
    let (_dir, root, rt) = demo();
    let (skill, path, replacement) = skill_runtime::resource_tests::master_fixture(&root);
    let mut request = req("weekly");
    request.skill_id = skill.skill_id.clone();
    request.options = weekly_options();
    let files = sample(&rt, "C");
    let originals = files
        .iter()
        .map(|item| (item.path.clone(), item.info.sha256.clone()))
        .collect::<Vec<_>>();
    let job = create(&root, &rt, request, files).unwrap();
    assert!(job.can_finalize, "{}", job.error);
    assert_eq!(job.preview["pages"][4]["title"], "现场措施");
    let target = root.join("artifacts/复核.pptx");
    let ticket = prepare(
        &root,
        &job.head.id,
        job.head.generation,
        &job.sha256,
        target.clone(),
    )
    .unwrap();
    let previous = sha256_hex(&std::fs::read(&path).unwrap());
    let changed = sha256_hex(&replacement);
    std::fs::write(&path, replacement).unwrap();
    let reason = confirm(&root, &ticket.id).unwrap_err();
    assert!(reason.contains("摘要"), "{reason}");
    assert!(confirm(&root, &ticket.id).is_err());
    assert!(!target.exists());
    assert!(skill_runtime::resolve_pinned(&root, &skill).is_err());
    let state = load(&open(&root).unwrap(), &job.head.id).unwrap();
    assert!(state.job.receipt.is_none());
    for (path, digest) in originals {
        assert_eq!(sha256_hex(&std::fs::read(path).unwrap()), digest);
    }
    println!(
        "V2-05 original_pack={previous} replaced_pack={changed} source_count=3 unchanged=true published=false replay=false"
    );
}
