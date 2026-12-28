//! 企业上游中断与本地对账表交付分别复验。仅在一次性、合成试用企业运行。
use super::*;

fn admin_call(route: &str, data: Value) -> Value {
    let port = std::env::var("RH_TEST_PORT").unwrap().parse().unwrap();
    let admin = std::env::var("RH_TEST_ADMIN").unwrap();
    crate::trial::transport::request(
        port,
        &format!("/v1/admin/{route}"),
        Some(&admin),
        Some(&data),
        6,
        || false,
    )
    .unwrap()
}

fn paired_recon(local: PathBuf, rt: &Runtime) -> (PathBuf, Job) {
    let port: u16 = std::env::var("RH_TEST_PORT").unwrap().parse().unwrap();
    admin_call(
        "members",
        json!({"tenant_id":"trial","subject":"finance","device_id":"qa-office","department":"合成验收","role":"财务"}),
    );
    let mut pair = admin_call(
        "pair",
        json!({"tenant_id":"trial","subject":"finance","device_id":"qa-office"}),
    );
    pair.as_object_mut().unwrap().remove("expires_at");
    pair["port"] = json!(port);
    let identity = session::pair(&local, serde_json::from_value(pair).unwrap()).unwrap();
    assert_eq!(identity.role, "财务");
    let root = session::active_root(local).unwrap();
    let skill = skill_runtime::smoke_enterprise(&root, "s-recon").unwrap();
    let mut new = req("recon");
    new.skill_id = skill.skill_id;
    new.skill_digest = Some(skill.digest);
    new.skill_pin = Some(skill.activation_id);
    let draft = create(&root, rt, new, sample(rt, "A")).unwrap();
    assert_eq!(draft.preview["net_difference_cents"], -8000);
    assert!(draft.can_finalize);
    (root, draft)
}

#[test]
#[ignore = "由 scripts/verify-managed.mjs --declined 启动合成企业，核准请求数与零上游调用"]
fn ac30b_managed_declined_draft_can_continue_after_a_verified_zero_receipt() {
    let (_temp, local, rt) = demo();
    let (root, draft) = paired_recon(local, &rt);
    let reason = std::env::var("RH_TEST_DECLINE").unwrap();
    if reason == "frozen" {
        admin_call("budget-db-status", json!({"online":false}));
    }
    if reason == "quota" {
        admin_call("quota", json!({"quota_cents":0}));
    }
    let id = &draft.head.id;
    let reviewed = review_model(&root, id, draft.head.generation, &draft.sha256, None).unwrap();
    let i = reviewed.inference.as_ref().unwrap();
    assert_eq!(i.status, "failed");
    assert_eq!(i.cost_cents, Some(0));
    assert!(i.error.contains("未受理") && i.output.is_empty() && i.tokens.is_none());
    assert_eq!(reviewed.sha256, draft.sha256);
    assert!(
        serde_json::to_value(&reviewed.head)
            .unwrap()
            .get("fee_pending")
            .is_none()
    );
    let proof = session::query(&root, &i.request_id).unwrap();
    assert_eq!(proof["status"], "not_accepted");
    assert_eq!(proof["reason"], reason);
    let db = open(&root).unwrap();
    let mut record = load(&db, id).unwrap();
    assert!(!record.locked());
    assert!(act(&root, id, reviewed.head.generation, "check_model").is_err());
    // 模拟只持久化了模型意图，未能保存返回值。查无记录时保持锁定。
    let pending = record.job.inference.as_mut().unwrap();
    pending.status = "needs_review".into();
    pending.cost_cents = None;
    pending.error.clear();
    pending.request_id = "unknown-request".into();
    persist(
        &db,
        &mut record,
        "review",
        "model.intent",
        "合成缺失记录",
        None,
    )
    .unwrap();
    assert!(act(&root, id, record.job.head.generation, "check_model").is_err());
    assert!(load(&db, id).unwrap().locked());
    record.job.inference.as_mut().unwrap().request_id = i.request_id.clone();
    persist(
        &db,
        &mut record,
        "review",
        "model.intent",
        "合成断线恢复",
        None,
    )
    .unwrap();
    let checked = act(&root, id, record.job.head.generation, "check_model").unwrap();
    assert_eq!(checked.inference.as_ref().unwrap().status, "failed");
    assert_eq!(checked.inference.as_ref().unwrap().cost_cents, Some(0));
    assert!(!load(&db, id).unwrap().locked());
    let revised = revise(
        &root,
        &rt,
        id,
        checked.head.generation,
        "",
        Default::default(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(revised.head.revision, 2);
    assert!(revised.inference.is_none());
    assert_eq!(revised.preview["net_difference_cents"], -8000);
    session::sign_out().unwrap();
    println!(
        "AC30B_DECLINE reason={reason} cost=0 reserved=0 query_recovered=true unknown_locked=true revised=true"
    );
}

#[test]
#[ignore = "由 scripts/verify-managed.mjs --outage 开启隔离企业服务和失败的合成上游"]
fn ac30b_managed_outage_exports_once_without_replaying_the_model_request() {
    let (_temp, local, rt) = demo();
    let (root, draft) = paired_recon(local, &rt);
    let id = draft.head.id.clone();
    let sha = &draft.sha256;
    let failed = review_model(&root, &id, draft.head.generation, sha, None).unwrap();
    let inference = failed.inference.as_ref().unwrap();
    assert_eq!(inference.status, "needs_review");
    assert!(inference.output.is_empty() && inference.cost_cents.is_none());
    assert_eq!(inference.fields, json!({"diff_cents":-8000}));
    let ledger = session::query(&root, &inference.request_id).unwrap();
    assert_eq!(ledger["status"], "needs_review");
    assert_eq!(ledger["reserved_cents"], 100);
    let reopened = read_view(&root, &id, None).unwrap();
    let generation = reopened.head.generation;
    assert_eq!(reopened.sha256, *sha);
    assert!(review_model(&root, &id, generation, sha, None).is_err());
    assert!(
        revise(
            &root,
            &rt,
            &id,
            generation,
            "",
            Default::default(),
            None,
            None
        )
        .is_err()
    );
    assert!(act(&root, &id, generation, "cancel").is_err());
    let dest = root.join("artifacts/对账单.xlsx");
    let checked = if workflow::pending(&reopened) {
        assert!(prepare(&root, &id, generation, sha, dest.clone()).is_err());
        act(&root, &id, generation, "acknowledge").unwrap()
    } else {
        reopened
    };
    let ticket = prepare(&root, &id, checked.head.generation, sha, dest.clone()).unwrap();
    assert!(!dest.exists());
    let published = confirm(&root, &ticket.id).unwrap();
    assert!(confirm(&root, &ticket.id).is_err());
    assert_eq!(published.head.status, "done");
    assert_eq!(
        serde_json::to_value(&published.head).unwrap()["fee_pending"],
        true
    );
    let receipt = published.receipt.as_ref().unwrap();
    assert!(!receipt.receipt_id.is_empty());
    assert_eq!(receipt.sha256, *sha);
    assert_eq!(sha256_hex(&std::fs::read(&dest).unwrap()), *sha);
    let unresolved = published.head.generation;
    assert!(
        prepare(
            &root,
            &id,
            unresolved,
            sha,
            dest.with_file_name("其他.xlsx")
        )
        .is_err()
    );
    assert!(act(&root, &id, unresolved, "check_model").is_err());
    let settled = admin_call(
        "resolve",
        json!({"request_id":inference.request_id,"payload_digest":ledger["payload_digest"],
        "settled_cents":0,"evidence_id":"synthetic-outage-review"}),
    );
    assert_eq!(settled["status"], "settled");
    let refreshed = act(&root, &id, unresolved, "check_model").unwrap();
    assert_eq!(refreshed.head.status, "done");
    assert!(
        serde_json::to_value(&refreshed.head)
            .unwrap()
            .get("fee_pending")
            .is_none()
    );
    let resolved = refreshed.inference.unwrap();
    assert_eq!(resolved.request_id, inference.request_id);
    assert_eq!(resolved.status, "settled");
    assert!(resolved.output.is_empty() && resolved.error.contains("未取回"));
    assert_eq!(resolved.cost_cents, Some(0));
    let reread = check_publication(&root, &id).unwrap();
    assert_eq!(reread.receipt.unwrap().receipt_id, receipt.receipt_id);
    assert_eq!(reread.sha256, *sha);
    assert_eq!(
        std::fs::read_dir(root.join("artifacts")).unwrap().count(),
        1
    );
    assert!(act(&root, &id, refreshed.head.generation, "check_model").is_err());
    session::sign_out().unwrap();
    println!(
        "AC30B_OFFICE net_cents=-8000 outputs=1 held_units=100 settled_units=0 same_receipt=true"
    );
}

#[test]
fn ac30b_only_a_finished_attempt_with_matching_summary_can_release_the_local_file() {
    let (_temp, root, rt) = demo();
    let job = create(&root, &rt, req("recon"), sample(&rt, "A")).unwrap();
    let mut r = load(&open(&root).unwrap(), &job.head.id).unwrap();
    let valid = Inference {
        route: "enterprise".into(),
        status: "needs_review".into(),
        model: "intranet-qwen".into(),
        request_id: "review-test".into(),
        revision: job.head.revision,
        fields: job.approved_fields.clone().unwrap(),
        cost_cents: None,
        tokens: None,
        output: String::new(),
        error: "missing".into(),
    };
    for invalid in [
        Inference {
            status: "pending".into(),
            ..valid.clone()
        },
        Inference {
            revision: 2,
            ..valid.clone()
        },
        Inference {
            route: "local".into(),
            ..valid.clone()
        },
        Inference {
            fields: json!({"diff_cents":888}),
            ..valid.clone()
        },
        Inference {
            request_id: String::new(),
            ..valid.clone()
        },
        Inference {
            output: "未确认的建议".into(),
            ..valid.clone()
        },
        Inference {
            cost_cents: Some(5),
            ..valid.clone()
        },
    ] {
        r.job.inference = Some(invalid);
        assert!(review(&r, job.head.generation, &job.sha256).is_err());
    }
    r.job.inference = Some(valid);
    assert!(r.locked());
    assert!(review(&r, job.head.generation, &job.sha256).is_ok());
    r.job.can_finalize = false;
    assert!(review(&r, job.head.generation, &job.sha256).is_err());
}
