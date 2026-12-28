//! 由 scripts/verify-egress.mjs 启动独立的回环观察器。只有合成材料进入临时工作区。
use super::*;
use crate::trial::transport;

// 使用独立端口同步实际收包和取消，无固定等待，也不向模型发送测试控制字段。
fn signal(name: &str) -> u16 {
    let control = std::env::var("RH_EGRESS_CONTROL")
        .expect("必须先运行 node scripts/verify-egress.mjs，缺少观察器不能通过")
        .parse::<u16>()
        .unwrap();
    let reply = transport::request(control, &format!("/v1/test/{name}"), None, None, 12, || {
        false
    })
    .expect("回环观察器未跑齐前序断言或已停止");
    assert_eq!(reply["ok"], true);
    u16::try_from(reply["port"].as_u64().unwrap()).unwrap()
}

fn review_at(root: &Path, job: &Job, port: u16) -> Result<Job, String> {
    review_model(
        root,
        &job.head.id,
        job.head.generation,
        &job.sha256,
        Some(port),
    )
}

fn marked_files(root: &Path, rt: &Runtime, sample_id: &str) -> Vec<Source> {
    sample(rt, sample_id)
        .into_iter()
        .map(|source| {
            let path = root
                .join("tmp")
                .join(format!("RH_PRIV_path_{}", source.info.name));
            let mut data = source.read().unwrap();
            if sample_id == "D" {
                data = String::from_utf8(data)
                    .unwrap()
                    .replace("门窗", "门窗RH_PRIV_notes")
                    .into_bytes();
            } else if sample_id == "A" {
                data = String::from_utf8(data)
                    .unwrap()
                    .replace("云栖庭院", "RH_PRIV_store")
                    .into_bytes();
            }
            std::fs::write(&path, data).unwrap();
            Source::open(path).unwrap()
        })
        .collect()
}

fn approved_rounds(root: &Path, rt: &Runtime) {
    for (kind, id, fields) in [
        ("minutes", "D", json!({"action_count":2})),
        ("recon", "A", json!({"diff_cents":-8000})),
        ("weekly", "C", json!({"actual_pct":74,"plan_pct":79})),
    ] {
        let port = signal(kind);
        let mut request = req(kind);
        request.title = "复核试用 RH_PRIV_task".into();
        request.model_port = Some(port);
        request.skill_id.clear();
        if kind == "weekly" {
            // 使技能正文、工具声明和结果确实出现在本地链路，检查第二轮并未拼入模型上下文。
            let manifest =
                include_str!("../../../../../../../samples/trial-skills/weekly-v1/SKILL.md")
                    .replace("name: 项目周报", "name: RH_PRIV_skill")
                    .replace("这是合成技能", "RH_PRIV_body")
                    .replace("现场复核", "RH_PRIV_slide")
                    .replace("逐项核对现场照片与本期施工分项。", "RH_PRIV_check");
            assert!(manifest.contains("RH_PRIV_body"));
            let skill = skill_runtime::smoke_import(root, manifest.as_bytes()).unwrap();
            request.skill_id = skill.skill_id;
            request.options = weekly_options();
            request.options.next_week = "RH_PRIV_notes".into();
        } else if kind == "minutes" {
            request.options.title = "RH_PRIV_title".into();
        }
        request.options.project = "RH_PRIV_project".into();
        let j = create(root, rt, request, marked_files(root, rt, id)).unwrap();
        assert_eq!(j.head.status, "review");
        assert!(j.can_finalize && j.approved_fields.as_ref() == Some(&fields));
        assert_eq!(j.skill.as_ref().unwrap().kind, kind);
        assert!(
            j.head
                .files
                .iter()
                .all(|f| f.name.starts_with("RH_PRIV_path"))
        );
        assert!(j.preview.to_string().contains(match kind {
            "minutes" => "RH_PRIV_notes",
            "recon" => "RH_PRIV_store",
            _ => "RH_PRIV_slide",
        }));
        if kind == "weekly" {
            assert_eq!(j.head.skill_name, "RH_PRIV_skill");
            assert_eq!(j.preview["pages"][4]["title"], "RH_PRIV_slide");
            assert!(
                j.batch
                    .as_ref()
                    .unwrap()
                    .checklist
                    .iter()
                    .any(|c| c == "RH_PRIV_check")
            );
        }
        let reviewed = review_at(root, &j, port).unwrap();
        let receipt = reviewed.inference.as_ref().unwrap();
        assert_eq!(receipt.fields, fields);
        assert_eq!(receipt.output, "确认本机测试响应");
        assert_eq!(receipt.tokens, Some(9));
        assert_eq!(receipt.status, "settled");
        assert_eq!(j.sha256, reviewed.sha256);
        assert!(review_at(root, &reviewed, port).is_err());
        assert!(review_at(root, &j, port).is_err());
    }
}

fn blocked_before_network(root: &Path, rt: &Runtime) {
    let port = signal("blocked");
    let files = marked_files(root, rt, "A");
    let path = files[0].path.clone();
    let changed = create(root, rt, req("recon"), files).unwrap();
    assert!(changed.can_finalize);
    std::fs::write(path, "替换后的合成收款资料").unwrap();
    assert!(review_at(root, &changed, port).is_err());
    assert!(
        load(&open(root).unwrap(), &changed.head.id)
            .unwrap()
            .job
            .inference
            .is_none()
    );
    super::preflight::bad_materials(Some(port));
    super::preflight::skill_only_column(port);
    let b = create(root, rt, req("recon"), sample(rt, "B")).unwrap();
    assert!(b.approved_fields.is_none() && !b.can_finalize);
    assert!(review_at(root, &b, port).is_err());
    let j = create(root, rt, req("minutes"), sample(rt, "D")).unwrap();
    assert!(review_model(root, &j.head.id, j.head.generation, "old", Some(port)).is_err());
    let store = open(root).unwrap();
    let mut r = load(&store, &j.head.id).unwrap();
    // 模拟本机历史摘要与实际归档内容不符。对外字段必须从现场重新计算。
    r.job.approved_fields = Some(json!({"action_count":"RH_PRIV_summary"}));
    store
        .conn
        .execute(
            "UPDATE office_jobs SET data=?1 WHERE task_id=?2",
            params![encoded(&r).unwrap(), &j.head.id],
        )
        .unwrap();
    assert!(review_at(root, &j, port).is_err());
    assert!(load(&store, &j.head.id).unwrap().job.inference.is_none());
}

fn invalid_responses(root: &Path, rt: &Runtime) {
    for phase in ["length", "extra_field", "tool_call", "redirect", "partial"] {
        let mut request = req("minutes");
        request.model_port = Some(signal(phase));
        let job = create(root, rt, request.clone(), sample(rt, "D")).unwrap();
        assert_eq!(job.head.status, "failed");
        assert!(job.head.revision == 0 && job.sha256.is_empty() && job.preview.is_null());
        assert!(!job.error.is_empty() && !job.error.contains("RH_PRIV_"));
        let again = create(root, rt, request, sample(rt, "D")).unwrap();
        assert_eq!(again.head.generation, job.head.generation);
    }
    let port = signal("denied");
    let j = create(root, rt, req("minutes"), sample(rt, "D")).unwrap();
    let denied = review_at(root, &j, port).unwrap();
    let i = denied.inference.as_ref().unwrap();
    assert_eq!(i.status, "failed");
    assert!(i.output.is_empty() && !i.error.contains("RH_PRIV_"));
    assert!(denied.can_finalize && denied.sha256 == j.sha256);
    assert!(review_at(root, &j, port).is_err());
    let retry = review_at(root, &denied, signal("explicit_retry")).unwrap();
    let rr = retry.inference.as_ref().unwrap();
    assert_ne!(rr.request_id, i.request_id);
    assert_eq!(rr.status, "settled");
    assert_eq!(rr.fields, json!({"action_count":2}));
}

fn cancel_while_waiting(root: &Path, rt: &Runtime) {
    let mut request = req("minutes");
    request.model_port = Some(signal("cancel_plan"));
    let id = request.id.clone();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| create(root, rt, request, sample(rt, "D")));
        signal("held");
        let before = load(&open(root).unwrap(), &id).unwrap().job;
        assert_eq!(before.head.status, "preparing");
        let planning = serde_json::to_value(&before.head).unwrap();
        assert_eq!(planning["progress"]["phase"], "planning");
        assert_eq!(planning["progress"]["completed"], 0);
        assert_eq!(planning["progress"]["total"], 3);
        let stopped = act(root, &id, before.head.generation, "cancel").unwrap();
        signal("release");
        assert_eq!(worker.join().unwrap().unwrap().head.status, "cancelled");
        let after = load(&open(root).unwrap(), &id).unwrap().job;
        assert_eq!(after.head.generation, stopped.head.generation);
        assert!(after.head.revision == 0 && !after.can_finalize);
    });
    let port = signal("cancel_review");
    let j = create(root, rt, req("minutes"), sample(rt, "D")).unwrap();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| review_at(root, &j, port));
        signal("held");
        let before = load(&open(root).unwrap(), &j.head.id).unwrap().job;
        assert_eq!(before.inference.as_ref().unwrap().status, "pending");
        let review = read_view(root, &j.head.id, None).unwrap();
        let waiting = serde_json::to_value(&review.head).unwrap();
        assert_eq!(waiting["progress"]["phase"], "inference");
        let list_row = list(&open(root).unwrap())
            .unwrap()
            .into_iter()
            .find(|h| h.id == j.head.id)
            .unwrap();
        assert_eq!(serde_json::to_value(list_row).unwrap(), waiting);
        let stopped = act(root, &j.head.id, before.head.generation, "check_model").unwrap();
        signal("release");
        assert!(worker.join().unwrap().is_err());
        let after = load(&open(root).unwrap(), &j.head.id).unwrap().job;
        let receipt = after.inference.unwrap();
        assert_eq!(receipt.status, "cancelled");
        assert!(receipt.output.is_empty());
        assert_eq!(after.head.generation, stopped.head.generation);
        assert_eq!(after.sha256, j.sha256);
    });
}

#[test]
#[ignore = "需要由 scripts/verify-egress.mjs 启动本机一次性观察器"]
fn egress_roundtrip() {
    let (_dir, root, rt) = demo();
    approved_rounds(&root, &rt);
    blocked_before_network(&root, &rt);
    invalid_responses(&root, &rt);
    cancel_while_waiting(&root, &rt);
    let port = signal("stop");
    let mut request = req("minutes");
    request.model_port = Some(port);
    let offline = create(&root, &rt, request, sample(&rt, "D")).unwrap();
    assert!(offline.head.status == "failed" && offline.error.contains("无法连接"));
    let local = create(&root, &rt, req("minutes"), sample(&rt, "D")).unwrap();
    let after = review_at(&root, &local, port).unwrap();
    assert!(after.can_finalize && after.sha256 == local.sha256);
    assert_eq!(after.inference.unwrap().status, "failed");
    let store = open(&root).unwrap();
    let jobs = list(&store).unwrap();
    // 新增的第 16 个任务在原表被替换后禁止复核。观察器收到的请求仍为 15 个。
    assert_eq!(jobs.len(), 16);
    for h in jobs {
        let events = store.list_events(&h.id).unwrap();
        assert!(!events.is_empty());
        assert!(events.iter().all(|e| !e.payload.contains("RH_PRIV_")));
    }
    assert_eq!(
        std::fs::read_dir(root.join("artifacts")).unwrap().count(),
        0
    );
    signal("finished");
    println!("RH_EGRESS_ASSERTIONS_DONE");
}
