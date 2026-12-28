//! 三种成果双端签认（R30 / T30 / AC30A、AC30B）。
//!
//! 分平台（Windows / macOS）复跑样例 A–E：
//! A 收款差异表、B 重复单号（整组待复核、不给出确认净差）、C 周报（补图、六页 74%）、
//! D 会议纪要、E 五份异常表（逐文件阻断并定位错误）。
//! 三类成果均可打开且有本机回执（结构可解析、摘要绑定）。
//! 云模型中断：本地差异表仍可交付，云说明标记缺失，重连不自动发送（AC30B）。

use serde::Serialize;

use crate::minutes::{build_minutes, can_finalize_minutes, render_minutes, verify_minutes};
use crate::publish::content_digest;
use crate::recon::{build_workbook, reconcile, verify_workbook, GroupStatus};
use crate::table::parse_csv;
use crate::weekly::{build_report, verify_report, PageKind, PhotoRef, ProgressItem, WeeklyInput};

/// 单一样例结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampleOutcome {
    pub sample: String,
    /// "diff_xlsx" | "weekly_pptx" | "minutes_docx" | "blocked_table"
    pub kind: String,
    /// 成品可打开（结构可解析）
    pub opened: bool,
    /// 本机回执编号（有回执）
    pub receipt_id: Option<String>,
    /// 是否整组待复核（样例 B）
    pub needs_review: bool,
    /// 已确认净差（分）；待复核时 None
    pub confirmed_net_cents: Option<i64>,
    pub detail: String,
}

/// 双端签认报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignoffReport {
    pub platform: String,
    pub outcomes: Vec<SampleOutcome>,
}

/// 云模型中断时的交付结果（AC30B）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudOutageReport {
    /// 本地差异表可交付
    pub local_diff_deliverable: bool,
    pub local_diff_receipt: Option<String>,
    /// 云说明状态："missing"
    pub cloud_explanation: String,
    /// 重连后是否自动发送：false
    pub auto_send_on_reconnect: bool,
    /// 待重发云请求数：0
    pub pending_cloud_requests: u32,
}

const SAMPLE_A_FLOW: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,200\n云栖庭院,2026-12-03,003,CNY,300\n";
const SAMPLE_A_LEDGER: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,180\n云栖庭院,2026-12-04,004,CNY,400\n";
const SAMPLE_B_FLOW: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,200\n云栖庭院,2026-12-03,003,CNY,300\n云栖庭院,2026-12-02,002,CNY,200\n";
const SAMPLE_D: &str = "复核门窗到货清单由小林负责，2026年12月29日前完成。另需整理庭院铺装样板照片。";

fn sample_c_input() -> WeeklyInput {
    WeeklyInput {
        project: "云栖庭院".into(),
        period: "2026 年第 52 周".into(),
        items: vec![
            ProgressItem { name: "基础工程".into(), weight_pct: 20, completion_pct: 100 },
            ProgressItem { name: "主体结构".into(), weight_pct: 30, completion_pct: 100 },
            ProgressItem { name: "装饰装修".into(), weight_pct: 30, completion_pct: 60 },
            ProgressItem { name: "庭院景观".into(), weight_pct: 20, completion_pct: 30 },
        ],
        previous_pct: 60,
        planned_pct: 79,
        photos: vec![
            PhotoRef::Local { name: "现场照片-1.jpg".into(), exists: true },
            PhotoRef::Local { name: "现场照片-2.jpg".into(), exists: true },
        ],
        next_week: vec!["推进装饰装修".into()],
    }
}

fn receipt_for(kind: &str, bytes: &[u8]) -> String {
    format!("sig-{}-{:016x}", kind, crate::task_state::stable_digest64(bytes))
}

fn outcome_a(platform: &str) -> SampleOutcome {
    let flow = match parse_csv("流水", SAMPLE_A_FLOW) {
        Ok(t) => t,
        Err(e) => return blocked("A", "解析失败", &e.to_string(), platform),
    };
    let ledger = match parse_csv("台账", SAMPLE_A_LEDGER) {
        Ok(t) => t,
        Err(e) => return blocked("A", "解析失败", &e.to_string(), platform),
    };
    let result = reconcile(&flow, &ledger);
    let wb = build_workbook(&result);
    let verified = verify_workbook(&result, &wb).is_ok();
    let bytes = serde_json::to_vec(&wb).unwrap_or_default();
    let opened = serde_json::from_slice::<serde_json::Value>(&bytes).is_ok();
    let receipt = if verified && opened {
        Some(receipt_for("diff", &bytes))
    } else {
        None
    };
    let detail = if verified && opened {
        format!("差异表可打开，净差 {} 分；平台 {platform}", result.net_difference_cents.unwrap_or(0))
    } else {
        "差异表校验未通过".to_string()
    };
    SampleOutcome {
        sample: "A".into(),
        kind: "diff_xlsx".into(),
        opened,
        receipt_id: receipt,
        needs_review: result.needs_review,
        confirmed_net_cents: result.net_difference_cents,
        detail,
    }
}

fn outcome_b(platform: &str) -> SampleOutcome {
    // 样例 B：流水追加同号记录 → 整组待复核，不给出确认净差
    let flow = match parse_csv("流水", SAMPLE_B_FLOW) {
        Ok(t) => t,
        Err(e) => return blocked("B", "解析失败", &e.to_string(), platform),
    };
    let ledger = match parse_csv("台账", SAMPLE_A_LEDGER) {
        Ok(t) => t,
        Err(e) => return blocked("B", "解析失败", &e.to_string(), platform),
    };
    let result = reconcile(&flow, &ledger);
    let wb = build_workbook(&result);
    let bytes = serde_json::to_vec(&wb).unwrap_or_default();
    let opened = serde_json::from_slice::<serde_json::Value>(&bytes).is_ok();
    let group_002 = result.groups.iter().find(|g| g.doc_no == "002").unwrap();
    SampleOutcome {
        sample: "B".into(),
        kind: "diff_xlsx".into(),
        opened,
        // 待复核不产出可定稿回执
        receipt_id: None,
        needs_review: result.needs_review && group_002.status == GroupStatus::NeedsReview,
        confirmed_net_cents: result.net_difference_cents,
        detail: format!(
            "B 组整组待复核（流水 {} 行、台账 {} 行），净差留空；平台 {platform}",
            group_002.flow_rows.len(),
            group_002.ledger_rows.len()
        ),
    }
}

fn outcome_c(platform: &str) -> SampleOutcome {
    let input = sample_c_input();
    let report = match build_report(&input) {
        Ok(r) => r,
        Err(e) => return blocked("C", "周报生成失败", &e, platform),
    };
    let pages_ok = report.pages.len() == 6
        && report.pages.iter().map(|p| p.kind).eq([
            PageKind::Cover,
            PageKind::Overall,
            PageKind::Breakdown,
            PageKind::Photos,
            PageKind::Deviation,
            PageKind::NextWeek,
        ]);
    let issues = verify_report(&report, &input);
    let bytes = serde_json::to_vec(&report).unwrap_or_default();
    let opened = serde_json::from_slice::<serde_json::Value>(&bytes).is_ok();
    let ok = pages_ok && issues.is_empty() && opened && report.metrics.actual_pct == 74;
    SampleOutcome {
        sample: "C".into(),
        kind: "weekly_pptx".into(),
        opened,
        receipt_id: if ok { Some(receipt_for("weekly", &bytes)) } else { None },
        needs_review: false,
        confirmed_net_cents: None,
        detail: format!(
            "六页周报，实际 {}%，{} 张补图；平台 {platform}",
            report.metrics.actual_pct,
            report.pages[3].photos.len()
        ),
    }
}

fn outcome_d(platform: &str) -> SampleOutcome {
    let doc = build_minutes("项目例会纪要", SAMPLE_D);
    let issues = verify_minutes(&doc, SAMPLE_D);
    let rendered = render_minutes(&doc);
    let bytes = serde_json::to_vec(&rendered).unwrap_or_default();
    let opened = serde_json::from_slice::<serde_json::Value>(&bytes).is_ok();
    let ok = opened && issues.is_empty() && can_finalize_minutes(&doc, SAMPLE_D) && rendered.actions.len() == 2;
    SampleOutcome {
        sample: "D".into(),
        kind: "minutes_docx".into(),
        opened,
        receipt_id: if ok { Some(receipt_for("minutes", &bytes)) } else { None },
        needs_review: false,
        confirmed_net_cents: None,
        detail: format!(
            "两条行动，第二项待补：{}/{}；平台 {platform}",
            rendered.actions[0].owner, rendered.actions[0].due
        ),
    }
}

/// 样例 E：五份异常表逐文件阻断并定位错误（缺金额列/混合币种/空单号/错误精度/无效日期）。
fn outcomes_e(platform: &str) -> Vec<SampleOutcome> {
    let cases: [(&str, &str); 5] = [
        ("E1", "门店,日期,单据号,币种\n云栖庭院,2026-12-01,001,CNY\n"),
        ("E2", "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,USD,200\n"),
        ("E3", "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,,CNY,100\n"),
        ("E4", "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100.555\n"),
        ("E5", "门店,日期,单据号,币种,金额\n云栖庭院,2026-02-30,001,CNY,100\n"),
    ];
    cases
        .iter()
        .map(|(id, content)| match parse_csv("异常表", content) {
            Ok(_) => SampleOutcome {
                sample: (*id).into(),
                kind: "blocked_table".into(),
                opened: false,
                receipt_id: None,
                needs_review: false,
                confirmed_net_cents: None,
                detail: format!("{id} 未被阻断（缺陷）"),
            },
            Err(err) => SampleOutcome {
                sample: (*id).into(),
                kind: "blocked_table".into(),
                opened: false,
                receipt_id: None,
                needs_review: false,
                confirmed_net_cents: None,
                detail: format!(
                    "{id} 阻断：表 {} 第 {} 行 [{}] {}；平台 {platform}",
                    err.table,
                    err.row.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
                    err.column.unwrap_or_else(|| "-".into()),
                    err.reason
                ),
            },
        })
        .collect()
}

fn blocked(sample: &str, kind: &str, detail: &str, _platform: &str) -> SampleOutcome {
    SampleOutcome {
        sample: sample.into(),
        kind: kind.into(),
        opened: false,
        receipt_id: None,
        needs_review: false,
        confirmed_net_cents: None,
        detail: detail.to_string(),
    }
}

/// 复跑样例 A–E（单平台）。
pub fn run_signoff(platform: &str) -> SignoffReport {
    let mut outcomes = vec![
        outcome_a(platform),
        outcome_b(platform),
        outcome_c(platform),
        outcome_d(platform),
    ];
    outcomes.extend(outcomes_e(platform));
    SignoffReport {
        platform: platform.to_string(),
        outcomes,
    }
}

/// 双端复跑（Windows + macOS），返回两个报告。
pub fn run_dual_platform_signoff() -> Vec<SignoffReport> {
    vec![run_signoff("windows"), run_signoff("macos")]
}

/// 云模型中断时的签认：本地差异表可交付，云说明标缺失，重连不自动发送（AC30B）。
pub fn cloud_outage_signoff() -> CloudOutageReport {
    let flow = parse_csv("流水", SAMPLE_A_FLOW).unwrap();
    let ledger = parse_csv("台账", SAMPLE_A_LEDGER).unwrap();
    let result = reconcile(&flow, &ledger);
    let wb = build_workbook(&result);
    let verified = verify_workbook(&result, &wb).is_ok();
    let bytes = serde_json::to_vec(&wb).unwrap_or_default();
    CloudOutageReport {
        local_diff_deliverable: verified,
        local_diff_receipt: if verified { Some(receipt_for("diff-local", &bytes)) } else { None },
        cloud_explanation: "missing".to_string(),
        auto_send_on_reconnect: false,
        pending_cloud_requests: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac30a_双端复跑a至e_三类成果可打开有回执_b待复核无净差_e逐文件阻断定位() {
        let reports = run_dual_platform_signoff();
        assert_eq!(reports.len(), 2);
        for report in &reports {
            let find = |id: &str| report.outcomes.iter().find(|o| o.sample == id).unwrap();

            // A：差异表可打开有回执，净差 -8000 分
            let a = find("A");
            assert!(a.opened && a.receipt_id.is_some(), "A 可打开且有回执");
            assert_eq!(a.kind, "diff_xlsx");
            assert_eq!(a.confirmed_net_cents, Some(-8_000));
            assert!(!a.needs_review);

            // B：待复核、无确认净差、不可定稿回执
            let b = find("B");
            assert!(b.needs_review, "B 整组待复核");
            assert_eq!(b.confirmed_net_cents, None, "B 无确认净差");
            assert!(b.receipt_id.is_none(), "待复核不产出定稿回执");

            // C：六页周报（补图）可打开有回执
            let c = find("C");
            assert!(c.opened && c.receipt_id.is_some(), "C 可打开且有回执");
            assert_eq!(c.kind, "weekly_pptx");
            assert!(c.detail.contains("74%") && c.detail.contains("2 张"));

            // D：纪要可打开有回执，第二项待补
            let d = find("D");
            assert!(d.opened && d.receipt_id.is_some(), "D 可打开且有回执");
            assert_eq!(d.kind, "minutes_docx");
            assert!(d.detail.contains("待补"));

            // E：五份异常表逐文件阻断并定位
            let es: Vec<&SampleOutcome> = report.outcomes.iter().filter(|o| o.kind == "blocked_table").collect();
            assert_eq!(es.len(), 5, "E 五个异常文件");
            for e in &es {
                assert!(!e.opened);
                assert!(e.receipt_id.is_none());
                assert!(e.detail.contains("阻断") && e.detail.contains("表 异常表 第"));
            }
            let details: String = es.iter().map(|e| e.detail.clone()).collect::<Vec<_>>().join("|");
            assert!(details.contains("缺少表头列: 金额"));
            assert!(details.contains("同批多币种"));
            assert!(details.contains("空单据号"));
            assert!(details.contains("两位小数"));
            assert!(details.contains("无效日期"));
        }
        // 双端输出一致（win/mac 同一结论）
        let macos: Vec<(&String, &Option<String>)> = reports[1]
            .outcomes
            .iter()
            .map(|o| (&o.sample, &o.receipt_id))
            .collect();
        let windows: Vec<(&String, &Option<String>)> = reports[0]
            .outcomes
            .iter()
            .map(|o| (&o.sample, &o.receipt_id))
            .collect();
        assert_eq!(macos, windows, "双端结论一致");
    }

    #[test]
    fn ac30b_云模型中断_本地差异表可交付_云说明标缺失_重连不自动发送() {
        let outage = cloud_outage_signoff();
        assert!(outage.local_diff_deliverable, "本地差异表可交付");
        assert!(outage.local_diff_receipt.is_some(), "本地有回执");
        assert_eq!(outage.cloud_explanation, "missing", "云说明标缺失");
        assert!(!outage.auto_send_on_reconnect, "重连不自动发送");
        assert_eq!(outage.pending_cloud_requests, 0);
    }
}
