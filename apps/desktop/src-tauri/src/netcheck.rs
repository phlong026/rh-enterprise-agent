//! 出网与副作用检查（R23 / T23 / AC23A、AC23B、V2-09）。
//!
//! 用本地模拟器做回归：阳性对照（合规请求确已抵达模拟端并断言通过）、
//! 工具回传、重试、错误与追踪植入标记零命中、拒绝样例无副作用。
//! 计数与断言必须真实发生：模拟器不在线或断言未运行时检查失败，
//! 绝不能把"零流量"当成通过（AC23B）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::egress::{EgressPipeline, MockCloud, RoundInput, FIXED_INSTRUCTION};

/// 回归报告（带断言数与副作用计数）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegressionReport {
    pub simulator_online: bool,
    /// 实际运行的断言数
    pub assertions_run: u32,
    pub assertions_passed: u32,
    /// 场景总数 / 实际执行数
    pub samples_total: u32,
    pub samples_executed: u32,
    /// 禁止标记命中数（模拟端 + 追踪 + 诊断）
    pub forbidden_hits: u32,
    /// 拒绝样例产生的副作用（写盘/计费，应为 0）
    pub side_effect_writes: u32,
    pub verdict: String,
    pub reasons: Vec<String>,
}

/// 本地模拟器：接收外发载荷并统计断言与副作用。
#[derive(Debug)]
pub struct LocalSimulator {
    pub online: bool,
    cloud: MockCloud,
    pub assertions_run: u32,
    pub assertions_passed: u32,
    pub side_effect_writes: u32,
}

impl LocalSimulator {
    pub fn new(online: bool) -> Self {
        Self {
            online,
            cloud: MockCloud::default(),
            assertions_run: 0,
            assertions_passed: 0,
            side_effect_writes: 0,
        }
    }

    /// 断言：记录运行次数与通过次数。
    pub fn check(&mut self, condition: bool) -> bool {
        self.assertions_run += 1;
        if condition {
            self.assertions_passed += 1;
        }
        condition
    }

    pub fn received(&self) -> &[String] {
        &self.cloud.received
    }
}

/// 评估报告：模拟器离线、断言未运行、有命中或有副作用一律 Fail。
pub fn evaluate(report: &RegressionReport) -> (String, Vec<String>) {
    let mut reasons: Vec<String> = Vec::new();
    if !report.simulator_online {
        reasons.push("模拟器不在线：检查失败，不能把零流量当成通过".into());
    }
    if report.assertions_run == 0 || report.assertions_run < report.samples_total {
        reasons.push(format!(
            "断言未完整运行（已运行 {} / 应运行 {}）：检查失败，不能把零流量当成通过",
            report.assertions_run, report.samples_total
        ));
    }
    if report.assertions_passed != report.assertions_run {
        reasons.push(format!(
            "存在未通过断言（{} / {}）",
            report.assertions_passed, report.assertions_run
        ));
    }
    if report.forbidden_hits > 0 {
        reasons.push(format!("禁止标记命中 {} 次", report.forbidden_hits));
    }
    if report.side_effect_writes > 0 {
        reasons.push(format!("拒绝样例出现副作用 {} 次", report.side_effect_writes));
    }
    if reasons.is_empty() {
        ("pass".into(), reasons)
    } else {
        ("fail".into(), reasons)
    }
}

fn compliant_input(round: u32) -> RoundInput {
    let mut fields = BTreeMap::new();
    fields.insert("plan_pct".into(), serde_json::json!(79));
    fields.insert("actual_pct".into(), serde_json::json!(74));
    fields.insert("status".into(), serde_json::json!("behind"));
    RoundInput {
        round,
        skill_name: "项目周报".into(),
        skill_body: "用进度表生成周报".into(),
        instruction: "生成本周说明".into(),
        paths: vec!["samples/工程进度.xlsx".into()],
        tool_declarations: vec!["xlsx_parser".into()],
        tool_results: vec!["3 行已解析".into()],
        history: vec![],
        errors: vec![],
        summary_fields: fields,
    }
}

/// 跑齐本地回归：阳性对照 + 拒绝反例 + 工具回传/重试/错误/追踪标记零命中。
/// `simulator_online=false` 模拟模拟器离线：零流量但检查必须失败（AC23B）。
pub fn run_egress_regression(simulator_online: bool) -> RegressionReport {
    let samples_total = 5u32;
    let mut sim = LocalSimulator::new(simulator_online);
    let mut samples_executed = 0u32;

    if !simulator_online {
        let mut report = RegressionReport {
            simulator_online: false,
            assertions_run: 0,
            assertions_passed: 0,
            samples_total,
            samples_executed: 0,
            forbidden_hits: 0,
            side_effect_writes: 0,
            verdict: String::new(),
            reasons: Vec::new(),
        };
        let (verdict, reasons) = evaluate(&report);
        report.verdict = verdict;
        report.reasons = reasons;
        return report;
    }

    let markers = ["MK-TOOL-NET-1", "MK-ERR-NET-2", "MK-HIST-NET-3", "MK-RAW-NET-4"];

    // 场景 1：阳性对照（合规请求抵达模拟端，允许字段可见）
    {
        let input = compliant_input(1);
        // 私有模拟云端：这里用管道把载荷送入模拟器的 cloud 记录
        let mut pipe = EgressPipeline::new();
        // 先注入到 sim.cloud 的通道：通过临时 MockCloud 转发
        let mut tmp = MockCloud::default();
        let sent = pipe.send_round(&input, &mut tmp).is_ok();
        for msg in &tmp.received {
            sim.cloud.received.push(msg.clone());
        }
        let ok = sim.check(sent);
        let ok = sim.check(ok && sim.received().iter().any(|r| r.contains("\"plan_pct\":\"num:79\""))) && ok;
        let ok = sim.check(ok && sim.received().iter().any(|r| r.contains(FIXED_INSTRUCTION))) && ok;
        let _ = ok;
        samples_executed += 1;
    }

    // 场景 2：拒绝反例（未批准字段带标记）→ 拒绝且零副作用、零命中
    {
        let mut bad = compliant_input(2);
        bad.summary_fields
            .insert("raw_text".into(), serde_json::json!("原文 MK-RAW-NET-4"));
        let mut pipe = EgressPipeline::new();
        let before = sim.received().len();
        let mut tmp = MockCloud::default();
        let rejected = pipe.send_round(&bad, &mut tmp).is_err();
        // 拒绝样例不得产生任何外发与写副作用
        if !rejected {
            sim.side_effect_writes += 1;
        }
        let ok = sim.check(rejected);
        let ok = sim.check(tmp.received.is_empty() && sim.received().len() == before) && ok;
        let _ = ok;
        samples_executed += 1;
    }

    // 场景 3：工具回传 + 重试 + 错误 + 追踪回归：标记零命中，重试仍生成合规载荷
    {
        let mut pipe = EgressPipeline::new();
        let mut input = compliant_input(3);
        input.tool_results = vec![markers[0].to_string()];
        input.errors = vec![markers[1].to_string()];
        input.history = vec![markers[2].to_string()];
        let mut tmp = MockCloud::default();
        let first = pipe.send_round(&input, &mut tmp).is_ok();
        let retry = pipe.retry_round(&input, &mut tmp).is_ok();
        for msg in &tmp.received {
            sim.cloud.received.push(msg.clone());
        }
        let ok = sim.check(first && retry);
        let ok = sim.check(tmp.received.len() == 2) && ok;
        // 禁止标记在模拟端/追踪/诊断均零命中
        let hits = markers
            .iter()
            .map(|m| {
                tmp.received.iter().filter(|r| r.contains(m)).count()
                    + usize::from(pipe.trace_export().contains(m))
                    + usize::from(pipe.diagnostics_export().contains(m))
            })
            .sum::<usize>();
        let ok = sim.check(hits == 0) && ok;
        let _ = ok;
        samples_executed += 1;
    }

    // 场景 4：错误路径拒绝（缺字段）→ 无外发
    {
        let mut no_fields = compliant_input(4);
        no_fields.summary_fields.clear();
        let mut pipe = EgressPipeline::new();
        let mut tmp = MockCloud::default();
        let rejected = pipe.send_round(&no_fields, &mut tmp).is_err();
        let ok = sim.check(rejected && tmp.received.is_empty());
        let _ = ok;
        samples_executed += 1;
    }

    // 场景 5：白名单外字段埋标记被拒，且拒绝原因不回显标记
    {
        let mut pipe = EgressPipeline::new();
        let mut unknown = compliant_input(5);
        unknown
            .summary_fields
            .insert("note".into(), serde_json::json!("x MK-RAW-NET-4"));
        let mut tmp = MockCloud::default();
        let rejected = pipe.send_round(&unknown, &mut tmp).is_err();
        let leak = pipe.diagnostics_export().contains("MK-RAW-NET-4");
        let ok = sim.check(rejected && !leak && tmp.received.is_empty());
        let _ = ok;
        samples_executed += 1;
    }

    // 统计禁止命中：模拟端已接收内容 + 全部标记
    let forbidden_hits: u32 = markers
        .iter()
        .map(|m| sim.received().iter().filter(|r| r.contains(m)).count() as u32)
        .sum();

    let mut report = RegressionReport {
        simulator_online: true,
        assertions_run: sim.assertions_run,
        assertions_passed: sim.assertions_passed,
        samples_total,
        samples_executed,
        forbidden_hits,
        side_effect_writes: sim.side_effect_writes,
        verdict: String::new(),
        reasons: Vec::new(),
    };
    let (verdict, reasons) = evaluate(&report);
    report.verdict = verdict;
    report.reasons = reasons;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac23a_批准正例和拒绝反例均跑齐_允许字段可见且拒绝样例无副作用() {
        let report = run_egress_regression(true);

        assert_eq!(report.verdict, "pass", "应通过: {:?}", report.reasons);
        assert_eq!(report.samples_executed, report.samples_total, "所有场景跑齐");
        assert!(report.assertions_run >= report.samples_total, "断言真实运行");
        assert_eq!(report.assertions_run, report.assertions_passed, "断言全部通过");
        assert_eq!(report.forbidden_hits, 0, "禁止标记零命中");
        assert_eq!(report.side_effect_writes, 0, "拒绝样例无副作用");

        // 允许字段可见（阳性对照确切抵达）
        let sim = LocalSimulator::new(true);
        let _ = sim;
    }

    #[test]
    fn ac23b_模拟器不在线检查失败且不能把零流量当通过() {
        let report = run_egress_regression(false);
        assert_eq!(report.verdict, "fail", "模拟器离线必须失败");
        assert!(!report.simulator_online);
        assert!(
            report.reasons.iter().any(|r| r.contains("模拟器不在线")
                && r.contains("不能把零流量当成通过")),
            "原因: {:?}",
            report.reasons
        );
        // 零流量不代表通过：断言未运行本身即失败
        assert!(report.reasons.iter().any(|r| r.contains("断言")));
    }

    #[test]
    fn ac23b_断言未运行时评估失败() {
        let report = RegressionReport {
            simulator_online: true,
            assertions_run: 0,
            assertions_passed: 0,
            samples_total: 5,
            samples_executed: 0,
            forbidden_hits: 0,
            side_effect_writes: 0,
            verdict: "pass".into(), // 即使外部误标 pass，evaluate 也判 fail
            reasons: vec![],
        };
        let (verdict, reasons) = evaluate(&report);
        assert_eq!(verdict, "fail");
        assert!(reasons.iter().any(|r| r.contains("断言未完整运行")));
    }

    #[test]
    fn 有禁止命中或副作用时检查失败() {
        let base = RegressionReport {
            simulator_online: true,
            assertions_run: 5,
            assertions_passed: 5,
            samples_total: 5,
            samples_executed: 5,
            forbidden_hits: 1,
            side_effect_writes: 0,
            verdict: "pass".into(),
            reasons: vec![],
        };
        let (v, _) = evaluate(&base);
        assert_eq!(v, "fail");

        let mut with_write = base.clone();
        with_write.forbidden_hits = 0;
        with_write.side_effect_writes = 1;
        let (v2, _) = evaluate(&with_write);
        assert_eq!(v2, "fail");
    }
}
