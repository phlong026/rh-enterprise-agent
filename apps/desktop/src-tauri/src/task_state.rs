//! 任务状态投影与生效回执（R04 / T04 / AC04A、AC04B）。
//!
//! 纯函数式投影器：事件流 → 任务视图。规则（PDF 模块 A/D）：
//! - 未知主版本：拒绝且不改本会话状态（AC04B，不写本会话）
//! - 重复序号同载荷：忽略（重复事件没有重复效果）
//! - 重复序号异载荷：冲突拒绝
//! - 序号缺口：不推进，调用方签发加载请求补齐
//! 回执校验绑定身份、技能版本、载荷摘要与策略版本。

use serde::Serialize;

/// 与 docs/protocol.md 同步的协议主版本
pub const PROTOCOL_MAJOR: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Created,
    Running,
    WaitingConfirm,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskEvent {
    pub task_id: String,
    pub seq: u64,
    pub kind: String,
    pub protocol_major: u32,
    /// 载荷摘要：同序号去重比较依据
    pub payload_digest: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepRecord {
    pub seq: u64,
    pub kind: String,
    pub payload_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskView {
    pub task_id: String,
    pub status: TaskStatus,
    pub last_seq: u64,
    pub steps: Vec<StepRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied,
    /// 重复事件：无重复效果
    DuplicateIgnored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// 未知主版本：不写本会话（AC04B）
    Incompatible { event_major: u32 },
    /// 序号缺口：期望 expected，收到 got；调用方签发加载请求补齐
    Gap { expected: u64, got: u64 },
    /// 同序号异载荷：数据冲突
    Conflict { seq: u64 },
}

fn status_for_kind(kind: &str) -> TaskStatus {
    match kind {
        "task.started" | "step.started" | "step.finished" => TaskStatus::Running,
        "draft.ready" => TaskStatus::WaitingConfirm,
        "task.done" => TaskStatus::Done,
        "task.failed" => TaskStatus::Failed,
        "task.cancelled" => TaskStatus::Cancelled,
        _ => TaskStatus::Running,
    }
}

/// 事件 → 视图投影器；同一事件序列得到同一视图（确定性，AC04A）。
#[derive(Debug, Clone)]
pub struct TaskProjector {
    task_id: String,
    view: TaskView,
}

impl TaskProjector {
    pub fn new(task_id: impl Into<String>) -> Self {
        let task_id = task_id.into();
        Self {
            view: TaskView {
                task_id: task_id.clone(),
                status: TaskStatus::Created,
                last_seq: 0,
                steps: Vec::new(),
            },
            task_id,
        }
    }

    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    pub fn view(&self) -> &TaskView {
        &self.view
    }

    /// 应用一条事件；返回结果或拒绝原因。被拒绝时投影器状态不变。
    pub fn apply(&mut self, event: &TaskEvent) -> Result<ApplyOutcome, Rejection> {
        if event.task_id != self.task_id {
            return Err(Rejection::Conflict { seq: event.seq });
        }
        if event.protocol_major != PROTOCOL_MAJOR {
            return Err(Rejection::Incompatible {
                event_major: event.protocol_major,
            });
        }
        let expected = self.view.last_seq + 1;
        if event.seq > expected {
            return Err(Rejection::Gap {
                expected,
                got: event.seq,
            });
        }
        if event.seq <= self.view.last_seq {
            // 已应用过的序号：同摘要忽略，异摘要冲突
            let known = self
                .view
                .steps
                .iter()
                .find(|s| s.seq == event.seq)
                .ok_or(Rejection::Conflict { seq: event.seq })?;
            if known.payload_digest == event.payload_digest && known.kind == event.kind {
                return Ok(ApplyOutcome::DuplicateIgnored);
            }
            return Err(Rejection::Conflict { seq: event.seq });
        }

        self.view.steps.push(StepRecord {
            seq: event.seq,
            kind: event.kind.clone(),
            payload_digest: event.payload_digest.clone(),
        });
        self.view.last_seq = event.seq;
        self.view.status = status_for_kind(&event.kind);
        Ok(ApplyOutcome::Applied)
    }

    /// 按序批量应用；任何拒绝立即上抛（调用方决定查单/补齐）。
    pub fn apply_all(&mut self, events: &[TaskEvent]) -> Result<Vec<ApplyOutcome>, Rejection> {
        events.iter().map(|e| self.apply(e)).collect()
    }
}

/// FNV-1a 64：无依赖的稳定摘要，用于加载请求号。
fn fnv1a(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 对外暴露的稳定 64 位摘要（FNV-1a）：模块内请求号与其他模块的临时标识共用。
pub fn stable_digest64(data: &[u8]) -> u64 {
    fnv1a(data)
}

/// 加载请求：从快照 lastSeq 补齐事件（PDF 模块 A：任务详情按 taskId 订阅，从快照 lastSeq 开始）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadRequest {
    pub request_id: String,
    pub task_id: String,
    pub from_seq: u64,
}

/// 签发加载请求号：同一 (任务, 进度, 会话) 稳定，不同输入不碰撞（64 位空间）。
pub fn issue_load_request(task_id: &str, last_seq: u64, session_salt: &str) -> LoadRequest {
    let digest = fnv1a(format!("{task_id}|{last_seq}|{session_salt}").as_bytes());
    LoadRequest {
        request_id: format!("lr-{digest:016x}"),
        task_id: task_id.to_string(),
        from_seq: last_seq + 1,
    }
}

/// 回执必须匹配的期望：身份、技能版本、载荷摘要与策略版本四项绑定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadExpectation {
    pub subject: String,
    pub skill_version: String,
    pub payload_digest: String,
    pub policy_version: String,
}

/// 子进程/网关返回的生效回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadReceipt {
    pub request_id: String,
    pub subject: String,
    pub skill_version: String,
    pub payload_digest: String,
    pub policy_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiptError {
    /// 回执不属于本次请求号：忽略并继续等待
    UnknownRequest,
    /// 某绑定项不符：字段名列出
    Mismatch { fields: Vec<&'static str> },
}

/// 按请求号与四项期望验回执（PDF：按身份、版本、摘要与策略验回执）。
pub fn verify_receipt(
    receipt: &LoadReceipt,
    request: &LoadRequest,
    expect: &LoadExpectation,
) -> Result<(), ReceiptError> {
    if receipt.request_id != request.request_id {
        return Err(ReceiptError::UnknownRequest);
    }
    let mut mismatch: Vec<&'static str> = Vec::new();
    if receipt.subject != expect.subject {
        mismatch.push("subject");
    }
    if receipt.skill_version != expect.skill_version {
        mismatch.push("skill_version");
    }
    if receipt.payload_digest != expect.payload_digest {
        mismatch.push("payload_digest");
    }
    if receipt.policy_version != expect.policy_version {
        mismatch.push("policy_version");
    }
    if mismatch.is_empty() {
        Ok(())
    } else {
        Err(ReceiptError::Mismatch { fields: mismatch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(seq: u64, kind: &str, digest: &str) -> TaskEvent {
        TaskEvent {
            task_id: "t-1".into(),
            seq,
            kind: kind.into(),
            protocol_major: 1,
            payload_digest: digest.into(),
            payload: serde_json::json!({ "seq": seq }),
        }
    }

    fn replay(seqs: &[(u64, &str, &str)]) -> TaskView {
        let mut p = TaskProjector::new("t-1");
        for (seq, kind, digest) in seqs {
            p.apply(&ev(*seq, kind, digest)).unwrap();
        }
        p.view().clone()
    }

    #[test]
    fn ac04a_回放第1223条事件只显示三步() {
        let mut p = TaskProjector::new("t-1");
        assert_eq!(p.apply(&ev(1, "task.started", "d1")).unwrap(), ApplyOutcome::Applied);
        assert_eq!(p.apply(&ev(2, "step.started", "d2")).unwrap(), ApplyOutcome::Applied);
        // 第 2 条重发：同摘要忽略
        assert_eq!(p.apply(&ev(2, "step.started", "d2")).unwrap(), ApplyOutcome::DuplicateIgnored);
        assert_eq!(p.apply(&ev(3, "task.done", "d3")).unwrap(), ApplyOutcome::Applied);

        let view = p.view();
        assert_eq!(view.last_seq, 3);
        assert_eq!(view.steps.len(), 3);
        // 与无重复回放完全一致（同一任务状态相同）
        assert_eq!(*view, replay(&[(1, "task.started", "d1"), (2, "step.started", "d2"), (3, "task.done", "d3")]));
        assert_eq!(view.status, TaskStatus::Done);
    }

    #[test]
    fn ac04a_相同事件序列得到相同视图() {
        let a = replay(&[(1, "task.started", "d1"), (2, "draft.ready", "d2")]);
        let b = replay(&[(1, "task.started", "d1"), (2, "draft.ready", "d2")]);
        assert_eq!(a, b);
        assert_eq!(a.status, TaskStatus::WaitingConfirm);
    }

    #[test]
    fn ac04b_未知主版本不写本会话且可继续接收当前版本() {
        let mut p = TaskProjector::new("t-1");
        p.apply(&ev(1, "task.started", "d1")).unwrap();

        let mut foreign = ev(2, "step.started", "d2");
        foreign.protocol_major = 99;
        assert_eq!(
            p.apply(&foreign),
            Err(Rejection::Incompatible { event_major: 99 })
        );
        // 拒绝后状态不变
        assert_eq!(p.view().last_seq, 1);
        assert_eq!(p.view().steps.len(), 1);

        // 随后当前版本事件正常推进
        p.apply(&ev(2, "step.started", "d2")).unwrap();
        assert_eq!(p.view().last_seq, 2);
    }

    #[test]
    fn ac04b_跨会话迟到重复事件无重复效果() {
        let with_dup = replay(&[(1, "task.started", "d1"), (2, "step.started", "d2"), (2, "step.started", "d2")]);
        let without_dup = replay(&[(1, "task.started", "d1"), (2, "step.started", "d2")]);
        assert_eq!(with_dup, without_dup, "重复事件不得产生第二条记录");
    }

    #[test]
    fn 同序号异载荷被拒绝() {
        let mut p = TaskProjector::new("t-1");
        p.apply(&ev(1, "task.started", "d1")).unwrap();
        assert_eq!(
            p.apply(&ev(1, "task.started", "篡改")),
            Err(Rejection::Conflict { seq: 1 })
        );
        assert_eq!(p.view().steps.len(), 1);
    }

    #[test]
    fn 序号缺口不推进并请求补齐() {
        let mut p = TaskProjector::new("t-1");
        p.apply(&ev(1, "task.started", "d1")).unwrap();
        assert_eq!(
            p.apply(&ev(3, "task.done", "d3")),
            Err(Rejection::Gap { expected: 2, got: 3 })
        );
        assert_eq!(p.view().last_seq, 1);
        // 补齐后继续
        p.apply(&ev(2, "step.started", "d2")).unwrap();
        p.apply(&ev(3, "task.done", "d3")).unwrap();
        assert_eq!(p.view().last_seq, 3);
        assert_eq!(p.view().steps.len(), 3);
    }

    #[test]
    fn 加载请求号稳定且随输入变化() {
        let a = issue_load_request("t-1", 5, "session-a");
        let b = issue_load_request("t-1", 5, "session-a");
        assert_eq!(a, b, "同任务同进度同会话请求号稳定");
        assert_eq!(a.from_seq, 6);
        let c = issue_load_request("t-1", 6, "session-a");
        assert_ne!(a.request_id, c.request_id);
        let d = issue_load_request("t-1", 5, "session-b");
        assert_ne!(a.request_id, d.request_id);
    }

    #[test]
    fn 回执四项一致通过且任一不符拒绝() {
        let request = issue_load_request("t-1", 5, "session-a");
        let expect = LoadExpectation {
            subject: "acme/alice".into(),
            skill_version: "weekly-report@2".into(),
            payload_digest: "sha:abc".into(),
            policy_version: "p-7".into(),
        };
        let good = LoadReceipt {
            request_id: request.request_id.clone(),
            subject: "acme/alice".into(),
            skill_version: "weekly-report@2".into(),
            payload_digest: "sha:abc".into(),
            policy_version: "p-7".into(),
        };
        assert_eq!(verify_receipt(&good, &request, &expect), Ok(()));

        // 换身份拒绝
        let mut bad = good.clone();
        bad.subject = "acme/bob".into();
        assert_eq!(
            verify_receipt(&bad, &request, &expect),
            Err(ReceiptError::Mismatch { fields: vec!["subject"] })
        );

        // 换策略版本拒绝
        let mut bad = good;
        bad.policy_version = "p-8".into();
        assert_eq!(
            verify_receipt(&bad, &request, &expect),
            Err(ReceiptError::Mismatch { fields: vec!["policy_version"] })
        );

        // 未知请求号：忽略等待正确回执
        let mut stray = LoadReceipt {
            request_id: "lr-其他请求".into(),
            subject: expect.subject.clone(),
            skill_version: expect.skill_version.clone(),
            payload_digest: expect.payload_digest.clone(),
            policy_version: expect.policy_version.clone(),
        };
        stray.request_id = "lr-0000000000000000".into();
        assert_eq!(
            verify_receipt(&stray, &request, &expect),
            Err(ReceiptError::UnknownRequest)
        );
    }
}
