use super::*;
use crate::trial::smoke_at;
use std::fs;

#[test]
fn recheck_requires_one_canonical_numeric_pid() {
    assert_eq!(pid("--trial-recheck=123").unwrap(), 123);
    for bad in [
        "--trial-recheck=",
        "--trial-recheck=0",
        "--trial-recheck=013",
        "--trial-recheck=+2",
        "--trial-recheck=-2",
        "--trial-recheck=４",
        "--trial-recheck=4294967296",
        "--trial-recheck=1/../2",
        "other",
    ] {
        assert!(pid(bad).is_err(), "{bad}");
    }
}

struct Demo {
    temp: tempfile::TempDir,
    runtime: Runtime,
    dest: PathBuf,
    digest: String,
}
impl Demo {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("Ronghe-Trial-Check-123");
        let runtime = Runtime::development().unwrap();
        smoke_at(&dest, &runtime, None).unwrap();
        let digest = sha256_hex(&fs::read(dest.join("report.json")).unwrap());
        Self {
            temp,
            runtime,
            dest,
            digest,
        }
    }
    fn check(&self) -> Result<(), String> {
        verify(self.temp.path(), 123, &self.digest, &self.runtime)
    }
    fn root(&self) -> PathBuf {
        crate::paths::data_root(&self.dest)
    }
    fn db(&self) -> PathBuf {
        self.root().join("db/local/default.sqlite3")
    }
    fn first(&self) -> PathBuf {
        self.root().join("artifacts/荣赫试用-A.xlsx")
    }
}

#[test]
fn v2_15_prior_workspace_read_only_rechecks_ids_receipts_and_original_bytes() {
    let case = Demo::new();
    let db = fs::read(case.db()).unwrap();
    let out = fs::read(case.first()).unwrap();
    let raw = fs::read(case.dest.join("report.json")).unwrap();
    let orig: Value = serde_json::from_slice(&raw).unwrap();
    let rows = orig["artifacts"].as_array().unwrap();
    for row in rows {
        assert!(
            row["task_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("check-"))
        );
        assert!(
            row["request_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("publish-"))
        );
        assert_eq!(row["revision"], 1);
    }
    case.check().unwrap();
    case.check().unwrap();
    assert_eq!(db, fs::read(case.db()).unwrap());
    assert_eq!(out, fs::read(case.first()).unwrap());
    assert_eq!(raw, fs::read(case.dest.join("report.json")).unwrap());
    assert_eq!(
        fs::read_dir(case.db().parent().unwrap()).unwrap().count(),
        1
    );
    assert_eq!(
        fs::read_dir(case.root().join("artifacts")).unwrap().count(),
        3
    );
    assert!(verify(case.temp.path(), 124, &case.digest, &case.runtime).is_err());
    assert!(!case.temp.path().join("Ronghe-Trial-Check-124").exists());
    assert!(verify(case.temp.path(), 123, &"a".repeat(64), &case.runtime).is_err());

    for field in [
        "task_id",
        "request_id",
        "revision",
        "receipt",
        "sha256",
        "version",
        "skill_digest",
        "skill_id",
        "file",
    ] {
        let mut wrong = orig.clone();
        wrong["artifacts"][0][field] = json!("substituted");
        let bad = serde_json::to_vec(&wrong).unwrap();
        fs::write(case.dest.join("report.json"), &bad).unwrap();
        assert!(
            verify(case.temp.path(), 123, &sha256_hex(&bad), &case.runtime).is_err(),
            "{field}"
        );
    }
    fs::write(case.dest.join("report.json"), raw).unwrap();
    fs::write(case.first(), b"changed").unwrap();
    assert!(case.check().is_err());
    assert_eq!(fs::read(case.first()).unwrap(), b"changed");
    fs::write(case.first(), out).unwrap();
    let db = rusqlite::Connection::open(case.db()).unwrap();
    db.execute(
        "UPDATE recovery_intents SET status='pending',receipt_id=NULL",
        [],
    )
    .unwrap();
    drop(db);
    assert!(case.check().is_err());
    let db = open(&case.root()).unwrap();
    assert!(
        db.list_intents(None)
            .unwrap()
            .iter()
            .all(|row| row.status == "pending" && row.receipt_id.is_none())
    );
}

#[cfg(unix)]
#[test]
fn restart_rejects_links_even_when_the_content_or_digest_matches() {
    use std::os::unix::fs::symlink;
    let case = Demo::new();
    for file in [
        case.dest.join("report.json"),
        case.first(),
        case.db(),
        case.root().join("db"),
        case.dest.clone(),
    ] {
        let other = case.temp.path().join("outside");
        fs::rename(&file, &other).unwrap();
        symlink(&other, &file).unwrap();
        assert!(case.check().is_err());
        fs::remove_file(&file).unwrap();
        fs::rename(&other, &file).unwrap();
    }
    case.check().unwrap();
}

#[test]
fn restart_requires_a_closed_database_and_cannot_write_to_the_original() {
    let case = Demo::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let side_file = case.db().with_file_name(format!("default.sqlite3{suffix}"));
        fs::write(&side_file, b"not a closed database").unwrap();
        assert!(case.check().is_err());
        assert_eq!(fs::read(&side_file).unwrap(), b"not a closed database");
        fs::remove_file(side_file).unwrap();
    }
    let connection = history(&case.root()).unwrap();
    assert!(
        connection
            .execute("UPDATE recovery_intents SET status='test'", [])
            .is_err()
    );
    drop(connection);
    case.check().unwrap();
}
