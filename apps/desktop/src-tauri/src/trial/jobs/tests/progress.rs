//! 通过第二条数据库连接读任务，不依赖动画计时或模拟完成百分比。
use super::*;

fn summary(root: &Path, id: &str) -> Value {
    let store = open(root).unwrap();
    let head = list(&store)
        .unwrap()
        .into_iter()
        .find(|h| h.id == id)
        .unwrap();
    let row = serde_json::to_value(&head).unwrap();
    let actual = serde_json::to_value(read_view(root, id, None).unwrap().head).unwrap();
    assert_eq!(row, actual);
    row
}

#[test]
fn ac07a_events_show_committed_steps_and_distinct_jobs_even_after_cancel() {
    let (_temp, root, rt) = demo();
    let store = open(&root).unwrap();
    let mut job = Job::default();
    let id = random_token("progress").unwrap();
    job.head.id = id.clone();
    job.head.created_at = now();
    job.head.title = "核对现场记录".into();
    job.skill = Some(skill_runtime::resolve(&root, "builtin-minutes").unwrap());
    let sources = sample(&rt, "D");
    job.head.files = sources.iter().map(|s| s.info.clone()).collect();
    let mut r = Record {
        job,
        sources,
        request_hash: "isolated".into(),
        denied_inputs: vec![],
    };
    let _processing = preparation::Preparing::begin(&store, &mut r.job.head).unwrap();
    persist(&store, &mut r, "preparing", "draft.started", "开始", None).unwrap();
    let start = summary(&root, &id);
    assert_eq!(start["progress"]["phase"], "checking");
    assert_eq!(start["progress"]["total"], 0);
    let first = r.job.head.generation;
    let mut observed = 0;
    let mut other_id = String::new();
    let result = workflow::execute_checked(&root, "local", &rt, &store, &mut r, None, |n| {
        let row = summary(&root, &id);
        let batch = serde_json::to_value(load(&store, &id)?.job.batch).unwrap();
        let actions = batch["actions"].as_array().unwrap();
        assert_eq!(row["progress"]["total"], actions.len());
        assert_eq!(row["progress"]["completed"], n);
        assert_eq!(row["progress"]["label"], actions[n]);
        assert_eq!(row["status"], "preparing");
        observed += 1;
        if n == 1 {
            let other = create(&root, &rt, req("recon"), sample(&rt, "A"))?;
            other_id = other.head.id;
            let ready = summary(&root, &other_id);
            assert_eq!(ready["status"], "review");
            assert!(ready.get("progress").is_none());
            assert_eq!(summary(&root, &id), row);
        } else {
            assert_eq!(row["progress"]["phase"], "verifying");
            let stopped = act(&root, &id, first, "cancel")?;
            assert_eq!(stopped.head.status, "cancelled");
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(observed, 2);
    let stopped = summary(&root, &id);
    assert_eq!(stopped["status"], "cancelled");
    assert!(stopped.get("progress").is_none());
    assert_eq!(summary(&root, &other_id)["status"], "review");
    assert_eq!(list(&store).unwrap().len(), 2);
    assert!(
        std::fs::read_dir(root.join("artifacts"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn ac07b_older_summary_and_unsettled_review_are_not_live_work() {
    let (_temp, root, rt) = demo();
    let job = create(&root, &rt, req("recon"), sample(&rt, "A")).unwrap();
    let id = &job.head.id;
    let store = open(&root).unwrap();
    let legacy = serde_json::to_value(&job.head).unwrap();
    assert!(legacy.get("progress").is_none());
    let mut r = load(&store, id).unwrap();
    r.job.inference = Some(Inference {
        request_id: "unsettled".into(),
        route: "enterprise".into(),
        model: "test".into(),
        status: "pending".into(),
        fields: json!({}),
        output: String::new(),
        error: String::new(),
        tokens: None,
        cost_cents: None,
        revision: 1,
    });
    persist(
        &store,
        &mut r,
        "review",
        "model.intent",
        "保留原始请求号",
        None,
    )
    .unwrap();
    let reopened = summary(&root, id);
    assert_eq!(reopened["status"], "review");
    assert!(reopened.get("progress").is_none());
    assert!(load(&store, id).unwrap().locked());
}

#[test]
fn ac07b_dropped_planning_owner_is_interrupted_without_replay_or_event_rewrite() {
    let (_temp, root, rt) = demo();
    let mut request = req("minutes");
    let id = request.id.clone();
    request.files.clear();
    let initial = create(&root, &rt, request, vec![]).unwrap();
    let store = open(&root).unwrap();
    let mut r = load(&store, &id).unwrap();
    r.sources = sample(&rt, "D");
    r.job.head.files = r.sources.iter().map(|s| s.info.clone()).collect();
    persist(&store, &mut r, "preparing", "draft.started", "开始", None).unwrap();
    r.job.batch = Some(workflow::Batch {
        started: r.job.head.generation,
        actions: vec!["读取记录".into(), "生成文档".into()],
        ..Default::default()
    });
    persist(
        &store,
        &mut r,
        "preparing",
        "model.planning",
        "等待模型",
        None,
    )
    .unwrap();
    assert_eq!(initial.head.status, "awaiting");
    assert_eq!(r.job.head.status, "preparing");
    let events = store.list_events(&id).unwrap().len();
    let before = encoded(&r).unwrap();
    drop(store);
    for _ in 0..2 {
        let display = summary(&root, &id);
        assert_eq!(display["status"], "interrupted");
        assert!(display.get("progress").is_none());
        let view = read_view(&root, &id, None).unwrap();
        assert!(view.error.contains("上次生成中断"));
        assert_eq!(view.head.files.len(), 1);
        assert_eq!(view.steps.len(), r.job.steps.len());
        let store = open(&root).unwrap();
        assert_eq!(store.list_events(&id).unwrap().len(), events);
        assert_eq!(encoded(&load(&store, &id).unwrap()).unwrap(), before);
    }
    let next = revise(
        &root,
        &rt,
        &id,
        r.job.head.generation,
        "builtin-minutes",
        Default::default(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(next.head.status, "review");
    assert_eq!(next.head.revision, 1);
    assert!(next.planning.is_none() && next.inference.is_none() && next.receipt.is_none());
}

#[test]
fn ac07b_second_process_recognizes_only_live_draft_owner_even_after_crash() {
    use std::{
        fs,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    const CHILD: &str = "RH_TEST_OFFICE_PREPARATION_CHILD";
    if let Some(id) = std::env::var_os(CHILD) {
        let root = crate::paths::ensure_data_layout(&std::env::current_dir().unwrap()).unwrap();
        let store = open(&root).unwrap();
        let mut r = load(&store, id.to_str().unwrap()).unwrap();
        let _guard = preparation::Preparing::begin(&store, &mut r.job.head).unwrap();
        persist(
            &store,
            &mut r,
            "preparing",
            "draft.started",
            "检查材料",
            None,
        )
        .unwrap();
        r.job.batch = Some(workflow::Batch {
            started: r.job.head.generation,
            actions: vec!["读取".into()],
            ..Default::default()
        });
        persist(
            &store,
            &mut r,
            "preparing",
            "model.planning",
            "等待模型",
            None,
        )
        .unwrap();
        fs::write("ready", b"").unwrap();
        thread::sleep(Duration::from_secs(45));
        panic!("未在时限内完成中断测试");
    }
    let (dir, root, rt) = demo();
    let initial = create(&root, &rt, req("minutes"), vec![]).unwrap();
    let id = &initial.head.id;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            concat!(
                module_path!(),
                "::ac07b_second_process_recognizes_only_live_draft_owner_even_after_crash"
            )
            .split_once("::")
            .unwrap()
            .1,
        ])
        .current_dir(dir.path())
        .env(CHILD, id)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !dir.path().join("ready").exists() && start.elapsed() < Duration::from_secs(20) {
        assert!(child.try_wait().unwrap().is_none(), "准备进程未能启动");
        thread::sleep(Duration::from_millis(20));
    }
    let during = summary(&root, id);
    let generation = during["generation"].as_u64().unwrap();
    let files = files::issue(&root, "local", rt.sample_files("D").unwrap())
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect::<Vec<_>>();
    let retry = || {
        revise_request(
            &root,
            &rt,
            RevisionRequest {
                id: id.clone(),
                generation,
                skill_id: "builtin-minutes".into(),
                skill_pin: None,
                skill_digest: None,
                options: Default::default(),
                files: files.clone(),
                model_port: None,
            },
        )
    };
    let early = retry();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(during["status"], "preparing");
    assert_eq!(during["progress"]["phase"], "planning");
    assert!(early.unwrap_err().contains("处理中"));
    let after = summary(&root, id);
    assert_eq!(after["status"], "interrupted");
    assert_eq!(after["generation"], generation);
    let resumed = retry().unwrap();
    assert!(resumed.can_finalize);
    assert_eq!(resumed.head.revision, 1);
    assert_eq!(resumed.head.status, "review");
    assert!(resumed.planning.is_none() && resumed.inference.is_none());
    assert!(
        fs::read_dir(root.join("artifacts"))
            .unwrap()
            .next()
            .is_none()
    );
}
