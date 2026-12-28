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
    if policy.now_ms >= policy.lease_expires_at {
        return Some(format!(
            "离线租期已过期（now={}，到期={}）",
            policy.now_ms, policy.lease_expires_at
        ));
    }
    // 3) 未授权脚本
    if !caps.scripts.is_empty() {
        return Some("未授权脚本拒绝执行".into());
    }
    // 4) 联网资源（联网图片）
    if !caps.network_resources.is_empty() {
        return Some("未授权联网资源拒绝执行".into());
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

// 风险扫描由 skill_runtime::inspection 的独立线程实际执行。业务解析由
// trial::jobs::workflow 在复核成功后运行，此处不构造解析结果或进程计数。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_end_is_exclusive_at_both_guard_stages() {
        let mut current = policy();
        current.now_ms = current.lease_expires_at;
        let mut log = GuardAuditLog::default();
        for stage in ["pre_distribute", "runtime"] {
            assert!(verify_capabilities(&approved_caps(), &current, stage, &mut log).is_err());
        }
    }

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
    fn ac15a_已审技能仅使用批准的本地解析器核对真实表头() {
        let mut log = GuardAuditLog::default();
        let mut caps = approved_caps();
        caps.tools = vec!["inspect_table_header".into()];
        let mut policy = policy();
        policy.approved_tools = caps.tools.clone();
        for stage in ["pre_distribute", "runtime"] {
            verify_capabilities(&caps, &policy, stage, &mut log).unwrap();
        }
        let file = include_str!("../../../../samples/A_流水.csv");
        let table = crate::table::parse_csv("流水.csv", file).unwrap();
        for name in ["门店", "日期", "金额"] {
            assert!(table.header.iter().any(|h| h == name));
        }
        assert_eq!(log.records.len(), 2);
        assert!(log.records.iter().all(|r| r.allowed));
    }

    #[test]
    fn ac15b_未授权脚本或外部图片在执行之前拒绝且不记录正文() {
        let mut log = GuardAuditLog::default();
        for is_script in [true, false] {
            let mut caps = approved_caps();
            if is_script {
                caps.scripts.push("private-file".into());
            } else {
                caps.network_resources.push("private-url".into());
            }
            let reason = verify_capabilities(&caps, &policy(), "runtime", &mut log).unwrap_err();
            assert!(reason.contains(if is_script {
                "未授权脚本"
            } else {
                "联网资源"
            }));
            assert!(!reason.contains("private"));
        }
        assert_eq!(log.records.len(), 2);
        assert!(log.records.iter().all(|r| !r.allowed));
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
        assert!(
            log.records
                .iter()
                .all(|r| !r.allowed && r.reason.contains("撤销序列"))
        );

        // 离线档：租期过期 → 两处均拒绝
        let mut offline = policy();
        offline.now_ms = 20_000;
        let mut log2 = GuardAuditLog::default();
        assert!(verify_capabilities(&caps, &offline, "pre_distribute", &mut log2).is_err());
        assert!(verify_capabilities(&caps, &offline, "runtime", &mut log2).is_err());
        assert!(
            log2.records
                .iter()
                .all(|r| !r.allowed && r.reason.contains("租期"))
        );

        // 资源根越界 → 两处均拒绝
        let mut bad_root = caps.clone();
        bad_root.resource_roots = vec!["../etc/".into()];
        let mut log3 = GuardAuditLog::default();
        assert!(verify_capabilities(&bad_root, &policy(), "pre_distribute", &mut log3).is_err());
        assert!(verify_capabilities(&bad_root, &policy(), "runtime", &mut log3).is_err());
        assert!(
            log3.records
                .iter()
                .all(|r| !r.allowed && r.reason.contains("资源根"))
        );

        // 未许可工具 → 两处均拒绝
        let mut bad_tool = caps.clone();
        bad_tool.tools = vec!["shell_exec".into()];
        let mut log4 = GuardAuditLog::default();
        assert!(verify_capabilities(&bad_tool, &policy(), "pre_distribute", &mut log4).is_err());
        assert!(verify_capabilities(&bad_tool, &policy(), "runtime", &mut log4).is_err());
        assert!(
            log4.records
                .iter()
                .all(|r| !r.allowed && r.reason.contains("未许可工具"))
        );

        // 正常策略：两处均通过
        let mut log5 = GuardAuditLog::default();
        verify_capabilities(&caps, &policy(), "pre_distribute", &mut log5).unwrap();
        verify_capabilities(&caps, &policy(), "runtime", &mut log5).unwrap();
        assert!(log5.records.iter().all(|r| r.allowed));
    }
}
