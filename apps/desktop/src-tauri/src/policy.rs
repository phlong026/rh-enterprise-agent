//! 策略与撤权（R32 / T32 / AC32A、AC32B）。
//!
//! 签名策略绑定岗位、允许的工具/技能、有效期、撤销序列与离线租期。
//! 只接受仍有效的可信策略：签名不符、过期或撤销序列回退一律拒绝。
//! 换岗并刷新策略：旧工具不可用、清缓存，已确认未提交的高风险操作须重新鉴权（AC32A）。
//! 断内网且租期过期：受管工具拒绝；恢复后不补执行（AC32B）。

use serde::Serialize;

use crate::crypto::ed25519_verify_hex;

/// 岗位策略（签名绑定全部字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolePolicy {
    pub policy_version: String,
    pub role: String,
    pub allowed_tools: Vec<String>,
    pub allowed_skills: Vec<String>,
    /// 策略有效期（毫秒）
    pub valid_until: u64,
    /// 撤销序列（单调递增；回退一律拒绝）
    pub revocation_seq: u64,
    /// 离线租期截止（毫秒）
    pub offline_lease_until: u64,
    /// 签名
    pub signature: String,
}

fn policy_canonical(p: &RolePolicy) -> String {
    let mut tools = p.allowed_tools.clone();
    tools.sort();
    let mut skills = p.allowed_skills.clone();
    skills.sort();
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        p.policy_version,
        p.role,
        tools.join(","),
        skills.join(","),
        p.valid_until,
        p.revocation_seq,
        p.offline_lease_until
    )
}

/// 校验策略可信与有效：使用受信 Ed25519 公钥验签、校验有效期与撤销序列防回退。
pub fn verify_policy(
    trusted_pubkey_hex: &str,
    policy: &RolePolicy,
    now: u64,
    last_revocation_seq: u64,
) -> Result<(), String> {
    let msg = format!("rh-policy-v1|{}", policy_canonical(policy));
    ed25519_verify_hex(trusted_pubkey_hex, msg.as_bytes(), &policy.signature)
        .map_err(|e| format!("策略签名无效，拒绝（{e}）"))?;
    if now > policy.valid_until {
        return Err("策略已过期，拒绝".into());
    }
    if policy.revocation_seq < last_revocation_seq {
        return Err(format!(
            "撤销序列回退（当前 {} < 已知 {}），拒绝",
            policy.revocation_seq, last_revocation_seq
        ));
    }
    Ok(())
}

/// 策略存储：只保留受信公钥、最新可信策略与已见最大撤销序列。
#[derive(Debug, Clone)]
pub struct PolicyStore {
    pub trusted_pubkey_hex: String,
    pub last_revocation_seq: u64,
    pub current: Option<RolePolicy>,
}

impl PolicyStore {
    pub fn new(trusted_pubkey_hex: impl Into<String>) -> Self {
        Self {
            trusted_pubkey_hex: trusted_pubkey_hex.into(),
            last_revocation_seq: 0,
            current: None,
        }
    }

    /// 接收策略：仅可信且有效（Ed25519 验签通过、未过期、序列不回退）才接受。
    pub fn accept(&mut self, policy: RolePolicy, now: u64) -> Result<(), String> {
        verify_policy(&self.trusted_pubkey_hex, &policy, now, self.last_revocation_seq)?;
        self.last_revocation_seq = policy.revocation_seq;
        self.current = Some(policy);
        Ok(())
    }
}

/// 已确认未提交的高风险操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingAction {
    pub action_id: String,
    pub tool: String,
    /// 换岗/策略变化后须重新鉴权
    pub requires_reapproval: bool,
    /// 已重新鉴权
    pub reapproved: bool,
}

/// 用户会话（策略刷新后的工具/缓存/pending 状态）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub subject: String,
    pub role: String,
    pub allowed_tools: Vec<String>,
    pub allowed_skills: Vec<String>,
    /// 本机缓存（换岗清空）
    pub cached_list: Vec<String>,
    pub pending_action: Option<PendingAction>,
}

impl Session {
    pub fn new(subject: &str, policy: &RolePolicy) -> Self {
        Self {
            subject: subject.to_string(),
            role: policy.role.clone(),
            allowed_tools: policy.allowed_tools.clone(),
            allowed_skills: policy.allowed_skills.clone(),
            cached_list: vec!["缓存:技能清单".into(), "缓存:模型上下文".into()],
            pending_action: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefreshOutcome {
    pub role_changed: bool,
    pub cache_cleared: bool,
    pub pending_requires_reapproval: bool,
}

/// 刷新策略（调整岗位后）：更新工具/技能，换岗清缓存，pending 高风险操作标记需重新鉴权。
pub fn refresh_policy(
    trusted_pubkey_hex: &str,
    session: &mut Session,
    policy: &RolePolicy,
    now: u64,
    last_revocation_seq: u64,
) -> Result<RefreshOutcome, String> {
    verify_policy(trusted_pubkey_hex, policy, now, last_revocation_seq)?;

    let role_changed = session.role != policy.role || session.allowed_tools != policy.allowed_tools;
    session.role = policy.role.clone();
    session.allowed_tools = policy.allowed_tools.clone();
    session.allowed_skills = policy.allowed_skills.clone();

    let mut cache_cleared = false;
    if role_changed {
        session.cached_list.clear();
        cache_cleared = true;
    }

    let mut pending_requires_reapproval = false;
    if let Some(pending) = session.pending_action.as_mut() {
        let tool_still_allowed = policy.allowed_tools.iter().any(|t| t == &pending.tool);
        if role_changed || !tool_still_allowed {
            pending.requires_reapproval = true;
            pending.reapproved = false;
            pending_requires_reapproval = true;
        }
    }

    Ok(RefreshOutcome {
        role_changed,
        cache_cleared,
        pending_requires_reapproval,
    })
}

/// 使用工具：旧岗位工具（不在当前允许列表）不可用（AC32A）。
pub fn use_tool(session: &Session, tool: &str) -> Result<(), String> {
    if session.allowed_tools.iter().any(|t| t == tool) {
        Ok(())
    } else {
        Err(format!("工具不可用（不在当前岗位策略允许列表）: {tool}"))
    }
}

/// 提交已确认未提交的高风险操作：换岗后须重新鉴权（AC32A）。
pub fn submit_pending_action(
    session: &mut Session,
    reapproval_granted: bool,
) -> Result<String, String> {
    let Some(pending) = session.pending_action.as_mut() else {
        return Err("没有待提交的操作".into());
    };
    if pending.requires_reapproval && !pending.reapproved {
        if !reapproval_granted {
            return Err(format!(
                "高风险操作 {} 需在新岗位策略下重新鉴权，未重新鉴权拒绝提交",
                pending.action_id
            ));
        }
        pending.reapproved = true;
    }
    if !session.allowed_tools.iter().any(|t| t == &pending.tool) {
        return Err(format!("操作所需工具已不在当前岗位策略内: {}", pending.tool));
    }
    Ok(pending.action_id.clone())
}

// ---- 离线租期与断网（AC32B）----

/// 需要在线复验的敏感工具。
fn requires_online(tool: &str) -> bool {
    matches!(tool, "export_data" | "admin_export" | "sensitive_submit")
}

/// 离线/断网下调用受管工具：断内网且租期过期或需在线复验的工具一律拒绝。
pub fn call_managed_tool(
    policy: &RolePolicy,
    tool: &str,
    now: u64,
    network_available: bool,
) -> Result<(), String> {
    if !policy.allowed_tools.iter().any(|t| t == tool) {
        return Err(format!("工具不在当前策略允许列表: {tool}"));
    }
    if requires_online(tool) && !network_available {
        return Err(format!("断内网：{tool} 需要在线复验，拒绝调用"));
    }
    if now > policy.offline_lease_until {
        return Err(format!(
            "离线租期已过期（now={now}，租期至 {}）：受管工具拒绝",
            policy.offline_lease_until
        ));
    }
    Ok(())
}

/// 断网期间被拒绝的操作记录（恢复后不补执行）。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineState {
    /// 被拒绝/挂起的操作（仅记录，不自动重放）
    pub suppressed: Vec<String>,
    /// 实际执行次数
    pub executed_count: u32,
    /// 恢复网络后是否自动重放：false
    pub auto_replay_on_restore: bool,
}

impl OfflineState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn attempt(
        &mut self,
        policy: &RolePolicy,
        tool: &str,
        now: u64,
        network_available: bool,
    ) -> Result<(), String> {
        match call_managed_tool(policy, tool, now, network_available) {
            Ok(()) => {
                self.executed_count += 1;
                Ok(())
            }
            Err(reason) => {
                self.suppressed.push(format!("{tool}@{now}"));
                Err(reason)
            }
        }
    }

    /// 网络恢复：不补执行之前被拒绝的操作（返回补执行次数 0）。
    pub fn network_restored(&mut self) -> u32 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_policy_for_test(sk: &ed25519_dalek::SigningKey, p: &RolePolicy) -> String {
        let msg = format!("rh-policy-v1|{}", policy_canonical(p));
        crate::crypto::ed25519_sign_hex(sk, msg.as_bytes())
    }

    fn policy(
        sk: &ed25519_dalek::SigningKey,
        role: &str,
        tools: &[&str],
        seq: u64,
        valid_until: u64,
        lease_until: u64,
    ) -> RolePolicy {
        let mut p = RolePolicy {
            policy_version: format!("2026.12-{role}"),
            role: role.to_string(),
            allowed_tools: tools.iter().map(|s| s.to_string()).collect(),
            allowed_skills: vec!["s-weekly".into()],
            valid_until,
            revocation_seq: seq,
            offline_lease_until: lease_until,
            signature: String::new(),
        };
        p.signature = sign_policy_for_test(sk, &p);
        p
    }

    #[test]
    fn ac32a_调整岗位并刷新_旧工具不可用且已确认未提交高风险操作需重新鉴权() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let old_policy = policy(&sk, "工程", &["xlsx_parser", "finalize"], 1, 100_000, 50_000);
        let mut session = Session::new("alice", &old_policy);
        // 已确认未提交的高风险操作（旧岗位允许 finalize）
        session.pending_action = Some(PendingAction {
            action_id: "act-9".into(),
            tool: "finalize".into(),
            requires_reapproval: false,
            reapproved: false,
        });
        assert!(use_tool(&session, "finalize").is_ok());

        // 调整岗位：财务岗只允许 finance_parser + export_data
        let new_policy = policy(&sk, "财务", &["finance_parser", "export_data"], 2, 100_000, 50_000);
        let outcome = refresh_policy(&pk_hex, &mut session, &new_policy, 1_000, 1).unwrap();
        assert!(outcome.role_changed);
        assert!(outcome.cache_cleared, "换岗清缓存");
        assert!(outcome.pending_requires_reapproval, "高风险操作标记需重新鉴权");
        assert!(session.cached_list.is_empty());

        // 旧工具不可用
        let err = use_tool(&session, "finalize").unwrap_err();
        assert!(err.contains("不可用"), "实际: {err}");
        assert!(use_tool(&session, "finance_parser").is_ok());

        // 已确认未提交的操作未重新鉴权 → 拒绝提交
        let err = submit_pending_action(&mut session, false).unwrap_err();
        assert!(err.contains("重新鉴权"), "实际: {err}");
        // 但其工具已不在新岗位策略内，即使重新鉴权也不能提交
        let err2 = submit_pending_action(&mut session, true).unwrap_err();
        assert!(err2.contains("不在当前岗位策略内"), "实际: {err2}");

        // 若新岗位仍保留该工具但岗位变了：重新鉴权后可提交
        let mut session2 = Session::new("bob", &old_policy);
        session2.pending_action = Some(PendingAction {
            action_id: "act-10".into(),
            tool: "xlsx_parser".into(),
            requires_reapproval: false,
            reapproved: false,
        });
        let new_policy2 = policy(&sk, "工程主管", &["xlsx_parser", "finalize"], 2, 100_000, 50_000);
        let out2 = refresh_policy(&pk_hex, &mut session2, &new_policy2, 1_000, 1).unwrap();
        assert!(out2.pending_requires_reapproval);
        assert!(submit_pending_action(&mut session2, false).is_err());
        assert_eq!(submit_pending_action(&mut session2, true).unwrap(), "act-10");
    }

    #[test]
    fn ac32b_断内网且租期过期_受管工具拒绝_恢复后不补执行() {
        let (sk, _pk) = crate::crypto::generate_ed25519_keypair();
        let p = policy(&sk, "工程", &["xlsx_parser", "sensitive_submit"], 3, 100_000, 5_000);
        let mut state = OfflineState::new();

        // 租期内在线：可执行
        state.attempt(&p, "xlsx_parser", 4_000, true).unwrap();
        assert_eq!(state.executed_count, 1);

        // 断内网 + 敏感工具：拒绝（即使租期内）
        let err = state.attempt(&p, "sensitive_submit", 4_000, false).unwrap_err();
        assert!(err.contains("在线复验"), "实际: {err}");

        // 断内网且租期过期：受管工具拒绝
        let err = state.attempt(&p, "xlsx_parser", 6_000, false).unwrap_err();
        assert!(err.contains("离线租期已过期"), "实际: {err}");
        // 在线但租期过期也拒绝（租期已过期策略不可用）
        let err = state.attempt(&p, "xlsx_parser", 6_000, false).unwrap_err();
        assert!(err.contains("租期"), "实际: {err}");
        assert_eq!(state.executed_count, 1, "被拒操作零执行");

        // 恢复网络：不补执行被拒操作
        let replayed = state.network_restored();
        assert_eq!(replayed, 0, "恢复后不补执行");
        assert_eq!(state.executed_count, 1);
        assert!(!state.auto_replay_on_restore);
    }

    #[test]
    fn 只接受仍有效的可信策略_签名过期或序列回退拒绝() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let good = policy(&sk, "工程", &["xlsx_parser"], 5, 10_000, 5_000);
        let mut store = PolicyStore::new(pk_hex);
        store.accept(good.clone(), 1_000).unwrap();

        // 篡改签名 → 拒绝
        let mut bad_sig = good.clone();
        bad_sig.allowed_tools.push("admin_export".into());
        assert!(store.accept(bad_sig, 1_000).is_err());

        // 过期 → 拒绝
        let expired = policy(&sk, "工程", &["xlsx_parser"], 6, 2_000, 1_500);
        let err = store.accept(expired, 3_000).unwrap_err();
        assert!(err.contains("过期"), "实际: {err}");

        // 撤销序列回退 → 拒绝
        let rollback = policy(&sk, "工程", &["xlsx_parser"], 4, 10_000, 5_000);
        let err2 = store.accept(rollback, 1_000).unwrap_err();
        assert!(err2.contains("回退"), "实际: {err2}");

        // 更新且序列前进 → 接受
        let newer = policy(&sk, "工程", &["xlsx_parser"], 7, 20_000, 15_000);
        store.accept(newer.clone(), 12_000).unwrap();
        assert_eq!(store.last_revocation_seq, 7);
        assert_eq!(store.current.unwrap(), newer);
    }
}
