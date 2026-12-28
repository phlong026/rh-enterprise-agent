//! 管理台与真实策略复验（R35 / T35 / AC35A、AC35B、V2-16）。
//!
//! 受管测试环境：真实身份、设备、策略、授权与计量下复跑请求，
//! 仅合规请求放行；停用、跨企业、撤权、超额、设备停用、模型未许可均拦截（AC35A）。
//! 管理接口鉴权：普通用户直接请求管理接口拒绝；跨部门导出拒绝；审计日志只含脱敏元数据，
//! 不含原文密钥（AC35B）。

use serde::Serialize;

/// 受管主体状态（真实身份/设备/策略/计量）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubjectState {
    pub subject: String,
    pub tenant_id: String,
    pub disabled: bool,
    /// 撤权（策略撤销序列前进后失效）
    pub revoked: bool,
    pub remaining_budget_cents: i64,
    pub model_allowed: bool,
    pub allowed_models: Vec<String>,
    pub device_enabled: bool,
    pub token_expires_at: u64,
    pub department: String,
    pub is_admin: bool,
}

/// 受管测试环境。
#[derive(Debug, Clone, Default)]
pub struct ComplianceEnv {
    pub tenant_id: String,
    pub states: Vec<SubjectState>,
    /// 上游调用次数（仅合规请求放行后递增）
    pub upstream_calls: u32,
    /// 脱敏拦截记录（仅主体与原因类别，不含原文/密钥）
    pub blocked: Vec<String>,
}

impl ComplianceEnv {
    pub fn find(&self, subject: &str) -> Option<&SubjectState> {
        self.states.iter().find(|s| s.subject == subject)
    }
}

/// 一次模型请求（经真实身份/策略/计量复核）。
#[derive(Debug, Clone)]
pub struct InferAttempt<'a> {
    pub subject: &'a str,
    pub claimed_tenant: &'a str,
    pub model: &'a str,
    pub cost_cents: i64,
    pub now: u64,
}

/// 合规复核：仅合规请求放行；任何拒绝零上游调用。
pub fn evaluate_infer(env: &mut ComplianceEnv, attempt: &InferAttempt<'_>) -> Result<(), String> {
    let reject = |env: &mut ComplianceEnv, reason: &str| -> Result<(), String> {
        env.blocked
            .push(format!("subject={} reason={reason}", attempt.subject));
        Err(reason.to_string())
    };

    // 跨企业
    if attempt.claimed_tenant != env.tenant_id {
        return reject(env, "跨企业拦截");
    }
    let Some(state) = env.find(attempt.subject).cloned() else {
        return reject(env, "身份不存在");
    };
    if state.tenant_id != env.tenant_id {
        return reject(env, "跨企业拦截");
    }
    if state.disabled {
        return reject(env, "停用拦截");
    }
    if state.revoked {
        return reject(env, "撤权拦截");
    }
    if attempt.now > state.token_expires_at {
        return reject(env, "凭证过期拦截");
    }
    if !state.device_enabled {
        return reject(env, "设备停用拦截");
    }
    if !state.model_allowed || !state.allowed_models.iter().any(|m| m == attempt.model) {
        return reject(env, "模型未许可拦截");
    }
    if state.remaining_budget_cents < attempt.cost_cents {
        return reject(env, "超额拦截");
    }

    // 放行：扣减额度并调用上游（仅一次）
    if let Some(s) = env.states.iter_mut().find(|s| s.subject == attempt.subject) {
        s.remaining_budget_cents -= attempt.cost_cents;
    }
    env.upstream_calls += 1;
    Ok(())
}

// ---- 管理台接口（AC35B）----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum AdminRequest {
    ListIdentities,
    ExportRecords { department: String },
}

#[derive(Debug, Default)]
pub struct AdminConsole {
    /// 导出开关（回退时收紧为管理员只读，停导出）
    pub export_enabled: bool,
    /// 脱敏审计日志（仅主体/动作/原因，无原文密钥）
    pub audit_log: Vec<String>,
}

impl AdminConsole {
    pub fn new(export_enabled: bool) -> Self {
        Self {
            export_enabled,
            audit_log: Vec::new(),
        }
    }
}

/// 处理管理接口请求：普通用户拒绝；导出需开启且不得跨部门。
pub fn handle_admin_request(
    env: &ComplianceEnv,
    console: &mut AdminConsole,
    caller_subject: &str,
    request: AdminRequest,
) -> Result<Vec<String>, String> {
    let Some(caller) = env.find(caller_subject) else {
        return Err("调用者不存在".into());
    };
    if !caller.is_admin {
        console.audit_log.push(format!(
            "admin_api denied subject={caller_subject} reason=not_admin"
        ));
        return Err("拒绝：普通用户无权访问管理接口".into());
    }
    match request {
        AdminRequest::ListIdentities => {
            let rows: Vec<String> = env
                .states
                .iter()
                .map(|s| {
                    format!(
                        "{}|{}|{}|{}",
                        s.subject,
                        s.department,
                        if s.disabled { "disabled" } else { "active" },
                        if s.is_admin { "admin" } else { "user" }
                    )
                })
                .collect();
            console
                .audit_log
                .push(format!("admin_api list_identities subject={caller_subject} rows={}", rows.len()));
            Ok(rows)
        }
        AdminRequest::ExportRecords { department } => {
            if !console.export_enabled {
                console.audit_log.push(format!(
                    "admin_export denied subject={caller_subject} reason=export_disabled"
                ));
                return Err("导出已停用（管理员只读）".into());
            }
            if caller.department != department {
                console.audit_log.push(format!(
                    "admin_export denied subject={caller_subject} reason=cross_department"
                ));
                return Err(format!(
                    "跨部门导出拒绝：调用者部门 {}，目标部门 {department}",
                    caller.department
                ));
            }
            let rows: Vec<String> = env
                .states
                .iter()
                .filter(|s| s.department == department)
                .map(|s| {
                    format!(
                        "{}|{}|{}",
                        s.subject,
                        s.department,
                        if s.disabled { "disabled" } else { "active" }
                    )
                })
                .collect();
            console.audit_log.push(format!(
                "admin_export allowed subject={caller_subject} department={department} rows={}",
                rows.len()
            ));
            Ok(rows)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, dept: &str, is_admin: bool) -> SubjectState {
        SubjectState {
            subject: name.to_string(),
            tenant_id: "tenant-a".into(),
            disabled: false,
            revoked: false,
            remaining_budget_cents: 5_000,
            model_allowed: true,
            allowed_models: vec!["rh-summary".into()],
            device_enabled: true,
            token_expires_at: 100_000,
            department: dept.to_string(),
            is_admin,
        }
    }

    fn env() -> ComplianceEnv {
        ComplianceEnv {
            tenant_id: "tenant-a".into(),
            states: vec![
                state("张伟", "工程部", false),
                state("李娜", "财务部", false),
                state("王强", "工程部", false),
                state("赵敏", "工程部", false),
                state("孙丽", "工程部", false),
                state("周涛", "工程部", false),
                state("管理员-工程", "工程部", true),
                state("管理员-财务", "财务部", true),
            ],
            upstream_calls: 0,
            blocked: Vec::new(),
        }
    }

    fn attempt<'a>(subject: &'a str, tenant: &'a str) -> InferAttempt<'a> {
        InferAttempt {
            subject,
            claimed_tenant: tenant,
            model: "rh-summary",
            cost_cents: 500,
            now: 5_000,
        }
    }

    #[test]
    fn ac35a_真实身份策略和计量重验_仅合规放行其余全拦截() {
        let mut e = env();
        // 改状态：李娜停用、赵敏撤权、孙丽超预算、周涛模型不许、王强设备停用
        e.states.iter_mut().find(|s| s.subject == "李娜").unwrap().disabled = true;
        e.states.iter_mut().find(|s| s.subject == "赵敏").unwrap().revoked = true;
        e.states.iter_mut().find(|s| s.subject == "孙丽").unwrap().remaining_budget_cents = 100;
        e.states.iter_mut().find(|s| s.subject == "周涛").unwrap().model_allowed = false;
        e.states.iter_mut().find(|s| s.subject == "王强").unwrap().device_enabled = false;

        // 合规请求（张伟）放行
        evaluate_infer(&mut e, &attempt("张伟", "tenant-a")).unwrap();
        assert_eq!(e.upstream_calls, 1);

        // 停用
        assert!(evaluate_infer(&mut e, &attempt("李娜", "tenant-a")).unwrap_err().contains("停用"));
        // 跨企业：tenant-b 声称 tenant-a
        e.states.push(SubjectState {
            subject: "外企员工".into(),
            tenant_id: "tenant-b".into(),
            ..state("外企员工", "工程部", false)
        });
        assert!(evaluate_infer(&mut e, &attempt("外企员工", "tenant-a")).unwrap_err().contains("跨企业"));
        // 撤权
        assert!(evaluate_infer(&mut e, &attempt("赵敏", "tenant-a")).unwrap_err().contains("撤权"));
        // 超额
        assert!(evaluate_infer(&mut e, &attempt("孙丽", "tenant-a")).unwrap_err().contains("超额"));
        // 设备停用
        assert!(evaluate_infer(&mut e, &attempt("王强", "tenant-a")).unwrap_err().contains("设备停用"));
        // 模型未许可
        assert!(evaluate_infer(&mut e, &attempt("周涛", "tenant-a")).unwrap_err().contains("模型未许可"));

        // 仅合规请求 1 次上游调用（所有拒绝均为 0 上游调用）
        assert_eq!(e.upstream_calls, 1);
        assert_eq!(e.blocked.len(), 6, "六类拦截均有脱敏记录");
        // 拦截记录只含主体与原因，不含模型输出/原文
        let all = e.blocked.join("|");
        assert!(!all.contains("sk-") && !all.contains("原文"));
    }

    #[test]
    fn ac35b_普通用户请求管理接口或跨部门导出拒绝且日志无原文密钥() {
        let e = env();
        let mut console = AdminConsole::new(true);

        // 普通用户直接请求管理接口 → 拒绝
        let err = handle_admin_request(&e, &mut console, "张伟", AdminRequest::ListIdentities).unwrap_err();
        assert!(err.contains("普通用户无权访问管理接口"), "实际: {err}");

        // 管理员可查看身份元数据
        let rows = handle_admin_request(&e, &mut console, "管理员-工程", AdminRequest::ListIdentities).unwrap();
        assert!(rows.iter().any(|r| r.contains("张伟")));
        assert!(!rows.iter().any(|r| r.contains("sk-")), "元数据无密钥");

        // 跨部门导出 → 拒绝
        let err = handle_admin_request(
            &e,
            &mut console,
            "管理员-工程",
            AdminRequest::ExportRecords { department: "财务部".into() },
        )
        .unwrap_err();
        assert!(err.contains("跨部门导出拒绝"), "实际: {err}");

        // 本部门导出 → 允许
        let rows = handle_admin_request(
            &e,
            &mut console,
            "管理员-工程",
            AdminRequest::ExportRecords { department: "工程部".into() },
        )
        .unwrap();
        assert!(rows.iter().all(|r| r.contains("工程部")));

        // 收紧为管理员只读（停导出）→ 导出拒绝
        console.export_enabled = false;
        let err = handle_admin_request(
            &e,
            &mut console,
            "管理员-工程",
            AdminRequest::ExportRecords { department: "工程部".into() },
        )
        .unwrap_err();
        assert!(err.contains("导出已停用"), "实际: {err}");

        // 日志无原文密钥
        let log = console.audit_log.join("\n");
        assert!(!log.contains("sk-"), "日志无总密钥");
        assert!(!log.contains("原文"), "日志无原文");
        assert!(log.contains("reason=not_admin"));
        assert!(log.contains("reason=cross_department"));
    }
}
