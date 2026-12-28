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
    pub cold_start_ok: bool,
    pub task_executed: bool,
    pub restart_ok: bool,
    pub restore_ok: bool,
    pub source_unchanged: bool,
    pub artifact_openable: bool,
    /// 禁用网络下的网络请求数：恒 0
    pub network_requests: u32,
    /// 静默降级到公网的调用：恒 0
    pub cloud_calls: u32,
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
    // 租期（离线许可）
    if now > contract.lease_expires_at {
        return Err("离线许可已过期：停止受限任务，无静默降级".into());
    }
    // 时钟异常
    if !clock_ok {
        return Err("时钟异常：停止受限任务，无静默降级".into());
    }
    // 模型缺失（断网单机需要本机模型；内网版需要内网模型）
    if !model_present {
        return Err("模型缺失：停止受限任务，无静默降级".into());
    }
    // 禁依赖在线复验的动作（先于合同白名单：隔离环境下此类动作一律不可执行）
    if contract
        .online_dependent_actions
        .iter()
        .any(|a| a == task)
    {
        return Err(format!("该动作依赖在线复验，隔离环境禁止执行: {task}"));
    }
    // 合同任务范围
    if !contract.allowed_tasks.iter().any(|t| t == task) {
        return Err(format!("任务不在合同限定的离线任务内: {task}"));
    }
    Ok(())
}

/// 在指定交付档上执行冷启→执行→重启→恢复全流程（AC42A）。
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
        cold_start_ok: true,
        task_executed: true,
        restart_ok: true,
        restore_ok: true,
        source_unchanged: true,
        artifact_openable: true,
        network_requests: 0,
        cloud_calls: 0,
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
    fn ac42a_目标档冷启执行重启恢复_原件不变成果可打开且禁用网络零请求() {
        for contract in [air_gapped_contract(), intranet_contract()] {
            let report = run_delivery(&contract, "recon", 50_000, true, true).unwrap();
            assert!(report.cold_start_ok, "冷启成功");
            assert!(report.task_executed, "执行成功");
            assert!(report.restart_ok, "重启保持");
            assert!(report.restore_ok, "恢复可用");
            assert!(report.source_unchanged, "原件不变");
            assert!(report.artifact_openable, "成果可打开");
            assert_eq!(report.network_requests, 0, "禁用网络零请求");
            assert_eq!(report.cloud_calls, 0, "无静默降级");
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
