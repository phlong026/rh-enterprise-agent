//! 进度由已提交的任务事件生成。窗口通知不携带任务、工作区或业务内容。
use super::{DB, Header, Job, STALE, Store};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
use tauri::Emitter;

static WINDOW: OnceLock<tauri::AppHandle> = OnceLock::new();

pub(crate) fn observe_changes(app: &tauri::AppHandle) {
    WINDOW.get_or_init(|| app.clone());
}

pub(super) fn changed() {
    if let Some(app) = WINDOW.get() {
        if app.emit_to("main", "trial-history-changed", ()).is_err() {
            eprintln!("今日任务刷新通知未送达，稍后可从任务历史重新读取");
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    phase: String,
    label: String,
    completed: usize,
    total: usize,
}

impl Progress {
    fn at(phase: &str, label: &str, completed: usize, total: usize) -> Self {
        Self {
            phase: phase.into(),
            label: label.into(),
            completed,
            total,
        }
    }

    pub(super) fn committed(job: &Job, status: &str, event: &str) -> Option<Self> {
        if status != "preparing" {
            return None;
        }
        if event == "draft.started" {
            return Some(Self::at("checking", "核对所选材料与技能", 0, 0));
        }
        let batch = job.batch.as_ref()?;
        let total = batch.actions.len();
        let n = batch.completed.len();
        if event == "model.planning" {
            return Some(Self::at("planning", "等待本机模型核对处理方案", n, total));
        }
        let (phase, label) = match batch.actions.get(n) {
            Some(action) if action == super::workflow::VERIFY => ("verifying", action.as_str()),
            Some(action) => ("executing", action.as_str()),
            None => ("verifying", "复核技能状态并保存草稿"),
        };
        Some(Self::at(phase, label, n, total))
    }
}

// 复核等待只在实际请求存活时显示为处理中。重启后仍是待确认，且只能核对原请求。
// 按工作区、任务和本次模型意图的代次匹配，不能把陈旧或跨工作区的请求标成执行中。
#[derive(Clone, PartialEq)]
struct ReviewKey {
    path: PathBuf,
    id: String,
    generation: u64,
}

pub(super) struct Reviewing(ReviewKey);
static REVIEWS: Mutex<Vec<ReviewKey>> = Mutex::new(Vec::new());
impl Reviewing {
    pub(super) fn begin(store: &Store, h: &Header) -> Result<Self, String> {
        let key = ReviewKey {
            path: store.path().to_owned(),
            id: h.id.clone(),
            generation: h.generation + 1,
        };
        let mut running = REVIEWS.lock().map_err(|_| DB)?;
        if running.contains(&key) {
            return Err(STALE.into());
        }
        running.push(key.clone());
        Ok(Self(key))
    }

    pub(super) fn display(store: &Store, heads: &mut [Header]) -> Result<(), String> {
        let running = REVIEWS.lock().map_err(|_| DB)?;
        for key in running.iter().filter(|k| k.path == store.path()) {
            if let Some(h) = heads
                .iter_mut()
                .find(|h| h.id == key.id && h.generation == key.generation && h.status == "review")
            {
                h.progress = Some(Progress::at("inference", "等待模型复核已确认的数字", 0, 0));
            }
        }
        Ok(())
    }
}

impl Drop for Reviewing {
    fn drop(&mut self) {
        let mut running = REVIEWS.lock().unwrap_or_else(|poison| poison.into_inner());
        running.retain(|key| key != &self.0);
        drop(running);
        changed();
    }
}
