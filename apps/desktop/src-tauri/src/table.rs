//! 本机表格解析（R24 / T24 / AC24A、AC24B）。
//!
//! 接入本机 XLSX 与 UTF-8 CSV，严格校验表头、单据号、币种、金额和来源行号。
//! 首版按人民币、两位小数、整数分处理：
//! 缺表头、公式金额、混币、空单号、超过两位小数、无效日期均阻止计算并给出表名与行号。

use std::io::Cursor;

use calamine::{DataRef, Reader, Xlsx, open_workbook_from_rs};
use serde::Serialize;

mod percentages;

/// 必需表头列（顺序不限，按列名映射）。
pub const REQUIRED_COLUMNS: [&str; 5] = ["门店", "日期", "单据号", "币种", "金额"];

/// 解析错误：带表名、行号（1-based，表头为第 1 行）与列名定位（AC24B）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableError {
    pub table: String,
    pub row: Option<u32>,
    pub column: Option<String>,
    pub reason: String,
}

impl TableError {
    fn new(table: &str, row: Option<u32>, column: Option<&str>, reason: impl Into<String>) -> Self {
        Self {
            table: table.to_string(),
            row,
            column: column.map(String::from),
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "表 {} 第 {} 行{}: {}",
            self.table,
            self.row
                .map(|r| r.to_string())
                .unwrap_or_else(|| "-".into()),
            self.column
                .as_deref()
                .map(|c| format!(" [{c}]"))
                .unwrap_or_default(),
            self.reason
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedRow {
    /// 源表行号（1-based；表头占第 1 行）
    pub row: u32,
    pub store: String,
    pub date: String,
    /// 单据号按文本保留（前导零不丢失）
    pub doc_no: String,
    pub currency: String,
    /// 金额（整数分）
    pub amount_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedTable {
    pub table: String,
    pub header: Vec<String>,
    pub rows: Vec<ParsedRow>,
    pub total_cents: i64,
    /// 出现过的门店（按出现顺序去重）
    pub stores: Vec<String>,
    pub currency: String,
    pub date_min: String,
    pub date_max: String,
}

/// 校验日期是否真实存在（YYYY-MM-DD，考虑闰年）。
pub(crate) fn valid_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        s[0..4].parse::<i32>(),
        s[5..7].parse::<u32>(),
        s[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if y == 0 || !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    d <= days
}

/// 金额字符串 → 整数分（严格两位小数以内，拒绝公式与非法格式）。
pub(crate) fn parse_amount_cents(raw: &str) -> Result<i64, &'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("金额为空");
    }
    if s.starts_with('=') {
        return Err("金额为公式，禁止计算");
    }
    let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else {
        (false, s)
    };
    if body.is_empty() {
        return Err("金额格式非法");
    }
    let mut parts = body.split('.');
    let int_part = parts.next().unwrap_or("");
    let frac_part = parts.next();
    if frac_part == Some("") || parts.next().is_some() {
        return Err("金额格式非法");
    }
    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err("金额格式非法");
    }
    let frac = frac_part.unwrap_or("");
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return Err("金额格式非法");
    }
    if frac.len() > 2 {
        return Err("金额超过两位小数");
    }
    let cents = int_part
        .parse::<i64>()
        .map_err(|_| "金额越界")?
        .checked_mul(100)
        .ok_or("金额越界")?;
    let frac_cents = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().map_err(|_| "金额格式非法")? * 10,
        _ => frac.parse::<i64>().map_err(|_| "金额格式非法")?,
    };
    let total = cents.checked_add(frac_cents).ok_or("金额越界")?;
    Ok(if neg { -total } else { total })
}

/// 统一校验与构造（CSV 与 XLSX 共用）。
fn build_table(table: &str, rows: Vec<(u32, Vec<String>)>) -> Result<ParsedTable, TableError> {
    // 找表头行：第一个非全空行
    let header_pos = rows
        .iter()
        .position(|(_, cells)| cells.iter().any(|c| !c.trim().is_empty()))
        .ok_or_else(|| TableError::new(table, Some(1), None, "空表：缺少表头"))?;
    let (header_row_no, header_cells) = rows[header_pos].clone();
    let header: Vec<String> = header_cells.iter().map(|c| c.trim().to_string()).collect();

    // 必备表头列校验
    let mut col_idx: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for required in REQUIRED_COLUMNS {
        if header.iter().filter(|h| *h == required).count() > 1 {
            return Err(TableError::new(
                table,
                Some(header_row_no),
                Some(required),
                "表头重复，请仅保留一列",
            ));
        }
        match header.iter().position(|h| h == required) {
            Some(i) => {
                col_idx.insert(required, i);
            }
            None => {
                return Err(TableError::new(
                    table,
                    Some(header_row_no),
                    Some(required),
                    format!("缺少表头列: {required}"),
                ));
            }
        }
    }

    let mut parsed_rows: Vec<ParsedRow> = Vec::new();
    let mut stores: Vec<String> = Vec::new();
    let mut table_currency: Option<String> = None;
    let mut total_cents: i64 = 0;
    let mut absolute_cents = 0u64;
    let mut seen_stores = std::collections::BTreeSet::new();

    for (row_no, cells) in rows.iter().skip(header_pos + 1) {
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue; // 跳过空行（行号保持源表行号）
        }
        if cells
            .iter()
            .skip(header.len())
            .any(|s| !s.trim().is_empty())
        {
            return Err(TableError::new(
                table,
                Some(*row_no),
                None,
                "数据列多于表头，请检查金额分隔符或空表头",
            ));
        }
        let cell = |name: &str| -> String {
            let idx = col_idx[name];
            cells
                .get(idx)
                .cloned()
                .unwrap_or_default()
                .trim()
                .to_string()
        };

        let store = cell("门店");
        if store.is_empty() {
            return Err(TableError::new(
                table,
                Some(*row_no),
                Some("门店"),
                "门店为空",
            ));
        }
        let date = cell("日期");
        if !valid_date(&date) {
            return Err(TableError::new(
                table,
                Some(*row_no),
                Some("日期"),
                format!("无效日期: {date}"),
            ));
        }
        let doc_no = cell("单据号");
        if doc_no.is_empty() {
            return Err(TableError::new(
                table,
                Some(*row_no),
                Some("单据号"),
                "空单据号",
            ));
        }
        for (column, value) in [("门店", &store), ("单据号", &doc_no)] {
            if value.starts_with('=')
                || value.chars().count() > 120
                || value.chars().any(char::is_control)
            {
                return Err(TableError::new(
                    table,
                    Some(*row_no),
                    Some(column),
                    "请使用不超过 120 个字符的普通文本，不能使用公式或控制字符",
                ));
            }
        }
        let currency = cell("币种");
        if currency.is_empty() {
            return Err(TableError::new(
                table,
                Some(*row_no),
                Some("币种"),
                "币种为空",
            ));
        }
        // 先判混币（同批多币种），再判币种是否受支持
        match &table_currency {
            Some(first) if first != &currency => {
                return Err(TableError::new(
                    table,
                    Some(*row_no),
                    Some("币种"),
                    format!("同批多币种: {first} 与 {currency}"),
                ));
            }
            None => {
                if currency != "CNY" && currency != "人民币" {
                    return Err(TableError::new(
                        table,
                        Some(*row_no),
                        Some("币种"),
                        format!("首版仅支持人民币（CNY），发现: {currency}"),
                    ));
                }
                table_currency = Some(currency.clone());
            }
            _ => {}
        }

        let amount_raw = cell("金额");
        let amount_cents = parse_amount_cents(&amount_raw)
            .map_err(|reason| TableError::new(table, Some(*row_no), Some("金额"), reason))?;

        // 两表任意分组及差额都能以 Excel 的 15 位有效数字精确表示到分。
        absolute_cents += amount_cents.unsigned_abs();
        if absolute_cents > 499_999_999_999_999 {
            return Err(TableError::new(
                table,
                Some(*row_no),
                Some("金额"),
                "金额绝对值累计超出可精确到分的范围，请分批处理",
            ));
        }
        total_cents = total_cents
            .checked_add(amount_cents)
            .ok_or_else(|| TableError::new(table, Some(*row_no), Some("金额"), "合计越界"))?;

        if seen_stores.insert(store.clone()) {
            stores.push(store.clone());
        }
        parsed_rows.push(ParsedRow {
            row: *row_no,
            store,
            date,
            doc_no,
            currency,
            amount_cents,
        });
    }

    if parsed_rows.is_empty() {
        return Err(TableError::new(
            table,
            Some(header_row_no + 1),
            None,
            "没有数据行",
        ));
    }

    let date_min = parsed_rows
        .iter()
        .map(|r| r.date.clone())
        .min()
        .unwrap_or_default();
    let date_max = parsed_rows
        .iter()
        .map(|r| r.date.clone())
        .max()
        .unwrap_or_default();

    Ok(ParsedTable {
        table: table.to_string(),
        header,
        rows: parsed_rows,
        total_cents,
        stores,
        currency: table_currency.unwrap_or_default(),
        date_min,
        date_max,
    })
}

const MAX_ROWS: usize = 20_001;
const MAX_COLS: usize = 128;
const MAX_CELLS: usize = 250_000;
const MAX_FIELD: usize = 4096;
const MAX_TEXT: usize = 16 * 1024 * 1024;
pub(crate) type Rows = Vec<(u32, Vec<String>)>;

/// UTF-8 CSV，支持 BOM、引号中的逗号与换行、双引号转义及 CRLF。
pub fn parse_csv(table: &str, content: &str) -> Result<ParsedTable, TableError> {
    build_table(table, csv_rows(table, content)?)
}

pub(crate) fn csv_rows(table: &str, content: &str) -> Result<Rows, TableError> {
    if content.len() > MAX_TEXT {
        return Err(TableError::new(table, None, None, "CSV 超过 16 MiB"));
    }
    let mut rows = Vec::new();
    let mut cur = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut closed = false;
    let mut total_cells = 0;
    let mut chars = content.trim_start_matches('\u{feff}').chars().peekable();
    loop {
        let ch = chars.next();
        let row_no = rows.len() as u32 + 1;
        let error = |message: &str| TableError::new(table, Some(row_no), None, message);
        if field.len() > MAX_FIELD {
            return Err(error("单元格内容超过 4096 字节"));
        }
        if in_quotes {
            match ch {
                Some('"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                Some('"') => {
                    in_quotes = false;
                    closed = true;
                }
                Some(c) => field.push(c),
                None => return Err(error("CSV 引号未闭合")),
            }
            continue;
        }
        match ch {
            None if cur.is_empty() && field.is_empty() && !closed => break,
            None | Some(',' | '\r' | '\n') => {
                total_cells += 1;
                if cur.len() >= MAX_COLS || rows.len() >= MAX_ROWS || total_cells > MAX_CELLS {
                    return Err(error("表格超出 2 万行、128 列或 25 万单元格，请分批处理"));
                }
                cur.push(std::mem::take(&mut field));
                closed = false;
                if ch != Some(',') {
                    if ch == Some('\r') && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    rows.push((row_no, std::mem::take(&mut cur)));
                }
                if ch.is_none() {
                    break;
                }
            }
            Some('"') if field.is_empty() && !closed => in_quotes = true,
            Some('"') => return Err(error("CSV 引号位置错误")),
            Some(_) if closed => return Err(error("CSV 引号后应为分隔符或换行")),
            Some(c) => field.push(c),
        }
    }
    Ok(rows)
}

pub fn parse_xlsx(table: &str, bytes: &[u8]) -> Result<ParsedTable, TableError> {
    build_table(table, read_xlsx_rows(table, bytes, true)?)
}

pub(crate) fn xlsx_rows(table: &str, bytes: &[u8]) -> Result<Rows, TableError> {
    read_xlsx_rows(table, bytes, false)
}

/// 按实际单元格流读取首张表。拒绝公式缓存，不按文件声明的巨大稀疏区域分配内存。
fn read_xlsx_rows(table: &str, bytes: &[u8], recon: bool) -> Result<Rows, TableError> {
    let error = |message: &str| TableError::new(table, None, None, message);
    crate::ooxml::checked_archive(bytes).map_err(|e| error(&e))?;
    let mut wb: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes))
        .map_err(|_| error("XLSX 打开失败，请确认格式与工作簿完整性"))?;
    let name = wb
        .sheet_names()
        .into_iter()
        .next()
        .ok_or_else(|| error("XLSX 缺少工作表"))?;
    let mut reader = wb
        .worksheet_cells_reader(&name)
        .map_err(|_| error("无法读取首张工作表"))?;
    let mut rows: Rows = Vec::new();
    let mut header_index: Option<usize> = None;
    let mut cells = 0;
    let mut expanded = 0;
    while let Some(cell) = reader
        .next_cell_with_formula_metadata()
        .map_err(|_| error("工作表单元格损坏或值无效"))?
    {
        let (row, col) = cell.pos;
        let col = col as usize;
        let row_no = row.saturating_add(1);
        let header = header_index
            .and_then(|idx| rows[idx].1.get(col))
            .map(|s| s.trim());
        let problem = |reason: &str| TableError::new(table, Some(row_no), header, reason);
        if cell.formula.is_some() {
            return Err(problem("单元格为公式，请复制为值后再处理"));
        }
        if matches!(cell.value, DataRef::Empty) {
            continue;
        }
        if col >= MAX_COLS || row as usize >= MAX_ROWS {
            return Err(problem("表格超出 2 万行或 128 列，请分批处理"));
        }
        // 数值 1 可以显示为 001，不能从数值准确恢复原单号，也不能猜测补几个零。
        if recon
            && header == Some("单据号")
            && !matches!(&cell.value, DataRef::String(_) | DataRef::SharedString(_))
        {
            return Err(problem("单据号须为文本，请按原始单号重新录入并保留前导零"));
        }
        let text = match cell.value {
            DataRef::String(s) => s,
            DataRef::SharedString(s) => s.to_owned(),
            DataRef::Int(n) => n.to_string(),
            DataRef::Float(n) if n.is_finite() => n.to_string(),
            DataRef::Bool(b) => b.to_string(),
            DataRef::DateTime(d)
                if !d.is_duration() && (1.0..=2_958_465.0).contains(&d.as_f64()) =>
            {
                let (year, month, day, h, m, s, ms) = d.to_ymd_hms_milli();
                if h != 0 || m != 0 || s != 0 || ms != 0 {
                    return Err(problem("日期含时分秒，请统一为年月日"));
                }
                format!("{year:04}-{month:02}-{day:02}")
            }
            DataRef::DateTimeIso(s) => s.trim_end_matches("T00:00:00").to_owned(),
            _ => return Err(problem("单元格含错误或不支持的数据类型")),
        };
        expanded += text.len();
        if text.len() > MAX_FIELD || expanded > MAX_TEXT {
            return Err(problem("单元格内容过长或表格文本合计超过 16 MiB"));
        }
        if rows.last().is_none_or(|(r, _)| *r != row_no) {
            if rows.last().is_some_and(|(r, _)| *r > row_no) {
                return Err(problem("工作表存在乱序或重复的行"));
            }
            rows.push((row_no, Vec::new()));
        }
        if header_index.is_none() && !text.trim().is_empty() {
            header_index = Some(rows.len() - 1);
        }
        let Some((_, row)) = rows.last_mut() else {
            return Err(error("无法定位工作表行"));
        };
        if col < row.len() {
            return Err(TableError::new(
                table,
                Some(row_no),
                None,
                "工作表存在乱序或重复的单元格",
            ));
        }
        cells += col + 1 - row.len();
        if cells > MAX_CELLS {
            return Err(error("表格超过 25 万单元格，请分批处理"));
        }
        row.resize(col, String::new());
        row.push(text);
    }
    drop(reader);
    if !recon && let Some(first) = header_index {
        percentages::normalize(table, &mut wb, &name, &mut rows[first..])?;
        // 显式百分比文字可能比原始数值更长，复核整张表（含标题之前的空白行）。
        if rows
            .iter()
            .flat_map(|(_, row)| row)
            .map(String::len)
            .sum::<usize>()
            > MAX_TEXT
        {
            return Err(error("表格文本合计超过 16 MiB"));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    const SAMPLE_A_FLOW: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,200\n云栖庭院,2026-12-03,003,CNY,300\n";
    const SAMPLE_A_LEDGER: &str = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,CNY,180\n云栖庭院,2026-12-04,004,CNY,400\n";

    #[test]
    fn ac24a_样例A两表预览_各3行门店日期匹配金额精确为分() {
        let flow = parse_csv("流水", SAMPLE_A_FLOW).unwrap();
        let ledger = parse_csv("台账", SAMPLE_A_LEDGER).unwrap();

        assert_eq!(flow.rows.len(), 3);
        assert_eq!(ledger.rows.len(), 3);
        // 门店与日期匹配（同一门店、日期范围重叠）
        assert_eq!(flow.stores, vec!["云栖庭院".to_string()]);
        assert_eq!(ledger.stores, vec!["云栖庭院".to_string()]);
        assert_eq!(flow.currency, "CNY");
        // 金额精确为分
        assert_eq!(flow.rows[0].amount_cents, 10_000);
        assert_eq!(flow.rows[1].amount_cents, 20_000);
        assert_eq!(flow.rows[2].amount_cents, 30_000);
        assert_eq!(flow.total_cents, 60_000);
        assert_eq!(ledger.total_cents, 68_000);
        // 单据号保留前导零、文本
        assert_eq!(flow.rows[0].doc_no, "001");
        assert_eq!(ledger.rows[0].doc_no, "001");
        // 来源行号（表头第 1 行，数据从第 2 行起）
        assert_eq!(flow.rows[0].row, 2);
        assert_eq!(flow.rows[2].row, 4);
        // 日期范围
        assert_eq!(flow.date_min, "2026-12-01");
        assert_eq!(flow.date_max, "2026-12-03");
    }

    #[test]
    fn ac24b_缺表头提示表名行号() {
        let content = "门店,日期,单据号,币种\n云栖庭院,2026-12-01,001,CNY\n";
        let err = parse_csv("流水", content).unwrap_err();
        assert_eq!(err.table, "流水");
        assert_eq!(err.row, Some(1));
        assert_eq!(err.column.as_deref(), Some("金额"));
        assert!(err.reason.contains("缺少表头列"));
        assert!(err.to_string().contains("表 流水 第 1 行 [金额]"));
    }

    #[test]
    fn ac24b_公式金额被拒绝并定位表名行号() {
        // CSV 内公式（=前缀）同样拒绝
        let content = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,=SUM(B2:B2)\n";
        let err = parse_csv("流水", content).unwrap_err();
        assert_eq!(err.table, "流水");
        assert_eq!(err.row, Some(2));
        assert_eq!(err.column.as_deref(), Some("金额"));
        assert!(err.reason.contains("公式"), "实际: {err}");
    }

    #[test]
    fn ac24b_同批多币种提示行号() {
        let content = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,USD,200\n";
        let err = parse_csv("流水", content).unwrap_err();
        assert_eq!(err.table, "流水");
        assert_eq!(err.row, Some(3));
        assert_eq!(err.column.as_deref(), Some("币种"));
        assert!(err.reason.contains("同批多币种"), "实际: {err}");
    }

    #[test]
    fn 空单号_无效日期_错误金额精度_均带表名行号() {
        let empty_doc = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,,CNY,100\n";
        let e = parse_csv("流水", empty_doc).unwrap_err();
        assert_eq!(e.row, Some(2));
        assert_eq!(e.column.as_deref(), Some("单据号"));
        assert!(e.reason.contains("空单据号"));

        let bad_date = "门店,日期,单据号,币种,金额\n云栖庭院,2026-02-30,001,CNY,100\n";
        let e = parse_csv("流水", bad_date).unwrap_err();
        assert_eq!(e.row, Some(2));
        assert_eq!(e.column.as_deref(), Some("日期"));
        assert!(e.reason.contains("无效日期"));

        let bad_precision = "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100.555\n";
        let e = parse_csv("流水", bad_precision).unwrap_err();
        assert_eq!(e.row, Some(2));
        assert_eq!(e.column.as_deref(), Some("金额"));
        assert!(e.reason.contains("两位小数"));
    }

    #[test]
    fn 金额解析支持两位以内小数且精确为分() {
        assert_eq!(parse_amount_cents("100").unwrap(), 10_000);
        assert_eq!(parse_amount_cents("100.5").unwrap(), 10_050);
        assert_eq!(parse_amount_cents("100.50").unwrap(), 10_050);
        assert_eq!(parse_amount_cents("0.01").unwrap(), 1);
        assert_eq!(parse_amount_cents("-20").unwrap(), -2_000);
        assert!(parse_amount_cents("1e3").is_err());
        assert!(parse_amount_cents("100.5.1").is_err());
        assert!(parse_amount_cents("").is_err());
    }

    // ---- XLSX 最小容器构造（测试用） ----

    #[derive(Clone)]
    enum TestCell {
        Blank,
        Text(String),
        Number(f64),
        Typed(&'static str, &'static str),
        Formula(String, f64), // 公式文本 + 缓存值
    }

    fn col_letter(idx: usize) -> String {
        // 0->A, 1->B, ...
        let mut s = String::new();
        let mut n = idx + 1;
        while n > 0 {
            let rem = (n - 1) % 26;
            s.insert(0, (b'A' + rem as u8) as char);
            n = (n - 1) / 26;
        }
        s
    }

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn build_xlsx(rows: &[Vec<TestCell>]) -> Vec<u8> {
        let mut sheet = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (r, row) in rows.iter().enumerate() {
            let row_no = r + 1;
            sheet.push_str(&format!("<row r=\"{row_no}\">"));
            for (c, cell) in row.iter().enumerate() {
                let coord = format!("{}{row_no}", col_letter(c));
                match cell {
                    TestCell::Blank => continue,
                    TestCell::Text(t) => {
                        sheet.push_str(&format!(
                            "<c r=\"{coord}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                            xml_escape(t)
                        ));
                    }
                    TestCell::Number(n) => {
                        sheet.push_str(&format!("<c r=\"{coord}\"><v>{n}</v></c>"));
                    }
                    TestCell::Typed(attrs, raw) => {
                        sheet.push_str(&format!("<c r=\"{coord}\" {attrs}><v>{raw}</v></c>"));
                    }
                    TestCell::Formula(f, cached) => {
                        sheet.push_str(&format!(
                            "<c r=\"{coord}\"><f>{}</f><v>{cached}</v></c>",
                            xml_escape(f)
                        ));
                    }
                }
            }
            sheet.push_str("</row>");
        }
        sheet.push_str("</sheetData></worksheet>");

        let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let wb_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
        let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;

        let styles = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<numFmts count="3"><numFmt numFmtId="164" formatCode="000"/><numFmt numFmtId="165" formatCode="0.0 %"/><numFmt numFmtId="166" formatCode="0&quot;%&quot;"/></numFmts>
<cellXfs count="6"><xf numFmtId="0"/><xf numFmtId="164" applyNumberFormat="1"/>
<xf numFmtId="9" applyNumberFormat="1"/><xf numFmtId="10" applyNumberFormat="1"/>
<xf numFmtId="165" applyNumberFormat="1"/><xf numFmtId="166" applyNumberFormat="1"/></cellXfs></styleSheet>"#;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, content) in [
                ("[Content_Types].xml", content_types),
                ("_rels/.rels", rels),
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet.as_str()),
                ("xl/styles.xml", styles),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn header_cells() -> Vec<TestCell> {
        vec![
            TestCell::Text("门店".into()),
            TestCell::Text("日期".into()),
            TestCell::Text("单据号".into()),
            TestCell::Text("币种".into()),
            TestCell::Text("金额".into()),
        ]
    }

    #[test]
    fn xlsx_样例A两表_金额以数值存储精确转分() {
        let flow_rows = vec![
            header_cells(),
            vec![
                TestCell::Text("云栖庭院".into()),
                TestCell::Text("2026-12-01".into()),
                TestCell::Text("001".into()),
                TestCell::Text("CNY".into()),
                TestCell::Number(100.0),
            ],
            vec![
                TestCell::Text("云栖庭院".into()),
                TestCell::Text("2026-12-02".into()),
                TestCell::Text("002".into()),
                TestCell::Text("CNY".into()),
                TestCell::Number(200.5),
            ],
        ];
        let bytes = build_xlsx(&flow_rows);
        let parsed = parse_xlsx("流水", &bytes).unwrap();
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[0].doc_no, "001", "前导零保留");
        assert_eq!(parsed.rows[0].amount_cents, 10_000);
        assert_eq!(parsed.rows[1].amount_cents, 20_050);
        assert_eq!(parsed.total_cents, 30_050);
    }

    #[test]
    fn ac24b_xlsx_document_numbers_require_original_text_before_reconciliation() {
        use TestCell::{Number, Text, Typed};
        let sheet = |id| {
            let mut headers = header_cells();
            headers.swap(0, 2);
            build_xlsx(&[
                vec![Text("  ".into())],
                headers,
                vec![
                    id,
                    Text("2026-12-01".into()),
                    Text("南店".into()),
                    Text("CNY".into()),
                    Number(100.50),
                ],
            ])
        };
        let text = sheet(Text("001".into()));
        assert_eq!(parse_xlsx("正确", &text).unwrap().rows[0].doc_no, "001");
        for id in [
            Typed(r#"t="n" s="1""#, "1"),
            Number(1.0),
            Typed(r#"t="b""#, "1"),
            Typed(r#"t="d""#, "2026-12-01"),
        ] {
            let bytes = sheet(id);
            let failure = parse_xlsx("流水", &bytes).unwrap_err();
            assert_eq!(failure.table, "流水");
            assert_eq!(failure.row, Some(3));
            assert_eq!(failure.column.as_deref(), Some("单据号"));
            assert!(failure.reason.contains("文本"), "{}", failure);
            let result = crate::office::build(
                "recon",
                &[
                    ("流水.xlsx".into(), bytes),
                    ("台账.xlsx".into(), text.clone()),
                ],
                &Default::default(),
            );
            let problem = result
                .err()
                .expect("不能把显示为 001 的数值 1 判成两条单边缺单");
            assert!(problem.contains("流水.xlsx 第 3 行 [单据号]"), "{problem}");
        }
    }

    #[test]
    fn xlsx_公式金额被拒绝并定位表名行号() {
        let rows = vec![
            header_cells(),
            vec![
                TestCell::Text("云栖庭院".into()),
                TestCell::Text("2026-12-01".into()),
                TestCell::Text("001".into()),
                TestCell::Text("CNY".into()),
                TestCell::Formula("SUM(1,2)".into(), 100.0),
            ],
        ];
        let bytes = build_xlsx(&rows);
        let err = parse_xlsx("流水", &bytes).unwrap_err();
        assert_eq!(err.table, "流水");
        assert_eq!(err.row, Some(2));
        assert_eq!(err.column.as_deref(), Some("金额"));
        assert!(err.reason.contains("公式"), "实际: {err}");
    }
    mod progress_percentages;

    #[test]
    fn native_xlsx_amounts_and_excel_percentages_enter_real_business_path() {
        use TestCell::{Number, Text};
        let payment = |amount| {
            build_xlsx(&[
                header_cells(),
                vec![
                    Text("南店".into()),
                    Text("2026-12-03".into()),
                    Text("0068".into()),
                    Text("人民币".into()),
                    Number(amount),
                ],
            ])
        };
        let draft = crate::office::build(
            "recon",
            &[
                ("一.xlsx".into(), payment(85.03)),
                ("二.xlsx".into(), payment(85.04)),
            ],
            &Default::default(),
        )
        .unwrap();
        assert_eq!(draft.preview["groups"][0]["doc_no"], "0068");
        assert_eq!(draft.preview["net_difference_cents"], -1);
        let table = build_xlsx(&[
            vec![
                Text("分项".into()),
                Text("本期完成率".into()),
                Text("权重".into()),
            ],
            vec![Text("主体".into()), Number(1.0), Number(0.6)],
            vec![Text("机电".into()), Number(0.5), Number(0.4)],
        ]);
        let opts = crate::office::OfficeOptions {
            project: "西区".into(),
            period: "第二周".into(),
            previous_pct: Some(60),
            planned_pct: Some(82),
            next_week: "复核".into(),
            ..Default::default()
        };
        let draft = crate::office::build("weekly", &[("输入.xlsx".into(), table)], &opts).unwrap();
        assert_eq!(draft.preview["metrics"]["actual_pct"], 80);
        assert!(!draft.can_finalize);
        assert_eq!(draft.warnings.len(), 2);
    }
}
