use super::*;
use crate::{skill_runtime, store::Store};
use rusqlite::params;

fn put(
    root: &Path,
    store: &Store,
    rt: &Runtime,
    weekly: bool,
    stopped: bool,
) -> Option<jobs::preparation::Preparing> {
    let (kind, sample, status, events) = if weekly {
        let mut events = vec!["draft.started", "model.planning"];
        if stopped {
            events.push("task.cancelled");
        }
        (
            "weekly",
            "C",
            if stopped { "cancelled" } else { "preparing" },
            events,
        )
    } else {
        (
            "recon",
            "A",
            "review",
            vec![
                "draft.started",
                "batch.approved",
                "batch.completed_step",
                "batch.completed_step",
                "batch.completed_step",
                "draft.ready",
            ],
        )
    };
    let sources = rt
        .sample_files(sample)
        .unwrap()
        .into_iter()
        .map(|path| files::Source::open(path).unwrap())
        .collect::<Vec<_>>();
    let mut job = jobs::Job::default();
    job.head.id = kind.into();
    job.head.status = status.into();
    job.head.generation = events.len() as u64;
    job.head.files = sources.iter().map(|s| s.info.clone()).collect();
    job.skill = Some(skill_runtime::resolve(root, &format!("builtin-{kind}")).unwrap());
    let mut completed = vec![];
    if !weekly {
        job.head.revision = 1;
        job.can_finalize = true;
        job.preview = json!({"net_difference_cents":-8000});
        job.sha256 = sha256_hex(b"fixture");
        job.extension = "xlsx".into();
        completed = (0..3)
            .map(|n| json!({"label":"核对","receipt":n.to_string()}))
            .collect();
    } else if !stopped {
        job.head.progress=Some(serde_json::from_value(json!({"phase":"planning","label":"等待本机模型核对处理方案","completed":0,"total":3})).unwrap());
    }
    job.batch = Some(
        serde_json::from_value(json!({"completed":completed,"actions":["读","处理","核对"],
        "checklist":[],"digest":"batch","started":1,"rejected":"","confirmed":false}))
        .unwrap(),
    );
    let guard = (weekly && !stopped)
        .then(|| jobs::preparation::Preparing::begin(store, &mut job.head).unwrap());
    let data = json!({"job":job,"sources":sources,"request_hash":"synthetic"}).to_string();
    let summary = json!(job.head).to_string();
    if stopped {
        store
            .conn
            .execute(
                "UPDATE tasks SET status=?1 WHERE task_id=?2",
                params![status, kind],
            )
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE office_jobs SET generation=3,summary=?1,data=?2 WHERE task_id=?3",
                params![summary, data, kind],
            )
            .unwrap();
    } else {
        store
            .conn
            .execute(
                "INSERT INTO tasks VALUES(?1,'local','default',?1,?2,0,0)",
                params![kind, status],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO office_jobs VALUES(?1,?2,?3,?4)",
                params![kind, job.head.generation, summary, data],
            )
            .unwrap();
        if !weekly {
            store
                .conn
                .execute(
                    "INSERT INTO office_drafts VALUES(?1,1,?2,?3)",
                    params![kind, job.sha256, b"fixture"],
                )
                .unwrap();
        }
    }
    for (n, event) in events.iter().enumerate().skip(if stopped { 2 } else { 0 }) {
        store
            .conn
            .execute(
                "INSERT INTO events VALUES(?1,?2,?3,1,0,'{}',0)",
                params![kind, n + 1, event],
            )
            .unwrap();
    }
    guard
}

#[test]
fn snapshot_requires_two_independent_runs_one_unpublished_draft_and_ordered_stop() {
    let dir = tempfile::tempdir().unwrap();
    let root = paths::ensure_data_layout(dir.path()).unwrap();
    let rt = Runtime::development().unwrap();
    let store = jobs::open(&root).unwrap();
    let _active = put(&root, &store, &rt, true, false);
    assert!(fingerprint(&root, &rt, false).is_err());
    put(&root, &store, &rt, false, false);
    let before = fingerprint(&root, &rt, false).unwrap();
    assert!(fingerprint(&root, &rt, true).is_err());
    fs::write(dir.path().join("overlap.received"), b"").unwrap();
    checkpoint(&root, &rt, 1451).unwrap();
    assert_eq!(
        fs::metadata(dir.path().join("overlap.both")).unwrap().len(),
        0
    );
    assert!(checkpoint(&root, &rt, 1451).is_err());
    put(&root, &store, &rt, true, true);
    assert!(fingerprint(&root, &rt, false).is_err());
    assert_eq!(fingerprint(&root, &rt, true).unwrap(), before);
    let closed = dir.path().join("overlap.closed");
    fs::write(&closed, b"unexpected input").unwrap();
    assert!(proof(&root, &rt).is_err());
    fs::write(&closed, b"").unwrap();
    let report = proof(&root, &rt).unwrap();
    assert_eq!(report["weekly"]["status"], "cancelled");
    assert_eq!(report["recon"]["status"], "review");
    assert_eq!(report["drafts"], 1);
    assert!(!report.to_string().contains("流水"));
    assert!(!report.to_string().contains(dir.path().to_str().unwrap()));
    fs::write(root.join("artifacts/意外另存.xlsx"), b"test").unwrap();
    assert!(proof(&root, &rt).is_err());
}

#[test]
fn extra_writes_changed_drafts_and_substituted_events_are_not_accepted() {
    let rt = Runtime::development().unwrap();
    for change in [
        "UPDATE office_drafts SET payload=x'00'",
        "INSERT INTO office_drafts SELECT task_id,2,sha256,payload FROM office_drafts",
        "INSERT INTO tasks VALUES('extra','local','default','extra','preparing',0,0)",
        "UPDATE events SET type='draft.failed' WHERE type='task.cancelled'",
        "UPDATE events SET type='model.planning' WHERE type='batch.approved'",
        "UPDATE office_jobs SET data=json_set(data,'$.job.preview.net_difference_cents',8000) WHERE task_id='recon'",
        "UPDATE office_jobs SET data=json_set(data,'$.job.head.title','已覆盖') WHERE task_id='recon'",
        "INSERT INTO recovery_intents VALUES('publish','local','default','recon','publish','sha','copy','pending',NULL,0,0)",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::ensure_data_layout(dir.path()).unwrap();
        let store = jobs::open(&root).unwrap();
        let _active = put(&root, &store, &rt, true, false);
        put(&root, &store, &rt, false, false);
        let before = fingerprint(&root, &rt, false).unwrap();
        put(&root, &store, &rt, true, true);
        store.conn.execute(change, []).unwrap();
        assert_ne!(
            fingerprint(&root, &rt, true).ok(),
            Some(before.clone()),
            "{change}"
        );
    }
}
