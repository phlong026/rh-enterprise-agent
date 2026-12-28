//! T40 通过本机受限观察器转发真实模型。无端口、无已运行模型时不得假绿。
use super::*;
use crate::trial::transport;
use std::thread;

fn stage(label: &str) -> u16 {
    let port = std::env::var("RH_LOCAL_PROBE_CONTROL")
        .expect("请用 scripts/probe-local-model/run.mjs --mlx 启动")
        .parse()
        .unwrap();
    let reply =
        transport::request(port, &format!("/v1/test/{label}"), None, None, 45, || false).unwrap();
    assert_eq!(reply["ok"], true);
    u16::try_from(reply["port"].as_u64().unwrap()).unwrap()
}

fn plan(root: &Path, rt: &Runtime, kind: &str, example: &str, port: u16) -> Job {
    let mut request = req(kind);
    request.model_port = Some(port);
    request.skill_id.clear();
    if kind == "weekly" {
        request.skill_id = skill_runtime::smoke_personal(root).unwrap().skill_id;
        request.options = weekly_options();
    }
    let j = create(root, rt, request, sample(rt, example)).unwrap();
    assert_eq!(j.head.status, "review");
    assert_eq!(j.skill.as_ref().unwrap().kind, kind);
    assert!(j.can_finalize && j.inference.is_none());
    j
}

fn review(root: &Path, job: &Job, port: u16) -> Result<Job, String> {
    review_model(
        root,
        &job.head.id,
        job.head.generation,
        &job.sha256,
        Some(port),
    )
}

fn check_advice(root: &Path, job: &Job, fields: Value, port: u16) {
    assert_eq!(job.approved_fields.as_ref(), Some(&fields));
    let checked = review(root, job, port).unwrap();
    let answer = checked.inference.as_ref().unwrap();
    assert_eq!(answer.status, "settled");
    assert_eq!(answer.fields, fields);
    assert_eq!(answer.route, "local");
    assert!(answer.tokens.is_some_and(|n| n > 0) && !answer.output.is_empty());
    assert_eq!(checked.sha256, job.sha256);
    assert!(review(root, &checked, port).is_err());
}

fn cancel_plan(root: &Path, rt: &Runtime) {
    let mut request = req("minutes");
    request.model_port = Some(stage("cancel-plan"));
    let id = request.id.clone();
    thread::scope(|scope| {
        let worker = scope.spawn(|| create(root, rt, request, sample(rt, "D")));
        stage("sent");
        let before = load(&open(root).unwrap(), &id).unwrap().job;
        assert_eq!(before.head.status, "preparing");
        let stopped = act(root, &id, before.head.generation, "cancel").unwrap();
        assert_eq!(worker.join().unwrap().unwrap().head.status, "cancelled");
        // 真实上游完成并且观察器确认客户端已断开后，再查任务和草稿库。
        stage("drain");
        let db = open(root).unwrap();
        let after = load(&db, &id).unwrap().job;
        assert_eq!(after.head.generation, stopped.head.generation);
        assert_eq!(after.head.revision, 0);
        assert!(after.sha256.is_empty() && after.preview.is_null() && !after.can_finalize);
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT count(*) FROM office_drafts WHERE task_id=?1",
                    [&id],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    });
}

fn cancel_review(root: &Path, rt: &Runtime) {
    let port = stage("cancel-review");
    let ready = create(root, rt, req("minutes"), sample(rt, "D")).unwrap();
    thread::scope(|scope| {
        let worker = scope.spawn(|| review(root, &ready, port));
        stage("sent");
        let before = load(&open(root).unwrap(), &ready.head.id).unwrap().job;
        assert_eq!(before.inference.as_ref().unwrap().status, "pending");
        let stopped = act(root, &ready.head.id, before.head.generation, "check_model").unwrap();
        assert!(worker.join().unwrap().is_err());
        stage("drain");
        let db = open(root).unwrap();
        let after = load(&db, &ready.head.id).unwrap().job;
        assert_eq!(after.head.generation, stopped.head.generation);
        assert_eq!(after.head.revision, ready.head.revision);
        assert_eq!(after.sha256, ready.sha256);
        let result = after.inference.unwrap();
        assert_eq!(result.status, "cancelled");
        assert!(result.output.is_empty() && result.tokens.is_none());
    });
}

#[test]
#[ignore = "只在已有本机 MLX 服务时使用脚本显式启动"]
fn t40_two_in_flight_cancel_and_outage() {
    let (_tmp, root, rt) = demo();
    let (_other, second, other_rt) = demo();
    let port = stage("start");
    let (minutes, recon) = thread::scope(|scope| {
        let m = scope.spawn(|| plan(&root, &rt, "minutes", "D", port));
        let a = scope.spawn(|| plan(&second, &other_rt, "recon", "A", port));
        (m.join().unwrap(), a.join().unwrap())
    });
    check_advice(&root, &minutes, json!({"action_count":2}), port);
    check_advice(&second, &recon, json!({"diff_cents":-8000}), port);
    let weekly = plan(&root, &rt, "weekly", "C", port);
    check_advice(&root, &weekly, json!({"actual_pct":74,"plan_pct":79}), port);
    cancel_plan(&root, &rt);
    cancel_review(&root, &rt);
    let closed = stage("stop");
    let mut request = req("minutes");
    request.model_port = Some(closed);
    let j = create(&root, &rt, request, sample(&rt, "D")).unwrap();
    assert!(j.head.status == "failed" && j.error.contains("无法连接") && j.head.revision == 0);
    let local = create(&root, &rt, req("minutes"), sample(&rt, "D")).unwrap();
    let after = review(&root, &local, closed).unwrap();
    assert_eq!(local.sha256, after.sha256);
    assert!(after.can_finalize && after.inference.unwrap().status == "failed");
    for workspace in [root, second] {
        let db = open(&workspace).unwrap();
        assert_eq!(
            db.conn
                .query_row("SELECT count(*) FROM recovery_intents", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            std::fs::read_dir(workspace.join("artifacts"))
                .unwrap()
                .count(),
            0
        );
    }
    stage("finish");
    println!("T40_CLIENT_ASSERTIONS_DONE");
}
