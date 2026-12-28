use super::*;

fn approval(root: &Path, rt: &Runtime) -> (Job, Ticket, PathBuf) {
    let job = create(root, rt, req("minutes"), sample(rt, "D")).unwrap();
    let path = root.join("artifacts/待发布.docx");
    let ticket = prepare(
        root,
        &job.head.id,
        job.head.generation,
        &job.sha256,
        path.clone(),
    )
    .unwrap();
    (job, ticket, path)
}

#[test]
fn ac28b_failed_write_and_failure_event_are_committed_together() {
    let (_dir, root, rt) = demo();
    let (job, ticket, path) = approval(&root, &rt);
    let db = open(&root).unwrap();
    db.conn
        .execute_batch(
            "CREATE TRIGGER refuse_failure_event BEFORE INSERT ON events
        WHEN NEW.type='publish.failed' BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        )
        .unwrap();
    let result = confirm_with_writer(&root, &ticket.id, |_, _| Err("试验写入失败".into()));
    assert!(result.is_err());
    drop(db);
    let db = open(&root).unwrap();
    let original = load(&db, &job.head.id).unwrap().job;
    assert_eq!(original.head.status, "publishing");
    assert_eq!(original.receipt.unwrap().request_id, ticket.id);
    let intent = db.get_intent(&ticket.id).unwrap().unwrap();
    assert_eq!(
        intent.status, "pending",
        "事件未入库时不能把另存意图单独改成失败"
    );
    assert!(intent.receipt_id.is_none());
    assert!(!original.can_finalize && !path.exists());
    assert!(confirm(&root, &ticket.id).is_err());
    assert!(check_publication(&root, &job.head.id).is_err());
    assert!(!path.exists());
}

#[test]
fn ac28b_missing_output_after_write_error_needs_new_approval() {
    let (_dir, root, rt) = demo();
    let (job, ticket, path) = approval(&root, &rt);
    let failed = confirm_with_writer(&root, &ticket.id, |_, _| Err("无剩余空间".into())).unwrap();
    assert_eq!(failed.head.status, "review");
    assert!(failed.can_finalize && failed.receipt.is_none() && !path.exists());
    let db = open(&root).unwrap();
    let intent = db.get_intent(&ticket.id).unwrap().unwrap();
    assert_eq!(intent.status, "failed");
    assert!(intent.receipt_id.is_none());
    let events = db.list_events(&job.head.id).unwrap();
    let fact: Value = serde_json::from_str(&events.last().unwrap().payload).unwrap();
    assert_eq!(fact["publication"], json!([ticket.id, ""]));
    assert_eq!(
        events.iter().filter(|e| e.kind == "publish.failed").count(),
        1
    );
    assert!(confirm(&root, &ticket.id).is_err());
    let next = prepare(
        &root,
        &job.head.id,
        failed.head.generation,
        &failed.sha256,
        path.clone(),
    )
    .unwrap();
    assert_ne!(ticket.id, next.id);
    let saved = confirm(&root, &next.id).unwrap();
    assert_eq!(saved.head.status, "done");
    assert_eq!(saved.receipt.unwrap().request_id, next.id);
    assert_eq!(db.get_intent(&ticket.id).unwrap().unwrap().status, "failed");
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn ac21b_ambiguous_result_checks_only_the_written_file_and_never_requeues() {
    let (_dir, root, rt) = demo();
    let (job, ticket, path) = approval(&root, &rt);
    let result = confirm_with_writer(&root, &ticket.id, |target, bytes| {
        crate::publish::write_new_verified(target, bytes)?;
        Err("写入后应答丢失".into())
    });
    assert!(matches!(result,Err(ref why) if why.contains("待核对")));
    let db = open(&root).unwrap();
    assert_eq!(
        db.get_intent(&ticket.id).unwrap().unwrap().status,
        "pending"
    );
    let stamp = path.metadata().unwrap().modified().unwrap();
    assert!(confirm(&root, &ticket.id).is_err());
    for _ in 0..2 {
        let proof = check_publication(&root, &job.head.id)
            .unwrap()
            .receipt
            .unwrap();
        assert_eq!(proof.request_id, ticket.id);
        assert_eq!(proof.sha256, job.sha256);
        assert!(!proof.receipt_id.is_empty());
    }
    assert_eq!(path.metadata().unwrap().modified().unwrap(), stamp);
    assert_eq!(db.list_intents(Some(&job.head.id)).unwrap().len(), 1);
    assert_eq!(
        db.list_events(&job.head.id)
            .unwrap()
            .iter()
            .filter(|e| e.kind == "publish.done")
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn new_pending_write_does_not_report_error_from_an_earlier_attempt() {
    let (_dir, root, rt) = demo();
    let (job, first, path) = approval(&root, &rt);
    let failed = confirm_with_writer(&root, &first.id, |_, _| Err("试验磁盘已满".into())).unwrap();
    assert_eq!(failed.error, "试验磁盘已满");
    let next = prepare(
        &root,
        &job.head.id,
        failed.head.generation,
        &failed.sha256,
        path.clone(),
    )
    .unwrap();
    let result = confirm_with_writer(&root, &next.id, |target, bytes| {
        crate::publish::write_new_verified(target, bytes)?;
        Err("尚未取得写入结果".into())
    });
    assert!(result.is_err());
    let db = open(&root).unwrap();
    let pending = load(&db, &job.head.id).unwrap().job;
    assert_eq!(pending.head.status, "publishing");
    assert!(pending.error.is_empty(), "新申请仍显示上一笔写入失败的原因");
    assert_eq!(pending.receipt.unwrap().request_id, next.id);
    assert_eq!(db.get_intent(&first.id).unwrap().unwrap().status, "failed");
    assert_eq!(db.get_intent(&next.id).unwrap().unwrap().status, "pending");
    let final_state = check_publication(&root, &job.head.id).unwrap();
    assert_eq!(final_state.head.status, "done");
    assert_eq!(final_state.receipt.unwrap().request_id, next.id);
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}
