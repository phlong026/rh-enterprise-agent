//! 仅对固定合成任务验证真实的重叠窗口、停止以及第二份草稿的一致性。
use super::*;
use crate::crypto::sha256_hex;
use runtime::Runtime;
use std::{
    fs,
    sync::OnceLock,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const BAD: &str = "双任务验收的进度、中断或草稿记录不符";
static BOTH: OnceLock<String> = OnceLock::new();

pub(super) fn requested(arg: Option<&str>) -> bool {
    arg == Some("--trial-ui-overlap")
}

// 仅复读运行时自带的样例。任务记录中的路径不能作为验收程序的读取参数。
fn sample_matches(record: &jobs::Record, rt: &Runtime, sample: &str) -> Result<bool, String> {
    let expected = rt
        .sample_files(sample)?
        .into_iter()
        .map(files::Source::open)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!(record.sources) == json!(expected)
        && json!(record.job.head.files)
            == json!(expected.iter().map(|s| &s.info).collect::<Vec<_>>()))
}

fn fingerprint(root: &Path, rt: &Runtime, stopped: bool) -> Result<String, String> {
    let store = jobs::open(root)?;
    let counts: (u64, u64, u64, u64) = store
        .conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM tasks),(SELECT COUNT(*) FROM office_jobs),
                (SELECT COUNT(*) FROM office_drafts),(SELECT COUNT(*) FROM recovery_intents)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|_| BAD)?;
    if counts != (2, 2, 1, 0)
        || fs::read_dir(root.join("artifacts"))
            .map_err(|_| BAD)?
            .next()
            .is_some()
    {
        return Err(BAD.into());
    }
    let mut weekly = None;
    let mut recon = None;
    for head in jobs::list(&store)? {
        let record = jobs::load(&store, &head.id)?;
        let job = &record.job;
        let skill = job.skill.as_ref().ok_or(BAD)?;
        let batch = job.batch.as_ref().ok_or(BAD)?;
        let mut visible = job.head.clone();
        visible.preparation = None;
        if json!(&head) != json!(visible)
            || job.receipt.is_some()
            || job.inference.is_some()
            || job.planning.is_some()
            || !job.error.is_empty()
            || !batch.rejected.is_empty()
        {
            return Err(BAD.into());
        }
        match skill.skill_id.as_str() {
            "builtin-weekly" if skill.kind == "weekly" && sample_matches(&record, rt, "C")? => {
                let progress = json!(&head.progress);
                let correct_state = if stopped {
                    head.status == "cancelled" && head.generation == 3 && head.progress.is_none()
                } else {
                    head.status == "preparing"
                        && head.generation == 2
                        && progress["phase"] == "planning"
                        && progress["completed"] == 0
                        && progress["total"] == 3
                };
                if !correct_state
                    || head.revision != 0
                    || !batch.completed.is_empty()
                    || !job.preview.is_null()
                    || !job.sha256.is_empty()
                    || job.can_finalize
                {
                    return Err(BAD.into());
                }
                weekly = Some(head.id);
            }
            "builtin-recon" if skill.kind == "recon" && sample_matches(&record, rt, "A")? => {
                if head.status != "review"
                    || head.progress.is_some()
                    || head.revision != 1
                    || head.generation != 6
                    || job.extension != "xlsx"
                    || !job.can_finalize
                    || batch.completed.len() != 3
                    || job.preview["net_difference_cents"] != -8000
                {
                    return Err(BAD.into());
                }
                let payload:Vec<u8>=store.conn.query_row(
                    "SELECT payload FROM office_drafts WHERE task_id=?1 AND revision=1 AND sha256=?2",
                    rusqlite::params![head.id,job.sha256],|row|row.get(0)
                ).map_err(|_|BAD)?;
                if payload.is_empty() || sha256_hex(&payload) != job.sha256 {
                    return Err(BAD.into());
                }
                recon = Some(record.job);
            }
            _ => return Err(BAD.into()),
        }
    }
    let weekly = weekly.ok_or(BAD)?;
    let recon = recon.ok_or(BAD)?;
    let other = &recon.head.id;
    // 校验实际提交顺序，排除重提、重试、额外模型调用和任何发布动作。
    let mut events = vec![
        (&weekly, "draft.started"),
        (&weekly, "model.planning"),
        (other, "draft.started"),
        (other, "batch.approved"),
        (other, "batch.completed_step"),
        (other, "batch.completed_step"),
        (other, "batch.completed_step"),
        (other, "draft.ready"),
    ];
    if stopped {
        events.push((&weekly, "task.cancelled"));
    }
    let mut stmt = store
        .conn
        .prepare("SELECT task_id,type FROM events ORDER BY rowid LIMIT 10")
        .map_err(|_| BAD)?;
    let mut rows = stmt.query([]).map_err(|_| BAD)?;
    for (id, event) in events {
        let row = rows.next().map_err(|_| BAD)?.ok_or(BAD)?;
        if row.get::<_, String>(0).map_err(|_| BAD)? != *id
            || row.get::<_, String>(1).map_err(|_| BAD)? != event
        {
            return Err(BAD.into());
        }
    }
    if rows.next().map_err(|_| BAD)?.is_some() {
        return Err(BAD.into());
    }
    Ok(sha256_hex(
        &serde_json::to_vec(&(weekly, recon)).map_err(|_| BAD)?,
    ))
}

// 只观察固定的空文件信号。IPC 不接收路径、端口、脚本、任务号或预期结果。
fn signal(path: &Path) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() && m.len() == 0 => return Ok(()),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && start.elapsed() < Duration::from_secs(4) =>
            {
                std::thread::sleep(Duration::from_millis(35));
            }
            _ => return Err(BAD.into()),
        }
    }
}

pub(super) fn checkpoint(root: &Path, rt: &Runtime, phase: u16) -> Result<(), String> {
    let base = root.parent().ok_or(BAD)?;
    match phase {
        1450 => {
            let tmp = std::env::temp_dir();
            let pid = std::process::id();
            if std::env::args_os().len() != 2
                || base != tmp.join(format!("Ronghe-UI-Check-{pid}"))
                || !tmp
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("Ronghe-Overlap-"))
                || !jobs::list(&jobs::open(root)?)?.is_empty()
            {
                return Err(BAD.into());
            }
            signal(&tmp.join(format!("overlap-{pid}.ready")))
        }
        1451 => {
            signal(&base.join("overlap.received"))?;
            BOTH.set(fingerprint(root, rt, false)?).map_err(|_| BAD)?;
            fs::File::create_new(base.join("overlap.both")).map_err(|_| BAD)?;
            Ok(())
        }
        1452 => {
            signal(&base.join("overlap.closed"))?;
            if BOTH.get().ok_or(BAD)? != &fingerprint(root, rt, true)? {
                return Err(BAD.into());
            }
            Ok(())
        }
        _ => Err(BAD.into()),
    }
}

pub(super) fn proof(root: &Path, rt: &Runtime) -> Result<Value, String> {
    checkpoint(root, rt, 1452)?;
    Ok(
        json!({"verified":true,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "source":"packaged_webview","scenario":"overlap","tasks":2,"drafts":1,"publications":0,
        "weekly":{"status":"cancelled","revision":0,"completed":0,"total":3},
        "recon":{"status":"review","revision":1,"completed":3,"net_difference_cents":-8000,"unchanged":true}}),
    )
}
