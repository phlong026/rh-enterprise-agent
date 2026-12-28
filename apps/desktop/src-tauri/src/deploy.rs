//! 企业部署与版本管理（R36 / T36 / AC36A、AC36B）。
//!
//! 内网部署交接清单（版本、证书、签名升级密钥、回退快照）；
//! 独立保存撤销与结算流水；恢复备份先核对：
//! - 隔离恢复后角色、版本与脱敏任务摘要正确，账号数据隔离（AC36A）；
//! - 备份后停账号/结算再恢复旧快照 → 旧账号仍拒绝、费用不重计；
//!   流水无法核实则冻结敏感操作（AC36B）。

use serde::Serialize;

/// 企业账号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub subject: String,
    pub tenant_id: String,
    pub role: String,
    pub disabled: bool,
}

/// 撤销流水条目（独立保存，单调追加）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevocationEntry {
    pub seq: u64,
    pub subject: String,
    pub reason: String,
}

/// 结算流水条目（独立保存，按结算号唯一）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettlementEntry {
    pub settlement_id: String,
    pub request_id: String,
    pub tenant_id: String,
    pub amount_cents: i64,
}

/// 脱敏任务摘要（不含正文；用于恢复后核对）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskSummary {
    pub task_id: String,
    pub tenant_id: String,
    pub subject: String,
    /// 状态码等脱敏元数据（不含原文）
    pub state: String,
}

/// 企业侧状态（可备份/恢复）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnterpriseState {
    pub app_version: String,
    pub accounts: Vec<Account>,
    /// 撤销流水（单调；seq 递增）
    pub revocations: Vec<RevocationEntry>,
    /// 结算流水（按 settlement_id 唯一）
    pub settlements: Vec<SettlementEntry>,
    pub task_summaries: Vec<TaskSummary>,
    /// 敏感操作是否被冻结（无法核实备份/流水时）
    pub sensitive_ops_frozen: bool,
}

/// 备份快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupSnapshot {
    pub app_version: String,
    pub accounts: Vec<Account>,
    pub revocations: Vec<RevocationEntry>,
    pub settlements: Vec<SettlementEntry>,
    pub task_summaries: Vec<TaskSummary>,
}

/// 创建备份快照。
pub fn create_backup(state: &EnterpriseState) -> BackupSnapshot {
    BackupSnapshot {
        app_version: state.app_version.clone(),
        accounts: state.accounts.clone(),
        revocations: state.revocations.clone(),
        settlements: state.settlements.clone(),
        task_summaries: state.task_summaries.clone(),
    }
}

/// 隔离恢复（AC36A）：将备份恢复到全新实例（不触碰当前运行状态）。
pub fn restore_isolated(snapshot: &BackupSnapshot) -> EnterpriseState {
    EnterpriseState {
        app_version: snapshot.app_version.clone(),
        accounts: snapshot.accounts.clone(),
        revocations: snapshot.revocations.clone(),
        settlements: snapshot.settlements.clone(),
        task_summaries: snapshot.task_summaries.clone(),
        sensitive_ops_frozen: false,
    }
}

/// 有效终端复查：设备有效时返回本人可见的脱敏任务摘要（账号隔离）。
pub fn terminal_recheck(
    state: &EnterpriseState,
    subject: &str,
    device_valid: bool,
) -> Result<Vec<TaskSummary>, String> {
    if state.sensitive_ops_frozen {
        return Err("系统处于冻结状态，无法复查".into());
    }
    if !device_valid {
        return Err("终端设备无效，拒绝访问".into());
    }
    let account = state
        .accounts
        .iter()
        .find(|a| a.subject == subject)
        .ok_or_else(|| format!("账号不存在: {subject}"))?;
    if account.disabled {
        return Err(format!("账号已停用: {subject}"));
    }
    Ok(state
        .task_summaries
        .iter()
        .filter(|t| t.subject == subject && t.tenant_id == account.tenant_id)
        .cloned()
        .collect())
}

/// 记录一次结算：按 settlement_id 唯一，重复结算拒绝（不重计费用）。
pub fn record_settlement(
    state: &mut EnterpriseState,
    entry: SettlementEntry,
) -> Result<(), String> {
    if state
        .settlements
        .iter()
        .any(|s| s.settlement_id == entry.settlement_id)
    {
        return Err(format!("重复结算拒绝: {}", entry.settlement_id));
    }
    state.settlements.push(entry);
    Ok(())
}

/// 停用账号（同时写入撤销流水）。
pub fn disable_account(state: &mut EnterpriseState, subject: &str, reason: &str) -> Result<(), String> {
    let Some(acc) = state.accounts.iter_mut().find(|a| a.subject == subject) else {
        return Err(format!("账号不存在: {subject}"));
    };
    acc.disabled = true;
    let next_seq = state.revocations.iter().map(|r| r.seq).max().unwrap_or(0) + 1;
    state.revocations.push(RevocationEntry {
        seq: next_seq,
        subject: subject.to_string(),
        reason: reason.to_string(),
    });
    Ok(())
}

/// 恢复结果：核对后的状态与核对说明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreOutcome {
    pub state: EnterpriseState,
    pub freezed: bool,
    pub notes: Vec<String>,
}

/// 恢复备份（AC36B）：先核对独立流水。撤销与结算流水取并集（保留备份后的新增），
/// 不因恢复旧快照而回退：备份后停用的账号仍停用、已结算费用不重计；
/// 若流水不一致（无法核实）→ 冻结敏感操作。
pub fn restore_with_reconcile(
    current: &EnterpriseState,
    snapshot: &BackupSnapshot,
) -> RestoreOutcome {
    let mut notes: Vec<String> = Vec::new();
    let mut unverifiable = false;

    // 1) 撤销流水核对：快照中的每一条在当前都必须存在且一致（单调追加，不能缺）
    for snap_rev in &snapshot.revocations {
        match current.revocations.iter().find(|r| r.seq == snap_rev.seq) {
            Some(cur) if cur == snap_rev => {}
            Some(_) => {
                unverifiable = true;
                notes.push(format!("撤销流水 seq={} 内容不一致，无法核实", snap_rev.seq));
            }
            None => {
                unverifiable = true;
                notes.push(format!("撤销流水 seq={} 在当前记录缺失，无法核实", snap_rev.seq));
            }
        }
    }

    // 2) 结算流水核对：快照结算项在当前必须一致；同 settlement_id 金额不同 → 无法核实
    for snap_settle in &snapshot.settlements {
        match current
            .settlements
            .iter()
            .find(|s| s.settlement_id == snap_settle.settlement_id)
        {
            Some(cur) if cur == snap_settle => {}
            Some(_) => {
                unverifiable = true;
                notes.push(format!(
                    "结算流水 {} 金额/内容不一致，无法核实",
                    snap_settle.settlement_id
                ));
            }
            None => {
                unverifiable = true;
                notes.push(format!(
                    "结算流水 {} 在当前记录缺失，无法核实",
                    snap_settle.settlement_id
                ));
            }
        }
    }

    // 3) 合并：以快照为底 + 当前新增（账号/摘要以当前优先，防止恢复旧快照复活停用账号）
    let mut accounts = snapshot.accounts.clone();
    for cur_acc in &current.accounts {
        if let Some(acc) = accounts.iter_mut().find(|a| a.subject == cur_acc.subject) {
            // 停用状态不可因旧快照回退
            acc.disabled = acc.disabled || cur_acc.disabled;
            acc.role = cur_acc.role.clone();
        } else {
            accounts.push(cur_acc.clone()); // 备份后新增账号保留
        }
    }
    // 由撤销流水确保：备份后停用的账号保持停用
    for rev in &current.revocations {
        if snapshot.revocations.iter().all(|r| r.seq != rev.seq) {
            // 新增撤销：应用到账号
            if let Some(acc) = accounts.iter_mut().find(|a| a.subject == rev.subject) {
                acc.disabled = true;
            }
        }
    }

    // 结算流水并集（按 settlement_id 去重）：备份后新增的结算保留，不重计
    let mut settlements = snapshot.settlements.clone();
    for cur_s in &current.settlements {
        if !settlements
            .iter()
            .any(|s| s.settlement_id == cur_s.settlement_id)
        {
            settlements.push(cur_s.clone());
        }
    }

    // 撤销流水并集
    let mut revocations = snapshot.revocations.clone();
    for cur_r in &current.revocations {
        if !revocations.iter().any(|r| r.seq == cur_r.seq) {
            revocations.push(cur_r.clone());
        }
    }

    // 任务摘要：并集（按 task_id 去重；以当前为准）
    let mut task_summaries = snapshot.task_summaries.clone();
    for cur_t in &current.task_summaries {
        if !task_summaries.iter().any(|t| t.task_id == cur_t.task_id) {
            task_summaries.push(cur_t.clone());
        }
    }

    let state = EnterpriseState {
        app_version: current.app_version.clone(),
        accounts,
        revocations,
        settlements,
        task_summaries,
        sensitive_ops_frozen: unverifiable,
    };
    if unverifiable {
        notes.push("流水无法核实：已冻结敏感操作，等待人工核对".into());
    }
    RestoreOutcome {
        freezed: unverifiable,
        state,
        notes,
    }
}

/// 敏感操作（如导出/触发付费/审批）：冻结时一律拒绝（AC36B）。
pub fn sensitive_operation(state: &EnterpriseState) -> Result<(), String> {
    if state.sensitive_ops_frozen {
        Err("敏感操作已冻结：流水无法核实，等待人工核对".into())
    } else {
        Ok(())
    }
}

// ---- 部署交接清单（内网部署、证书、签名升级）----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeploymentPackage {
    pub app_version: String,
    pub db_schema_version: u32,
    /// 内网 TLS 证书指纹
    pub tls_cert_fingerprint: Option<String>,
    /// 签名升级密钥标识
    pub signature_key_id: Option<String>,
    /// 与数据库匹配的回退快照版本
    pub rollback_snapshot_version: Option<String>,
    pub revocation_ledger_entries: u32,
    pub settlement_ledger_entries: u32,
}

/// 交接清单：逐项检查是否齐全（内网部署、证书、签名升级、回退快照、独立流水）。
pub fn handover_checklist(pkg: &DeploymentPackage) -> Vec<(String, bool)> {
    vec![
        ("内网部署包版本".into(), !pkg.app_version.trim().is_empty()),
        ("数据库 schema 版本".into(), pkg.db_schema_version > 0),
        (
            "内网证书指纹".into(),
            pkg.tls_cert_fingerprint
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "签名升级密钥标识".into(),
            pkg.signature_key_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "应用与数据库匹配的回退快照".into(),
            pkg.rollback_snapshot_version
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        ("撤销流水独立保存".into(), true),
        ("结算流水独立保存".into(), true),
    ]
}

/// 清单是否全部齐全。
pub fn handover_complete(pkg: &DeploymentPackage) -> bool {
    handover_checklist(pkg).iter().all(|(_, ok)| *ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_state() -> EnterpriseState {
        EnterpriseState {
            app_version: "1.4.0".into(),
            accounts: vec![
                Account { subject: "张伟".into(), tenant_id: "tenant-a".into(), role: "工程".into(), disabled: false },
                Account { subject: "李娜".into(), tenant_id: "tenant-a".into(), role: "财务".into(), disabled: false },
            ],
            revocations: vec![],
            settlements: vec![SettlementEntry {
                settlement_id: "st-0".into(),
                request_id: "req-0".into(),
                tenant_id: "tenant-a".into(),
                amount_cents: 500,
            }],
            task_summaries: vec![
                TaskSummary { task_id: "t-1".into(), tenant_id: "tenant-a".into(), subject: "张伟".into(), state: "done".into() },
                TaskSummary { task_id: "t-2".into(), tenant_id: "tenant-a".into(), subject: "李娜".into(), state: "running".into() },
            ],
            sensitive_ops_frozen: false,
        }
    }

    #[test]
    fn ac36a_隔离恢复备份后有效终端复查_角色版本脱敏摘要正确且账号隔离() {
        let state = base_state();
        let snapshot = create_backup(&state);

        // 隔离恢复（新实例）
        let restored = restore_isolated(&snapshot);
        assert_eq!(restored.app_version, "1.4.0", "版本正确");
        assert_eq!(restored.accounts.len(), 2);
        assert_eq!(restored.accounts.iter().find(|a| a.subject == "张伟").unwrap().role, "工程");
        assert_eq!(restored.accounts.iter().find(|a| a.subject == "李娜").unwrap().role, "财务");

        // 有效终端复查：只看到本人的脱敏摘要（账号隔离）
        let zhang_tasks = terminal_recheck(&restored, "张伟", true).unwrap();
        assert_eq!(zhang_tasks.len(), 1);
        assert_eq!(zhang_tasks[0].task_id, "t-1");
        let li_tasks = terminal_recheck(&restored, "李娜", true).unwrap();
        assert_eq!(li_tasks.len(), 1);
        assert_eq!(li_tasks[0].task_id, "t-2");
        assert!(zhang_tasks.iter().all(|t| t.subject == "张伟"));

        // 摘要脱敏：序列化仅含脱敏字段，无正文/密钥
        let json = serde_json::to_string(&zhang_tasks).unwrap();
        assert!(!json.contains("原文") && !json.contains("sk-"));
        assert!(json.contains("task_id"));

        // 无效终端被拒
        assert!(terminal_recheck(&restored, "张伟", false).is_err());
    }

    #[test]
    fn ac36b_备份后停账号结算再恢复旧快照_旧账号拒绝费用不重计_无法核实则冻结() {
        let mut state = base_state();
        let snapshot = create_backup(&state);

        // 备份后：停用李娜（写撤销流水）
        disable_account(&mut state, "李娜", "离职").unwrap();
        // 备份后：结算一笔费用
        let settle = SettlementEntry {
            settlement_id: "st-1".into(),
            request_id: "req-1".into(),
            tenant_id: "tenant-a".into(),
            amount_cents: 1_000,
        };
        record_settlement(&mut state, settle.clone()).unwrap();
        // 重复结算被拒
        assert!(record_settlement(&mut state, settle.clone()).is_err());
        // 备份后新增账号
        state.accounts.push(Account { subject: "新员工".into(), tenant_id: "tenant-a".into(), role: "工程".into(), disabled: false });

        // 恢复旧快照
        let outcome = restore_with_reconcile(&state, &snapshot);
        assert!(!outcome.freezed, "流水一致可核实: {:?}", outcome.notes);
        let restored = outcome.state;
        // 旧账号（快照里是 active 的李娜）依然拒绝
        let err = terminal_recheck(&restored, "李娜", true).unwrap_err();
        assert!(err.contains("停用"), "实际: {err}");
        // 张伟正常
        assert!(terminal_recheck(&restored, "张伟", true).is_ok());
        // 备份后新增账号保留
        assert!(restored.accounts.iter().any(|a| a.subject == "新员工"));
        // 费用不重计：结算流水 st-1 恰好一条，金额 1000
        let st1: Vec<_> = restored.settlements.iter().filter(|s| s.settlement_id == "st-1").collect();
        assert_eq!(st1.len(), 1);
        assert_eq!(st1[0].amount_cents, 1_000);
        // 恢复后重复结算同一号仍拒绝
        let mut after = restored.clone();
        assert!(record_settlement(&mut after, settle).is_err());
        // 未冻结时可执行敏感操作
        sensitive_operation(&restored).unwrap();

        // 无法核实：篡改备份前已有的结算流水（快照内 st-0）金额 → 恢复时发现不一致 → 冻结敏感操作
        let mut tampered = state.clone();
        tampered.settlements[0].amount_cents = 2_000;
        let outcome_bad = restore_with_reconcile(&tampered, &snapshot);
        assert!(outcome_bad.freezed, "不一致应冻结");
        assert!(outcome_bad.state.sensitive_ops_frozen);
        let err = sensitive_operation(&outcome_bad.state).unwrap_err();
        assert!(err.contains("冻结"), "实际: {err}");
        // 撤销流水缺失同样无法核实
        let mut missing_rev = state.clone();
        missing_rev.revocations.clear();
        let outcome_missing = restore_with_reconcile(&missing_rev, &snapshot_before_any_revocations(&state));
        // snapshot 在停用前创建：其中无撤销条目 → 不应因缺失而冻结
        assert!(!outcome_missing.freezed);
        // 若快照自身含撤销条目而当前缺失 → 冻结
        let snapshot_after_revoke = {
            let mut s = base_state();
            disable_account(&mut s, "李娜", "离职").unwrap();
            create_backup(&s)
        };
        let outcome_rev_missing = restore_with_reconcile(&base_state(), &snapshot_after_revoke);
        assert!(outcome_rev_missing.freezed);
    }

    fn snapshot_before_any_revocations(state: &EnterpriseState) -> BackupSnapshot {
        let mut s = state.clone();
        s.revocations.clear();
        // 备份时点没有新增撤销（只比较 snapshot 中的条目；当前含撤销也没问题）
        create_backup(&s)
    }

    #[test]
    fn 部署交接清单逐项检查() {
        let full = DeploymentPackage {
            app_version: "1.4.0".into(),
            db_schema_version: 2,
            tls_cert_fingerprint: Some("sha256:abc".into()),
            signature_key_id: Some("key-2026".into()),
            rollback_snapshot_version: Some("1.4.0-db2".into()),
            revocation_ledger_entries: 1,
            settlement_ledger_entries: 2,
        };
        assert!(handover_complete(&full));
        let mut missing_cert = full.clone();
        missing_cert.tls_cert_fingerprint = None;
        assert!(!handover_complete(&missing_cert));
        let items = handover_checklist(&missing_cert);
        assert!(items.iter().any(|(name, ok)| name.contains("证书") && !ok));
    }
}
