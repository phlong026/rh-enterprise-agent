//! “正在生成”只在原处理者仍持有本轮文件锁时成立。显示历史不触发任务或改写事件。
use super::{DB, Header, Store, random_token, sha256_hex};
use std::{
    fs::{self, File, TryLockError},
    io::ErrorKind,
    path::PathBuf,
};

pub(super) const INTERRUPTED: &str =
    "上次生成中断，已保留原件和处理记录。请核对后手动生成，系统不会自动重发。";

pub(in crate::trial) struct Preparing {
    path: PathBuf,
    _lock: File,
}

fn marker(store: &Store, head: &Header, stamp: &str) -> PathBuf {
    // 路径只取固定长度的摘要，不能使用持久化的任务号或标记作为路径。
    let name = sha256_hex(format!("{}:{stamp}", head.id).as_bytes());
    store.path().with_file_name(format!(".{name}.draft"))
}

impl Preparing {
    pub(in crate::trial) fn begin(store: &Store, head: &mut Header) -> Result<Self, String> {
        let stamp = random_token("draft")?;
        let path = marker(store, head, &stamp);
        let file = File::create_new(&path).map_err(|_| DB)?;
        let guard = Self { path, _lock: file };
        guard._lock.try_lock().map_err(|_| DB)?;
        head.preparation = Some(stamp);
        Ok(guard)
    }
}

impl Drop for Preparing {
    fn drop(&mut self) {
        // 本轮独占随机文件，不会被下一轮复用。即使异常退出留下空文件，也不能证明仍在运行。
        if let Err(e) = fs::remove_file(&self.path) {
            if e.kind() != ErrorKind::NotFound {
                eprintln!("未能清理本轮空白进度标记，任务记录未受影响");
            }
        }
    }
}

pub(super) fn live(store: &Store, head: &Header) -> Result<bool, String> {
    let Some(stamp) = head.preparation.as_deref() else {
        return Ok(false);
    };
    let file = match File::open(marker(store, head, stamp)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(DB.into()),
    };
    // 只尝试共享锁，不阻塞读历史，也不会让两个同时查历史的窗口彼此误判。
    match file.try_lock_shared() {
        Err(TryLockError::WouldBlock) => Ok(true),
        Ok(()) => Ok(false),
        Err(TryLockError::Error(_)) => Err(DB.into()),
    }
}

pub(super) fn display(store: &Store, head: &mut Header) -> Result<(), String> {
    if head.status == "preparing" && !live(store, head)? {
        head.status = "interrupted".into();
        head.progress = None;
    }
    head.preparation = None;
    Ok(())
}
