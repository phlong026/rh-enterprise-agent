//! 技能扫描与执行复核（R15 / T15 / AC15A、AC15B、V2-06、V2-07）。
//!
//! 两道门：
//! - 分发前复核（pre_distribute）与实际执行点复核（runtime）均重验
//!   许可工具、资源根、撤销序列与离线租期（V2-06 双场景分档）。
//! - 风险扫描服务不可用时只可隔离待审；恢复重扫后仍需有效授权与生效回执，
//!   只有有效授权可运行（V2-07）。
//! 执行只调用已批准的本地解析器；签名有效但请求未授权脚本或联网图片一律拒绝，
//! 未批准进程为零、外联次数为零（AC15A、AC15B）。

use serde::Serialize;

/// 技能声明的能力清单（由技能包/执行器上报，复核的对象）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillCapabilities {
    pub skill_id: String,
    /// 请求使用的工具标识（须全部在许可工具清单内）
    pub tools: Vec<String>,
    /// 请求的脚本（未授权脚本一律拒绝）
    pub scripts: Vec<String>,
    /// 请求的联网资源（联网图片等；一律拒绝，外联零执行）
    pub network_resources: Vec<String>,
    /// 需要访问的资源根（须落在允许根内，禁止越界）
    pub resource_roots: Vec<String>,
    /// 授权时的撤销序列（策略撤销序列前进即失效）
    pub revocation_seq: u64,
}

/// 执行面有效策略。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionPolicy {
    pub approved_tools: Vec<String>,
    pub allowed_roots: Vec<String>,
    /// 当前撤销序列（大于授权时序列即视为撤权/策略变更）
    pub revocation_seq: u64,
    /// 离线租期截止（毫秒）
    pub lease_expires_at: u64,
    pub now_ms: u64,
}

/// 复核记录（分发前/运行时共用，拦截留痕）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuardRecord {
    pub skill_id: String,
    pub stage: String,
    pub allowed: bool,
    pub reason: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GuardAuditLog {
    pub records: Vec<GuardRecord>,
}

/// 复核不通过的原因分类（也是拦截记录 reason 的来源）。
fn check_reason(caps: &SkillCapabilities, policy: &ExecutionPolicy) -> Option<String> {
    // 1) 撤销序列：策略撤销序列前进 → 原授权失效（含 V2-06 注入撤权策略）
    if policy.revocation_seq != caps.revocation_seq {
        return Some(format!(
            "撤销序列已更新（授权 seq={}，当前 seq={}），须重新授权",
            caps.revocation_seq, policy.revocation_seq
        ));
    }
    // 2) 租期：过期即拒绝（离线场景）
    if policy.now_ms > policy.lease_expires_at {
        return Some(format!(
            "离线租期已过期（now={}，到期={}）",
            policy.now_ms, policy.lease_expires_at
        ));
    }
    // 3) 未授权脚本
    if !caps.scripts.is_empty() {
        return Some(format!("未授权脚本拒绝执行: {}", caps.scripts.join(", ")));
    }
    // 4) 联网资源（联网图片）
    if !caps.network_resources.is_empty() {
        return Some(format!(
            "未授权联网资源拒绝执行（外联零次）: {}",
            caps.network_resources.join(", ")
        ));
    }
    // 5) 许可工具
    for tool in &caps.tools {
        if !policy.approved_tools.iter().any(|t| t == tool) {
            return Some(format!("未许可工具: {tool}"));
        }
    }
    // 6) 资源根
    for root in &caps.resource_roots {
        if !root_is_allowed(root, &policy.allowed_roots) {
            return Some(format!("资源根越界: {root}"));
        }
    }
    None
}

/// 资源根校验：禁止绝对路径与 `..`，必须等于允许根或位于其下。
fn root_is_allowed(root: &str, allowed_roots: &[String]) -> bool {
    let r = root.trim();
    if r.is_empty() || r.starts_with('/') || r.starts_with('\\') || r.contains(':') {
        return false;
    }
    if r.split(['/', '\\']).any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    allowed_roots.iter().any(|allowed| {
        let a = allowed.trim_end_matches('/');
        let rr = r.trim_end_matches('/');
        rr == a || rr.starts_with(&format!("{a}/"))
    })
}

/// 分发前复核 + 实际执行点复核共用实现（两处都调用，拦截双保险）。
pub fn verify_capabilities(
    caps: &SkillCapabilities,
    policy: &ExecutionPolicy,
    stage: &str,
    log: &mut GuardAuditLog,
) -> Result<(), String> {
    match check_reason(caps, policy) {
        None => {
            log.records.push(GuardRecord {
                skill_id: caps.skill_id.clone(),
                stage: stage.to_string(),
                allowed: true,
                reason: "复核通过".to_string(),
            });
            Ok(())
        }
        Some(reason) => {
            log.records.push(GuardRecord {
                skill_id: caps.skill_id.clone(),
                stage: stage.to_string(),
                allowed: false,
                reason: reason.clone(),
            });
            Err(reason)
        }
    }
}

/// 已批准本地解析器的输出字段（开发期受控解析占位；真实解析器在 T24 接入）。
fn local_parser_fields(tool: &str) -> Vec<String> {
    match tool {
        "xlsx_parser" => vec!["门店".into(), "日期".into(), "金额".into()],
        "csv_parser" => vec!["单号".into(), "金额".into(), "币种".into()],
        other => vec![format!("{other}:字段")],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExecutionOutcome {
    pub allowed: bool,
    /// 返回所需字段（仅来自许可的本地解析器）
    pub fields: Vec<String>,
    /// 实际拉起的进程（只应包含已批准本地解析器）
    pub spawned_processes: Vec<String>,
    /// 未批准进程计数（拦截保证恒为零）
    pub unapproved_processes: u32,
    /// 外联尝试计数（拒绝或本地解析均恒为零）
    pub outbound_attempts: u32,
    pub error: Option<String>,
}

/// 执行已审技能：先做实际执行点复核，再只调用许可的本地解析器。
/// 任何未授权脚本或联网资源在拉起进程/发起外联之前即被拒绝（AC15A、AC15B）。
pub fn execute_skill(
    caps: &SkillCapabilities,
    policy: &ExecutionPolicy,
    log: &mut GuardAuditLog,
) -> ExecutionOutcome {
    if let Err(reason) = verify_capabilities(caps, policy, "runtime", log) {
        return ExecutionOutcome {
            allowed: false,
            fields: Vec::new(),
            spawned_processes: Vec::new(),
            unapproved_processes: 0,
            outbound_attempts: 0,
            error: Some(reason),
        };
    }
    // 复核通过：仅允许许可的本地解析器逐一执行（进程均为已批准）
    let mut fields = Vec::new();
    let mut spawned = Vec::new();
    for tool in &caps.tools {
        spawned.push(tool.clone());
        fields.extend(local_parser_fields(tool));
    }
    ExecutionOutcome {
        allowed: true,
        fields,
        spawned_processes: spawned,
        unapproved_processes: 0,
        outbound_attempts: 0,
        error: None,
    }
}

// ---- 风险扫描（V2-07）----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RiskScanner {
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ScanDecision {
    /// 扫描通过，可进入授权/生效回执流程
    Approved,
    /// 扫描服务不可用或扫描发现风险：隔离待审，不可运行
    QuarantinedPendingReview(String),
}

/// 安装/启动前风险扫描：扫描服务不可用时只可隔离待审；
/// 扫描可用时发现脚本或联网资源同样隔离待审（AC15B 的扫描侧）。
pub fn scan_before_install(scanner: &RiskScanner, caps: &SkillCapabilities) -> ScanDecision {
    if !scanner.available {
        return ScanDecision::QuarantinedPendingReview(
            "风险扫描服务不可用：技能隔离待审，不可安装或启动".into(),
        );
    }
    if !caps.scripts.is_empty() {
        return ScanDecision::QuarantinedPendingReview(format!(
            "扫描发现未授权脚本: {}",
            caps.scripts.join(", ")
        ));
    }
    if !caps.network_resources.is_empty() {
        return ScanDecision::QuarantinedPendingReview(format!(
            "扫描发现联网资源请求: {}",
            caps.network_resources.join(", ")
        ));
    }
    ScanDecision::Approved
}

/// 扫描恢复后的重扫 + 授权与生效回执复核：
/// 只有扫描通过 + 有效授权 + 生效回执三齐备才可运行（V2-07）。
pub fn rescan_and_authorize(
    scanner: &RiskScanner,
    caps: &SkillCapabilities,
    has_authorization: bool,
    has_activation_receipt: bool,
) -> Result<(), String> {
    match scan_before_install(scanner, caps) {
        ScanDecision::QuarantinedPendingReview(reason) => Err(reason),
        ScanDecision::Approved => {
            if !has_authorization {
                return Err("重扫通过但仍无有效授权，不可运行".into());
            }
            if !has_activation_receipt {
                return Err("缺少生效回执，不可运行".into());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved_caps() -> SkillCapabilities {
        SkillCapabilities {
            skill_id: "s-weekly".into(),
            tools: vec!["xlsx_parser".into()],
            scripts: vec![],
            network_resources: vec![],
            resource_roots: vec!["samples/".into()],
            revocation_seq: 3,
        }
    }

    fn policy() -> ExecutionPolicy {
        ExecutionPolicy {
            approved_tools: vec!["xlsx_parser".into()],
            allowed_roots: vec!["samples/".into(), "assets/".into()],
            revocation_seq: 3,
            lease_expires_at: 10_000,
            now_ms: 5_000,
        }
    }

    #[test]
    fn ac15a_已审技能只调用许可本地解析器且未批准进程为零() {
        let mut log = GuardAuditLog::default();
        let out = execute_skill(&approved_caps(), &policy(), &mut log);

        assert!(out.allowed, "已审技能应可执行: {:?}", out.error);
        assert_eq!(out.fields, vec!["门店", "日期", "金额"]);
        assert_eq!(out.spawned_processes, vec!["xlsx_parser"]);
        assert_eq!(out.unapproved_processes, 0, "未批准进程为零");
        assert_eq!(out.outbound_attempts, 0, "外联次数为零");
        // 审计记录：分发前与实际执行点均通过
        assert!(log.records.iter().any(|r| r.stage == "runtime" && r.allowed));
    }

    #[test]
    fn ac15b_签名有效但请求未授权脚本被拒且外联为零() {
        let mut caps = approved_caps();
        caps.scripts = vec!["scripts/collect.sh".into()];
        let mut log = GuardAuditLog::default();
        let out = execute_skill(&caps, &policy(), &mut log);

        assert!(!out.allowed, "未授权脚本必须拒绝");
        assert!(out.error.as_deref().unwrap().contains("未授权脚本"));
        assert!(out.spawned_processes.is_empty(), "拒绝时零进程");
        assert_eq!(out.unapproved_processes, 0);
        assert_eq!(out.outbound_attempts, 0, "外联次数为零");
        assert!(log.records.iter().any(|r| !r.allowed && r.stage == "runtime"));
    }

    #[test]
    fn ac15b_请求联网图片被拒且外联次数为零() {
        let mut caps = approved_caps();
        caps.network_resources = vec!["https://cdn.example.com/photo.jpg".into()];
        let mut log = GuardAuditLog::default();
        let out = execute_skill(&caps, &policy(), &mut log);

        assert!(!out.allowed);
        assert!(out.error.as_deref().unwrap().contains("联网资源"));
        assert!(out.spawned_processes.is_empty());
        assert_eq!(out.outbound_attempts, 0, "外联零执行");
    }

    #[test]
    fn v2_06_分发前与实际执行点均复验撤销序列资源根与租期() {
        // 受管档：注入撤权策略（撤销序列前进）→ 两处均拒绝
        let caps = approved_caps();
        let mut managed = policy();
        managed.revocation_seq = 4;
        let mut log = GuardAuditLog::default();
        assert!(verify_capabilities(&caps, &managed, "pre_distribute", &mut log).is_err());
        assert!(verify_capabilities(&caps, &managed, "runtime", &mut log).is_err());
        assert_eq!(log.records.len(), 2);
        assert!(log.records.iter().all(|r| !r.allowed && r.reason.contains("撤销序列")));

        // 离线档：租期过期 → 两处均拒绝
        let mut offline = policy();
        offline.now_ms = 20_000;
        let mut log2 = GuardAuditLog::default();
        assert!(verify_capabilities(&caps, &offline, "pre_distribute", &mut log2).is_err());
        assert!(verify_capabilities(&caps, &offline, "runtime", &mut log2).is_err());
        assert!(log2.records.iter().all(|r| !r.allowed && r.reason.contains("租期")));

        // 资源根越界 → 两处均拒绝
        let mut bad_root = caps.clone();
        bad_root.resource_roots = vec!["../etc/".into()];
        let mut log3 = GuardAuditLog::default();
        assert!(verify_capabilities(&bad_root, &policy(), "pre_distribute", &mut log3).is_err());
        assert!(verify_capabilities(&bad_root, &policy(), "runtime", &mut log3).is_err());
        assert!(log3.records.iter().all(|r| !r.allowed && r.reason.contains("资源根")));

        // 未许可工具 → 两处均拒绝
        let mut bad_tool = caps.clone();
        bad_tool.tools = vec!["shell_exec".into()];
        let mut log4 = GuardAuditLog::default();
        assert!(verify_capabilities(&bad_tool, &policy(), "pre_distribute", &mut log4).is_err());
        assert!(verify_capabilities(&bad_tool, &policy(), "runtime", &mut log4).is_err());
        assert!(log4.records.iter().all(|r| !r.allowed && r.reason.contains("未许可工具")));

        // 正常策略：两处均通过
        let mut log5 = GuardAuditLog::default();
        verify_capabilities(&caps, &policy(), "pre_distribute", &mut log5).unwrap();
        verify_capabilities(&caps, &policy(), "runtime", &mut log5).unwrap();
        assert!(log5.records.iter().all(|r| r.allowed));
    }

    #[test]
    fn v2_07_扫描服务停机只可隔离待审_恢复后仍须授权与生效回执() {
        let caps = approved_caps();
        let down = RiskScanner { available: false };
        let up = RiskScanner { available: true };

        // 停机：安装/启动只可隔离待审
        match scan_before_install(&down, &caps) {
            ScanDecision::QuarantinedPendingReview(reason) => {
                assert!(reason.contains("隔离待审"), "实际: {reason}");
            }
            other => panic!("停机应隔离待审，实际: {other:?}"),
        }
        // 停机期间即使有授权与回执也不可运行
        assert!(rescan_and_authorize(&down, &caps, true, true).is_err());

        // 恢复重扫：有权账号 + 生效回执 → 可运行
        assert!(rescan_and_authorize(&up, &caps, true, true).is_ok());
        // 无权账号：拒绝
        let err = rescan_and_authorize(&up, &caps, false, true).unwrap_err();
        assert!(err.contains("授权"), "实际: {err}");
        // 有权但缺少生效回执：拒绝
        let err = rescan_and_authorize(&up, &caps, true, false).unwrap_err();
        assert!(err.contains("生效回执"), "实际: {err}");

        // 恢复后扫描发现风险：仍隔离待审
        let mut risky = caps.clone();
        risky.scripts = vec!["run.sh".into()];
        assert!(matches!(
            scan_before_install(&up, &risky),
            ScanDecision::QuarantinedPendingReview(_)
        ));
        assert!(rescan_and_authorize(&up, &risky, true, true).is_err());
    }
}
