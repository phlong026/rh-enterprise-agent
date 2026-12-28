//! 仅供已安装副本自检。两个进程只操作系统临时目录中的合成技能库。
use super::*;
use crate::{crypto::sha256_hex, paths, publish::write_new_verified};
use serde_json::{Value, json};
use std::{fs, io::Read};

const BAD: &str = "技能自检目录、原件或回执不匹配";
const VERSION: &str = "技能版本流转未通过复核";
const FIRST: &str = "--trial-skill-check";
const NEXT: &str = "--trial-skill-recheck=";

fn check(ok: bool) -> Result<(), String> {
    ok.then_some(()).ok_or_else(|| VERSION.to_owned())
}

fn plain(path: &Path, directory: bool) -> Result<fs::Metadata, String> {
    let meta = path.symlink_metadata().map_err(|_| BAD)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(BAD.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !directory && meta.nlink() != 1 {
            return Err(BAD.into());
        }
    }
    if directory && meta.is_dir() || !directory && meta.is_file() {
        Ok(meta)
    } else {
        Err(BAD.into())
    }
}

// 拒绝替换目录、遗留日志和多余的包。所有路径段均来自代码或受信随包样例。
fn contents(path: &Path, names: &[&str]) -> Result<(), String> {
    plain(path, true)?;
    let mut expected = names.to_vec();
    for item in fs::read_dir(path).map_err(|_| BAD)? {
        let name = item.map_err(|_| BAD)?.file_name();
        let index = expected.iter().position(|n| name == *n).ok_or(BAD)?;
        expected.swap_remove(index);
    }
    if !expected.is_empty() {
        return Err(BAD.into());
    }
    Ok(())
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let size = plain(path, false)?.len();
    if size > limit {
        return Err(BAD.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| BAD)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() as u64 != size {
        return Err(BAD.into());
    }
    Ok(bytes)
}

fn database(root: &Path, v1: &TrialSkill, v2: Option<&TrialSkill>) -> Result<String, String> {
    contents(root, &paths::SUBDIRS)?;
    contents(&root.join("db"), &["local"])?;
    let db = root.join("db/local");
    contents(&db, &["default.sqlite3"])?;
    let skills = root.join("skills");
    contents(&skills, &[".catalog.lock", "personal"])?;
    read(&skills.join(".catalog.lock"), 0)?;
    let personal = skills.join("personal");
    contents(&personal, &[&v1.skill.skill_id])?;
    let folder = personal.join(&v1.skill.skill_id);
    let first = format!("{}.md", crate::skillpack::digest_hex(&v1.skill.digest)?);
    if let Some(next) = v2 {
        let second = format!("{}.zip", crate::skillpack::digest_hex(&next.skill.digest)?);
        contents(&folder, &[&first, &second])?;
        plain(&folder.join(second), false)?;
    } else {
        contents(&folder, &[&first])?;
    }
    plain(&folder.join(first), false)?;
    Ok(sha256_hex(&read(
        &db.join("default.sqlite3"),
        2 * 1024 * 1024,
    )?))
}

fn active(
    root: &Path,
    expected: &TrialSkill,
    count: usize,
) -> Result<(ResolvedSkill, Value), String> {
    let id = &expected.skill.skill_id;
    let selected = resolve(root, id)?;
    let rows = list(root)?;
    let current = rows.iter().find(|s| s.skill == selected).ok_or(VERSION)?;
    check_receipt(current)?;
    check(
        current.source == "personal"
            && current.pinned
            && current.state == "active"
            && selected.version == expected.skill.version
            && selected.digest == expected.skill.digest
            && rows
                .first()
                .is_some_and(|r| r.pinned && &r.skill.skill_id == id)
            && rows.iter().filter(|r| r.source == "personal").count() == count,
    )?;
    let matched = matching(root, "生成工程周报", "")?;
    let candidates: Vec<_> = matched
        .candidates
        .iter()
        .filter(|r| r.source == "personal")
        .collect();
    check(
        matched.local_only
            && matched.notice.is_some()
            && candidates.len() == 1
            && candidates[0].skill_id == *id
            && candidates[0].version == selected.version
            && candidates[0].score > 0
            && candidates[0].name_conflict
            && matched
                .candidates
                .iter()
                .any(|r| r.skill_id == "builtin-weekly" && r.name_conflict),
    )?;
    let steps = workflow(root, &selected)?;
    let [
        _,
        _,
        WorkflowStep::CheckProgress { lag_pp },
        WorkflowStep::SetSlide { page: 5, title, .. },
        _,
    ] = steps.as_slice()
    else {
        return Err(VERSION.into());
    };
    check(matches!(
        (selected.version.as_str(), *lag_pp, title.as_str()),
        ("1.0.0", 3, "现场复核") | ("2.0.0", 5, "纠偏安排")
    ))?;
    let info = json!({"digest":selected.digest, "version":selected.version, "steps":steps.len(),
        "lag_pp":lag_pp, "slide5":title, "activation_sha256":sha256_hex(selected.activation_id.as_bytes())});
    Ok((selected, info))
}

fn install_report(pid: u32, id: &str, activated: &Value, db: &str) -> Value {
    json!({"schema":1,"phase":"install","pid":pid,"architecture":std::env::consts::ARCH,
        "os":std::env::consts::OS, "skill_id":id, "active":activated, "db_sha256":db,
        "personal_versions":1, "duplicate_reused":true, "pinned":true,
        "pre_activation_blocked":true, "name_conflict":true})
}

fn duplicate(root: &Path, raw: &[u8], expected: &TrialSkill) -> Result<(), String> {
    let again = inspect(root, "SKILL.md", raw)?;
    check(again.duplicate && again.item.skill == expected.skill)?;
    let rows = install(root, "SKILL.md", raw, &expected.skill.digest)?;
    check(
        rows.iter().filter(|r| r.source == "personal").count() == 1
            && catalog::read(root, expected)? == raw,
    )
}

fn first(dir: &Path, pid: u32, raw: &[u8], sample: &TrialSkill) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|_| BAD)?;
    let root = paths::ensure_data_layout(dir).map_err(|_| BAD)?;
    let inspection = inspect(&root, "SKILL.md", raw)?;
    let id = &sample.skill.skill_id;
    let digest = &sample.skill.digest;
    check(
        !inspection.duplicate
            && inspection.current_version.is_none()
            && inspection.item.skill == sample.skill
            && inspection.item.state == "installed",
    )?;
    let installed = install(&root, "SKILL.md", raw, digest)?;
    check(
        installed
            .iter()
            .any(|r| &r.skill.skill_id == id && r.state == "installed" && r.receipt.is_none()),
    )?;
    duplicate(&root, raw, sample)?;
    check(
        resolve(&root, id).is_err()
            && matching(&root, "生成工程周报", "")?
                .candidates
                .iter()
                .all(|r| &r.skill_id != id),
    )?;
    activate(&root, id, digest, false)?;
    pin(&root, id, true)?;
    let (_, snapshot) = active(&root, sample, 1)?;
    let db = database(&root, sample, None)?;
    let report = install_report(pid, id, &snapshot, &db);
    write_new_verified(&dir.join("report.json"), report.to_string().as_bytes())
}

fn second(
    dir: &Path,
    pid: u32,
    prior: u32,
    digest: &str,
    sample: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    contents(dir, &[paths::IDENTIFIER, "report.json"])?;
    let raw = read(&dir.join("report.json"), 16 * 1024)?;
    if sha256_hex(&raw) != digest {
        return Err(BAD.into());
    }
    let report: Value = serde_json::from_slice(&raw).map_err(|_| BAD)?;
    let root = paths::data_root(dir);
    let original = sample("weekly")?;
    let one = package::parse("personal", "SKILL.md", &original)?;
    let id = &one.skill.skill_id;
    let db = database(&root, &one, None)?;
    if report != install_report(prior, id, &report["active"], &db)
        || catalog::read(&root, &one)? != original
    {
        return Err(BAD.into());
    }
    // 同一份初始报告只可进入一次升级测试，并发复核也不能重复应用变更。
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(".rechecking"))
        .map_err(|_| BAD)?;
    let (old, restored) = active(&root, &one, 1)?;
    check(report["active"] == restored)?;
    duplicate(&root, &original, &one)?;
    check(resolve(&root, id)? == old)?;

    // 只改合成副本的根许可，拒绝必须发生在签发安装回执和写入版本之前。
    let unconfirmed = std::str::from_utf8(&original).map_err(|_| BAD)?.replacen(
        &format!("license: {}", one.license),
        "license: 待确认",
        1,
    );
    check(
        unconfirmed.as_bytes() != original
            && inspect(&root, "SKILL.md", unconfirmed.as_bytes())
                .is_err_and(|e| e.contains("license"))
            && install(&root, "SKILL.md", unconfirmed.as_bytes(), &one.skill.digest)
                .is_err_and(|e| e.contains("license"))
            && active(&root, &one, 1)?.0 == old,
    )?;
    database(&root, &one, None)?;

    let blocked = sample("needs-adaptation")?;
    let reason = inspect(&root, "needs-adaptation.zip", &blocked)
        .err()
        .ok_or(VERSION)?;
    check(
        reason.contains("example-unavailable-host")
            && install(&root, "needs-adaptation.zip", &blocked, &one.skill.digest)
                .is_err_and(|e| e.contains("example-unavailable-host")),
    )?;
    check(active(&root, &one, 1)?.0 == old)?;

    let raw = sample("weekly-v2")?;
    let next = inspect(&root, "weekly-v2.zip", &raw)?;
    let two = next.item;
    check(
        !next.duplicate
            && next.current_version.as_deref() == Some("1.0.0")
            && &two.skill.skill_id == id
            && two.skill.version == "2.0.0"
            && two.skill.digest != old.digest
            && two.is_zip
            && two.files.len() == 3,
    )?;
    install(&root, "weekly-v2.zip", &raw, &two.skill.digest)?;
    check(active(&root, &one, 2)?.0 == old)?;
    activate(&root, id, &two.skill.digest, false)?;
    let (updated, upgraded) = active(&root, &two, 2)?;
    check(
        updated.activation_id != old.activation_id
            && resolve_pinned(&root, &old)? == old
            && workflow(&root, &old)? == one.workflow,
    )?;
    check(
        activate(&root, id, &one.skill.digest, false).is_err_and(|e| e.contains("回退未确认"))
            && resolve(&root, id)? == updated,
    )?;
    activate(&root, id, &one.skill.digest, true)?;
    let (reverted, rollback) = active(&root, &one, 2)?;
    check(
        reverted.activation_id != old.activation_id
            && reverted.activation_id != updated.activation_id
            && resolve_pinned(&root, &updated)? == updated
            && catalog::read(&root, &one)? == original
            && catalog::read(&root, &two)? == raw,
    )?;
    let db = database(&root, &one, Some(&two))?;
    let proof = json!({"schema":1,"phase":"recheck","pid":pid,"architecture":std::env::consts::ARCH,
        "os":std::env::consts::OS,"first_pid":prior,"first_sha256":digest,
        "db_sha256":db,"skill_id":id, "restored":restored,"upgraded":upgraded,"rollback":rollback,
        "personal_versions":2,"pinned":true,"name_conflict":true,"old_version_resolved":true,
        "rollback_guard":true, "matched_version":updated.version, "adaptation_required":true,
        "placeholder_license_rejected":true, "restricted_sha256":sha256_hex(&blocked)});
    write_new_verified(&dir.join("recheck.json"), proof.to_string().as_bytes())
}

fn run_at(
    base: &Path,
    arg: &str,
    pid: u32,
    digest: Option<&str>,
    sample: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let dir = |id| base.join(format!("Ronghe-Skill-Check-{id}"));
    if arg == FIRST {
        let raw = sample("weekly")?;
        let one = package::parse("personal", "SKILL.md", &raw)?;
        check(one.skill.kind == "weekly" && one.skill.version == "1.0.0")?;
        return first(&dir(pid), pid, &raw, &one);
    }
    let suffix = arg.strip_prefix(NEXT).ok_or(BAD)?;
    let id = suffix.parse::<u32>().map_err(|_| BAD)?;
    if id == 0 || id == pid || suffix != id.to_string() {
        return Err(BAD.into());
    }
    second(&dir(id), pid, id, digest.ok_or(BAD)?, sample)
}

pub(crate) fn run(
    arg: &str,
    sample: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let digest = std::env::var("RH_TRIAL_SKILL_SHA256").ok();
    run_at(
        &std::env::temp_dir(),
        arg,
        std::process::id(),
        digest.as_deref(),
        sample,
    )
}

#[cfg(test)]
pub(crate) fn upgrade_weekly(root: &Path, bytes: &[u8]) -> ResolvedSkill {
    let name = "weekly-v2.zip";
    let next = inspect(root, name, bytes).unwrap().item.skill;
    install(root, name, bytes, &next.digest).unwrap();
    activate(root, &next.skill_id, &next.digest, false).unwrap();
    resolve(root, &next.skill_id).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env,
        process::{Command, Stdio},
    };

    fn sample(kind: &str) -> Result<Vec<u8>, String> {
        let bytes: &[u8] = match kind {
            "weekly" => include_bytes!("../../../../../samples/trial-skills/weekly-v1/SKILL.md"),
            "weekly-v2" => include_bytes!("../../../../../samples/trial-skills/weekly-v2.zip"),
            "needs-adaptation" => {
                include_bytes!("../../../../../samples/trial-skills/needs-adaptation.zip")
            }
            _ => return Err("unexpected fixture".into()),
        };
        Ok(bytes.into())
    }

    fn evidence(base: &Path, id: u32) -> std::path::PathBuf {
        base.join(format!("Ronghe-Skill-Check-{id}"))
    }

    #[test]
    fn first_and_second_process_share_one_checked_catalog() {
        // 子进程只运行本用例，使用独立 HOME、空 PATH、固定随包合成文件。
        const MODE: &str = "RH_SKILL_LIFECYCLE_TEST_CHILD";
        if let Ok(flag) = env::var(MODE) {
            run(&flag, sample).unwrap();
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().canonicalize().unwrap();
        fs::create_dir(dir.join("empty")).unwrap();
        let launch = |flag: &str, digest: &str| {
            let mut cmd = Command::new(env::current_exe().unwrap());
            cmd.args(["--exact","skill_runtime::lifecycle::tests::first_and_second_process_share_one_checked_catalog"])
                .env_clear().current_dir(&dir)
                .env("PATH",dir.join("empty"))
                .env(MODE,flag).env("RH_TRIAL_SKILL_SHA256",digest)
                .stdin(Stdio::null());
            for name in [
                "TMP",
                "TEMP",
                "TMPDIR",
                "HOME",
                "APPDATA",
                "LOCALAPPDATA",
                "USERPROFILE",
            ] {
                cmd.env(name, &dir);
            }
            for name in ["SystemRoot", "WINDIR", "SystemDrive"] {
                if let Some(value) = env::var_os(name) {
                    cmd.env(name, value);
                }
            }
            let mut proc = cmd.spawn().unwrap();
            let id = proc.id();
            assert!(proc.wait().unwrap().success());
            id
        };
        let old = launch("--trial-skill-check", "");
        let proof = evidence(&dir, old);
        let raw = fs::read(proof.join("report.json")).unwrap();
        let first: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(first["pid"], old);
        assert_eq!(first["personal_versions"], 1);
        assert_eq!(first["active"]["lag_pp"], 3);
        assert_eq!(first["pre_activation_blocked"], true);
        assert_eq!(first["duplicate_reused"], true);
        let next = launch(&format!("--trial-skill-recheck={old}"), &sha256_hex(&raw));
        let second: Value =
            serde_json::from_slice(&fs::read(proof.join("recheck.json")).unwrap()).unwrap();
        assert_eq!(second["pid"], next);
        assert_eq!(second["first_pid"], old);
        assert_eq!(second["first_sha256"], sha256_hex(&raw));
        assert_eq!(second["restored"], first["active"]);
        assert_eq!(second["upgraded"]["lag_pp"], 5);
        assert_eq!(second["matched_version"], "2.0.0");
        assert_eq!(second["old_version_resolved"], true);
        assert_eq!(second["rollback_guard"], true);
        assert_eq!(second["rollback"]["version"], "1.0.0");
        assert_ne!(
            second["rollback"]["activation_sha256"],
            first["active"]["activation_sha256"]
        );
        assert_eq!(second["personal_versions"], 2);
        assert_eq!(second["adaptation_required"], true);
        assert_eq!(second["name_conflict"], true);
        assert_eq!(second["placeholder_license_rejected"], true);
        assert_eq!(fs::read(proof.join("report.json")).unwrap(), raw);
        assert!(
            run_at(
                &dir,
                &format!("--trial-skill-recheck={old}"),
                99,
                Some(&sha256_hex(&raw)),
                sample
            )
            .is_err()
        );
    }

    #[test]
    fn only_distinct_canonical_pids_and_a_digest_bound_receipt_are_accepted() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        for bad in [
            "0",
            "01",
            "-1",
            "+7",
            "../../other",
            "4294967296",
            "７",
            "7 ",
        ] {
            let flag = format!("--trial-skill-recheck={bad}");
            assert!(run_at(root, &flag, 77, Some(&"a".repeat(64)), sample).is_err());
        }
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        run_at(root, "--trial-skill-check", 7, None, sample).unwrap();
        assert!(run_at(root, "--trial-skill-check", 7, None, sample).is_err());
        let path = evidence(root, 7);
        let report = path.join("report.json");
        let digest = sha256_hex(&fs::read(&report).unwrap());
        let recheck =
            |pid, value: Option<&str>| run_at(root, "--trial-skill-recheck=7", pid, value, sample);
        assert!(recheck(7, Some(digest.as_str())).is_err());
        assert!(recheck(8, None).is_err());
        assert!(recheck(8, Some(&"b".repeat(64))).is_err());
        let db = crate::paths::data_root(&path).join("db/local/default.sqlite3");
        let original = fs::read(&db).unwrap();
        fs::write(&db, b"synthetic-replacement").unwrap();
        assert!(recheck(8, Some(&digest)).is_err());
        assert_eq!(fs::read(&db).unwrap(), b"synthetic-replacement");
        fs::write(&db, original).unwrap();
        fs::write(&report, vec![0; 16 * 1024 + 1]).unwrap();
        assert!(recheck(8, Some(&digest)).is_err());
        assert!(!path.join("recheck.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn replaced_database_or_linked_parent_stops_before_second_launch_writes() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        run_at(root, "--trial-skill-check", 7, None, sample).unwrap();
        let dir = evidence(root, 7);
        let expected = sha256_hex(&fs::read(dir.join("report.json")).unwrap());
        let recheck = || run_at(root, "--trial-skill-recheck=7", 8, Some(&expected), sample);
        let db = crate::paths::data_root(&dir).join("db/local/default.sqlite3");
        let sibling = root.join("outside");
        fs::rename(db.parent().unwrap(), &sibling).unwrap();
        let before = fs::read(sibling.join("default.sqlite3")).unwrap();
        std::os::unix::fs::symlink(&sibling, db.parent().unwrap()).unwrap();
        assert!(recheck().is_err());
        assert_eq!(fs::read(sibling.join("default.sqlite3")).unwrap(), before);
        assert!(!dir.join("recheck.json").exists());
    }
}
