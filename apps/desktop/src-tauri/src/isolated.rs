//! 隔离环境交付（R42 / T42 / AC42A、AC42B）。
//!
//! 分内网版（Intranet）与断网单机版（AirGapped）；按合同限定离线任务白名单；
//! 复验撤销介质、租期与回滚；禁依赖在线复验的动作。
//! 目标档冷启、执行、重启、恢复全流程：原件不变、成果可打开、禁用网络零请求（AC42A）。
//! 离线许可过期、时钟异常或模型缺失 → 停止受限任务，无静默降级（AC42B）。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryEdition {
    Intranet,
    AirGapped,
}

impl DeliveryEdition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intranet => "intranet",
            Self::AirGapped => "air_gapped",
        }
    }
}

/// 合同限定的隔离交付约定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IsolationContract {
    pub edition: DeliveryEdition,
    /// 合同限定的离线任务白名单
    pub allowed_tasks: Vec<String>,
    /// 离线许可租期截止（毫秒）
    pub lease_expires_at: u64,
    /// 撤销介质（签名撤销包）有效
    pub revocation_media_valid: bool,
    /// 回滚介质就绪
    pub rollback_media_ready: bool,
    /// 依赖在线复验的动作（隔离开关下禁止）
    pub online_dependent_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliveryRunReport {
    pub edition: String,
    pub task: String,
    /// 合同静态前置校验已通过（不代表真机运行时已完成验收）
    pub contract_ok: bool,
    /// 是否已在真实隔离环境完成冷启/执行/重启/恢复取证（纯逻辑校验恒为 false）
    pub runtime_verified: bool,
    pub cold_start_ok: Option<bool>,
    pub task_executed: Option<bool>,
    pub restart_ok: Option<bool>,
    pub restore_ok: Option<bool>,
    pub source_unchanged: Option<bool>,
    pub artifact_openable: Option<bool>,
    pub network_requests: Option<u32>,
    pub cloud_calls: Option<u32>,
    /// 仍待真实隔离机人工/自动化取证的项目
    pub pending_evidence: Vec<String>,
}

/// 复验与运行约束。
pub fn recheck_contract(
    contract: &IsolationContract,
    task: &str,
    now: u64,
    clock_ok: bool,
    model_present: bool,
) -> Result<(), String> {
    // 复验撤销介质
    if !contract.revocation_media_valid {
        return Err("撤销介质无效或缺失：拒绝交付与受限任务".into());
    }
    // 复验回滚介质
    if !contract.rollback_media_ready {
        return Err("回滚介质未就绪：拒绝交付".into());
    }
    check_offline_scope(
        &contract.allowed_tasks,
        task,
        contract.lease_expires_at,
        now,
        clock_ok,
        contract.online_dependent_actions.iter().any(|a| a == task),
    )?;
    // 模型缺失（断网单机需要本机模型；内网版需要内网模型）
    if !model_present {
        return Err("模型缺失：停止受限任务，无静默降级".into());
    }
    Ok(())
}

/// 同时用于完整交付合同与只允许本机办公规则的签名介质。
pub(crate) fn check_offline_scope(
    allowed: &[String],
    task: &str,
    until: u64,
    now: u64,
    clock_ok: bool,
    online: bool,
) -> Result<(), String> {
    if now >= until {
        return Err("离线许可已过期：停止受限任务，无静默降级".into());
    }
    if !clock_ok {
        return Err("时钟异常：停止受限任务，无静默降级".into());
    }
    if online {
        return Err(format!("该动作依赖在线复验，隔离环境禁止执行: {task}"));
    }
    // 合同任务范围
    if !allowed.iter().any(|t| t == task) {
        return Err(format!("任务不在合同限定的离线任务内: {task}"));
    }
    Ok(())
}

/// 校验隔离交付合同前置条件，并如实列出待真机取证项。
/// 注意：本函数不执行真实冷启/重启/抓包，绝不伪造运行时 `true` 或 `0`。
pub fn run_delivery(
    contract: &IsolationContract,
    task: &str,
    now: u64,
    clock_ok: bool,
    model_present: bool,
) -> Result<DeliveryRunReport, String> {
    recheck_contract(contract, task, now, clock_ok, model_present)?;
    Ok(DeliveryRunReport {
        edition: contract.edition.as_str().to_string(),
        task: task.to_string(),
        contract_ok: true,
        runtime_verified: false,
        cold_start_ok: None,
        task_executed: None,
        restart_ok: None,
        restore_ok: None,
        source_unchanged: None,
        artifact_openable: None,
        network_requests: None,
        cloud_calls: None,
        pending_evidence: vec![
            "真机冷启日志".into(),
            "任务执行与原件摘要对比".into(),
            "重启与恢复演练记录".into(),
            "禁网抓包与零公网回退证明".into(),
        ],
    })
}

/// 回滚复验：使用回滚介质恢复上一可信档位（要求介质就绪）。
pub fn rollback_edition(contract: &IsolationContract, authorized: bool) -> Result<(), String> {
    if !authorized {
        return Err("未授权回滚".into());
    }
    if !contract.rollback_media_ready {
        return Err("回滚介质未就绪，无法回滚".into());
    }
    Ok(())
}

/// 停发不合格交付档位（回退手段）：返回停发记录说明。
pub fn stop_edition(edition: DeliveryEdition, reason: &str) -> String {
    format!("已停发交付档位 {}：{reason}", edition.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn air_gapped_contract() -> IsolationContract {
        IsolationContract {
            edition: DeliveryEdition::AirGapped,
            allowed_tasks: vec!["recon".into(), "weekly".into(), "minutes".into()],
            lease_expires_at: 100_000,
            revocation_media_valid: true,
            rollback_media_ready: true,
            online_dependent_actions: vec!["cloud_summary".into()],
        }
    }

    fn intranet_contract() -> IsolationContract {
        IsolationContract {
            edition: DeliveryEdition::Intranet,
            allowed_tasks: vec!["recon".into(), "weekly".into()],
            lease_expires_at: 200_000,
            revocation_media_valid: true,
            rollback_media_ready: true,
            online_dependent_actions: vec!["cloud_summary".into()],
        }
    }

    #[test]
    fn ac42a_合同前置校验通过但如实标记待真机取证() {
        for contract in [air_gapped_contract(), intranet_contract()] {
            let report = run_delivery(&contract, "recon", 50_000, true, true).unwrap();
            assert!(report.contract_ok, "合同前置校验通过");
            assert!(!report.runtime_verified, "纯逻辑校验不得伪装为真机已验收");
            assert!(report.cold_start_ok.is_none());
            assert!(report.network_requests.is_none());
            assert!(!report.pending_evidence.is_empty());
            assert_eq!(report.task, "recon");
        }
        // 断网单机也可跑周报/纪要
        let ag = air_gapped_contract();
        assert!(run_delivery(&ag, "weekly", 50_000, true, true).is_ok());
        assert!(run_delivery(&ag, "minutes", 50_000, true, true).is_ok());
        // 回滚复验
        rollback_edition(&ag, true).unwrap();
        assert!(rollback_edition(&ag, false).is_err());
        // 停发档位
        assert!(stop_edition(DeliveryEdition::AirGapped, "复验不合格").contains("已停发"));
    }

    #[test]
    fn ac42b_离线许可过期或时钟异常或模型缺失_停止受限任务且无静默降级() {
        let contract = air_gapped_contract();

        // 离线许可过期
        let err = run_delivery(&contract, "recon", 100_001, true, true).unwrap_err();
        assert!(err.contains("离线许可已过期"), "实际: {err}");
        assert!(err.contains("无静默降级"));

        // 时钟异常
        let err = run_delivery(&contract, "recon", 50_000, false, true).unwrap_err();
        assert!(err.contains("时钟异常"), "实际: {err}");

        // 模型缺失
        let err = run_delivery(&contract, "recon", 50_000, true, false).unwrap_err();
        assert!(err.contains("模型缺失"), "实际: {err}");
        assert!(err.contains("无静默降级"));

        // 合同外任务
        let err = run_delivery(&contract, "export_all", 50_000, true, true).unwrap_err();
        assert!(err.contains("不在合同限定"), "实际: {err}");

        // 依赖在线复验的动作：隔离环境禁止
        let err = run_delivery(&contract, "cloud_summary", 50_000, true, true).unwrap_err();
        assert!(err.contains("依赖在线复验"), "实际: {err}");

        // 撤销介质无效 → 拒绝
        let mut bad_media = contract.clone();
        bad_media.revocation_media_valid = false;
        assert!(run_delivery(&bad_media, "recon", 50_000, true, true).is_err());
        // 回滚介质未就绪 → 拒绝
        let mut no_rollback = contract.clone();
        no_rollback.rollback_media_ready = false;
        assert!(run_delivery(&no_rollback, "recon", 50_000, true, true).is_err());
    }
}
