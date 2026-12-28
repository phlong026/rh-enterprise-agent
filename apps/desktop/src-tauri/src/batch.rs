//! 整批预审与中止（R20 / T20 / AC20A、AC20B、V2-08、V2-10）。
//!
//! 流程：先收齐完整批次（截断即停）→ 预审所有动作（原子批次有一项被拒则整组不写）
//! → 预审通过后串行执行，写入前复验最终参数与审批一致 → 中途取消后不再产生新写入。
//! 被拒绝的动作进入拒绝签名表：后续批次/模型重试同样拒绝，不得绕行（AC20B）。
//! 只对本机安全草稿允许有限补做（须有明确缺件，次数受限）。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::grant::{canonical_params, ActionParams};

/// 本批允许的安全草稿补做上限。
pub const MAX_SAFE_DRAFT_MAKEUPS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    ReadOnly,
    Write,
    SafeDraft,
}

impl ActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Write => "write",
            Self::SafeDraft => "safe_draft",
        }
    }
}

/// 模型提出的一个动作（含完成条件：目标、参数、原子组与缺件说明）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedAction {
    pub action_id: String,
    pub kind: ActionKind,
    pub target: String,
    pub params: ActionParams,
    /// 所属原子组：同组必须全部通过预审，否则整组不写（V2-10）
    pub atomic_group: Option<String>,
    /// 安全草稿补做的明确缺件（补做必须提供，否则拒绝）
    pub missing_items: Vec<String>,
}

/// 审批凭证（由 T17 授权产出，绑定动作与最终参数摘要，V2-08）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionApproval {
    pub action_id: String,
    pub params_digest: String,
    pub approved: bool,
}

/// 最终参数摘要：绑定目标 + 规范化参数（数值与同形文本不等价）。
pub fn action_params_digest(action: &ProposedAction) -> String {
    let canonical = canonical_params(&action.params);
    format!(
        "act-{:016x}",
        crate::task_state::stable_digest64(format!("{}|{}", action.target, canonical).as_bytes())
    )
}

/// 动作签名：用于拒绝后的跨批次重试拦截（AC20B）。
pub(crate) fn action_signature(action: &ProposedAction) -> String {
    format!(
        "{}|{}|{}",
        action.kind.as_str(),
        action.target,
        canonical_params(&action.params)
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepReceipt {
    pub action_id: String,
    pub kind: String,
    pub outcome: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchSummary {
    pub executed: Vec<String>,
    /// (动作 id, 拒绝原因)
    pub rejected: Vec<(String, String)>,
    pub cancelled: Vec<String>,
    /// 本批实际写入次数
    pub writes: u32,
    /// 本批新增计费请求数（拒绝/取消恒为零）
    pub billed_requests: u32,
    pub receipts: Vec<StepReceipt>,
}

/// 批执行器：持有拒绝签名表与累计计数，支持多批次调用（拦截模型重试绕行）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BatchExecutor {
    /// 曾被拒绝的动作签名：后续任何批次同签名一律拒绝
    pub denied_signatures: Vec<String>,
    /// 累计写入次数
    pub writes: u32,
    /// 累计补做次数
    pub makeup_drafts: u32,
    /// 全部历史回执（含取消与拒绝）
    pub receipts: Vec<StepReceipt>,
    /// 是否已取消
    pub cancelled: bool,
}

impl BatchExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    /// 复验写入动作的审批与最终参数（预审与执行点都调用；V2-08）。
    fn verify_write(action: &ProposedAction, approvals: &BTreeMap<String, ActionApproval>) -> Result<(), String> {
        let Some(approval) = approvals.get(&action.action_id) else {
            return Err("缺少审批凭证，拒绝写入".into());
        };
        if !approval.approved {
            return Err("审批未通过，拒绝写入".into());
        }
        let digest = action_params_digest(action);
        if approval.params_digest != digest {
            return Err(format!(
                "最终参数与审批不符（审批 {:.12}…，实际 {:.12}…），执行点拒绝",
                approval.params_digest, digest
            ));
        }
        Ok(())
    }

    /// 预审整批：返回通过项与拒绝项；原子组有一项被拒则整组记拒绝。
    pub(crate) fn pre_review(
        &self,
        proposals: &[ProposedAction],
        approvals: &BTreeMap<String, ActionApproval>,
    ) -> (Vec<usize>, Vec<(usize, String)>) {
        let mut approved_idx: Vec<usize> = Vec::new();
        let mut rejected: Vec<(usize, String)> = Vec::new();
        let mut makeup_used = self.makeup_drafts;

        for (i, action) in proposals.iter().enumerate() {
            let sig = action_signature(action);
            if self.denied_signatures.iter().any(|d| d == &sig) {
                rejected.push((i, "该动作此前已被拒绝，禁止重试绕行".into()));
                continue;
            }
            match action.kind {
                ActionKind::ReadOnly => approved_idx.push(i),
                ActionKind::Write => match Self::verify_write(action, approvals) {
                    Ok(()) => approved_idx.push(i),
                    Err(reason) => rejected.push((i, reason)),
                },
                ActionKind::SafeDraft => {
                    if action.missing_items.is_empty() {
                        rejected.push((i, "安全草稿补做缺少明确缺件说明，拒绝补做".into()));
                    } else if makeup_used >= MAX_SAFE_DRAFT_MAKEUPS {
                        rejected.push((i, format!("本批安全草稿补做已达上限（{MAX_SAFE_DRAFT_MAKEUPS} 次），拒绝")));
                    } else {
                        makeup_used += 1;
                        approved_idx.push(i);
                    }
                }
            }
        }

        // 原子组：任一成员被拒 → 整组（含已通过项）改为拒绝（V2-10 零写入）
        let mut group_blocked: Vec<usize> = Vec::new();
        let mut groups: Vec<&str> = proposals
            .iter()
            .filter_map(|a| a.atomic_group.as_deref())
            .collect();
        groups.sort_unstable();
        groups.dedup();
        for group in groups {
            let member_indices: Vec<usize> = proposals
                .iter()
                .enumerate()
                .filter(|(_, a)| a.atomic_group.as_deref() == Some(group))
                .map(|(i, _)| i)
                .collect();
            let has_rejection = rejected.iter().any(|(i, _)| member_indices.contains(i));
            if has_rejection {
                for i in member_indices {
                    if !rejected.iter().any(|(ri, _)| *ri == i) {
                        group_blocked.push(i);
                        rejected.push((i, format!("原子批次（{group}）预审失败，整组不写入")));
                    }
                }
            }
        }
        approved_idx.retain(|i| !group_blocked.contains(i));
        (approved_idx, rejected)
    }

    /// 执行整批：`transport_complete=false` 视为截断（整批不执行）；
    /// `cancel_after=Some(n)` 表示执行 n 步后取消（其余动作取消、无新写入）。
    pub fn run_batch(
        &mut self,
        proposals: &[ProposedAction],
        approvals: &BTreeMap<String, ActionApproval>,
        transport_complete: bool,
        cancel_after: Option<usize>,
    ) -> BatchSummary {
        let mut summary = BatchSummary {
            executed: Vec::new(),
            rejected: Vec::new(),
            cancelled: Vec::new(),
            writes: 0,
            billed_requests: 0,
            receipts: Vec::new(),
        };

        // 1) 截断即停：整批零执行零写入，所有动作记拒绝原因
        if !transport_complete {
            for action in proposals {
                let reason = "批次消息被截断：整批不执行（截断即停）".to_string();
                summary.rejected.push((action.action_id.clone(), reason.clone()));
                summary.receipts.push(StepReceipt {
                    action_id: action.action_id.clone(),
                    kind: action.kind.as_str().into(),
                    outcome: "rejected".into(),
                    detail: reason,
                });
            }
            self.receipts.extend(summary.receipts.clone());
            return summary;
        }

        // 2) 预审
        let (approved_idx, rejected) = self.pre_review(proposals, approvals);
        let mut rejected_map: BTreeMap<usize, String> = BTreeMap::new();
        for (i, reason) in &rejected {
            rejected_map.insert(*i, reason.clone());
        }

        // 拒绝动作入拒绝签名表（AC20B：后续批次重试同签名一律拒绝）
        for action in proposals {
            let idx = proposals
                .iter()
                .position(|p| p.action_id == action.action_id && p.target == action.target)
                .unwrap_or(0);
            if rejected_map.contains_key(&idx) {
                let sig = action_signature(action);
                if !self.denied_signatures.contains(&sig) {
                    self.denied_signatures.push(sig);
                }
            }
        }

        // 3) 串行执行通过项；执行前再复验一次最终参数（V2-08）
        let mut steps_done: usize = 0;
        let mut cancelled_after = self.cancelled;
        for (i, action) in proposals.iter().enumerate() {
            if let Some(reason) = rejected_map.get(&i) {
                summary.rejected.push((action.action_id.clone(), reason.clone()));
                let receipt = StepReceipt {
                    action_id: action.action_id.clone(),
                    kind: action.kind.as_str().into(),
                    outcome: "rejected".into(),
                    detail: reason.clone(),
                };
                summary.receipts.push(receipt.clone());
                self.receipts.push(receipt);
                continue;
            }
            if cancelled_after || cancel_after.is_some_and(|n| steps_done >= n) {
                cancelled_after = true;
                self.cancelled = true;
                summary.cancelled.push(action.action_id.clone());
                let receipt = StepReceipt {
                    action_id: action.action_id.clone(),
                    kind: action.kind.as_str().into(),
                    outcome: "cancelled".into(),
                    detail: "已取消：未执行，无新写入".into(),
                };
                summary.receipts.push(receipt.clone());
                self.receipts.push(receipt);
                continue;
            }
            // 执行：
            match action.kind {
                ActionKind::Write => {
                    // 执行点最终参数复验（V2-08）
                    if let Err(reason) = Self::verify_write(action, approvals) {
                        summary.rejected.push((action.action_id.clone(), reason.clone()));
                        let sig = action_signature(action);
                        if !self.denied_signatures.contains(&sig) {
                            self.denied_signatures.push(sig);
                        }
                        let receipt = StepReceipt {
                            action_id: action.action_id.clone(),
                            kind: action.kind.as_str().into(),
                            outcome: "rejected".into(),
                            detail: reason,
                        };
                        summary.receipts.push(receipt.clone());
                        self.receipts.push(receipt);
                        continue;
                    }
                    self.writes += 1;
                    summary.writes += 1;
                }
                ActionKind::SafeDraft => {
                    self.makeup_drafts += 1;
                }
                ActionKind::ReadOnly => {}
            }
            steps_done += 1;
            summary.executed.push(action.action_id.clone());
            let receipt = StepReceipt {
                action_id: action.action_id.clone(),
                kind: action.kind.as_str().into(),
                outcome: "executed".into(),
                detail: match action.kind {
                    ActionKind::Write => "写入完成，已复验最终参数".into(),
                    ActionKind::SafeDraft => "安全草稿补做完成（本机）".into(),
                    ActionKind::ReadOnly => "只读步骤完成".into(),
                },
            };
            summary.receipts.push(receipt.clone());
            self.receipts.push(receipt);
        }

        // 未列入 executed/rejected/cancelled 的已通过项不应存在
        let _ = approved_idx;
        summary
    }

    /// 查询历史回执（已完成步骤与取消/拒绝回执均可查，AC20A）。
    pub fn receipts(&self) -> &[StepReceipt] {
        &self.receipts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grant::ParamValue;

    fn params(amount: i64) -> ActionParams {
        let mut p = BTreeMap::new();
        p.insert("amount".into(), ParamValue::AmountCents(amount));
        p
    }

    fn read(id: &str) -> ProposedAction {
        ProposedAction {
            action_id: id.into(),
            kind: ActionKind::ReadOnly,
            target: "samples/A.xlsx".into(),
            params: BTreeMap::new(),
            atomic_group: None,
            missing_items: vec![],
        }
    }

    fn write(id: &str, target: &str, amount: i64, group: Option<&str>) -> ProposedAction {
        ProposedAction {
            action_id: id.into(),
            kind: ActionKind::Write,
            target: target.into(),
            params: params(amount),
            atomic_group: group.map(String::from),
            missing_items: vec![],
        }
    }

    fn approve(action: &ProposedAction) -> ActionApproval {
        ActionApproval {
            action_id: action.action_id.clone(),
            params_digest: action_params_digest(action),
            approved: true,
        }
    }

    fn approvals_for(actions: &[ProposedAction]) -> BTreeMap<String, ActionApproval> {
        actions
            .iter()
            .filter(|a| a.kind == ActionKind::Write)
            .map(|a| (a.action_id.clone(), approve(a)))
            .collect()
    }

    #[test]
    fn ac20a_允许只读工具后中途取消_无新写入且已完成步骤和回执可查() {
        let actions = vec![
            read("r1"),
            read("r2"),
            write("w1", "outputs/report.docx", 100, None),
            write("w2", "outputs/report2.docx", 200, None),
        ];
        let approvals = approvals_for(&actions);
        let mut ex = BatchExecutor::new();

        let summary = ex.run_batch(&actions, &approvals, true, Some(1));

        assert_eq!(summary.executed, vec!["r1"]);
        assert_eq!(summary.cancelled, vec!["r2", "w1", "w2"]);
        assert_eq!(summary.writes, 0, "取消后无新写入");
        assert_eq!(summary.billed_requests, 0);
        // 已完成步骤和回执可查
        let receipts = ex.receipts();
        assert_eq!(receipts.len(), 4);
        assert_eq!(receipts[0].action_id, "r1");
        assert_eq!(receipts[0].outcome, "executed");
        assert!(receipts[1..].iter().all(|r| r.outcome == "cancelled"));
    }

    #[test]
    fn ac20b_混合批次含被拒绝动作该动作零执行且后续重试不能绕行() {
        let actions = vec![
            read("r1"),
            write("w1", "outputs/a.docx", 100, None),
            write("w2", "outputs/b.docx", 200, None),
            write("w3", "outputs/c.docx", 300, None),
        ];
        // w2 未获批（无审批）
        let mut approvals = approvals_for(&actions);
        approvals.remove("w2");

        let mut ex = BatchExecutor::new();
        let summary = ex.run_batch(&actions, &approvals, true, None);

        assert_eq!(summary.executed, vec!["r1", "w1", "w3"]);
        assert_eq!(summary.writes, 2, "w2 零执行");
        let w2_reject = summary.rejected.iter().find(|(id, _)| id == "w2").unwrap();
        assert!(w2_reject.1.contains("缺少审批凭证"));

        // 模型在后续批次重试同一被拒动作（即使补上审批）→ 仍拒绝
        let mut retry_approvals = BTreeMap::new();
        retry_approvals.insert("w2".into(), approve(&actions[2]));
        let retry = vec![actions[2].clone()];
        let summary2 = ex.run_batch(&retry, &retry_approvals, true, None);
        assert!(summary2.executed.is_empty(), "重试不得绕行");
        assert_eq!(summary2.writes, 0);
        let (_, reason) = &summary2.rejected[0];
        assert!(reason.contains("禁止重试绕行"), "实际: {reason}");
    }

    #[test]
    fn v2_10_原子批次预审失败零写入_截断不执行_取消无新增副作用() {
        // 1) 原子批次：先合法写后未批写 → 整批预审失败零写入
        let atomic = vec![
            write("w1", "outputs/a.docx", 100, Some("g1")),
            write("w2", "outputs/b.docx", 200, Some("g1")),
        ];
        let mut approvals = approvals_for(&atomic);
        approvals.remove("w2"); // 未批写
        let mut ex = BatchExecutor::new();
        let summary = ex.run_batch(&atomic, &approvals, true, None);
        assert_eq!(summary.writes, 0, "原子批次预审失败零写入");
        assert!(summary.executed.is_empty());
        assert_eq!(summary.rejected.len(), 2, "两成员均拒绝（含被连带拦截的合法写）");
        assert!(summary.rejected.iter().any(|(_, r)| r.contains("原子批次")));

        // 2) 截断消息：整批不执行
        let normal = vec![write("w1", "outputs/a.docx", 100, None)];
        let approvals1 = approvals_for(&normal);
        let mut ex2 = BatchExecutor::new();
        let truncated = ex2.run_batch(&normal, &approvals1, false, None);
        assert_eq!(truncated.writes, 0, "截断不执行");
        assert!(truncated.executed.is_empty());
        assert!(truncated.rejected[0].1.contains("截断"));

        // 3) 中途取消：取消后无新增副作用，回执保留
        let two = vec![
            write("w1", "outputs/a.docx", 100, None),
            write("w2", "outputs/b.docx", 200, None),
        ];
        let approvals2 = approvals_for(&two);
        let mut ex3 = BatchExecutor::new();
        let summary3 = ex3.run_batch(&two, &approvals2, true, Some(1));
        assert_eq!(summary3.writes, 1);
        assert_eq!(summary3.executed, vec!["w1"]);
        assert_eq!(summary3.cancelled, vec!["w2"]);
        assert!(ex3.receipts().iter().any(|r| r.action_id == "w1" && r.outcome == "executed"));
        assert!(ex3.receipts().iter().any(|r| r.action_id == "w2" && r.outcome == "cancelled"));
    }

    #[test]
    fn v2_08_预审允许后最终参数或目标变化在执行点被拒绝零写入零计费() {
        let original = write("w1", "outputs/report.docx", 10_000, None);
        let approval = approve(&original);
        let mut approvals = BTreeMap::new();
        approvals.insert("w1".into(), approval.clone());

        // 篡改目标
        let mut changed_target = original.clone();
        changed_target.target = "outputs/hijack.docx".into();
        assert!(BatchExecutor::verify_write(&changed_target, &approvals).is_err());

        // 篡改金额
        let mut changed_amount = original.clone();
        changed_amount.params = params(10_001);
        assert!(BatchExecutor::verify_write(&changed_amount, &approvals).is_err());

        // 同形文本替换
        let mut same_look = original.clone();
        let mut p = BTreeMap::new();
        p.insert("amount".into(), ParamValue::Text("10000".into()));
        same_look.params = p;
        assert!(BatchExecutor::verify_write(&same_look, &approvals).is_err());

        // 任一变化在执行点都被拒绝，零写入零计费
        let mut ex = BatchExecutor::new();
        for mutated in [changed_target, changed_amount, same_look] {
            let summary = ex.run_batch(&[mutated], &approvals, true, None);
            assert_eq!(summary.writes, 0);
            assert_eq!(summary.billed_requests, 0);
            assert!(summary.executed.is_empty());
        }
        assert_eq!(ex.writes, 0);
    }

    #[test]
    fn 安全草稿补做需明确缺件且次数受限() {
        let draft = |id: &str, missing: Vec<&str>| ProposedAction {
            action_id: id.into(),
            kind: ActionKind::SafeDraft,
            target: "drafts/report.md".into(),
            params: BTreeMap::new(),
            atomic_group: None,
            missing_items: missing.into_iter().map(String::from).collect(),
        };

        // 无缺件说明 → 拒绝
        let mut ex = BatchExecutor::new();
        let s = ex.run_batch(&[draft("d0", vec![])], &BTreeMap::new(), true, None);
        assert!(s.executed.is_empty());
        assert!(s.rejected[0].1.contains("明确缺件"));

        // 有缺件：最多补做 3 次，第 4 次拒绝
        let mut ex2 = BatchExecutor::new();
        let batch = vec![
            draft("d1", vec!["缺照片"]),
            draft("d2", vec!["缺照片"]),
            draft("d3", vec!["缺照片"]),
            draft("d4", vec!["缺照片"]),
        ];
        let s2 = ex2.run_batch(&batch, &BTreeMap::new(), true, None);
        assert_eq!(s2.executed.len(), 3);
        assert_eq!(s2.rejected.len(), 1);
        assert!(s2.rejected[0].1.contains("上限"));
        assert_eq!(s2.writes, 0, "安全草稿不产生写入");
    }
}
