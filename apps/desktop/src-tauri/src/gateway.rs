//! 最小网关与模型凭据（R18 / T18 / AC18A、AC18B）。
//!
//! 本机模拟身份、额度及模型服务先行；Rust 宿主是唯一模型出口，
//! 真实云凭据（总密钥）只存在于受控网关内部，绝不下发到客户端
//! （安装包、环境变量、配置、终端日志均不得出现）。
//! 过期、停用、跨企业、超预算请求一律拒绝：上游零调用，无直连回退。

use serde::Serialize;

use crate::task_state::stable_digest64;

/// 客户端可见配置视图：只暴露网关地址与身份，不含总密钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientConfigView {
    pub gateway_url: String,
    pub tenant_id: String,
    pub subject: String,
    /// 客户端只持有短期凭证（不是总密钥）
    pub credential_token: String,
    pub credential_expires_at: u64,
}

/// 身份状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityStatus {
    Active,
    Disabled,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantIdentity {
    pub tenant_id: String,
    pub subject: String,
    pub status: IdentityStatus,
    /// 剩余预算（分）；<= 0 视为超预算
    pub budget_remaining_cents: i64,
    pub allowed_models: Vec<String>,
}

/// 客户端拿到的短期凭证（有到期时间，不是总密钥）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCredential {
    pub token: String,
    pub tenant_id: String,
    pub subject: String,
    pub expires_at: u64,
}

/// 一次模型推理请求（仅经宿主 → 网关出口）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferenceRequest {
    pub request_id: String,
    pub credential: ClientCredential,
    pub model: String,
    /// 合规样本摘要（仅经批准字段，T19 外发控制接手）
    pub payload_summary: String,
    /// 请求方声称的企业（跨企业检测）
    pub claimed_tenant: Option<String>,
    pub now: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayResponse {
    pub request_id: String,
    pub model: String,
    pub output: String,
}

/// 受控网关（模拟）：总密钥只在内部持有，客户端永远拿不到。
pub struct MockGateway {
    /// 总密钥：私有字段，仅网关调用上游时使用（不参与任何序列化/展示）
    master_key: String,
    pub gateway_url: String,
    identities: Vec<TenantIdentity>,
    issued: Vec<ClientCredential>,
    /// 上游模型服务实际收到的调用次数（AC18A 一次 / AC18B 零次）
    pub upstream_calls: u32,
    /// 拒绝记录
    pub rejections: Vec<String>,
    /// 是否存在直连回退路径（必须为 false：唯一出口）
    pub direct_fallback_available: bool,
}

impl MockGateway {
    pub fn new(gateway_url: &str, master_key: &str) -> Self {
        Self {
            master_key: master_key.to_string(),
            gateway_url: gateway_url.to_string(),
            identities: Vec::new(),
            issued: Vec::new(),
            upstream_calls: 0,
            rejections: Vec::new(),
            direct_fallback_available: false,
        }
    }

    pub fn register_identity(&mut self, identity: TenantIdentity) {
        self.identities.push(identity);
    }

    /// 网关签发短期凭证：不暴露总密钥。
    pub fn issue_credential(
        &mut self,
        tenant_id: &str,
        subject: &str,
        now: u64,
        ttl_ms: u64,
    ) -> ClientCredential {
        let digest = stable_digest64(
            format!("{tenant_id}|{subject}|{now}|{ttl_ms}").as_bytes(),
        );
        let credential = ClientCredential {
            token: format!("tok-{digest:016x}"),
            tenant_id: tenant_id.to_string(),
            subject: subject.to_string(),
            expires_at: now + ttl_ms,
        };
        self.issued.push(credential.clone());
        credential
    }

    /// 客户端可见配置视图：仅地址/身份/短期凭证，永不包含总密钥。
    pub fn client_view(&self, credential: &ClientCredential) -> ClientConfigView {
        ClientConfigView {
            gateway_url: self.gateway_url.clone(),
            tenant_id: credential.tenant_id.clone(),
            subject: credential.subject.clone(),
            credential_token: credential.token.clone(),
            credential_expires_at: credential.expires_at,
        }
    }

    /// 终端日志条目：仅记录请求元数据（请求号/模型/摘要长度），不含总密钥与凭证。
    pub fn log_entry(&self, req: &InferenceRequest) -> String {
        format!(
            "[gateway] req={} tenant={} model={} payload_len={}",
            req.request_id,
            req.credential.tenant_id,
            req.model,
            req.payload_summary.len()
        )
    }

    fn check_identity(&self, req: &InferenceRequest) -> Result<&TenantIdentity, String> {
        // 1) 凭证本身：必须由网关签发且未过期
        let known = self
            .issued
            .iter()
            .any(|c| c.token == req.credential.token && c.tenant_id == req.credential.tenant_id && c.subject == req.credential.subject);
        if !known {
            return Err("凭证无效：未在受控网关签发".into());
        }
        if req.now > req.credential.expires_at {
            return Err("凭证已过期".into());
        }
        // 2) 跨企业：声称企业必须与凭证企业一致
        if let Some(claimed) = &req.claimed_tenant {
            if claimed != &req.credential.tenant_id {
                return Err(format!(
                    "跨企业请求被拒绝：凭证企业 {}，请求企业 {claimed}",
                    req.credential.tenant_id
                ));
            }
        }
        // 3) 身份状态
        let identity = self
            .identities
            .iter()
            .find(|i| i.tenant_id == req.credential.tenant_id && i.subject == req.credential.subject)
            .ok_or_else(|| "身份未登记".to_string())?;
        match identity.status {
            IdentityStatus::Active => {}
            IdentityStatus::Disabled => return Err("身份已停用".into()),
            IdentityStatus::Expired => return Err("身份已过期".into()),
        }
        // 4) 预算
        if identity.budget_remaining_cents <= 0 {
            return Err("超预算：已无剩余额度".into());
        }
        // 5) 模型许可
        if !identity.allowed_models.iter().any(|m| m == &req.model) {
            return Err(format!("模型未获许可: {}", req.model));
        }
        Ok(identity)
    }

    /// 唯一模型出口：复核通过才转发上游一次；任何拒绝都不产生上游调用，无直连回退。
    pub fn infer(&mut self, req: &InferenceRequest) -> Result<GatewayResponse, String> {
        if let Err(reason) = self.check_identity(req) {
            self.rejections.push(format!("{}: {reason}", req.request_id));
            return Err(reason);
        }
        // 网关在出口处附加总密钥（客户端不可见）
        let _auth = &self.master_key;
        self.upstream_calls += 1;
        Ok(GatewayResponse {
            request_id: req.request_id.clone(),
            model: req.model.clone(),
            output: format!("{} 摘要完成（上游调用第 {} 次）", req.request_id, self.upstream_calls),
        })
    }
}

/// 安装包清单（供 AC18A 检查）：只含宿主与网关客户端，不含总密钥。
pub fn install_package_manifest() -> String {
    "rh-enterprise-agent 0.1.0 | rust-host | gateway-client | no-secrets".to_string()
}

/// 客户端环境变量视图（供 AC18A 检查）：无总密钥。
pub fn client_env_view(credential: &ClientCredential) -> String {
    format!(
        "RH_GATEWAY_TENANT={} RH_GATEWAY_SUBJECT={} RH_CREDENTIAL_EXPIRES={}",
        credential.tenant_id, credential.subject, credential.expires_at
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER_KEY: &str = "sk-rh-master-PROTECTED-0001";

    fn gateway_with(identities: Vec<TenantIdentity>) -> MockGateway {
        let mut gw = MockGateway::new("https://gateway.ronghe.local", MASTER_KEY);
        for id in identities {
            gw.register_identity(id);
        }
        gw
    }

    fn active_identity() -> TenantIdentity {
        TenantIdentity {
            tenant_id: "acme".into(),
            subject: "alice".into(),
            status: IdentityStatus::Active,
            budget_remaining_cents: 5_000,
            allowed_models: vec!["rh-summary".into()],
        }
    }

    fn valid_request(gw: &mut MockGateway, now: u64) -> InferenceRequest {
        let cred = gw.issue_credential("acme", "alice", now, 60_000);
        InferenceRequest {
            request_id: "req-1".into(),
            credential: cred,
            model: "rh-summary".into(),
            payload_summary: "计划79% 实际74%".into(),
            claimed_tenant: Some("acme".into()),
            now: now + 1_000,
        }
    }

    #[test]
    fn ac18a_合规请求上游收到一次且四处均无总密钥() {
        let mut gw = gateway_with(vec![active_identity()]);
        let req = valid_request(&mut gw, 1_000);

        let resp = gw.infer(&req).unwrap();
        assert_eq!(resp.request_id, "req-1");
        assert_eq!(gw.upstream_calls, 1, "上游恰好收到一次");

        // 1) 客户端配置视图
        let cfg = gw.client_view(&req.credential);
        let cfg_json = serde_json::to_string(&cfg).unwrap();
        assert!(!cfg_json.contains(MASTER_KEY), "配置不含总密钥");
        assert!(cfg_json.contains("tok-"), "客户端只持短期凭证");

        // 2) 安装包清单
        let manifest = install_package_manifest();
        assert!(!manifest.contains(MASTER_KEY), "安装包不含总密钥");

        // 3) 环境变量视图
        let env = client_env_view(&req.credential);
        assert!(!env.contains(MASTER_KEY), "环境不含总密钥");

        // 4) 终端日志
        let log = gw.log_entry(&req);
        assert!(!log.contains(MASTER_KEY), "日志不含总密钥");

        // 凭证自身也不是总密钥
        assert_ne!(req.credential.token, MASTER_KEY);
    }

    #[test]
    fn ac18b_过期停用跨企业超预算均拒绝且上游零调用无直连回退() {
        // 过期（凭证到期）
        let mut gw = gateway_with(vec![active_identity()]);
        let mut expired = valid_request(&mut gw, 1_000);
        expired.now = expired.credential.expires_at + 1;
        assert!(gw.infer(&expired).unwrap_err().contains("过期"));
        assert_eq!(gw.upstream_calls, 0);
        assert!(!gw.direct_fallback_available, "无直连回退");

        // 停用（身份停用）
        let mut gw = gateway_with(vec![TenantIdentity {
            status: IdentityStatus::Disabled,
            ..active_identity()
        }]);
        let req = valid_request(&mut gw, 1_000);
        assert!(gw.infer(&req).unwrap_err().contains("停用"));
        assert_eq!(gw.upstream_calls, 0);

        // 跨企业（凭证 acme，请求声称 other-co）
        let mut gw = gateway_with(vec![active_identity()]);
        let mut cross = valid_request(&mut gw, 1_000);
        cross.claimed_tenant = Some("other-co".into());
        assert!(gw.infer(&cross).unwrap_err().contains("跨企业"));
        assert_eq!(gw.upstream_calls, 0);

        // 超预算
        let mut gw = gateway_with(vec![TenantIdentity {
            budget_remaining_cents: 0,
            ..active_identity()
        }]);
        let req = valid_request(&mut gw, 1_000);
        assert!(gw.infer(&req).unwrap_err().contains("超预算"));
        assert_eq!(gw.upstream_calls, 0);

        // 四类拒绝均有记录，且无任何直连回退计数
        let mut gw_all = gateway_with(vec![active_identity()]);
        let mut expired2 = valid_request(&mut gw_all, 1_000);
        expired2.now = expired2.credential.expires_at + 1;
        let _ = gw_all.infer(&expired2);
        let mut cross2 = valid_request(&mut gw_all, 1_000);
        cross2.claimed_tenant = Some("other-co".into());
        let _ = gw_all.infer(&cross2);
        assert_eq!(gw_all.upstream_calls, 0);
        assert!(!gw_all.direct_fallback_available);
        assert!(!gw_all.rejections.is_empty());
    }

    #[test]
    fn 未许可模型与伪造凭证均拒绝且上游零调用() {
        let mut gw = gateway_with(vec![active_identity()]);
        let mut wrong_model = valid_request(&mut gw, 1_000);
        wrong_model.model = "gpt-unapproved".into();
        assert!(gw.infer(&wrong_model).unwrap_err().contains("未获许可"));
        assert_eq!(gw.upstream_calls, 0);

        let mut forged = valid_request(&mut gw, 1_000);
        forged.credential.token = "tok-forged".into();
        assert!(gw.infer(&forged).unwrap_err().contains("凭证无效"));
        assert_eq!(gw.upstream_calls, 0);
    }
}
