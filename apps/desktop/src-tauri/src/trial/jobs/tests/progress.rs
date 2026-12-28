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
