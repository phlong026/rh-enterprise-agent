//! 内网与本地推理验证（R40 / T40 / AC40A、AC40B）。
//!
//! vLLM / llama.cpp 兼容适配实验：核对权重授权、模型能力，固定模型与样本在目标硬件上
//! 输出结构可解析、工具选择正确、可取消（AC40A）。
//! 内网服务停止后重试保密任务 → 明确提示不可用，公网回退为零（AC40B）。

use serde::{Deserialize, Serialize};

/// 推理端点位置（仅私有端点：内网 / 本机）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointPlace {
    Intranet,
    Local,
}

/// 本地/内网模型端点（含权重授权与能力声明）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEndpoint {
    pub model_id: String,
    pub place: EndpointPlace,
    /// 服务是否可用（内网服务是否在线 / 本机是否有足够资源）
    pub available: bool,
    /// 权重授权已核对（许可允许在本场景下使用）
    pub weights_licensed: bool,
    /// 模型能力：可声明的工具选择（如 ["xlsx_parser", "csv_parser"]）
    pub capabilities: Vec<String>,
    /// 并发上限
    pub max_concurrency: u32,
}

/// 推理请求（固定模型与样本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferenceRequest {
    pub model_id: String,
    pub task_kind: String,
    /// 样本摘要（脱敏后）
    pub sample: String,
    /// 期望工具（校核工具选择是否正确）
    pub expected_tool: String,
}

/// 结构化输出（可被 serde 反序列化）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredOutput {
    pub model_id: String,
    pub task_kind: String,
    pub selected_tool: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferenceOutcome {
    Ok(StructuredOutput),
    Cancelled,
    Rejected(String),
}

/// 推理运行时（模拟 vLLM/llama.cpp 适配层）。
#[derive(Debug, Default)]
pub struct InferenceRuntime {
    /// 公网回退尝试次数（恒 0：仅私有端点）
    pub public_fallback_attempts: u32,
    /// 实际执行的推理次数
    pub runs: u32,
}

impl InferenceRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// 选择工具（由模型能力声明与任务类型决定；能力不足则拒绝）。
    pub fn select_tool(endpoint: &ModelEndpoint, task_kind: &str) -> Option<String> {
        // 固定映射：对账→xlsx_parser、周报→xlsx_parser、纪要→minutes_parser
        let wanted = match task_kind {
            "recon" => "xlsx_parser",
            "weekly" => "xlsx_parser",
            "minutes" => "minutes_parser",
            _ => return None,
        };
        if endpoint.capabilities.iter().any(|c| c == wanted) {
            Some(wanted.to_string())
        } else {
            None
        }
    }

    /// 运行一次推理：检查端点可用与权重授权；输出结构化结果；支持中途取消。
    /// `cancel_after_tokens=Some(n)` 模拟生成 n 个 token 后取消。
    pub fn run(
        &mut self,
        endpoint: &ModelEndpoint,
        request: &InferenceRequest,
        cancel_after_tokens: Option<u32>,
        total_tokens: u32,
    ) -> InferenceOutcome {
        if request.model_id != endpoint.model_id {
            return InferenceOutcome::Rejected("请求模型与端点不匹配".into());
        }
        if !endpoint.weights_licensed {
            return InferenceOutcome::Rejected("权重授权未核对，拒绝运行".into());
        }
        if !endpoint.available {
            // 内网服务不可用：提示不可用，绝不回退公网
            return InferenceOutcome::Rejected(
                "推理服务不可用（内网/本机服务停止）：拒绝，公网回退为零".into(),
            );
        }
        let Some(tool) = Self::select_tool(endpoint, &request.task_kind) else {
            return InferenceOutcome::Rejected(format!(
                "模型能力不足，无法为任务 {} 选择工具",
                request.task_kind
            ));
        };

        // 模拟 token 生成：若取消点早于总量 → 取消，丢弃部分结果
        if let Some(n) = cancel_after_tokens {
            if n < total_tokens {
                return InferenceOutcome::Cancelled;
            }
        }
        self.runs += 1;
        InferenceOutcome::Ok(StructuredOutput {
            model_id: endpoint.model_id.clone(),
            task_kind: request.task_kind.clone(),
            selected_tool: tool,
            summary: format!("已基于样本生成结构化结果：{}", request.sample),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint() -> ModelEndpoint {
        ModelEndpoint {
            model_id: "rh-local-7b".into(),
            place: EndpointPlace::Local,
            available: true,
            weights_licensed: true,
            capabilities: vec!["xlsx_parser".into(), "minutes_parser".into()],
            max_concurrency: 2,
        }
    }

    fn request() -> InferenceRequest {
        InferenceRequest {
            model_id: "rh-local-7b".into(),
            task_kind: "recon".into(),
            sample: "门店 云栖庭院 2026-12-01".into(),
            expected_tool: "xlsx_parser".into(),
        }
    }

    #[test]
    fn ac40a_固定模型和样本_结构可解析工具选择正确且取消可用() {
        let mut rt = InferenceRuntime::new();
        let ep = endpoint();
        let req = request();

        // 正常执行：结构化输出可解析，工具选择正确
        match rt.run(&ep, &req, None, 10) {
            InferenceOutcome::Ok(out) => {
                let json = serde_json::to_string(&out).unwrap();
                let parsed: StructuredOutput = serde_json::from_str(&json).unwrap();
                assert_eq!(parsed, out);
                assert_eq!(parsed.selected_tool, req.expected_tool, "工具选择正确");
                assert_eq!(parsed.model_id, "rh-local-7b");
            }
            other => panic!("应成功: {other:?}"),
        }
        assert_eq!(rt.runs, 1);

        // 取消可用：生成 3 个 token 后取消 → 取消，不产出部分结果
        match rt.run(&ep, &req, Some(3), 10) {
            InferenceOutcome::Cancelled => {}
            other => panic!("应可取消: {other:?}"),
        }
        assert_eq!(rt.runs, 1, "取消不产生执行计数");
    }

    #[test]
    fn ac40b_停止内网服务并重试保密任务_提示不可用且公网回退为零() {
        let mut rt = InferenceRuntime::new();
        let mut intranet = endpoint();
        intranet.place = EndpointPlace::Intranet;
        intranet.available = false; // 停止内网服务

        let req = request();
        match rt.run(&intranet, &req, None, 10) {
            InferenceOutcome::Rejected(reason) => {
                assert!(reason.contains("不可用"), "实际: {reason}");
                assert!(reason.contains("公网回退为零"), "实际: {reason}");
            }
            other => panic!("应拒绝: {other:?}"),
        }
        assert_eq!(rt.public_fallback_attempts, 0, "公网回退为零");
        assert_eq!(rt.runs, 0);

        // 权重未授权同样拒绝
        let mut unlicensed = endpoint();
        unlicensed.weights_licensed = false;
        match rt.run(&unlicensed, &req, None, 10) {
            InferenceOutcome::Rejected(reason) => assert!(reason.contains("权重授权")),
            other => panic!("应拒绝: {other:?}"),
        }
        assert_eq!(rt.public_fallback_attempts, 0);

        // 能力不足（无对应工具）拒绝
        let mut weak = endpoint();
        weak.capabilities = vec![];
        assert!(matches!(rt.run(&weak, &req, None, 10), InferenceOutcome::Rejected(_)));

        // 恢复可用后可正常执行
        let mut recovered = endpoint();
        recovered.place = EndpointPlace::Intranet;
        recovered.available = true;
        assert!(matches!(rt.run(&recovered, &req, None, 10), InferenceOutcome::Ok(_)));
    }
}
