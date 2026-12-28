use super::*;

mod publication_failure;

fn demo() -> (tempfile::TempDir, PathBuf, Runtime) {
    let dir = tempfile::tempdir().unwrap();
    let root = crate::paths::ensure_data_layout(dir.path()).unwrap();
    (dir, root, Runtime::development().unwrap())
}
fn req(skill: &str) -> NewJob {
    NewJob {
        id: random_token("task").unwrap(),
        title: "试用业务流程".into(),
        skill_id: format!("builtin-{skill}"),
        skill_pin: None,
        skill_digest: None,
        preference: None,
        files: vec![],
        options: OfficeOptions::default(),
        model_port: None,
    }
}
fn sample(rt: &Runtime, which: &str) -> Vec<Source> {
    rt.sample_files(which)
        .unwrap()
        .into_iter()
        .map(|p| Source::open(p).unwrap())
        .collect()
}

#[test]
fn restored_history_never_writes_and_revisions_expire_approval() {
    let (_dir, root, rt) = demo();
    let request = req("recon");
    let id = request.id.clone();
    let mut job = create(&root, &rt, request, sample(&rt, "A")).unwrap();
    assert_eq!(job.head.status, "review");
    assert_eq!(job.preview["net_difference_cents"], -8000);
    let destination = root.join("artifacts/确认.xlsx");
    let old = prepare(
        &root,
        &id,
        job.head.generation,
        &job.sha256,
        destination.clone(),
    )
    .unwrap();
    assert!(!destination.exists());
    let old_gen = job.head.generation;
    job = revise(&root, &rt, &id, old_gen, "", Default::default(), None, None).unwrap();
    assert_eq!(job.head.revision, 2);
    assert!(revise(&root, &rt, &id, old_gen, "", Default::default(), None, None).is_err());
    assert!(confirm(&root, &old.id).is_err());
    assert!(!destination.exists());
    let ok = prepare(
        &root,
        &id,
        job.head.generation,
        &job.sha256,
        destination.clone(),
    )
    .unwrap();
    let done = confirm(&root, &ok.id).unwrap();
    assert_eq!(done.head.status, "done");
    assert!(confirm(&root, &ok.id).is_err());
    let db = open(&root).unwrap();
    assert_eq!(list(&db).unwrap().len(), 1);
    let record = load(&db, &id).unwrap();
    assert!(record.job.receipt.is_some());
    assert_eq!(
        record.job.sha256,
        sha256_hex(&std::fs::read(&destination).unwrap())
    );
    assert!(db.list_events(&id).unwrap().len() >= 5);
    let _ = std::fs::write(&destination, "另行编辑");
    assert!(check_publication(&root, &id).is_err());
    assert_eq!(std::fs::read_to_string(destination).unwrap(), "另行编辑");
}

#[test]
fn changed_source_incomplete_duplicate_and_cancelled_drafts_never_publish() {
    let (_dir, root, rt) = demo();
    let mut files = sample(&rt, "A");
    let scratch = root.join("tmp/流水.csv");
    std::fs::copy(&files[0].path, &scratch).unwrap();
    files[0] = Source::open(scratch.clone()).unwrap();
    let j = create(&root, &rt, req("recon"), files).unwrap();
    let dest = root.join("artifacts/test.xlsx");
    let ticket = prepare(
        &root,
        &j.head.id,
        j.head.generation,
        &j.sha256,
        dest.clone(),
    )
    .unwrap();
    std::fs::write(scratch, "已修改").unwrap();
    assert!(confirm(&root, &ticket.id).is_err());
    assert!(!dest.exists());
    let b = create(&root, &rt, req("recon"), sample(&rt, "B")).unwrap();
    assert!(!b.can_finalize && b.preview["net_difference_cents"].is_null());
    assert!(
        prepare(
            &root,
            &b.head.id,
            b.head.generation,
            &b.sha256,
            dest.clone()
        )
        .is_err()
    );
    let cancelled = cancel(&root, &b.head.id, b.head.generation).unwrap();
    assert_eq!(cancelled.head.status, "cancelled");
    assert!(
        revise(
            &root,
            &rt,
            &b.head.id,
            cancelled.head.generation,
            "",
            Default::default(),
            None,
            None
        )
        .is_err()
    );
    for error in ["E1", "E2", "E3", "E4", "E5"] {
        let job = create(&root, &rt, req("recon"), sample(&rt, error)).unwrap();
        assert_eq!(job.head.status, "failed");
        assert!(!job.error.is_empty() && job.sha256.is_empty());
    }
}

#[test]
fn empty_task_can_be_resumed_and_replay_is_idempotent() {
    let (_dir, root, rt) = demo();
    let mut request = req("minutes");
    let new = create(&root, &rt, request.clone(), vec![]).unwrap();
    assert_eq!(new.head.status, "awaiting");
    assert_eq!(
        new.head.generation,
        create(&root, &rt, request.clone(), vec![])
            .unwrap()
            .head
            .generation
    );
    request.title += "变化";
    assert!(create(&root, &rt, request, vec![]).is_err());
    let job = revise(
        &root,
        &rt,
        &new.head.id,
        new.head.generation,
        "",
        Default::default(),
        Some(sample(&rt, "D")),
        None,
    )
    .unwrap();
    assert_eq!(job.head.revision, 1);
    assert_eq!(job.preview["actions"].as_array().unwrap().len(), 2);
    assert_eq!(job.head.status, "review");
}

fn weekly_options() -> OfficeOptions {
    OfficeOptions {
        project: "云栖庭院".into(),
        period: "2026 年第 52 周".into(),
        previous_pct: Some(60),
        planned_pct: Some(79),
        next_week: "完成庭院铺装，复核装饰工程质量".into(),
        ..Default::default()
    }
}

#[test]
fn independent_recalculation_and_snapshot_are_bound_to_each_revision() {
    let (_dir, root, rt) = demo();
    let mut req = req("weekly");
    req.options = weekly_options();
    let j = create(&root, &rt, req, sample(&rt, "C")).unwrap();
    assert!(j.can_finalize, "{}", j.error);
    assert_eq!(j.preview["metrics"]["actual_pct"], 74);
    let mut options = j.options.clone();
    options.page_titles = vec!["改版周报".into()];
    let next = revise(
        &root,
        &rt,
        &j.head.id,
        j.head.generation,
        "",
        options,
        None,
        None,
    )
    .unwrap();
    assert_ne!(j.sha256, next.sha256);
    let old = snapshot(&open(&root).unwrap(), &j.head.id, 1).unwrap();
    assert!(!old.can_finalize);
    assert_eq!(old.sha256, j.sha256);
    assert_eq!(next.preview["pages"][0]["title"], "改版周报");
    assert!(review_model(&root, &j.head.id, j.head.generation, &j.sha256, Some(18638)).is_err());
    assert!(review_model(&root, &j.head.id, next.head.generation, &next.sha256, None).is_err());
    let store = open(&root).unwrap();
    let fresh = load(&store, &j.head.id).unwrap().job;
    assert!(fresh.inference.is_none());
}

#[test]
#[ignore = "仅在本机存在已启动模型时以隔离合成材料执行"]
fn installed_model_to_skill_to_receipt() {
    let (_dir, root, rt) = demo();
    smoke_business(&root, &rt, Some(18638)).unwrap();
}

#[test]
fn offline_business_to_receipt() {
    let (_dir, root, rt) = demo();
    let report = smoke_business(&root, &rt, None).unwrap();
    assert_eq!(report["artifacts"].as_array().unwrap().len(), 3);
    for (row, count) in report["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .zip([7, 8, 5])
    {
        assert!(row["skill_id"].as_str().unwrap().starts_with("personal-"));
        assert_eq!(row["batch"]["completed"].as_array().unwrap().len(), count);
        assert_eq!(row["batch"]["confirmed"], true);
        assert_eq!(row["batch"]["checklist"].as_array().unwrap().len(), 2);
    }
}

#[test]
#[ignore = "由 scripts/verify-managed.mjs 在一次性本机进程内启动"]
fn managed_office_and_ledger() {
    use crate::trial::transport;
    let (_temp, local, rt) = demo();
    let port = std::env::var("RH_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let admin = std::env::var("RH_TEST_ADMIN").unwrap();
    let command = |route: &str, data: Value| {
        transport::request(
            port,
            &format!("/v1/admin/{route}"),
            Some(&admin),
            Some(&data),
            6,
            || false,
        )
        .unwrap()
    };
    let user = json!({"tenant_id":"trial","subject":"staff","device_id":"pc"});
    command(
        "members",
        json!({"tenant_id":"trial","subject":"staff","device_id":"pc","department":"项目部","role":"工程"}),
    );
    let route = std::env::var("RH_TEST_ROUTE").unwrap_or_else(|_| "local-llama".to_string());
    if route == "local-llama" {
        command(
            "role",
            json!({"role":"工程","config":{
                "allowed_models":["local-llama"],"allowed_skills":["s-weekly","s-minutes"],
                "allowed_tools":["validate_office_result","inspect_table_header"],"offline_minutes":30
            }}),
        );
    }
    let mut pairing = command("pair", user.clone());
    pairing.as_object_mut().unwrap().remove("expires_at");
    pairing["port"] = json!(port);
    let identity = session::pair(&local, serde_json::from_value(pairing).unwrap()).unwrap();
    assert_eq!(identity.role, "工程");
    let root = session::active_root(local.clone()).unwrap();
    assert_ne!(root, local);
    assert!(skill_runtime::resolve(&root, "builtin-recon").is_err());
    let skill = skill_runtime::smoke_enterprise(&root, "s-weekly").unwrap();
    let mut req = req("weekly");
    req.skill_id = skill.skill_id;
    req.options = weekly_options();
    let mut sources = sample(&rt, "C");
    let table = root.join("tmp/带小数的工程进度.csv");
    std::fs::write(&table, "分项,权重,本期完成率\n放样,25%,37%\n复核,75%,38%").unwrap();
    sources[0] = Source::open(table).unwrap();
    let j = create(&root, &rt, req, sources).unwrap();
    assert!(j.can_finalize, "{}", j.error);
    assert_eq!(j.approved_fields.as_ref().unwrap()["actual_pct"], 37.75);
    let j = review_model(&root, &j.head.id, j.head.generation, &j.sha256, None).unwrap();
    let result = j.inference.as_ref().unwrap();
    assert_eq!(result.status, "settled", "{}", result.error);
    assert!(!result.output.is_empty());
    let ledger = session::query(&root, &result.request_id).unwrap();
    assert_eq!(ledger["model"], route);
    assert_eq!(serde_json::to_value(result).unwrap()["model"], route);
    assert_eq!(ledger["cost_cents"], 100);
    assert_eq!(ledger["status"], "settled");
    assert!(review_model(&root, &j.head.id, j.head.generation, &j.sha256, None).is_err());
    let dest = root.join("artifacts/企业周报.pptx");
    let ticket = prepare(
        &root,
        &j.head.id,
        j.head.generation,
        &j.sha256,
        dest.clone(),
    )
    .unwrap();
    command("revoke", json!({"tenant_id":"trial","device_id":"pc"}));
    assert!(confirm(&root, &ticket.id).is_err());
    assert!(!dest.exists());
    assert!(session::active_root(local.clone()).is_err());
    let _ = session::sign_out();
    assert_eq!(session::active_root(local.clone()).unwrap(), local);
    assert!(list(&open(&local).unwrap()).unwrap().is_empty());
    println!(
        "MANAGED_RECEIPT signed={} status={} route={route} actual_pct=37.75 count=1 trial_points=100 revoked_before_export=true logout_isolated=true",
        skill.digest, result.status
    );
}

#[test]
fn preview_images_are_bound_to_archived_bytes_instead_of_rereading_source() {
    let (_dir, root, rt) = demo();
    let mut req = req("weekly");
    req.options = weekly_options();
    let j = create(&root, &rt, req, sample(&rt, "C")).unwrap();
    assert_eq!(photos(&root, &j.head.id, 1, &j.sha256).unwrap().len(), 2);
    assert!(photos(&root, &j.head.id, 2, &j.sha256).is_err());
    assert!(photos(&root, &j.head.id, 1, "other").is_err());
}

#[test]
fn after_interruption_recover_receipt_only_for_bound_target() {
    let (_dir, root, rt) = demo();
    let store = open(&root).unwrap();
    let j = create(&root, &rt, req("minutes"), sample(&rt, "D")).unwrap();
    let mut r = load(&store, &j.head.id).unwrap();
    let path = root.join("artifacts/test.docx");
    let bytes = artifact(&store, &j).unwrap();
    let grant = prepare(
        &root,
        &j.head.id,
        j.head.generation,
        &j.sha256,
        path.clone(),
    )
    .unwrap();
    r.job.receipt = Some(Publication {
        request_id: grant.id,
        target: grant.target,
        sha256: j.sha256.clone(),
        revision: 1,
        inputs: r.sources.iter().map(|s| s.info.sha256.clone()).collect(),
        skill_digest: j.skill.unwrap().digest,
        at: now(),
        receipt_id: String::new(),
    });
    r.job.can_finalize = false;
    persist(
        &store,
        &mut r,
        "publishing",
        "publish.intent",
        "登记意图",
        None,
    )
    .unwrap();
    assert!(check_publication(&root, &j.head.id).is_err());
    assert!(!path.exists());
    crate::publish::write_new_verified(&path, &bytes).unwrap();
    drop(store);
    let proof = check_publication(&root, &j.head.id)
        .unwrap()
        .receipt
        .unwrap();
    assert_eq!(
        proof.receipt_id,
        check_publication(&root, &j.head.id)
            .unwrap()
            .receipt
            .unwrap()
            .receipt_id
    );
    assert_eq!(
        std::fs::read_dir(root.join("artifacts")).unwrap().count(),
        1
    );
}

#[test]
fn ac20b_personal_workflow_checks_entire_batch_before_draft_and_requires_review() {
    let (_dir, root, rt) = demo();
    let skill = skill_runtime::smoke_personal(&root).unwrap();
    let mut request = req("weekly");
    request.skill_id = skill.skill_id;
    request.options = weekly_options();
    // 表格符合要求但缺少一张必需照片。整批预审必须拒绝，不能先完成前面的动作。
    let mut inputs = sample(&rt, "C");
    inputs.pop();
    let failed = create(&root, &rt, request, inputs).unwrap();
    let id = &failed.head.id;
    assert_eq!(failed.head.status, "failed");
    assert_eq!(failed.head.revision, 0);
    let stored = open(&root).unwrap();
    let log = serde_json::to_value(&load(&stored, id).unwrap().job).unwrap();
    assert_eq!(log["batch"]["completed"], json!([]));
    assert!(log["batch"]["rejected"].as_str().unwrap().contains("照片"));
    let retry = revise(
        &root,
        &rt,
        id,
        failed.head.generation,
        "",
        weekly_options(),
        None,
        Some(1),
    )
    .unwrap();
    assert!(retry.error.contains("已拒绝"), "{}", retry.error);
    assert_eq!(
        stored
            .conn
            .query_row("SELECT count(*) FROM office_drafts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let current = revise(
        &root,
        &rt,
        id,
        retry.head.generation,
        "",
        weekly_options(),
        Some(sample(&rt, "C")),
        None,
    )
    .unwrap();
    assert_eq!(current.head.status, "review", "{}", current.error);
    assert_eq!(current.preview["pages"][4]["title"], "现场复核");
    let data = serde_json::to_value(&current).unwrap();
    let batch = &data["batch"];
    assert_eq!(batch["confirmed"], false);
    assert_eq!(batch["checklist"].as_array().unwrap().len(), 2);
    assert!(batch["checklist"][0].as_str().unwrap().contains('5'));
    assert_eq!(batch["completed"].as_array().unwrap().len(), 8);
    assert_eq!(batch["actions"].as_array().unwrap().len(), 8);
    let dest = root.join("artifacts/确认周报.pptx");
    assert!(
        prepare(
            &root,
            id,
            current.head.generation,
            &current.sha256,
            dest.clone()
        )
        .is_err()
    );
    assert!(!dest.exists());
    assert_eq!(
        std::fs::read_dir(root.join("artifacts")).unwrap().count(),
        0
    );
}

#[test]
fn ac20a_cancel_after_real_read_preserves_checkpoint_and_stops_before_build() {
    let (_dir, root, rt) = demo();
    let store = open(&root).unwrap();
    let request = req("minutes");
    let skill = skill_runtime::resolve(&root, &request.skill_id).unwrap();
    let mut job = Job::default();
    job.head.id = request.id;
    job.head.title = request.title;
    job.head.created_at = now();
    job.skill = Some(skill);
    let sources = sample(&rt, "D");
    job.head.files = sources.iter().map(|s| s.info.clone()).collect();
    let mut r = Record {
        job,
        sources,
        request_hash: "isolated".into(),
        denied_inputs: vec![],
    };
    persist(&store, &mut r, "preparing", "draft.started", "开始", None).unwrap();
    let first = r.job.head.generation;
    let id = r.job.head.id.clone();
    let result =
        workflow::execute_checked(&root, "local", &rt, &store, &mut r, None, |completed| {
            if completed == 1 {
                let stopped = act(&root, &id, first, "cancel")?;
                assert_eq!(stopped.head.status, "cancelled");
            }
            Ok(())
        });
    assert!(result.is_err());
    drop(store);
    let store = open(&root).unwrap();
    let job = load(&store, &id).unwrap().job;
    assert_eq!(job.head.status, "cancelled");
    let b = serde_json::to_value(&job).unwrap();
    assert_eq!(b["batch"]["completed"].as_array().unwrap().len(), 1);
    assert!(
        b["batch"]["completed"][0]["label"]
            .as_str()
            .unwrap()
            .contains("原件")
    );
    assert_eq!(
        b["batch"]["completed"][0]["receipt"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        store
            .conn
            .query_row("SELECT count(*) FROM office_drafts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(act(&root, &id, first, "cancel").is_err());
    assert!(store.list_events(&id).unwrap().len() >= 4);
}

#[test]
fn ac13a_explicit_same_id_revision_stays_bound_to_the_original_activation() {
    let (_dir, root, rt) = demo();
    let old = skill_runtime::smoke_personal(&root).unwrap();
    let mut request = req("weekly");
    request.skill_id = old.skill_id.clone();
    request.options = weekly_options();
    let original = create(&root, &rt, request, sample(&rt, "C")).unwrap();
    assert_eq!(original.preview["pages"][4]["title"], "现场复核");
    let active =
        skill_runtime::lifecycle::upgrade_weekly(&root, &rt.sample_skill("weekly-v2").unwrap());
    assert_eq!(active.skill_id, old.skill_id);
    assert_ne!(active.activation_id, old.activation_id);
    let mut options = original.options.clone();
    options.page_titles[1] = "本周现场进展".into();
    let updated = revise(
        &root,
        &rt,
        &original.head.id,
        original.head.generation,
        &old.skill_id,
        options,
        None,
        None,
    )
    .unwrap();
    assert_eq!(updated.skill.as_ref().unwrap().version, "1.0.0");
    assert_eq!(updated.skill.as_ref(), Some(&old));
    assert_eq!(updated.preview["pages"][1]["title"], "本周现场进展");
    assert_eq!(updated.preview["pages"][4]["title"], "现场复核");
    assert!(
        updated
            .batch
            .unwrap()
            .checklist
            .iter()
            .any(|x| x.contains("现场照片"))
    );
    let mut fresh = req("weekly");
    fresh.skill_id = old.skill_id;
    fresh.options = weekly_options();
    let new = create(&root, &rt, fresh, sample(&rt, "C")).unwrap();
    assert_eq!(new.skill.as_ref(), Some(&active));
    assert_eq!(new.preview["pages"][4]["title"], "纠偏安排");
    assert!(
        new.batch
            .unwrap()
            .checklist
            .iter()
            .any(|x| x.contains("纠偏措施"))
    );
}

#[test]
fn checklist_confirmation_is_archived_and_invalidated_when_the_draft_changes() {
    let (_dir, root, rt) = demo();
    let mut request = req("weekly");
    request.skill_id = skill_runtime::smoke_personal(&root).unwrap().skill_id;
    request.options = weekly_options();
    let v1 = create(&root, &rt, request, sample(&rt, "C")).unwrap();
    let id = &v1.head.id;
    let checked = workflow::acknowledge(&root, id, v1.head.generation).unwrap();
    assert!(!workflow::pending(&checked));
    assert!(workflow::acknowledge(&root, id, checked.head.generation).is_err());
    let save = prepare(
        &root,
        id,
        checked.head.generation,
        &checked.sha256,
        root.join("artifacts/旧版.pptx"),
    )
    .unwrap();
    let mut next = checked.options.clone();
    next.page_titles[4] = "现场负责人意见".into();
    let v2 = revise(
        &root,
        &rt,
        id,
        checked.head.generation,
        "",
        next,
        None,
        None,
    )
    .unwrap();
    assert_eq!(v2.preview["pages"][4]["title"], "现场负责人意见");
    assert!(workflow::pending(&v2));
    assert_eq!(v2.head.revision, 2);
    assert!(confirm(&root, &save.id).is_err());
    assert!(workflow::acknowledge(&root, id, v1.head.generation).is_err());
    let old = snapshot(&open(&root).unwrap(), id, 1).unwrap();
    assert!(!workflow::pending(&old));
    assert!(old.batch.as_ref().unwrap().confirmed);
    assert!(!old.can_finalize);
    assert_eq!(old.sha256, v1.sha256);
    assert_ne!(
        old.batch.as_ref().unwrap().digest,
        v2.batch.as_ref().unwrap().digest
    );
}

mod egress;
mod inspection;
mod live_model;
#[path = "../../library/managed_tests.rs"]
mod managed_library;
mod offline;
mod outage;
mod preference;
mod preflight;
mod preview;
mod progress;
mod project;
mod selection;

#[allow(clippy::too_many_arguments)]
fn revise(
    root: &Path,
    rt: &Runtime,
    id: &str,
    generation: u64,
    skill_id: &str,
    options: OfficeOptions,
    inputs: Option<Vec<Source>>,
    model_port: Option<u16>,
) -> Result<Job, String> {
    let original = load(&open(root)?, id)?.job.skill;
    let selected = if skill_id.is_empty() || original.is_some_and(|s| s.skill_id == skill_id) {
        None
    } else {
        Some(skill_runtime::resolve(root, skill_id)?)
    };
    let files = match inputs {
        None => vec![],
        Some(items) => files::issue(
            root,
            &session::scope(root)?,
            items.into_iter().map(|s| s.path).collect(),
        )?
        .into_iter()
        .map(|f| f.id)
        .collect(),
    };
    revise_request(
        root,
        rt,
        RevisionRequest {
            id: id.into(),
            generation,
            skill_id: skill_id.into(),
            skill_pin: selected.as_ref().map(|s| {
                if s.activation_id.is_empty() {
                    s.digest.clone()
                } else {
                    s.activation_id.clone()
                }
            }),
            skill_digest: selected.map(|s| s.digest),
            files,
            options,
            model_port,
        },
    )
}
