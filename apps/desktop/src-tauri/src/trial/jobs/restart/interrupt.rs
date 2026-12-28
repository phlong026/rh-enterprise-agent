//! 仅测试程序包含这个同步点。父进程只终止自己创建且已进入等待状态的子进程。
use super::*;
use std::{
    cell::Cell,
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};

const MODE: &str = "RH_TEST_RECOVERY_SAMPLE";
const MARKER: &str = "published-before-settle";
thread_local! { static ARMED: Cell<bool> = const { Cell::new(false) }; }

pub(in crate::trial::jobs) fn published() {
    if ARMED.with(Cell::get) {
        fs::write(MARKER, b"ready").unwrap();
        // 父进程异常退出时也不会永久卡住测试。
        thread::sleep(Duration::from_secs(45));
        panic!("父进程未在回执提交前停止该子进程");
    }
}

fn publish_child(id: &str) {
    let kind = match id {
        "A" => "recon",
        "C" => "weekly",
        "D" => "minutes",
        _ => panic!("未知合成样例"),
    };
    let base = std::env::current_dir().unwrap().join("workspace");
    fs::create_dir(&base).unwrap();
    let root = crate::paths::ensure_data_layout(&base).unwrap();
    let rt = Runtime::development().unwrap();
    let sources = rt
        .sample_files(id)
        .unwrap()
        .into_iter()
        .map(|p| Source::open(p).unwrap())
        .collect();
    let mut options = OfficeOptions::default();
    if id == "C" {
        options.project = "云栖庭院".into();
        options.period = "2026 年第 52 周".into();
        options.previous_pct = Some(60);
        options.planned_pct = Some(79);
        options.next_week = "复核工程量".into();
    }
    let request = NewJob {
        id: random_token("check").unwrap(),
        title: "另存恢复测试".into(),
        skill_id: format!("builtin-{kind}"),
        skill_pin: None,
        skill_digest: None,
        preference: None,
        files: vec![],
        options,
        model_port: None,
    };
    let job = create(&root, &rt, request, sources).unwrap();
    assert!(job.can_finalize, "{}", job.error);
    let path = root
        .join("artifacts")
        .join(format!("核对.{}", job.extension));
    let ticket = prepare(&root, &job.head.id, job.head.generation, &job.sha256, path).unwrap();
    ARMED.with(|armed| armed.set(true));
    confirm(&root, &ticket.id).unwrap();
    panic!("未触发回执前同步点");
}

#[test]
fn v2_11_stop_after_real_write_then_recover_only_the_original_receipt() {
    if let Ok(id) = std::env::var(MODE) {
        publish_child(&id);
        return;
    }
    for (id, ext) in [("A", "xlsx"), ("C", "pptx"), ("D", "docx")] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::v2_11_stop_after_real_write_then_recover_only_the_original_receipt"
                )
                .split_once("::")
                .unwrap()
                .1,
            ])
            .env(MODE, id)
            .current_dir(dir.path())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !dir.path().join(MARKER).is_file() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "{id} 子进程未到达中断点"
            );
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{id} 等待中断点超时");
            }
            thread::sleep(Duration::from_millis(15));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let root = crate::paths::data_root(&dir.path().join("workspace"));
        let path = root.join("artifacts").join(format!("核对.{ext}"));
        let stamp = path.metadata().unwrap().modified().unwrap();
        let before = sha256_hex(&fs::read(&path).unwrap());
        let db = open(&root).unwrap();
        let intent = db.list_intents(None).unwrap().pop().unwrap();
        let task = &intent.task_id;
        assert_eq!(intent.status, "pending");
        assert_eq!(intent.payload_digest, before);
        assert_eq!(load(&db, task).unwrap().job.head.status, "publishing");
        assert!(intent.receipt_id.is_none());
        drop(db);

        // 同名文件变动或暂时消失只能挂起，不得重做或覆盖。
        let saved = root.join("tmp/original");
        fs::rename(&path, &saved).unwrap();
        assert!(check_publication(&root, task).is_err());
        assert!(!path.exists());
        fs::write(&path, b"changed").unwrap();
        assert!(check_publication(&root, task).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"changed");
        assert_eq!(
            open(&root)
                .unwrap()
                .get_intent(&intent.request_id)
                .unwrap()
                .unwrap()
                .status,
            "pending"
        );
        fs::rename(&path, root.join("tmp/changed")).unwrap();
        fs::rename(&saved, &path).unwrap();

        let proof = check_publication(&root, task).unwrap().receipt.unwrap();
        let second = check_publication(&root, task).unwrap().receipt.unwrap();
        assert_eq!(proof.request_id, intent.request_id);
        assert!(!proof.receipt_id.is_empty());
        assert_eq!(proof.receipt_id, second.receipt_id);
        assert_eq!(proof.sha256, before);
        assert_eq!(path.metadata().unwrap().modified().unwrap(), stamp);
        assert_eq!(fs::read_dir(root.join("artifacts")).unwrap().count(), 1);
        let db = open(&root).unwrap();
        let intents = db.list_intents(None).unwrap();
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].status, "confirmed");
        assert_eq!(intents[0].receipt_id.as_ref(), Some(&proof.receipt_id));
        let events = db.list_events(task).unwrap();
        for action in ["publish.intent", "publish.done"] {
            assert_eq!(events.iter().filter(|e| e.kind == action).count(), 1);
        }
    }
}
