//! 三类任务与模型路由（R22 / T22 / AC22A、AC22B）。
//!
//! 三类任务：
//! - 本机规则（LocalRule）：不调用模型，固定走本机规则；
//! - 获准云摘要（CloudSummary）：可在获准端点间路由（云/内网/本机模型）；
//! - 保密任务（Confidential）：只允许本机或内网私有端点，缺合规端点时明确拒绝，
//!   绝不降级到公网（公网零请求）。
//! 同一脱敏任务分别切三个模拟端点：返回结构可解析，技能版本保持不变（AC22A）。

use serde::{Deserialize, Serialize};

/// 任务类别（三类任务）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskClass {
    /// 本机规则：不调用模型
    LocalRule,
    /// 获准云摘要
    CloudSummary,
    /// 保密任务：私有推理（本机/内网）
    Confidential,
}

/// 模拟端点类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    LocalRules,
    LocalModel,
    IntranetModel,
    CloudModel,
}

impl EndpointKind {
    /// 是否公网端点（保密任务禁止）。
    pub fn is_public_network(self) -> bool {
        matches!(self, Self::CloudModel)
    }

    /// 是否模型端点（本机规则不是模型调用）。
    pub fn is_model_endpoint(self) -> bool {
        !matches!(self, Self::LocalRules)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalRules => "local_rules",
            Self::LocalModel => "local_model",
            Self::IntranetModel => "intranet_model",
            Self::CloudModel => "cloud_model",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub kind: EndpointKind,
    pub available: bool,
    pub version: String,
}

/// 路由决策：明确给出端点与是否模型调用；无合规端点时 endpoint=None（拒绝推理）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteDecision {
    pub endpoint: Option<EndpointKind>,
    pub is_model_call: bool,
    pub reason: String,
}

/// 路由函数：按任务类别与可用端点决定走哪条路。
pub fn route(
    task: TaskClass,
    preferred: Option<EndpointKind>,
    endpoints: &[Endpoint],
) -> RouteDecision {
    // 1) 本机规则：不调用模型（无论首选什么，忽略模型端点）
    if task == TaskClass::LocalRule {
        return RouteDecision {
            endpoint: Some(EndpointKind::LocalRules),
            is_model_call: false,
            reason: "本地规则不调用模型".into(),
        };
    }

    let avail = |k: EndpointKind| endpoints.iter().any(|e| e.kind == k && e.available);

    // 2) 保密任务：只允许本机模型 / 内网模型；不得降级公网
    if task == TaskClass::Confidential {
        if let Some(p) = preferred {
            if p.is_model_endpoint() && !p.is_public_network() && avail(p) {
                return RouteDecision {
                    endpoint: Some(p),
                    is_model_call: true,
                    reason: format!("保密任务路由到私有端点 {}", p.as_str()),
                };
            }
        }
        for k in [EndpointKind::LocalModel, EndpointKind::IntranetModel] {
            if avail(k) {
                return RouteDecision {
                    endpoint: Some(k),
                    is_model_call: true,
                    reason: format!("保密任务路由到私有端点 {}", k.as_str()),
                };
            }
        }
        return RouteDecision {
            endpoint: None,
            is_model_call: false,
            reason: "保密任务缺少合规私有端点：拒绝推理，不得降级到公网".into(),
        };
    }

    // 3) 获准云摘要：优先首选端点；否则按 云→内网→本机模型；都没有则回退本机规则
    if let Some(p) = preferred {
        if p.is_model_endpoint() && avail(p) {
            return RouteDecision {
                endpoint: Some(p),
                is_model_call: true,
                reason: format!("按首选端点路由 {}", p.as_str()),
            };
        }
    }
    for k in [
        EndpointKind::CloudModel,
        EndpointKind::IntranetModel,
        EndpointKind::LocalModel,
    ] {
        if avail(k) {
            return RouteDecision {
                endpoint: Some(k),
                is_model_call: true,
                reason: format!("按可用端点路由 {}", k.as_str()),
            };
        }
    }
    RouteDecision {
        endpoint: Some(EndpointKind::LocalRules),
        is_model_call: false,
        reason: "无可用模型端点：回退本机规则模板，不发起模型调用".into(),
    }
}

/// 任务运行结果（结构可解析）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskOutput {
    pub endpoint: String,
    pub skill_version: String,
    pub summary: String,
}

/// 路由模拟器：计数公网请求与模型调用，便于验证零公网请求。
#[derive(Debug, Clone)]
pub struct RouteSimulator {
    pub endpoints: Vec<Endpoint>,
    pub skill_version: String,
    pub public_requests: u32,
    pub model_calls: u32,
}

impl RouteSimulator {
    pub fn new(endpoints: Vec<Endpoint>, skill_version: &str) -> Self {
        Self {
            endpoints,
            skill_version: skill_version.to_string(),
            public_requests: 0,
            model_calls: 0,
        }
    }

    pub fn run(
        &mut self,
        task: TaskClass,
        preferred: Option<EndpointKind>,
        payload: &str,
    ) -> Result<TaskOutput, String> {
        let decision = route(task, preferred, &self.endpoints);
        let Some(ep) = decision.endpoint else {
            return Err(decision.reason);
        };
        // 双保险：保密任务即使被路由到公网也拒绝（零公网请求）
        if task == TaskClass::Confidential && ep.is_public_network() {
            return Err("保密任务不得降级到公网：拒绝推理".into());
        }
        if decision.is_model_call && ep.is_model_endpoint() {
            self.model_calls += 1;
            if ep.is_public_network() {
                self.public_requests += 1;
            }
        }
        Ok(TaskOutput {
            endpoint: ep.as_str().to_string(),
            skill_version: self.skill_version.clone(),
            summary: format!("已生成结构化说明：{payload}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoints_all() -> Vec<Endpoint> {
        vec![
            Endpoint { kind: EndpointKind::LocalModel, available: true, version: "1.0".into() },
            Endpoint { kind: EndpointKind::IntranetModel, available: true, version: "1.0".into() },
            Endpoint { kind: EndpointKind::CloudModel, available: true, version: "1.0".into() },
        ]
    }

    #[test]
    fn ac22a_同一脱敏任务分别切三个模拟端点_结构可解析且技能版本不变() {
        let payload = "脱敏任务：进度 74%，计划 79%";
        let mut sim = RouteSimulator::new(endpoints_all(), "s-weekly@2.0.0");

        for (kind, preferred) in [
            (EndpointKind::CloudModel, EndpointKind::CloudModel),
            (EndpointKind::IntranetModel, EndpointKind::IntranetModel),
            (EndpointKind::LocalModel, EndpointKind::LocalModel),
        ] {
            let out = sim
                .run(TaskClass::CloudSummary, Some(preferred), payload)
                .unwrap();
            assert_eq!(out.endpoint, kind.as_str());
            assert_eq!(out.skill_version, "s-weekly@2.0.0", "技能版本不变");
            // 结构可解析：序列化→反序列化回同构
            let json = serde_json::to_string(&out).unwrap();
            let parsed: TaskOutput = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, out);
        }
        assert_eq!(sim.model_calls, 3, "三次模型端点调用");
        assert_eq!(sim.public_requests, 1, "仅云端一次属公网");
    }

    #[test]
    fn ac22b_保密任务仅剩云服务可用_拒绝推理且公网零请求() {
        let endpoints = vec![Endpoint { kind: EndpointKind::CloudModel, available: true, version: "1.0".into() }];
        let mut sim = RouteSimulator::new(endpoints, "s-weekly@2.0.0");

        let err = sim.run(TaskClass::Confidential, None, "保密数据").unwrap_err();
        assert!(err.contains("拒绝推理") && err.contains("不得降级到公网"), "实际: {err}");
        assert_eq!(sim.public_requests, 0, "公网零请求");
        assert_eq!(sim.model_calls, 0, "未发生模型调用");

        // 即使首选云端也拒绝
        let err2 = sim
            .run(TaskClass::Confidential, Some(EndpointKind::CloudModel), "保密数据")
            .unwrap_err();
        assert!(err2.contains("拒绝推理"));
        assert_eq!(sim.public_requests, 0);
    }

    #[test]
    fn 保密任务在私有端点可用时正常路由到私有端点() {
        let endpoints = vec![
            Endpoint { kind: EndpointKind::CloudModel, available: true, version: "1.0".into() },
            Endpoint { kind: EndpointKind::IntranetModel, available: true, version: "1.0".into() },
        ];
        let mut sim = RouteSimulator::new(endpoints, "s-weekly@2.0.0");
        let out = sim.run(TaskClass::Confidential, None, "保密数据").unwrap();
        assert_eq!(out.endpoint, "intranet_model");
        assert_eq!(sim.public_requests, 0);
    }

    #[test]
    fn 本地规则不调用模型_无模型端点时云摘要回退本地规则模板() {
        let mut sim = RouteSimulator::new(endpoints_all(), "s-weekly@2.0.0");
        let out = sim.run(TaskClass::LocalRule, Some(EndpointKind::CloudModel), "对账数据").unwrap();
        assert_eq!(out.endpoint, "local_rules");
        assert_eq!(sim.model_calls, 0, "本地规则不调用模型");
        assert_eq!(sim.public_requests, 0);

        // 云摘要且无模型端点可用 → 回退本机规则，不发起模型调用
        let mut sim2 = RouteSimulator::new(vec![], "s-weekly@2.0.0");
        let out2 = sim2.run(TaskClass::CloudSummary, None, "周报数据").unwrap();
        assert_eq!(out2.endpoint, "local_rules");
        assert_eq!(sim2.model_calls, 0);
    }
}
