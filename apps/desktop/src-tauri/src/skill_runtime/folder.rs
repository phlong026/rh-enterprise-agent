//! 文件夹只能由系统选择器产生。前端只收到预检结果和一次性凭据，安装重新读取并核对。
use super::{Catalog, Inspection, TrialSkill, inspection, install_checked};
use crate::trial::session;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

mod archive;
mod native;
use archive::snapshot;
const FILENAME: &str = "selected-skill.zip";
const EXPIRED: &str = "本次预检已失效，请重新选择技能文件夹";
const TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, serde::Serialize)]
pub struct Review {
    #[serde(flatten)]
    inspection: Inspection,
    ticket: Option<String>,
}

struct Pending {
    workspace: PathBuf,
    scope: String,
    ticket: String,
    digest: String,
    folder: PathBuf,
    expires: Instant,
}

// 每个客户端仅保留最后一次选择。对话框未结束时，拒绝并行选择或安装。
#[derive(Default)]
struct Shelf(Mutex<Option<Pending>>);
static SHELF: Shelf = Shelf(Mutex::new(None));

fn check_scope(root: &Path, scope: &str) -> Result<(), String> {
    if session::scope(root)? != scope
        || session::current_identity()?.is_some_and(|s| s.isolated.is_some())
    {
        return Err("工作区已变化或当前授权不允许个人技能，请重新核对".into());
    }
    Ok(())
}

impl Shelf {
    fn inspect(
        &self,
        root: &Path,
        scope: &str,
        choose: impl FnOnce() -> Result<Option<PathBuf>, String>,
    ) -> Result<Option<Review>, String> {
        check_scope(root, scope)?;
        let mut slot = self.0.try_lock().map_err(|_| "上一次技能选择尚未完成")?;
        *slot = None;
        let Some(folder) = choose()? else {
            return Ok(None);
        };
        check_scope(root, scope)?;
        let bytes = snapshot(&folder)?;
        let inspection = super::inspect(root, FILENAME, &bytes)?;
        session::with_current(root, scope, || {
            let ticket = if inspection.duplicate {
                None
            } else {
                let ticket = crate::crypto::random_token("skill-folder")?;
                *slot = Some(Pending {
                    workspace: root.into(),
                    scope: scope.into(),
                    ticket: ticket.clone(),
                    digest: inspection.item.skill.digest.clone(),
                    folder,
                    expires: Instant::now() + TTL,
                });
                Some(ticket)
            };
            Ok(Some(Review { inspection, ticket }))
        })
    }

    fn install(
        &self,
        root: &Path,
        scope: &str,
        ticket: &str,
        digest: &str,
    ) -> Result<Vec<TrialSkill>, String> {
        check_scope(root, scope)?;
        let mut slot = self.0.try_lock().map_err(|_| EXPIRED)?;
        let Some(selected) = slot.as_ref() else {
            return Err(EXPIRED.into());
        };
        if selected.ticket != ticket || selected.scope != scope || selected.workspace != root {
            return Err(EXPIRED.into());
        }
        let selected = slot.take().ok_or(EXPIRED)?;
        if selected.digest != digest || Instant::now() >= selected.expires {
            return Err(EXPIRED.into());
        }
        let bytes = snapshot(&selected.folder)?;
        // 先按现有目录锁顺序刷新岗位授权。with_current 内不能再次打开目录或取会话。
        let db = Catalog::open(root)?;
        let row = inspection::candidate("personal", FILENAME, &bytes, db.policy.as_ref())?;
        session::with_current(root, scope, || {
            if Instant::now() >= selected.expires {
                return Err(EXPIRED.into());
            }
            install_checked(root, db, row, &bytes, digest)
        })
    }
}

pub(super) fn pick(root: &Path, scope: &str) -> Result<Option<Review>, String> {
    SHELF.inspect(root, scope, native::choose)
}

pub(super) fn confirm(
    root: &Path,
    scope: &str,
    ticket: &str,
    digest: &str,
) -> Result<Vec<TrialSkill>, String> {
    SHELF.install(root, scope, ticket, digest)
}

fn open_root(
    root: &Path,
    scope: &str,
    open: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if scope != "local" {
        return Err("受管工作区不开放包含历史版本的整份技能目录".into());
    }
    session::with_current(root, scope, || {
        let _guard = archive::guard_root(root)?;
        let skills = root.join("skills");
        let _skills = archive::ensure_dir(&skills)?;
        let personal = skills.join("personal");
        let _personal = archive::ensure_dir(&personal)?;
        open(&personal)
    })
}

pub(super) fn reveal(root: &Path, scope: &str) -> Result<(), String> {
    open_root(root, scope, native::open)
}

#[cfg(test)]
#[path = "folder_tests.rs"]
mod tests;
