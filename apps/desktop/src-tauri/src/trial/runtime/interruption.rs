//! AC02B 独立安装副本自检。全部试验文件都位于本次专用的新建目录。
use super::*;
use std::fs;

const BAD: &str = "随包子进程未通过中断验收";
const SAMPLE: &[u8] = include_bytes!("../../../../../../samples/A_流水.csv");

fn same_file(path: &Path, expected: &[u8]) -> Result<(), String> {
    let info = fs::symlink_metadata(path).map_err(|_| BAD)?;
    if !info.is_file()
        || info.len() != expected.len() as u64
        || fs::read(path).map_err(|_| BAD)? != expected
    {
        return Err(BAD.into());
    }
    Ok(())
}

fn run_at(dest: &Path, rt: &Runtime) -> Result<(), String> {
    same_file(&rt.script, HOST_BYTES)?;
    same_file(&rt.samples.join("A_流水.csv"), SAMPLE)?;
    fs::create_dir(dest).map_err(|_| BAD)?;
    let workdir = dest.join("worker");
    fs::create_dir(&workdir).map_err(|_| BAD)?;
    let input = workdir.join("A_流水.csv");
    crate::publish::write_new_verified(&input, SAMPLE).map_err(|_| BAD)?;
    let pid = sidecar::interruption::verify(
        SidecarConfig {
            program: rt.program.clone(),
            script: rt.script.clone(),
            role: SidecarRole::Office,
            workdir: workdir.clone(),
            handshake_timeout: Duration::from_secs(10),
        },
        SAMPLE.len(),
    )?;
    same_file(&input, SAMPLE)?;
    if fs::read_dir(&workdir).map_err(|_| BAD)?.count() != 1 {
        return Err(BAD.into());
    }
    let report = json!({"schema":1,"pid":std::process::id(),"child_pid":pid,
        "os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "tool":"inspect_table_header","status":"interrupted","message":"本机工具执行中断，未重试。",
        "start_events":1,"spawn_count":1,"replay_blocked":true,"writes":0,
        "input_sha256":crate::crypto::sha256_hex(SAMPLE)});
    let bytes = serde_json::to_vec_pretty(&report).map_err(|_| BAD)?;
    crate::publish::write_new_verified(&dest.join("report.json"), &bytes)
        .map_err(|_| BAD.to_owned())
}

pub(in crate::trial) fn run(rt: &Runtime) -> Result<(), String> {
    let dest = sidecar::normalize_path(std::env::temp_dir())
        .join(format!("Ronghe-Interrupt-{}", std::process::id()));
    run_at(&dest, rt)?;
    println!("本机工具执行中断，未重试。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_worker_must_start_reading_before_forced_exit_and_deny_replay() {
        let d = tempfile::tempdir().unwrap();
        let dest = sidecar::normalize_path(d.path().join("中断 专用验收"));
        let rt = Runtime::development().unwrap();
        run_at(&dest, &rt).unwrap();
        let bytes = fs::read(dest.join("report.json")).unwrap();
        let row: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(row["status"], "interrupted");
        assert_eq!(row["message"], "本机工具执行中断，未重试。");
        assert_eq!(row["start_events"], 1);
        assert_eq!(row["spawn_count"], 1);
        assert_eq!(row["writes"], 0);
        assert_eq!(row["replay_blocked"], true);
        assert_eq!(row["pid"], std::process::id());
        assert_ne!(row["pid"], row["child_pid"]);
        assert!(row["child_pid"].as_u64().unwrap() > 0);
        assert_eq!(fs::read_dir(dest.join("worker")).unwrap().count(), 1);
        assert!(!row.to_string().contains(dest.to_str().unwrap()));
        assert!(run_at(&dest, &rt).is_err());
        assert_eq!(fs::read(dest.join("report.json")).unwrap(), bytes);
    }

    #[test]
    fn changed_script_or_substituted_sample_never_reaches_the_probe() {
        let d = tempfile::tempdir().unwrap();
        let mut rt = Runtime::development().unwrap();
        rt.script = d.path().join("untrusted.mjs");
        fs::write(&rt.script, b"// placeholder").unwrap();
        assert!(run_at(&d.path().join("bad-host"), &rt).is_err());
        let mut rt = Runtime::development().unwrap();
        rt.samples = d.path().into();
        fs::write(rt.samples.join("A_流水.csv"), b"other").unwrap();
        assert!(run_at(&d.path().join("bad-sample"), &rt).is_err());
        for name in ["bad-host", "bad-sample"] {
            assert!(!d.path().join(name).join("report.json").exists());
        }
    }
}
