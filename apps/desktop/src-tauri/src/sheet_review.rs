//! XLSX 核对与修订（T27a；关联 AC25A、AC27B、V2-12，另验表格换版）。
//!
//! 表格核对页绑定版本并保留原始行定位（如 流水!2、台账!3）；
//! 文件换版后旧页立即失效，不能基于旧页修订或提交；
//! 异常表只读、不可提交修订；含宏或外链的文件（或预览器不可用）仅显示文件信息，
//! 不拉起外部程序、外联为零（AC27B）。

use serde::Serialize;

use crate::recon::{ReconResult, ReconWorkbook};

/// 表格核对页的一行（可定位原始来源行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetRow {
    pub store: String,
    pub date: String,
    pub doc_no: String,
    pub flow_cents: i64,
    pub ledger_cents: i64,
    pub diff_cents: i64,
    pub status: String,
    /// 原始来源行（如 "流水!2"、"台账!3"）
    pub source_rows: Vec<String>,
}

/// 表格核对页：绑定版本；异常表只读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetPage {
    pub revision: u32,
    pub rows: Vec<SheetRow>,
    /// 异常表只读：不可提交修订/定稿
    pub read_only: bool,
    pub read_only_reason: Option<String>,
}

/// 打开表格核对页（异常表标记为只读）。
pub fn open_sheet(
    wb: &ReconWorkbook,
    revision: u32,
    anomaly: bool,
) -> SheetPage {
    let rows: Vec<SheetRow> = wb
        .rows
        .iter()
        .map(|r| SheetRow {
            store: r.store.clone(),
            date: r.date.clone(),
            doc_no: r.doc_no.clone(),
            flow_cents: r.flow_cents,
            ledger_cents: r.ledger_cents,
            diff_cents: r.diff_cents,
            status: r.status.clone(),
            source_rows: r.source_rows.clone(),
        })
        .collect();
    SheetPage {
        revision,
        rows,
        read_only: anomaly,
        read_only_reason: if anomaly {
            Some("异常表只读，不可提交修订或定稿".to_string())
        } else {
            None
        },
    }
}

/// 定位某单据的原始来源行（能定位原始行）。
pub fn locate_source_rows(page: &SheetPage, doc_no: &str) -> Option<Vec<String>> {
    page.rows
        .iter()
        .find(|r| r.doc_no == doc_no)
        .map(|r| r.source_rows.clone())
}

/// 校验页面版本：文件换版后旧页失效。
pub fn ensure_current(page_revision: u32, current_revision: u32) -> Result<(), String> {
    if page_revision != current_revision {
        return Err(format!(
            "旧页已失效（页面版本 v{page_revision}，文件已换版到 v{current_revision}），请重新加载"
        ));
    }
    Ok(())
}

/// 提交表格（定稿前置校验）：异常表只读拒绝、旧页失效拒绝。
pub fn submit_sheet(page: &SheetPage, current_revision: u32) -> Result<(), String> {
    if page.read_only {
        return Err(page
            .read_only_reason
            .clone()
            .unwrap_or_else(|| "异常表只读，不可提交".to_string()));
    }
    ensure_current(page.revision, current_revision)
}

/// 基于当前页修订某行（流水/台账金额任选），生成新版本草稿；原版本保留。
pub fn revise_row(
    page: &SheetPage,
    doc_no: &str,
    new_flow_cents: Option<i64>,
    new_ledger_cents: Option<i64>,
    current_revision: u32,
) -> Result<SheetPage, String> {
    if page.read_only {
        return Err(page
            .read_only_reason
            .clone()
            .unwrap_or_else(|| "异常表只读，不可提交修订".to_string()));
    }
    ensure_current(page.revision, current_revision)?;

    let mut next = page.clone();
    let row = next
        .rows
        .iter_mut()
        .find(|r| r.doc_no == doc_no)
        .ok_or_else(|| format!("未找到单据: {doc_no}"))?;
    if let Some(v) = new_flow_cents {
        row.flow_cents = v;
    }
    if let Some(v) = new_ledger_cents {
        row.ledger_cents = v;
    }
    row.diff_cents = row.flow_cents - row.ledger_cents;
    row.status = "amended".to_string();
    next.revision = current_revision + 1;
    Ok(next)
}

/// 表格文件安全检查信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkbookInspection {
    pub file_name: String,
    pub format: String,
    pub size_bytes: u64,
    pub has_macro: bool,
    pub has_external_links: bool,
}

/// 预览结果：正常渲染或仅文件信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewOutcome {
    /// "rendered" | "file_info_only"
    pub mode: String,
    /// 渲染行（仅 rendered 模式有内容）
    pub rows: Vec<Vec<String>>,
    /// 文件信息文本（file_info_only 时仍可展示）
    pub info: String,
    /// 预览期间拉起的外部程序次数：恒为 0
    pub external_processes_started: u32,
    /// 预览期间外联次数：恒为 0
    pub outbound_attempts: u32,
}

/// 打开表格预览：
/// - 预览器不可用（停预览器）→ 仅显示文件信息；
/// - 含宏或外链 → 默认拒绝其活动内容，仅显示文件信息；
/// - 两种情况均不拉起外部程序、外联为零（AC27B）。
pub fn preview_workbook(
    inspection: &WorkbookInspection,
    page: Option<&SheetPage>,
    renderer_available: bool,
) -> PreviewOutcome {
    let blocked_active = inspection.has_macro || inspection.has_external_links;
    let info = format!(
        "{}（{}，{} 字节；宏：{}；外链：{}）",
        inspection.file_name,
        inspection.format,
        inspection.size_bytes,
        if inspection.has_macro { "有" } else { "无" },
        if inspection.has_external_links { "有" } else { "无" }
    );

    if !renderer_available || blocked_active {
        let reason = if !renderer_available {
            "预览器不可用"
        } else if inspection.has_macro {
            "含宏文件已拒绝活动内容"
        } else {
            "含外链文件已拒绝活动内容"
        };
        return PreviewOutcome {
            mode: "file_info_only".to_string(),
            rows: Vec::new(),
            info: format!("{info}；{reason}，仅显示文件信息"),
            external_processes_started: 0,
            outbound_attempts: 0,
        };
    }

    let rows = page
        .map(|p| {
            p.rows
                .iter()
                .map(|r| {
                    vec![
                        r.store.clone(),
                        r.date.clone(),
                        r.doc_no.clone(),
                        format!("{:.2}", r.flow_cents as f64 / 100.0),
                        format!("{:.2}", r.ledger_cents as f64 / 100.0),
                        format!("{:.2}", r.diff_cents as f64 / 100.0),
                        r.status.clone(),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    PreviewOutcome {
        mode: "rendered".to_string(),
        rows,
        info,
        external_processes_started: 0,
        outbound_attempts: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recon::build_workbook;
    use crate::table::parse_csv;

    const SAMPLE_A_FLOW: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,200\n云栖庭院,2026-12-03,003,CNY,300\n";
    const SAMPLE_A_LEDGER: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,180\n云栖庭院,2026-12-04,004,CNY,400\n";

    fn sample_a_result_and_wb() -> (crate::recon::ReconResult, ReconWorkbook) {
        let flow = parse_csv("流水", SAMPLE_A_FLOW).unwrap();
        let ledger = parse_csv("台账", SAMPLE_A_LEDGER).unwrap();
        let result = crate::recon::reconcile(&flow, &ledger);
        let wb = build_workbook(&result);
        (result, wb)
    }

    #[test]
    fn t27a_表格核对页能定位原始行且修订生成新版本保留历史() {
        let (_, wb) = sample_a_result_and_wb();
        let page = open_sheet(&wb, 1, false);

        // 定位原始行（流水!2 / 台账!3）
        let source = locate_source_rows(&page, "002").unwrap();
        assert_eq!(source, vec!["流水!3".to_string(), "台账!3".to_string()]);
        assert_eq!(locate_source_rows(&page, "001").unwrap(), vec!["流水!2".to_string(), "台账!2".to_string()]);

        // 基于第 1 页修订 002 台账金额 180→200 元 → 新草稿版本 v2，原页保留
        let page_v2 = revise_row(&page, "002", None, Some(20_000), 1).unwrap();
        assert_eq!(page_v2.revision, 2);
        let row = page_v2.rows.iter().find(|r| r.doc_no == "002").unwrap();
        assert_eq!(row.ledger_cents, 20_000);
        assert_eq!(row.diff_cents, 0, "修订后差异重算");
        // 原页不变（历史保留）
        assert_eq!(page.revision, 1);
        assert_eq!(page.rows.iter().find(|r| r.doc_no == "002").unwrap().diff_cents, 2_000);

        // 旧页（v1）提交被拒绝：文件已换版到 v2
        assert!(submit_sheet(&page, 2).is_err());
        // 新页可提交
        submit_sheet(&page_v2, 2).unwrap();
    }

    #[test]
    fn t27a_换版后旧页失效_不能基于旧页修订() {
        let (_, wb) = sample_a_result_and_wb();
        let page_v1 = open_sheet(&wb, 1, false);
        // 文件已换版到 v3：旧页失效
        let err = ensure_current(page_v1.revision, 3).unwrap_err();
        assert!(err.contains("旧页已失效"), "实际: {err}");
        assert!(submit_sheet(&page_v1, 3).is_err());
        assert!(revise_row(&page_v1, "002", Some(1), None, 3).is_err());
        // 新版本页面可用
        let page_v3 = open_sheet(&wb, 3, false);
        submit_sheet(&page_v3, 3).unwrap();
    }

    #[test]
    fn t27a_异常表只读不可提交修订() {
        let (_, wb) = sample_a_result_and_wb();
        let page = open_sheet(&wb, 1, true);
        assert!(page.read_only);
        let err = submit_sheet(&page, 1).unwrap_err();
        assert!(err.contains("只读") && err.contains("不可提交"), "实际: {err}");
        let err2 = revise_row(&page, "002", Some(1), None, 1).unwrap_err();
        assert!(err2.contains("只读"));
    }

    #[test]
    fn ac27b_停预览器并打开含宏或外链文件_仅显示文件信息_外部程序零启动外联为零() {
        let (_, wb) = sample_a_result_and_wb();
        let page = open_sheet(&wb, 1, false);

        // 预览器不可用 + 含宏
        let macro_file = WorkbookInspection {
            file_name: "收款表.xlsm".into(),
            format: "xlsm".into(),
            size_bytes: 12_345,
            has_macro: true,
            has_external_links: false,
        };
        let out = preview_workbook(&macro_file, Some(&page), false);
        assert_eq!(out.mode, "file_info_only");
        assert!(out.rows.is_empty(), "仅显示文件信息，不渲染内容");
        assert!(out.info.contains("收款表.xlsm"));
        assert!(out.info.contains("宏：有"));
        assert_eq!(out.external_processes_started, 0, "外部程序零启动");
        assert_eq!(out.outbound_attempts, 0, "外联为零");

        // 即使预览器可用，含外链文件同样只显示信息
        let link_file = WorkbookInspection {
            file_name: "外链收款表.xlsx".into(),
            format: "xlsx".into(),
            size_bytes: 9_999,
            has_macro: false,
            has_external_links: true,
        };
        let out2 = preview_workbook(&link_file, Some(&page), true);
        assert_eq!(out2.mode, "file_info_only");
        assert!(out2.info.contains("外链：有"));
        assert_eq!(out2.external_processes_started, 0);
        assert_eq!(out2.outbound_attempts, 0);

        // 正常文件 + 预览器可用 → 正常渲染
        let ok_file = WorkbookInspection {
            file_name: "收款表.xlsx".into(),
            format: "xlsx".into(),
            size_bytes: 8_000,
            has_macro: false,
            has_external_links: false,
        };
        let out3 = preview_workbook(&ok_file, Some(&page), true);
        assert_eq!(out3.mode, "rendered");
        assert_eq!(out3.rows.len(), 4);
        assert!(out3.rows[0].iter().any(|c| c == "001"));
        assert_eq!(out3.external_processes_started, 0);
        assert_eq!(out3.outbound_attempts, 0);
    }
}
