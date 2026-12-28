//! 本机表格解析（R24 / T24 / AC24A、AC24B）。
//!
//! 接入本机 XLSX 与 UTF-8 CSV，严格校验表头、单据号、币种、金额和来源行号。
//! 首版按人民币、两位小数、整数分处理：
//! 缺表头、公式金额、混币、空单号、超过两位小数、无效日期均阻止计算并给出表名与行号。

use std::io::Cursor;

use calamine::{open_workbook_from_rs, Data, Reader, Xlsx};
use serde::Serialize;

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
            self.row.map(|r| r.to_string()).unwrap_or_else(|| "-".into()),
            self.column.as_deref().map(|c| format!(" [{c}]")).unwrap_or_default(),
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
fn valid_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        s[0..4].parse::<i32>(),
        s[5..7].parse::<u32>(),
        s[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&m) || d == 0 {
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
fn parse_amount_cents(raw: &str) -> Result<i64, &'static str> {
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
    if parts.next().is_some() {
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
fn build_table(
    table: &str,
    rows: Vec<(u32, Vec<String>)>,
) -> Result<ParsedTable, TableError> {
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

    for (row_no, cells) in rows.iter().skip(header_pos + 1) {
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue; // 跳过空行（行号保持源表行号）
        }
        let cell = |name: &str| -> String {
            let idx = col_idx[name];
            cells.get(idx).cloned().unwrap_or_default().trim().to_string()
        };

        let store = cell("门店");
        if store.is_empty() {
            return Err(TableError::new(table, Some(*row_no), Some("门店"), "门店为空"));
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
            return Err(TableError::new(table, Some(*row_no), Some("单据号"), "空单据号"));
        }
        let currency = cell("币种");
        if currency.is_empty() {
            return Err(TableError::new(table, Some(*row_no), Some("币种"), "币种为空"));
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
        let amount_cents = parse_amount_cents(&amount_raw).map_err(|reason| {
            TableError::new(table, Some(*row_no), Some("金额"), reason)
        })?;

        total_cents = total_cents
            .checked_add(amount_cents)
            .ok_or_else(|| TableError::new(table, Some(*row_no), Some("金额"), "合计越界"))?;

        if !stores.contains(&store) {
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
        return Err(TableError::new(table, Some(header_row_no + 1), None, "没有数据行"));
    }

    let date_min = parsed_rows.iter().map(|r| r.date.clone()).min().unwrap_or_default();
    let date_max = parsed_rows.iter().map(|r| r.date.clone()).max().unwrap_or_default();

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

/// 解析 UTF-8 CSV：单元格用逗号分隔，支持引号与转义；行号 1-based。
pub fn parse_csv(table: &str, content: &str) -> Result<ParsedTable, TableError> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content); // 去 BOM
    let mut rows: Vec<(u32, Vec<String>)> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = content.chars().peekable();
    let mut row_no: u32 = 0;
    let mut pending_row = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => {
                in_quotes = true;
                pending_row = true;
            }
            ',' => {
                cur.push(std::mem::take(&mut field));
                pending_row = true;
            }
            '\r' => {
                // CRLF：忽略 CR，由 LF 或末尾收束
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                cur.push(std::mem::take(&mut field));
                row_no += 1;
                rows.push((row_no, std::mem::take(&mut cur)));
                pending_row = false;
            }
            '\n' => {
                cur.push(std::mem::take(&mut field));
                row_no += 1;
                rows.push((row_no, std::mem::take(&mut cur)));
                pending_row = false;
            }
            other => {
                field.push(other);
                pending_row = true;
            }
        }
    }
    if in_quotes {
        return Err(TableError::new(table, None, None, "CSV 引号未闭合"));
    }
    if pending_row || !field.is_empty() || !cur.is_empty() {
        cur.push(field);
        row_no += 1;
        rows.push((row_no, cur));
    }
    build_table(table, rows)
}

/// 解析 XLSX（首个工作表）：公式金额被拒绝（不把公式缓存值当计算结果）。
pub fn parse_xlsx(table: &str, bytes: &[u8]) -> Result<ParsedTable, TableError> {
    let mut wb: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes.to_vec()))
        .map_err(|e| TableError::new(table, None, None, format!("XLSX 打开失败: {e}")))?;
    let names = wb.sheet_names();
    let sheet_name = names
        .first()
        .cloned()
        .ok_or_else(|| TableError::new(table, None, None, "XLSX 缺少工作表"))?;
    let range = wb
        .worksheet_range(&sheet_name)
        .map_err(|e| TableError::new(table, None, None, format!("XLSX 读取失败: {e}")))?;

    // 公式检测：记录存在公式的绝对坐标
    let formulas = wb.worksheet_formula(&sheet_name).ok();
    let formula_at = |abs: (u32, u32)| -> Option<String> {
        let f = formulas.as_ref()?;
        let s = f.get_value(abs)?;
        if s.is_empty() {
            None
        } else {
            Some(s.clone())
        }
    };

    let start = range.start().unwrap_or((0, 0));
    let mut rows: Vec<(u32, Vec<String>)> = Vec::new();
    for (r_off, row) in range.rows().enumerate() {
        let abs_row = start.0 + r_off as u32; // 0-based 绝对行
        let row_no = abs_row + 1; // 1-based 源行号
        let mut cells: Vec<String> = Vec::new();
        for (c_off, cell) in row.iter().enumerate() {
            let abs_col = start.1 + c_off as u32;
            // 公式单元格：金额列由 build_table 之外单独拦截，这里先把公式标记写入
            if let Some(f) = formula_at((abs_row, abs_col)) {
                // 公式内容以 "=" 前缀呈现，金额列会在 parse_amount_cents 报"公式金额"
                cells.push(format!("={f}"));
                continue;
            }
            cells.push(match cell {
                Data::Empty => String::new(),
                Data::String(s) => s.clone(),
                Data::Float(f) => {
                    if f.fract() == 0.0 {
                        format!("{f:.0}")
                    } else {
                        format!("{f}")
                    }
                }
                Data::Int(i) => i.to_string(),
                Data::Bool(b) => b.to_string(),
                Data::DateTime(dt) => dt.to_string(),
                Data::DateTimeIso(s) => s.clone(),
                Data::DurationIso(s) => s.clone(),
                Data::Error(e) => format!("#ERR:{e:?}"),
            });
        }
        rows.push((row_no, cells));
    }
    build_table(table, rows)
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
        let content =
            "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n云栖庭院,2026-12-02,002,USD,200\n";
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
        Text(String),
        Number(f64),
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
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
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
                    TestCell::Text(t) => {
                        sheet.push_str(&format!(
                            "<c r=\"{coord}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                            xml_escape(t)
                        ));
                    }
                    TestCell::Number(n) => {
                        sheet.push_str(&format!("<c r=\"{coord}\"><v>{n}</v></c>"));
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
}
