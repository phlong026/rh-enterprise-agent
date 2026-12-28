//! 今日任务分组与核验驱动推进（R07 / T07 / AC07A、AC07B）。
//!
//! 分组只认核验后的事件投影结果：待确认（draft.ready）、处理中（Created/Running）、
//! 已完成/历史（Done/Failed/Cancelled）。重复与陈旧事件不得改变分组或重复计数（AC07B）。

use serde::Serialize;

use crate::task_state::{ApplyOutcome, TaskEvent, TaskProjector, TaskStatus};

/// 今日任务看板：三组展示，失败与取消保留在已完成区并带状态标记（历史可见）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct TodayBoard {
    pub waiting_confirm: Vec<TaskCard>,
    pub running: Vec<TaskCard>,
    pub done: Vec<TaskCard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskCard {
    pub task_id: String,
    pub title: String,
    pub status: TaskStatus,
    pub last_seq: u64,
}

/// 从 (task_id, 标题, 事件流) 构建看板；每个任务独立投影，交错推进互不影响（AC07A）。
/// 保留持久化 task_id，空事件流也不再回退为标题（修复 PR#7 P1）。
pub fn board_from(tasks: &[(String, String, Vec<TaskEvent>)]) -> TodayBoard {
    let mut board = TodayBoard::default();
    for (task_id, title, events) in tasks {
        let mut projector = TaskProjector::new(task_id.clone());
        // 投影器逐条应用；被拒绝的陈旧/冲突事件不影响看板（AC07B 的核心保证）
        for ev in events {
            let _ = projector.apply(ev);
        }
        let view = projector.view().clone();
        let card = TaskCard {
            task_id: task_id.clone(),
            title: title.clone(),
            status: view.status,
            last_seq: view.last_seq,
        };
        match view.status {
            TaskStatus::WaitingConfirm => board.waiting_confirm.push(card),
            TaskStatus::Created | TaskStatus::Running => board.running.push(card),
            TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled => board.done.push(card),
        }
    }
    board
}

/// 生成下一条核验事件的辅助：seq = 当前 +1，摘要带种类与单调计数。
pub fn next_event(task_id: &str, last_seq: u64, kind: &str, tick: u64) -> TaskEvent {
    TaskEvent {
        task_id: task_id.to_string(),
        seq: last_seq + 1,
        kind: kind.to_string(),
        protocol_major: 1,
        payload_digest: format!("{kind}:{tick}"),
        payload: serde_json::json!({ "kind": kind, "tick": tick }),
    }
}

/// 推进一次；返回 (结果, 新序号)。失败返回 Err 由调用方落库为失败事件。
pub fn apply_advance(
    projector: &mut TaskProjector,
    kind: &str,
    tick: u64,
) -> Result<u64, String> {
    let last = projector.view().last_seq;
    let ev = next_event(projector.task_id(), last, kind, tick);
    match projector.apply(&ev) {
        Ok(ApplyOutcome::Applied) => Ok(ev.seq),
        Ok(ApplyOutcome::DuplicateIgnored) => Ok(last),
        Err(e) => Err(format!("推进被拒绝: {e:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events_for(task_id: &str, steps: &[(&str, u64)]) -> (String, String, Vec<TaskEvent>) {
        let mut out = Vec::new();
        for (i, (kind, tick)) in steps.iter().enumerate() {
            out.push(TaskEvent {
                task_id: task_id.to_string(),
                seq: (i + 1) as u64,
                kind: (*kind).to_string(),
                protocol_major: 1,
                payload_digest: format!("{kind}:{tick}"),
                payload: serde_json::json!({}),
            });
        }
        (task_id.to_string(), task_id.to_string(), out)
    }

    #[test]
    fn ac07a_两任务交错推进各归正确分组() {
        let weekly = events_for(
            "t-weekly",
            &[
                ("task.started", 1),
                ("step.started", 2),
                ("draft.ready", 3),
            ],
        );
        let audit = events_for(
            "t-audit",
            &[("task.started", 1), ("draft.ready", 2), ("task.done", 3)],
        );

        let board = board_from(&[weekly, audit]);
        // 周报停在待确认（草稿只出现在待确认组）
        assert_eq!(board.waiting_confirm.len(), 1);
        assert_eq!(board.waiting_confirm[0].task_id, "t-weekly");
        // 对账已完成
        assert_eq!(board.done.len(), 1);
        assert_eq!(board.done[0].task_id, "t-audit");
        assert_eq!(board.running.len(), 0);
    }

    #[test]
    fn ac07b_陈旧完成事件不回跳不重复计数() {
        let (id, title, mut events) = events_for(
            "t-audit",
            &[
                ("task.started", 1),
                ("draft.ready", 2),
                ("task.done", 3),
            ],
        );

        let board_before = board_from(&[(id.clone(), title.clone(), events.clone())]);
        assert_eq!(board_before.done.len(), 1);

        // 模拟旧页面迟到重发 task.done（同序号同摘要 → 忽略；异摘要 → 拒绝）
        let stale_dup = TaskEvent {
            seq: 3,
            kind: "task.done".into(),
            payload_digest: "task.done:3".into(),
            ..events[2].clone()
        };
        events.push(stale_dup);
        let board_after_dup = board_from(&[(id.clone(), title.clone(), events.clone())]);
        assert_eq!(board_after_dup, board_before, "重复完成事件不得重复计数");

        let mut stale_conflict = events[2].clone();
        stale_conflict.payload_digest = "篡改摘要".into();
        events.push(stale_conflict);
        let board_after_conflict = board_from(&[(id, title, events)]);
        assert_eq!(board_after_conflict, board_before, "冲突事件不得改变看板");
    }

    #[test]
    fn 推进生成合法下一序号且拒绝落到当前组之外() {
        let mut p = TaskProjector::new("t-x");
        let seq1 = apply_advance(&mut p, "task.started", 1).unwrap();
        assert_eq!(seq1, 1);
        let seq2 = apply_advance(&mut p, "draft.ready", 2).unwrap();
        assert_eq!(seq2, 2);
        assert_eq!(p.view().status, TaskStatus::WaitingConfirm);
        assert_eq!(p.view().last_seq, 2);
    }

    #[test]
    fn 未知种类按处理中兜底不崩() {
        let (id, title, events) = events_for("t-unknown", &[("mystery.kind", 1)]);
        let board = board_from(&[(id, title, events)]);
        assert_eq!(board.running.len(), 1);
    }

    #[test]
    fn 同名空事件任务保持各自唯一task_id() {
        let board = board_from(&[
            ("t-1".into(), "同名任务".into(), vec![]),
            ("t-2".into(), "同名任务".into(), vec![]),
        ]);
        assert_eq!(board.running.len(), 2);
        assert_eq!(board.running[0].task_id, "t-1");
        assert_eq!(board.running[1].task_id, "t-2");
    }
}
