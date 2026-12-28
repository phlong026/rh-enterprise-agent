//! 只读核对同一份合成工作区，禁止再次发起发布或调用工具。
use super::*;

#[cfg(test)]
pub(super) mod interrupt;

#[cfg(test)]
mod tests;

use rusqlite::{Connection, OpenFlags};
use std::fs;

const BAD: &str = "原始合成验收目录、回执或成果不匹配，已停止只读复核";

pub(in crate::trial) fn pid(arg: &str) -> Result<u32, String> {
    let suffix = arg.strip_prefix("--trial-recheck=").ok_or(BAD)?;
    let id = suffix.parse::<u32>().map_err(|_| BAD)?;
    if id == 0 || id.to_string() != suffix {
        return Err(BAD.into());
    }
    Ok(id)
}

pub(super) fn summary(job: &Job, file: &str, kind: &str) -> Result<Value, String> {
    let skill = job.skill.as_ref().ok_or(INVALID)?;
    let receipt = job.receipt.as_ref().ok_or(INVALID)?;
    Ok(
        json!({"file":file,"kind":kind,"task_id":job.head.id,"revision":job.head.revision,
        "request_id":receipt.request_id,"skill_id":skill.skill_id,"version":skill.version,
        "skill_digest":skill.digest,"sha256":job.sha256,"receipt":receipt.receipt_id,
        "model":job.inference,"batch":job.batch,"verified":true}),
    )
}

// 构造路径时只使用宿主固定的名称或严格的数值 PID，不接受报告或数据库中的路径。
pub(super) fn ordinary(path: &Path, directory: bool) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|_| BAD)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(BAD.into());
        }
    }
    if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
        Ok(())
    } else {
        Err(BAD.into())
    }
}

fn history(root: &Path) -> Result<Connection, String> {
    let db = root.join("db");
    ordinary(&db, true)?;
    let folder = db.join("local");
    ordinary(&folder, true)?;
    let path = folder.join("default.sqlite3");
    ordinary(&path, false)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        // 前进程已退出，不把未检查点的日志当作一份完整的静态库。
        match fs::symlink_metadata(folder.join(format!("default.sqlite3{suffix}"))) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(BAD.into()),
        }
    }
    let canonical = path.canonicalize().map_err(|_| BAD)?;
    let mut uri = tauri::Url::from_file_path(canonical).map_err(|_| BAD)?;
    if uri.has_host() {
        return Err(BAD.into());
    }
    uri.set_query(Some("mode=ro&immutable=1"));
    let db = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| BAD)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(|_| BAD)?;
    Ok(db)
}

pub(in crate::trial) fn verify(
    base: &Path,
    prior: u32,
    digest: &str,
    rt: &Runtime,
) -> Result<(), String> {
    let dir = base.join(format!("Ronghe-Trial-Check-{prior}"));
    ordinary(&dir, true)?;
    let report = dir.join("report.json");
    ordinary(&report, false)?;
    if fs::metadata(&report).map_err(|_| BAD)?.len() > 2 * 1024 * 1024 {
        return Err(BAD.into());
    }
    let bytes = fs::read(&report).map_err(|_| BAD)?;
    if sha256_hex(&bytes) != digest {
        return Err(BAD.into());
    }
    let report: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    let rows = report["artifacts"].as_array().ok_or(BAD)?;
    if rows.len() != 3
        || report["verified"] != true
        || report["negative_cases"] != negative::CASES.len()
        || report["architecture"] != std::env::consts::ARCH
        || report["os"] != std::env::consts::OS
    {
        return Err(BAD.into());
    }
    let root = crate::paths::data_root(&dir);
    ordinary(&root, true)?;
    let artifacts = root.join("artifacts");
    ordinary(&artifacts, true)?;
    let db = history(&root)?;
    let negative = negative::collect(&db, rt).map_err(|_| BAD)?;
    if report["negative_evidence"] != Value::Array(negative) {
        return Err(BAD.into());
    }
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM recovery_intents", [], |row| {
            row.get(0)
        })
        .map_err(|_| BAD)?;
    if count != 3 {
        return Err(BAD.into());
    }
    for (row, (id, kind, ext)) in rows.iter().zip([
        ("A", "recon", "xlsx"),
        ("C", "weekly", "pptx"),
        ("D", "minutes", "docx"),
    ]) {
        let file = format!("荣赫试用-{id}.{ext}");
        let target = artifacts.join(&file);
        ordinary(&target, false)?;
        let task = row["task_id"]
            .as_str()
            .filter(|s| s.starts_with("check-"))
            .ok_or(BAD)?;
        let request = row["request_id"]
            .as_str()
            .filter(|s| s.starts_with("publish-"))
            .ok_or(BAD)?;
        let (data,payload):(String,Vec<u8>)=db.query_row(
            "SELECT j.data,d.payload FROM recovery_intents i
             JOIN tasks t ON t.task_id=i.task_id AND t.status='done'
             JOIN office_jobs j ON j.task_id=i.task_id
             JOIN office_drafts d ON d.task_id=i.task_id AND d.revision=1 AND d.sha256=i.payload_digest
             WHERE i.tenant='local' AND i.subject='default' AND i.action='publish' AND i.status='confirmed'
             AND i.task_id=?1 AND i.request_id=?2 AND i.receipt_id=?3 AND i.target_path=?4 AND i.payload_digest=?5",
            params![task,request,row["receipt"].as_str().ok_or(BAD)?,target.to_str().ok_or(BAD)?,row["sha256"].as_str().ok_or(BAD)?],
            |r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|BAD)?;
        let record: Record = serde_json::from_str(&data).map_err(|_| BAD)?;
        let job = record.job;
        let skill = job.skill.as_ref().ok_or(BAD)?;
        let mut publication = job.receipt.as_ref().ok_or(BAD)?.clone();
        let receipt = std::mem::take(&mut publication.receipt_id);
        let inputs = rt
            .sample_files(id)?
            .into_iter()
            .map(|path| Source::open(path).map(|s| s.info.sha256))
            .collect::<Result<Vec<_>, _>>()?;
        if job.head.status != "done"
            || job.head.revision != 1
            || job.head.title != format!("{kind} 安装核对")
            || job.extension != ext
            || skill.kind != kind
            || skill.version != "1.0.0"
            || !skill.skill_id.starts_with("personal-")
            || job.inference.is_some()
            || summary(&job, &file, kind)? != *row
            || sha256_hex(&payload) != job.sha256
            || publication.revision != 1
            || publication.sha256 != job.sha256
            || publication.skill_digest != skill.digest
            || Path::new(&publication.target) != target
            || publication.inputs != inputs
            || format!("receipt-{}", sha256_hex(encoded(&publication)?.as_bytes())) != receipt
        {
            return Err(BAD.into());
        }
        files::verified_output(&target, &job.sha256)?;
    }
    Ok(())
}
