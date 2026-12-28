//! 分离恢复与操作查单（R21 / T21 / AC21A、AC21B、V2-11）。
//!
//! 记录意图、请求号（幂等键）与载荷摘要：
//! - 并发同键同载荷：只执行一次，同一回执；同键异载荷拒绝（AC21A）。
//! - 回执丢失后重启：先显示待核对，未查清前零重发（AC21B）。
//! - 按意图与摘要查单：归属确定只补回执（不重复写），无法确认则挂起（V2-11）。
//! - 界面回放历史只读，不触发任何动作（AC21B、V2-11）。

use serde::Serialize;

use crate::task_state::stable_digest64;

/// 操作意图：请求号即幂等键，绑定任务、动作、载荷摘要与目标。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OperationIntent {
    pub request_id: String,
    pub task_id: String,
    pub action: String,
    pub payload_digest: String,
    pub target: String,
    pub created_at: u64,
}

/// 执行回执：同一请求号与摘要恒定生成同一回执号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub receipt_id: String,
    pub request_id: String,
    pub task_id: String,
    pub action: String,
    pub payload_digest: String,
    pub target: String,
}

fn receipt_for(intent: &OperationIntent) -> Receipt {
    let digest = stable_digest64(
        format!(
            "{}|{}|{}|{}",
            intent.request_id, intent.task_id, intent.action, intent.payload_digest
        )
        .as_bytes(),
    );
    Receipt {
        receipt_id: format!("rcpt-{digest:016x}"),
        request_id: intent.request_id.clone(),
        task_id: intent.task_id.clone(),
        action: intent.action.clone(),
        payload_digest: intent.payload_digest.clone(),
        target: intent.target.clone(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OperationStatus {
    /// 已记录意图，尚未执行
    Pending,
    /// 已执行并持有回执
    Executed { receipt: Receipt },
    /// 结果未知（如回执丢失）：挂起待核对，未查清前零重发
    NeedsReview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntentRecord {
    pub intent: OperationIntent,
    pub status: OperationStatus,
}

/// 只读回放事件：回放旧任务时仅展示历史，不触发执行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplayEvent {
    pub request_id: String,
    pub action: String,
    pub target: String,
    pub payload_digest: String,
    pub status: String,
    pub receipt_id: Option<String>,
    /// 固定为 true：界面回放只读
    pub read_only: bool,
}

/// 查单证据：对目标现场核实的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetEvidence {
    /// 目标已存在且摘要与意图一致（归属确定）
    Confirmed { target_digest: String },
    /// 目标不存在或不一致（无法确认归属）
    Unconfirmed,
}

#[derive(Debug, Default)]
pub struct RecoveryStore {
    records: Vec<IntentRecord>,
    /// 实际执行次数（防止重复执行的硬计数）
    pub executions: u32,
    /// 补回执次数（补回执不产生新执行）
    pub receipts_completed: u32,
}

impl RecoveryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn find(&self, request_id: &str) -> Option<&IntentRecord> {
        self.records.iter().find(|r| r.intent.request_id == request_id)
    }

    /// 记录意图：同键同载荷幂等；同键异载荷拒绝（AC21A）。
    pub fn record_intent(&mut self, intent: OperationIntent) -> Result<OperationStatus, String> {
        if let Some(existing) = self.find(&intent.request_id) {
            if existing.intent.payload_digest != intent.payload_digest
                || existing.intent.action != intent.action
                || existing.intent.target != intent.target
                || existing.intent.task_id != intent.task_id
            {
                return Err(format!(
                    "同键异载荷拒绝：请求号 {} 已绑定不同动作/摘要/目标",
                    intent.request_id
                ));
            }
            return Ok(existing.status.clone());
        }
        self.records.push(IntentRecord {
            intent,
            status: OperationStatus::Pending,
        });
        Ok(OperationStatus::Pending)
    }

    /// 执行已记录意图：
    /// - 已执行（有回执）→ 返回同一回执，不重复执行；
    /// - 待核对（结果未知）→ 拒绝重发，零执行；
    /// - 待执行 → 执行恰好一次；`outcome_known=false` 模拟回执丢失 → 待核对。
    pub fn execute_recorded(
        &mut self,
        request_id: &str,
        outcome_known: bool,
    ) -> Result<OperationStatus, String> {
        let idx = self
            .records
            .iter()
            .position(|r| r.intent.request_id == request_id)
            .ok_or_else(|| format!("未找到意图: {request_id}"))?;

        match &self.records[idx].status {
            OperationStatus::Executed { receipt } => Ok(OperationStatus::Executed {
                receipt: receipt.clone(),
            }),
            OperationStatus::NeedsReview => {
                Err("结果未知，挂起待核对：未查清前零重发、零重写".into())
            }
            OperationStatus::Pending => {
                self.executions += 1;
                let intent = self.records[idx].intent.clone();
                let status = if outcome_known {
                    OperationStatus::Executed {
                        receipt: receipt_for(&intent),
                    }
                } else {
                    OperationStatus::NeedsReview
                };
                self.records[idx].status = status.clone();
                Ok(status)
            }
        }
    }

    /// 便捷单次提交：同键同载荷只执行一次（并发/重试多次提交等价）。
    pub fn submit(&mut self, intent: OperationIntent, outcome_known: bool) -> Result<OperationStatus, String> {
        let request_id = intent.request_id.clone();
        self.record_intent(intent)?;
        self.execute_recorded(&request_id, outcome_known)
    }

    /// 重启恢复：列出所有待核对请求（先显示待核对，绝不自动重发）。
    pub fn pending_review_after_restart(&self) -> Vec<String> {
        self.records
            .iter()
            .filter(|r| r.status == OperationStatus::NeedsReview)
            .map(|r| r.intent.request_id.clone())
            .collect()
    }

    /// 按意图与摘要查单：归属确定（目标摘要与意图一致）→ 只补回执；
    /// 无法确认 → 保持挂起（不重复写）（V2-11）。
    pub fn resolve_with_evidence(
        &mut self,
        request_id: &str,
        evidence: TargetEvidence,
    ) -> Result<OperationStatus, String> {
        let idx = self
            .records
            .iter()
            .position(|r| r.intent.request_id == request_id)
            .ok_or_else(|| format!("未找到意图: {request_id}"))?;
        match &self.records[idx].status {
            OperationStatus::NeedsReview => {
                let intent = self.records[idx].intent.clone();
                match evidence {
                    TargetEvidence::Confirmed { target_digest }
                        if target_digest == intent.payload_digest =>
                    {
                        // 归属确定：只补回执，不产生新执行
                        let receipt = receipt_for(&intent);
                        self.receipts_completed += 1;
                        self.records[idx].status = OperationStatus::Executed {
                            receipt: receipt.clone(),
                        };
                        Ok(OperationStatus::Executed { receipt })
                    }
                    _ => {
                        // 无法确认：继续挂起，不重复写
                        Ok(OperationStatus::NeedsReview)
                    }
                }
            }
            other => Ok(other.clone()),
        }
    }

    /// 只读回放旧任务：仅展示历史状态，不触发任何执行（V2-11）。
    pub fn replay_task(&self, task_id: &str) -> Vec<ReplayEvent> {
        self.records
            .iter()
            .filter(|r| r.intent.task_id == task_id)
            .map(|r| {
                let (status, receipt_id) = match &r.status {
                    OperationStatus::Pending => ("pending".to_string(), None),
                    OperationStatus::Executed { receipt } => {
                        ("executed".to_string(), Some(receipt.receipt_id.clone()))
                    }
                    OperationStatus::NeedsReview => ("needs_review".to_string(), None),
                };
                ReplayEvent {
                    request_id: r.intent.request_id.clone(),
                    action: r.intent.action.clone(),
                    target: r.intent.target.clone(),
                    payload_digest: r.intent.payload_digest.clone(),
                    status,
                    receipt_id,
                    read_only: true,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(req: &str, digest: &str) -> OperationIntent {
        OperationIntent {
            request_id: req.into(),
            task_id: "t-publish".into(),
            action: "finalize".into(),
            payload_digest: digest.into(),
            target: "outputs/report.docx".into(),
            created_at: 1_000,
        }
    }

    #[test]
    fn ac21a_并发同键同载荷只执行一次同一回执_同键异载荷拒绝() {
        let mut store = RecoveryStore::new();

        // 并发同键同载荷：两次提交
        let s1 = store.submit(intent("req-1", "pl-d1"), true).unwrap();
        let s2 = store.submit(intent("req-1", "pl-d1"), true).unwrap();

        let (r1, r2) = match (&s1, &s2) {
            (
                OperationStatus::Executed { receipt: a },
                OperationStatus::Executed { receipt: b },
            ) => (a.clone(), b.clone()),
            other => panic!("应为已执行状态: {other:?}"),
        };
        assert_eq!(r1, r2, "同一回执");
        assert_eq!(store.executions, 1, "只执行一次");
        assert_eq!(r1.request_id, "req-1");

        // 跨会话重查（同一持久化存储再次查询）：同一回执，不再执行
        let requery = store.submit(intent("req-1", "pl-d1"), true).unwrap();
        assert_eq!(requery, s1);
        assert_eq!(store.executions, 1);

        // 同键异载荷：拒绝
        let err = store.submit(intent("req-1", "pl-d2"), true).unwrap_err();
        assert!(err.contains("同键异载荷"), "实际: {err}");
        assert_eq!(store.executions, 1);

        // 同键但动作/目标变化同样拒绝
        let mut other_target = intent("req-1", "pl-d1");
        other_target.target = "outputs/other.docx".into();
        assert!(store.submit(other_target, true).is_err());
        assert_eq!(store.executions, 1);
    }

    #[test]
    fn ac21b_回执丢失后重启先显示待核对未查清前零重发() {
        let mut store = RecoveryStore::new();
        // 执行成功但回执丢失（outcome_known=false）
        let s = store.submit(intent("req-2", "pl-d3"), false).unwrap();
        assert_eq!(s, OperationStatus::NeedsReview);
        assert_eq!(store.executions, 1, "动作实际已执行一次");

        // 模拟重启：先显示待核对
        let pending = store.pending_review_after_restart();
        assert_eq!(pending, vec!["req-2".to_string()]);

        // 未查清前尝试重发：拒绝且零重发
        let err = store.execute_recorded("req-2", true).unwrap_err();
        assert!(err.contains("待核对"), "实际: {err}");
        assert_eq!(store.executions, 1, "零重发");

        // 再次提交同键同载荷：被拒绝（待核对期间零重发），不重新执行
        let err2 = store.submit(intent("req-2", "pl-d3"), true).unwrap_err();
        assert!(err2.contains("待核对"), "实际: {err2}");
        assert_eq!(store.executions, 1);
    }

    #[test]
    fn v2_11_回放旧任务只读_按意图与摘要查单_归属确定只补回执_无法确认挂起() {
        let mut store = RecoveryStore::new();
        // 旧任务已执行并持有回执
        let s = store.submit(intent("req-old", "pl-old"), true).unwrap();
        let old_receipt = match s {
            OperationStatus::Executed { receipt } => receipt,
            other => panic!("应为已执行: {other:?}"),
        };
        // 新任务：发布成功但回执丢失
        store.submit(intent("req-new", "pl-new"), false).unwrap();
        assert_eq!(store.executions, 2);

        // 回放旧任务：只读，展示历史回执，不触发执行
        let replay = store.replay_task("t-publish");
        assert_eq!(replay.len(), 2);
        assert!(replay.iter().all(|e| e.read_only));
        let old = replay.iter().find(|e| e.request_id == "req-old").unwrap();
        assert_eq!(old.status, "executed");
        assert_eq!(old.receipt_id.as_deref(), Some(old_receipt.receipt_id.as_str()));
        assert_eq!(store.executions, 2, "回放不触发执行");

        // 查单：无法确认 → 挂起，不重复写
        let unresolved = store
            .resolve_with_evidence("req-new", TargetEvidence::Unconfirmed)
            .unwrap();
        assert_eq!(unresolved, OperationStatus::NeedsReview);
        assert_eq!(store.executions, 2);

        // 查单：目标摘要与意图不一致 → 无法确认归属 → 挂起
        let wrong = store
            .resolve_with_evidence(
                "req-new",
                TargetEvidence::Confirmed {
                    target_digest: "pl-其他".into(),
                },
            )
            .unwrap();
        assert_eq!(wrong, OperationStatus::NeedsReview);
        assert_eq!(store.executions, 2);

        // 查单：摘要一致（归属确定）→ 只补回执，不重复写
        let resolved = store
            .resolve_with_evidence(
                "req-new",
                TargetEvidence::Confirmed {
                    target_digest: "pl-new".into(),
                },
            )
            .unwrap();
        match resolved {
            OperationStatus::Executed { receipt } => {
                assert_eq!(receipt.request_id, "req-new");
                assert_eq!(receipt.payload_digest, "pl-new");
            }
            other => panic!("应补回执: {other:?}"),
        }
        assert_eq!(store.executions, 2, "补回执不产生新执行");
        assert_eq!(store.receipts_completed, 1);
        assert!(store.pending_review_after_restart().is_empty());
    }
}
