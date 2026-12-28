//! 收款差异与独立复算（R25 / T25 / AC25A、AC25B、V2-12）。
//!
//! 按门店、日期、单号分组，流水减台账，按分复算。
//! 同组任一侧多行（重复单号）→ 整组待复核，不自动合并，不给出已确认净差。
//! 输出差异明细（含来源行号）并校验：独立复算一致、合计公式范围完整、公式缓存未过期；
//! 任一不符阻止定稿（V2-12）。源金额公式按 AC24B 在解析阶段即被拦截。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::table::ParsedTable;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupStatus {
    /// 一致
    Matched,
    /// 金额差异（流水与台账都有记录但不等）
    AmountDiff,
    /// 仅流水有记录
    FlowOnly,
    /// 仅台账有记录
    LedgerOnly,
    /// 重复单号/同组多行：整组待复核，不自动合并
    NeedsReview,
}

impl GroupStatus {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Matched => "一致",
            Self::FlowOnly => "仅流水",
            Self::LedgerOnly => "仅台账",
            Self::AmountDiff => "金额差异",
            Self::NeedsReview => "待复核",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::AmountDiff => "amount_diff",
            Self::FlowOnly => "flow_only",
            Self::LedgerOnly => "ledger_only",
            Self::NeedsReview => "needs_review",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReconGroup {
    pub store: String,
    pub date: String,
    pub doc_no: String,
    pub flow_cents: i64,
    pub ledger_cents: i64,
    /// 差额（分）= 流水 − 台账；待复核组为 0（未确认差异）
    pub diff_cents: i64,
    pub status: GroupStatus,
    /// 流水侧来源行号
    pub flow_rows: Vec<u32>,
    /// 台账侧来源行号
    pub ledger_rows: Vec<u32>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReconResult {
    pub groups: Vec<ReconGroup>,
    /// 全场净差（分）；存在待复核组时为 None（不给出已确认净差）
    pub net_difference_cents: Option<i64>,
    pub needs_review: bool,
    /// 存在重复单号时保留每笔原始金额，不把相同键的多条记录相加。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub review_rows: Vec<ReviewRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewRow {
    pub group_index: usize,
    pub side: String,
    pub row: u32,
    pub amount_cents: i64,
}

/// 按门店、日期、单号对账（AC25A、AC25B 核心）。
pub fn reconcile(flow: &ParsedTable, ledger: &ParsedTable) -> ReconResult {
    type Key = (String, String, String); // store, date, doc_no
    let mut flow_map: BTreeMap<Key, Vec<(u32, i64)>> = BTreeMap::new();
    let mut ledger_map: BTreeMap<Key, Vec<(u32, i64)>> = BTreeMap::new();

    for r in &flow.rows {
        flow_map
            .entry((r.store.clone(), r.date.clone(), r.doc_no.clone()))
            .or_default()
            .push((r.row, r.amount_cents));
    }
    for r in &ledger.rows {
        ledger_map
            .entry((r.store.clone(), r.date.clone(), r.doc_no.clone()))
            .or_default()
            .push((r.row, r.amount_cents));
    }

    let mut keys: Vec<&Key> = flow_map.keys().chain(ledger_map.keys()).collect();
    keys.sort();
    keys.dedup();

    let mut groups: Vec<ReconGroup> = Vec::new();
    let mut review_rows = Vec::new();
    let mut any_review = false;
    let mut net: i64 = 0;

    for key in keys {
        let f = flow_map.get(key).cloned().unwrap_or_default();
        let l = ledger_map.get(key).cloned().unwrap_or_default();

        let flow_sum = if f.len() == 1 { f[0].1 } else { 0 };
        let ledger_sum = if l.len() == 1 { l[0].1 } else { 0 };
        let flow_rows: Vec<u32> = f.iter().map(|(r, _)| *r).collect();
        let ledger_rows: Vec<u32> = l.iter().map(|(r, _)| *r).collect();

        let (status, diff_cents, reason) = if f.len() > 1 || l.len() > 1 {
            any_review = true;
            for (side, records) in [("流水", &f), ("台账", &l)] {
                for &(row, amount_cents) in records {
                    review_rows.push(ReviewRow {
                        group_index: groups.len(),
                        side: side.into(),
                        row,
                        amount_cents,
                    });
                }
            }
            (
                GroupStatus::NeedsReview,
                0,
                Some(format!(
                    "同组多行（流水 {} 行、台账 {} 行）：整组待复核，不自动合并",
                    f.len(),
                    l.len()
                )),
            )
        } else if !f.is_empty() && !l.is_empty() {
            let diff = flow_sum - ledger_sum;
            if diff == 0 {
                (GroupStatus::Matched, 0, None)
            } else {
                net += diff;
                (GroupStatus::AmountDiff, diff, None)
            }
        } else if !f.is_empty() {
            net += flow_sum;
            (GroupStatus::FlowOnly, flow_sum, None)
        } else {
            net -= ledger_sum;
            (GroupStatus::LedgerOnly, -ledger_sum, None)
        };

        groups.push(ReconGroup {
            store: key.0.clone(),
            date: key.1.clone(),
            doc_no: key.2.clone(),
            flow_cents: flow_sum,
            ledger_cents: ledger_sum,
            diff_cents,
            status,
            flow_rows,
            ledger_rows,
            reason,
        });
    }

    ReconResult {
        groups,
        net_difference_cents: if any_review { None } else { Some(net) },
        needs_review: any_review,
        review_rows,
    }
}

// ---- 输出差异表与校验（V2-12）----

/// 输出明细行（含来源行号可追溯）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReconOutputRow {
    pub store: String,
    pub date: String,
    pub doc_no: String,
    pub flow_cents: i64,
    pub ledger_cents: i64,
    pub diff_cents: i64,
    pub status: String,
    /// 来源行号（如 "流水!2"、"台账!3"）
    pub source_rows: Vec<String>,
}

/// 生成的差异表（工作簿模型）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReconWorkbook {
    pub rows: Vec<ReconOutputRow>,
    /// 合计公式覆盖的明细行下标范围（0-based，含端点）
    pub total_range: (usize, usize),
    /// 合计公式缓存值（分）
    pub cached_total_cents: i64,
    /// 合计公式文本（展示用）
    pub total_formula: String,
}

/// 从对账结果生成差异表模型（合计范围覆盖全部明细行）。
pub fn build_workbook(result: &ReconResult) -> ReconWorkbook {
    let rows: Vec<ReconOutputRow> = result
        .groups
        .iter()
        .map(|g| {
            let mut source_rows: Vec<String> =
                g.flow_rows.iter().map(|r| format!("流水!{r}")).collect();
            source_rows.extend(g.ledger_rows.iter().map(|r| format!("台账!{r}")));
            ReconOutputRow {
                store: g.store.clone(),
                date: g.date.clone(),
                doc_no: g.doc_no.clone(),
                flow_cents: g.flow_cents,
                ledger_cents: g.ledger_cents,
                diff_cents: g.diff_cents,
                status: g.status.as_str().to_string(),
                source_rows,
            }
        })
        .collect();
    let total_range = if rows.is_empty() {
        (0, 0)
    } else {
        (0, rows.len() - 1)
    };
    let cached_total_cents = rows.iter().map(|r| r.diff_cents).sum();
    let total_formula = if rows.is_empty() || result.needs_review {
        String::new()
    } else {
        // 明细从第 2 行开始（表头第 1 行），差异在 F 列
        format!("=SUM(F2:F{})", rows.len() + 1)
    };
    ReconWorkbook {
        rows,
        total_range,
        cached_total_cents,
        total_formula,
    }
}

/// 独立复算并校验差异表；返回全部错误（空即通过，可定稿）。
/// 检查：独立复算一致、合计范围完整、公式缓存未过期、无待复核组（V2-12）。
pub fn verify_workbook(result: &ReconResult, wb: &ReconWorkbook) -> Result<(), Vec<String>> {
    let mut errors: Vec<String> = Vec::new();

    // 0) 待复核组：不自动合并，不给出已确认净差，禁止定稿
    if result.needs_review {
        errors.push("存在待复核组（重复单号/多行）：不自动合并，不给出已确认净差，禁止定稿".into());
    }

    // 1) 独立复算：逐行用来源金额以分重算差额，与输出明细比对
    for (position, g) in result.groups.iter().enumerate() {
        let Some(row) = wb
            .rows
            .get(position)
            .filter(|r| r.store == g.store && r.date == g.date && r.doc_no == g.doc_no)
        else {
            errors.push(format!(
                "输出明细缺少分组: {} {} {}",
                g.store, g.date, g.doc_no
            ));
            continue;
        };
        let independent_diff = match g.status {
            GroupStatus::NeedsReview => 0,
            _ => g.flow_cents - g.ledger_cents,
        };
        if row.diff_cents != independent_diff
            || row.flow_cents != g.flow_cents
            || row.ledger_cents != g.ledger_cents
        {
            errors.push(format!(
                "明细差异与来源行复算不一致: {} {} {}（输出 {}，复算 {}）",
                g.store, g.date, g.doc_no, row.diff_cents, independent_diff
            ));
        }
        if row.source_rows.is_empty() {
            errors.push(format!("输出明细缺少来源行号: {} {}", g.date, g.doc_no));
        }
    }
    if wb.rows.len() != result.groups.len() {
        errors.push(format!(
            "输出明细行数（{}）与分组数（{}）不一致",
            wb.rows.len(),
            result.groups.len()
        ));
    }

    // 2) 合计公式范围：必须覆盖全部明细行（删去一行即报错）
    if !wb.rows.is_empty() {
        let (start, end) = wb.total_range;
        if !result.needs_review && wb.total_formula != format!("=SUM(F2:F{})", wb.rows.len() + 1) {
            errors.push("合计公式范围不正确，须覆盖全部差额明细".into());
        }
        if end >= wb.rows.len() {
            errors.push("合计公式范围超出明细".into());
        }
        if start != 0 || end.saturating_add(1) < wb.rows.len() {
            for i in 0..wb.rows.len() {
                if i < start || i > end {
                    errors.push(format!(
                        "合计公式范围遗漏明细行：第 {} 行（输出 {}）不在范围 {}..={}",
                        i + 1,
                        wb.rows[i].doc_no,
                        start,
                        end
                    ));
                }
            }
        }
    }

    // 3) 公式缓存：必须等于范围内明细的独立复算合计
    let (start, end) = wb.total_range;
    let recomputed_total: i64 = wb
        .rows
        .iter()
        .enumerate()
        .filter(|(i, _)| *i >= start && *i <= end)
        .map(|(_, r)| r.diff_cents)
        .sum();
    if wb.cached_total_cents != recomputed_total {
        errors.push(format!(
            "公式缓存过期：缓存 {} 与复算合计 {} 不一致",
            wb.cached_total_cents, recomputed_total
        ));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// 对刚生成的工作簿重新开卷。独立按原始记录分桶，逐行核对数值、空白和来源，
/// 再从源表直接求净额并对比公式范围与缓存。仅接收本机生成的有界输出。
pub(crate) fn verify_xlsx(
    bytes: &[u8],
    flow: &ParsedTable,
    ledger: &ParsedTable,
) -> Result<(), String> {
    use crate::table::{ParsedRow, parse_amount_cents};
    use calamine::{Data, Range, Reader, Xlsx, open_workbook_from_rs};
    fn text_at(sheet: &Range<Data>, r: u32, c: u32) -> String {
        sheet
            .get_value((r, c))
            .map(ToString::to_string)
            .unwrap_or_default()
    }
    fn check_money(
        sheet: &Range<Data>,
        r: u32,
        c: u32,
        expected: Option<i64>,
    ) -> Result<(), String> {
        let cell = sheet.get_value((r, c));
        let matches = match (cell, expected) {
            (None | Some(Data::Empty), None) => true,
            (Some(n @ (Data::Float(_) | Data::Int(_))), Some(amount)) => {
                parse_amount_cents(&n.to_string()) == Ok(amount)
            }
            _ => false,
        };
        if matches {
            Ok(())
        } else {
            Err(format!(
                "成品第 {} 行第 {} 列金额、空白或公式缓存复核失败",
                r + 1,
                c + 1
            ))
        }
    }
    let mut wb: Xlsx<_> =
        open_workbook_from_rs(std::io::Cursor::new(bytes)).map_err(|_| "无法复读对账工作簿")?;
    let detail = wb
        .worksheet_range("收款差异明细")
        .map_err(|_| "缺少差异明细表")?;
    let summary = wb.worksheet_range("汇总").map_err(|_| "缺少汇总表")?;
    let review = wb.worksheet_range("待复核").map_err(|_| "缺少待复核表")?;
    let formulas = wb
        .worksheet_formula("收款差异明细")
        .map_err(|_| "无法核验公式")?;
    let mut buckets: BTreeMap<(&str, &str, &str), [Vec<&ParsedRow>; 2]> = BTreeMap::new();
    let mut net = 0i128;
    for (side, table) in [flow, ledger].iter().enumerate() {
        for row in &table.rows {
            buckets
                .entry((&row.store, &row.date, &row.doc_no))
                .or_default()[side]
                .push(row);
            net += if side == 0 {
                i128::from(row.amount_cents)
            } else {
                -i128::from(row.amount_cents)
            };
        }
    }
    let total_row = buckets.len() as u32 + 1;
    if detail.height() != total_row as usize + 1
        || summary.height() != 7
        || text_at(&detail, total_row, 0) != "净差合计"
    {
        return Err("成品明细或汇总行数有误".into());
    }
    let mut counts = [0; 5];
    let mut pending = 1;
    for (index, ((store, date, doc), pair)) in buckets.into_iter().enumerate() {
        let r = index as u32 + 1;
        let disputed = pair.iter().any(|records| records.len() > 1);
        let mut delta = 0;
        for (side, records) in pair.iter().enumerate() {
            let amount = match records.as_slice() {
                [single] => Some(single.amount_cents),
                _ => None,
            };
            check_money(&detail, r, 3 + side as u32, amount)?;
            let ids: Vec<_> = records.iter().map(|r| r.row).collect();
            if text_at(&detail, r, 7 + side as u32) != crate::ooxml::join_rows(&ids) {
                return Err(format!("差异明细第 {} 行来源行号不一致", r + 1));
            }
            if disputed {
                for source in records {
                    let side_name = if side == 0 { "流水" } else { "台账" };
                    if [store, date, doc, side_name]
                        .iter()
                        .enumerate()
                        .any(|(col, s)| text_at(&review, pending, col as u32) != *s)
                        || text_at(&review, pending, 4) != source.row.to_string()
                    {
                        return Err(format!("待复核第 {} 行记录不一致", pending + 1));
                    }
                    check_money(&review, pending, 5, Some(source.amount_cents))?;
                    pending += 1;
                }
            } else if let Some(cents) = amount {
                delta += if side == 0 { cents } else { -cents };
            }
        }
        let category = if disputed {
            4
        } else if pair[0].is_empty() {
            3
        } else if pair[1].is_empty() {
            2
        } else {
            usize::from(delta != 0)
        };
        counts[category] += 1;
        let label = ["一致", "金额差异", "仅流水", "仅台账", "待复核"][category];
        if [store, date, doc]
            .iter()
            .enumerate()
            .any(|(c, s)| text_at(&detail, r, c as u32) != *s)
            || text_at(&detail, r, 6) != label
            || !matches!(detail.get_value((r, 2)), Some(Data::String(_)))
        {
            return Err(format!("差异明细第 {} 行单据或分类不一致", r + 1));
        }
        check_money(&detail, r, 5, (!disputed).then_some(delta))?;
    }
    if review.height() != pending as usize
        || counts
            .iter()
            .enumerate()
            .any(|(i, n)| text_at(&summary, i as u32 + 1, 1) != n.to_string())
    {
        return Err("待复核行数或汇总组数与源表不一致".into());
    }
    let expected = (pending == 1).then_some(i64::try_from(net).map_err(|_| "净差越界")?);
    check_money(&detail, total_row, 5, expected)?;
    check_money(&summary, 6, 1, expected)?;
    let expected_formula = expected.map(|_| format!("SUM(F2:F{total_row})"));
    if formulas.used_cells().count() != usize::from(expected.is_some())
        || formulas.get_value((total_row, 5)) != expected_formula.as_ref()
    {
        return Err("成品净差合计公式范围复核失败".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::parse_csv;

    const SAMPLE_A_FLOW: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,200\n云栖庭院,2026-12-03,003,CNY,300\n";
    const SAMPLE_A_LEDGER: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,180\n云栖庭院,2026-12-04,004,CNY,400\n";

    fn sample_a() -> ReconResult {
        let flow = parse_csv("流水", SAMPLE_A_FLOW).unwrap();
        let ledger = parse_csv("台账", SAMPLE_A_LEDGER).unwrap();
        reconcile(&flow, &ledger)
    }

    #[test]
    fn ac25a_样例A_一致_多20元_仅流水_仅台账_净差负80元() {
        let r = sample_a();
        assert!(!r.needs_review);
        assert_eq!(r.groups.len(), 4);

        let g = |doc: &str| r.groups.iter().find(|g| g.doc_no == doc).unwrap();

        // A 一致
        assert_eq!(g("001").status, GroupStatus::Matched);
        assert_eq!(g("001").diff_cents, 0);
        // B 多 20 元（流水 200 − 台账 180 = +2000 分）
        assert_eq!(g("002").status, GroupStatus::AmountDiff);
        assert_eq!(g("002").diff_cents, 2_000);
        // C 仅流水
        assert_eq!(g("003").status, GroupStatus::FlowOnly);
        assert_eq!(g("003").diff_cents, 30_000);
        // D 仅台账
        assert_eq!(g("004").status, GroupStatus::LedgerOnly);
        assert_eq!(g("004").diff_cents, -40_000);
        // 净差 = 600 − 680 = −80 元
        assert_eq!(r.net_difference_cents, Some(-8_000));

        // 差异表：可生成且校验通过（独立复算一致、范围完整、缓存未过期）
        let wb = build_workbook(&r);
        assert_eq!(wb.cached_total_cents, -8_000);
        verify_workbook(&r, &wb).unwrap();
        // 来源行号可追溯
        assert_eq!(
            wb.rows
                .iter()
                .find(|x| x.doc_no == "002")
                .unwrap()
                .source_rows,
            vec!["流水!3".to_string(), "台账!3".to_string()]
        );
    }

    #[test]
    fn ac25b_样例B增加同号记录_B全组待复核_不自动合并_不给出已确认净差() {
        // 样例 A 的流水末尾追加 B 200（同号，流水第 5 行）
        let flow_b = format!("{}云栖庭院,2026-12-02,002,CNY,200\n", SAMPLE_A_FLOW);
        let flow = parse_csv("流水", &flow_b).unwrap();
        let ledger = parse_csv("台账", SAMPLE_A_LEDGER).unwrap();

        let r = reconcile(&flow, &ledger);
        assert!(r.needs_review);
        assert_eq!(r.net_difference_cents, None, "不给出已确认净差");

        let b = r.groups.iter().find(|g| g.doc_no == "002").unwrap();
        assert_eq!(b.status, GroupStatus::NeedsReview);
        assert_eq!(b.diff_cents, 0, "不自动合并、未确认差异");
        assert_eq!(b.flow_rows, vec![3, 5], "流水第 3、5 行");
        assert_eq!(b.ledger_rows, vec![3], "台账第 3 行");
        assert!(b.reason.as_deref().unwrap().contains("待复核"));

        // 其他组仍可查看但整体带待复核标记
        assert_eq!(r.groups.len(), 4);

        // 待复核结果阻止定稿
        let wb = build_workbook(&r);
        let errs = verify_workbook(&r, &wb).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("待复核") && e.contains("禁止定稿"))
        );
    }

    #[test]
    fn v2_12_合计范围删行与过期公式缓存均被识别并阻止定稿() {
        let r = sample_a();
        let wb = build_workbook(&r);
        verify_workbook(&r, &wb).unwrap();

        // 1) 合计范围删去一行（范围少覆盖最后一行）
        let mut bad_range = wb.clone();
        bad_range.total_range = (0, wb.rows.len() - 2);
        let errs = verify_workbook(&r, &bad_range).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("合计公式范围遗漏")),
            "应识别范围错误: {errs:?}"
        );

        // 2) 注入过期公式缓存
        let mut stale_cache = wb.clone();
        stale_cache.cached_total_cents = wb.cached_total_cents + 100;
        let errs2 = verify_workbook(&r, &stale_cache).unwrap_err();
        assert!(
            errs2.iter().any(|e| e.contains("公式缓存过期")),
            "应识别缓存错误: {errs2:?}"
        );

        // 3) 明细与来源复算不一致（篡改某行差额）
        let mut bad_detail = wb.clone();
        bad_detail.rows[1].diff_cents += 1;
        bad_detail.cached_total_cents += 1;
        let errs3 = verify_workbook(&r, &bad_detail).unwrap_err();
        assert!(
            errs3.iter().any(|e| e.contains("不一致")),
            "应识别独立复算不一致: {errs3:?}"
        );
    }

    #[test]
    fn 源表金额公式在解析阶段即被拦截() {
        let formula_csv = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,=100+0\n";
        assert!(parse_csv("流水", formula_csv).is_err());
    }

    #[test]
    fn 空表或无差异时行为稳定() {
        let flow = parse_csv("流水", SAMPLE_A_FLOW).unwrap();
        let same_ledger = parse_csv("台账", SAMPLE_A_FLOW).unwrap();
        let r = reconcile(&flow, &same_ledger);
        assert!(!r.needs_review);
        assert_eq!(r.net_difference_cents, Some(0));
        assert!(r.groups.iter().all(|g| g.status == GroupStatus::Matched));
        let wb = build_workbook(&r);
        verify_workbook(&r, &wb).unwrap();
    }
}
