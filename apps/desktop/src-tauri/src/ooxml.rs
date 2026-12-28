//! 真实 OOXML 二进制文档生成器（.xlsx / .pptx / .docx）。
//!
//! 使用标准 `zip::ZipWriter` 打包符合 ECMA-376 规范的最小完整容器，
//! 所有动态文本均经过严格 XML 转义，并附带完整关系表、`[Content_Types].xml`
//! 与中文兼容字体声明（Microsoft YaHei / Noto Sans SC）。
//! 生成的 `.xlsx` 可直接被 `calamine`、`openpyxl` 与 Microsoft Excel / WPS 打开。

use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::minutes::RenderedMinutes;
use crate::recon::{GroupStatus, ReconResult};
use crate::weekly::{PageKind, ReportPage};

/// 粗判字节流是否为 ZIP/OOXML 容器魔数（`PK\x03\x04`）。
pub fn is_zip_ooxml(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4B, 0x03, 0x04]
}

/// 仅在内存中检查用户提供的 Office 容器。压缩头声明和实际展开量均须受限。
pub(crate) fn checked_archive(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>, String> {
    if bytes.len() > 16 * 1024 * 1024 || !is_zip_ooxml(bytes) {
        return Err("文件超过 16 MiB 或不是有效 Office 文档".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| "文档容器无法打开，请检查文档是否损坏或加密")?;
    if archive.len() > 512 {
        return Err("Office 文档内嵌文件过多，请仅保留业务数据".into());
    }
    let mut remaining = 32 * 1024 * 1024;
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| "文档条目损坏或已加密")?;
        let path = entry
            .name()
            .map_err(|_| "文档条目名无效")?
            .to_ascii_lowercase();
        if entry.is_symlink()
            || path.starts_with('/')
            || path.contains(['\\', ':'])
            || path.split('/').any(|s| s == "..")
            || !seen.insert(path.clone())
        {
            return Err("文档存在重复或非法条目".into());
        }
        if path.ends_with("vbaproject.bin")
            || path.contains("/macrosheets/")
            || path.contains("/activex/")
        {
            return Err("请移除宏或 ActiveX 控件后重新选择文档".into());
        }
        if entry.size() > remaining {
            return Err("文档展开超过 32 MiB".into());
        }
        let size = std::io::copy(&mut entry.take(remaining + 1), &mut std::io::sink())
            .map_err(|_| "文档条目校验失败")?;
        remaining = remaining.checked_sub(size).ok_or("文档展开超过 32 MiB")?;
    }
    Ok(archive)
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{fffe}' | '\u{ffff}' => {}
            // 剔除 XML 1.0 非法控制字符
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn pack_entries(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        for (path, content) in files {
            zip.start_file(*path, opts)
                .map_err(|e| format!("写入 OOXML 条目 {path} 失败: {e}"))?;
            zip.write_all(content)
                .map_err(|e| format!("写入 OOXML 内容 {path} 失败: {e}"))?;
        }
        zip.finish()
            .map_err(|e| format!("封装 OOXML ZIP 失败: {e}"))?;
    }
    Ok(cursor.into_inner())
}

fn col_letter(idx: usize) -> String {
    let mut n = idx + 1;
    let mut s = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

fn inline_str_cell(ref_id: &str, text: &str) -> String {
    format!(
        r#"<c r="{ref_id}" t="inlineStr" s="3"><is><t>{}</t></is></c>"#,
        xml_escape(text)
    )
}

fn money(cents: i64) -> String {
    let n = cents.unsigned_abs();
    format!(
        "{}{}.{:02}",
        if cents < 0 { "-" } else { "" },
        n / 100,
        n % 100
    )
}

fn money_cell(id: &str, cents: i64) -> String {
    format!(r#"<c r="{id}" s="2"><v>{}</v></c>"#, money(cents))
}

pub(crate) fn join_rows(rows: &[u32]) -> String {
    if rows.len() > 32 {
        return format!("共 {} 行，详见待复核", rows.len());
    }
    rows.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn sheet(headers: &[&str], widths: &[u32], rows: &str, end: usize) -> String {
    let mut cols = String::new();
    let mut labels = String::new();
    for (i, (&header, width)) in headers.iter().zip(widths).enumerate() {
        let col = i + 1;
        cols.push_str(&format!(
            r#"<col min="{col}" max="{col}" width="{width}" customWidth="1"/>"#
        ));
        labels.push_str(&format!(
            r#"<c r="{}1" t="inlineStr" s="1"><is><t>{}</t></is></c>"#,
            col_letter(i),
            xml_escape(header)
        ));
    }
    let filter = if end > 1 {
        format!(
            r#"<autoFilter ref="A1:{}{end}"/>"#,
            col_letter(headers.len() - 1)
        )
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>
<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>
<sheetFormatPr defaultRowHeight="20"/><cols>{cols}</cols>
<sheetData><row r="1" ht="27" customHeight="1">{labels}</row>{rows}</sheetData>{filter}
<printOptions horizontalCentered="1"/>
<pageMargins left="0.25" right="0.25" top="0.65" bottom="0.65" header="0.2" footer="0.2"/>
<pageSetup paperSize="9" fitToWidth="1" fitToHeight="0" orientation="landscape"/>
</worksheet>"#
    )
}

/// T25：输出明细、汇总与待复核三张表。待复核组及缺单侧不写伪造的零金额。
pub fn build_recon_xlsx(result: &ReconResult) -> Result<Vec<u8>, String> {
    let mut details = String::new();
    for (i, g) in result.groups.iter().enumerate() {
        let r = i + 2;
        let height = if g.reason.as_deref().is_some_and(|v| v.chars().count() > 14) {
            r#" ht="60" customHeight="1""#
        } else {
            ""
        };
        details.push_str(&format!(r#"<row r="{r}"{height}>"#));
        for (col, value) in [("A", &g.store), ("B", &g.date), ("C", &g.doc_no)] {
            details.push_str(&inline_str_cell(&format!("{col}{r}"), value));
        }
        if g.flow_rows.len() == 1 {
            details.push_str(&money_cell(&format!("D{r}"), g.flow_cents));
        }
        if g.ledger_rows.len() == 1 {
            details.push_str(&money_cell(&format!("E{r}"), g.ledger_cents));
        }
        if g.status != GroupStatus::NeedsReview {
            details.push_str(&money_cell(&format!("F{r}"), g.diff_cents));
        }
        for (col, value) in [
            ("G", g.status.label()),
            ("H", &join_rows(&g.flow_rows)),
            ("I", &join_rows(&g.ledger_rows)),
            ("J", g.reason.as_deref().unwrap_or("")),
        ] {
            if !value.is_empty() {
                details.push_str(&inline_str_cell(&format!("{col}{r}"), value));
            }
        }
        details.push_str("</row>");
    }
    let last = result.groups.len() + 1;
    let total = last + 1;
    details.push_str(&format!(
        r#"<row r="{total}">{}"#,
        inline_str_cell(&format!("A{total}"), "净差合计")
    ));
    if let Some(net) = result
        .net_difference_cents
        .filter(|_| !result.needs_review && last > 1)
    {
        details.push_str(&format!(
            r#"<c r="F{total}" s="2"><f>SUM(F2:F{last})</f><v>{}</v></c>"#,
            money(net)
        ));
    } else {
        details.push_str(&inline_str_cell(&format!("G{total}"), "待复核，净差留空"));
    }
    details.push_str("</row>");
    let detail = sheet(
        &[
            "门店",
            "日期",
            "单据号",
            "流水金额(元)",
            "台账金额(元)",
            "差额(元)",
            "状态",
            "流水行号",
            "台账行号",
            "说明",
        ],
        &[16, 14, 16, 18, 18, 18, 20, 12, 12, 30],
        &details,
        last,
    );

    let mut stats = String::new();
    for (i, status) in [
        GroupStatus::Matched,
        GroupStatus::AmountDiff,
        GroupStatus::FlowOnly,
        GroupStatus::LedgerOnly,
        GroupStatus::NeedsReview,
    ]
    .iter()
    .enumerate()
    {
        let count = result.groups.iter().filter(|g| &g.status == status).count();
        let r = i + 2;
        stats.push_str(&format!(
            r#"<row r="{r}">{}<c r="B{r}"><v>{count}</v></c></row>"#,
            inline_str_cell(&format!("A{r}"), status.label())
        ));
    }
    let net = result
        .net_difference_cents
        .filter(|_| !result.needs_review)
        .map(|value| money_cell("B7", value))
        .unwrap_or_default();
    let note = if result.needs_review {
        "存在多笔同号记录，请先核对待复核表。"
    } else {
        "按门店、日期、单据号分组，流水减台账。"
    };
    stats.push_str(&format!(
        r#"<row r="7">{}{net}{}</row>"#,
        inline_str_cell("A7", "净差（元）"),
        inline_str_cell("C7", note)
    ));
    let summary = sheet(
        &["分类", "组数 / 金额", "核对口径"],
        &[22, 26, 64],
        &stats,
        0,
    );

    let mut pending = String::new();
    for (i, item) in result.review_rows.iter().enumerate() {
        let g = result
            .groups
            .get(item.group_index)
            .ok_or("待复核组索引无效")?;
        let r = i + 2;
        pending.push_str(&format!(r#"<row r="{r}">"#));
        for (col, value) in [
            ("A", &g.store),
            ("B", &g.date),
            ("C", &g.doc_no),
            ("D", &item.side),
        ] {
            pending.push_str(&inline_str_cell(&format!("{col}{r}"), value));
        }
        pending.push_str(&format!(
            r#"<c r="E{r}"><v>{}</v></c>{}</row>"#,
            item.row,
            money_cell(&format!("F{r}"), item.amount_cents)
        ));
    }
    let review = sheet(
        &["门店", "日期", "单据号", "来源", "原表行号", "原始金额(元)"],
        &[23, 16, 22, 16, 16, 22],
        &pending,
        result.review_rows.len() + 1,
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet3.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="收款差异明细" sheetId="1" r:id="rId1"/>
    <sheet name="汇总" sheetId="2" r:id="rId2"/>
    <sheet name="待复核" sheetId="3" r:id="rId3"/>
  </sheets>
  <definedNames>
    <definedName name="_xlnm.Print_Titles" localSheetId="0">'收款差异明细'!$1:$1</definedName>
    <definedName name="_xlnm.Print_Titles" localSheetId="1">'汇总'!$1:$1</definedName>
    <definedName name="_xlnm.Print_Titles" localSheetId="2">'待复核'!$1:$1</definedName>
  </definedNames>
</workbook>"#;

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet3.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2"><font><sz val="11"/><name val="Microsoft YaHei"/></font><font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Microsoft YaHei"/></font></fonts>
  <fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF173D46"/><bgColor indexed="64"/></patternFill></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="4">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFill="1" applyFont="1" applyAlignment="1"><alignment vertical="center"/></xf>
    <xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyAlignment="1"><alignment vertical="center" horizontal="right" indent="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="center" horizontal="left" wrapText="1"/></xf>
  </cellXfs>
  <cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
  <dxfs count="0"/>
</styleSheet>"#;

    pack_entries(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", detail.as_bytes()),
        ("xl/worksheets/sheet2.xml", summary.as_bytes()),
        ("xl/worksheets/sheet3.xml", review.as_bytes()),
    ])
}

struct Photo {
    extension: &'static str,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

pub(crate) fn valid_photo(filename: &str, data: &[u8]) -> bool {
    Photo::read(filename, data).is_some()
}

impl Photo {
    fn read(filename: &str, data: &[u8]) -> Option<Self> {
        let ext = filename.rsplit_once('.')?.1.to_ascii_lowercase();
        let image = match ext.as_str() {
            "png" => Self::png(data)?,
            "jpg" | "jpeg" => Self::jpeg(data)?,
            _ => return None,
        };
        (image.width > 0
            && image.height > 0
            && image.width <= 16_384
            && image.height <= 16_384
            && u64::from(image.width) * u64::from(image.height) <= 64_000_000)
            .then_some(image)
    }

    // PNG 规范 5.5，按块类型和内容复核 CRC，避免只凭文件头接受损坏图片。
    fn png_crc(chunk: &[u8]) -> u32 {
        const TABLE: [u32; 256] = {
            let mut table = [0; 256];
            let mut i = 0;
            while i < 256 {
                let mut c = i as u32;
                let mut n = 0;
                while n < 8 {
                    c = (c >> 1) ^ if c & 1 != 0 { 0xedb8_8320 } else { 0 };
                    n += 1;
                }
                table[i] = c;
                i += 1;
            }
            table
        };
        !chunk.iter().fold(u32::MAX, |crc, &b| {
            TABLE[((crc as u8) ^ b) as usize] ^ (crc >> 8)
        })
    }

    // 仅保留像素、调色板和透明度，排除 EXIF、文本和文件尾附加数据。
    fn png(data: &[u8]) -> Option<Self> {
        let signature = b"\x89PNG\r\n\x1a\n";
        let mut rest = data.strip_prefix(signature)?;
        let mut bytes = signature.to_vec();
        let mut dimensions = None;
        let mut pixels = false;
        while !rest.is_empty() {
            let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
            let kind = rest.get(4..8)?;
            let chunk = rest.get(..length.checked_add(12)?)?;
            if dimensions.is_none() && kind != b"IHDR" {
                return None;
            }
            if Self::png_crc(&chunk[4..length + 8]).to_be_bytes() != chunk[length + 8..] {
                return None;
            }
            match kind {
                b"IHDR" if dimensions.is_none() && length == 13 => {
                    let w = u32::from_be_bytes(chunk[8..12].try_into().ok()?);
                    let h = u32::from_be_bytes(chunk[12..16].try_into().ok()?);
                    let depths = matches!(
                        (chunk[17], chunk[16]),
                        (0, 1 | 2 | 4 | 8 | 16) | (2 | 4 | 6, 8 | 16) | (3, 1 | 2 | 4 | 8)
                    );
                    if !depths || chunk[18] != 0 || chunk[19] != 0 || chunk[20] > 1 {
                        return None;
                    }
                    dimensions = Some((w, h));
                }
                b"IDAT" => pixels |= length > 0,
                b"IEND" if length == 0 && pixels => {
                    bytes.extend_from_slice(chunk);
                    let (width, height) = dimensions?;
                    return Some(Self {
                        extension: "png",
                        width,
                        height,
                        bytes,
                    });
                }
                b"PLTE" | b"tRNS" => {}
                b"acTL" | b"fcTL" | b"fdAT" => return None,
                _ if kind[0].is_ascii_lowercase() => {
                    rest = &rest[chunk.len()..];
                    continue;
                }
                _ => return None,
            }
            bytes.extend_from_slice(chunk);
            rest = &rest[chunk.len()..];
        }
        None
    }

    // 逐段检查 JPEG，移除应用元数据和注释，保留编码表、帧和扫描数据。
    fn jpeg(data: &[u8]) -> Option<Self> {
        let mut rest = data.strip_prefix(&[0xff, 0xd8])?;
        let mut bytes = vec![0xff, 0xd8];
        let mut dimensions = None;
        let mut scanned = false;
        while rest.len() >= 2 {
            if rest[0] != 0xff {
                return None;
            }
            if rest[1] == 0xff {
                rest = &rest[1..];
                continue;
            }
            let marker = rest[1];
            if marker == 0xd9 && scanned {
                bytes.extend_from_slice(&rest[..2]);
                let (width, height) = dimensions?;
                return Some(Self {
                    extension: "jpg",
                    width,
                    height,
                    bytes,
                });
            }
            let size = u16::from_be_bytes(rest.get(2..4)?.try_into().ok()?) as usize;
            if size < 2 {
                return None;
            }
            let segment = rest.get(..size + 2)?;
            rest = &rest[segment.len()..];
            if matches!(marker, 0xe0..=0xef | 0xfe) {
                continue;
            }
            if matches!(marker, 0xc0..=0xc2) {
                if dimensions.is_some() || size < 11 {
                    return None;
                }
                let h = u16::from_be_bytes(segment[5..7].try_into().ok()?);
                let w = u16::from_be_bytes(segment[7..9].try_into().ok()?);
                dimensions = Some((u32::from(w), u32::from(h)));
            }
            bytes.extend_from_slice(segment);
            if marker == 0xda {
                let len = rest
                    .windows(2)
                    .position(|p| p[0] == 0xff && !matches!(p[1], 0 | 0xd0..=0xd7))?;
                if len == 0 || dimensions.is_none() || size < 8 {
                    return None;
                }
                scanned = true;
                bytes.extend_from_slice(&rest[..len]);
                rest = &rest[len..];
            }
        }
        None
    }
}

// 960 × 540 pt。文字和条形图均使用原生可编辑图形，照片保持宽高比。
const INK: &str = "123944";
const TEAL: &str = "08786C";
const MUTED: &str = "46636B";
const PALE: &str = "DBE9E6";
const AMBER: &str = "B64B20";

#[derive(Default)]
struct Slide {
    xml: String,
    shapes: u32,
}

fn position([x, y, w, h]: [i32; 4]) -> String {
    format!(
        r#"<a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
        x * 12700,
        y * 12700,
        w * 12700,
        h * 12700
    )
}

impl Slide {
    fn shape(&mut self, bounds: [i32; 4], fill: &str, body: &str) {
        self.shapes += 1;
        let id = self.shapes + 1;
        let geometry = position(bounds);
        let brush = if fill.is_empty() {
            "<a:noFill/>".into()
        } else {
            format!(r#"<a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>"#)
        };
        self.xml.push_str(&format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="内容 {id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{geometry}{brush}<a:ln><a:noFill/></a:ln></p:spPr>{body}</p:sp>"#));
    }

    fn block(&mut self, rect: [i32; 4], color: &str) {
        if rect[2] > 0 && rect[3] > 0 {
            self.shape(rect, color, "");
        }
    }

    fn text(&mut self, rect: [i32; 4], text: &str, size: i32, color: &str, bold: bool) {
        if text.is_empty() {
            return;
        }
        let b = u8::from(bold);
        let font = size * 100;
        let escaped = xml_escape(text);
        let body = format!(
            r#"<p:txBody><a:bodyPr wrap="square" lIns="0" tIns="0" rIns="0" bIns="0" anchor="ctr"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:pPr><a:spcBef><a:spcPts val="0"/></a:spcBef><a:spcAft><a:spcPts val="0"/></a:spcAft></a:pPr><a:r><a:rPr lang="zh-CN" sz="{font}" b="{b}"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill><a:latin typeface="Arial"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>{escaped}</a:t></a:r></a:p></p:txBody>"#
        );
        self.shape(rect, "", &body);
    }

    fn bar(&mut self, [x, y, w, h]: [i32; 4], pct: &str, color: &str) {
        let value = pct
            .trim_end_matches('%')
            .parse::<f64>()
            .unwrap_or(0.)
            .clamp(0., 100.);
        let filled = (w as f64 * value / 100.).round() as i32;
        self.block([x, y, filled, h], color);
        self.block([x + filled, y, w - filled, h], PALE);
    }

    fn picture(&mut self, num: usize, x: i32, photo: &Photo) {
        let scale = (408. / f64::from(photo.width)).min(274. / f64::from(photo.height));
        let w = (scale * f64::from(photo.width)).round().max(1.) as i32;
        let h = (scale * f64::from(photo.height)).round().max(1.) as i32;
        let geometry = position([x + (408 - w) / 2, 128 + (274 - h) / 2, w, h]);
        self.shapes += 1;
        let id = self.shapes + 1;
        self.xml.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="现场照片 {num}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>
<p:blipFill><a:blip r:embed="rIdImg{num}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
<p:spPr>{geometry}</p:spPr></p:pic>"#));
    }
}

fn slide_content(page: &ReportPage, photos: &[Photo]) -> String {
    let mut slide = Slide::default();
    let field = |key: &str| page.fields.get(key).map(String::as_str).unwrap_or_default();
    let cover = page.kind == PageKind::Cover;
    let ink = if cover { "FFFFFF" } else { INK };
    let muted = if cover { "C3E0DB" } else { MUTED };
    slide.text(
        [50, 23, 300, 23],
        "荣赫智能    /    工程周报",
        13,
        muted,
        true,
    );
    slide.text(
        [839, 23, 86, 23],
        &format!("{:02}  /  06", page.index),
        13,
        muted,
        true,
    );
    if !cover {
        slide.text(
            [48, 48, 860, 62],
            &page.title,
            if page.title.chars().count() > 21 {
                32
            } else {
                36
            },
            ink,
            true,
        );
    }
    match page.kind {
        PageKind::Cover => {
            slide.block([51, 143, 78, 5], "68DBC0");
            let size = if page.title.chars().count() <= 12 {
                46
            } else {
                36
            };
            slide.text([48, 165, 580, 136], &page.title, size, ink, true);
            slide.text([51, 311, 565, 70], field("周期"), 23, muted, false);
            if !page.title.contains(field("项目")) {
                slide.text([51, 386, 565, 49], field("项目"), 18, muted, false);
            }
            // 封面采用工程立面式线稿，不将示意图当作项目现场。
            for (x, y, w) in [(672, 200, 84), (756, 110, 96), (852, 250, 65)] {
                slide.block([x, y, w, 2], "478889");
                slide.block([x, y, 2, 419 - y], "478889");
                for top in (y + 21..407).step_by(21) {
                    slide.block([x + 9, top, w - 17, 2], "33666A");
                }
            }
            slide.block([852, 110, 2, 140], "478889");
            slide.block([917, 250, 2, 169], "478889");
            slide.block([645, 419, 286, 3], "68DBC0");
        }
        PageKind::Overall => {
            slide.text([50, 147, 305, 40], "本期完成率", 20, MUTED, false);
            slide.text(
                [44, 185, 345, 112],
                field("本期完成率"),
                if field("本期完成率").len() > 5 {
                    68
                } else {
                    86
                },
                TEAL,
                true,
            );
            for (i, (key, value)) in [("较上期", field("较上期")), ("较计划", field("较计划"))]
                .iter()
                .enumerate()
            {
                let y = 314 + i as i32 * 48;
                slide.text([50, y, 87, 38], key, 18, MUTED, false);
                slide.text(
                    [138, y, 256, 38],
                    value,
                    20,
                    if value.starts_with('-') { AMBER } else { INK },
                    true,
                );
            }
            for (i, (key, color)) in [
                ("上期完成率", "6B878D"),
                ("本期完成率", TEAL),
                ("计划完成率", INK),
            ]
            .iter()
            .enumerate()
            {
                let y = 141 + i as i32 * 96;
                slide.text([417, y, 240, 39], key, 18, MUTED, false);
                slide.text([800, y, 110, 39], field(key), 20, INK, true);
                slide.bar([417, y + 49, 487, 16], field(key), color);
            }
        }
        PageKind::Breakdown => {
            for (x, key) in [
                (50, "分项"),
                (302, "权重"),
                (426, "本期进度"),
                (828, "完成率"),
            ] {
                slide.text([x, 119, 104, 26], key, 14, MUTED, true);
            }
            let count = (1..=8)
                .take_while(|i| !field(&format!("分项{i}名称")).is_empty())
                .count();
            let step = (285 / count.max(1) as i32).min(90);
            for i in 0..count {
                let n = i + 1;
                let y = 150 + step * i as i32;
                let pct = field(&format!("分项{n}完成率"));
                slide.block([50, y, 855, 1], PALE);
                slide.text(
                    [50, y + 1, 247, step - 1],
                    field(&format!("分项{n}名称")),
                    18,
                    INK,
                    true,
                );
                slide.text(
                    [302, y + 1, 99, step - 1],
                    field(&format!("分项{n}权重")),
                    18,
                    MUTED,
                    false,
                );
                slide.bar([426, y + step / 2 - 5, 363, 10], pct, TEAL);
                slide.text([828, y + 1, 86, step - 1], pct, 18, INK, true);
            }
        }
        PageKind::Photos => {
            for (i, x) in [50, 498].into_iter().enumerate() {
                if let Some(photo) = photos.get(i) {
                    slide.picture(i + 1, x, photo);
                } else {
                    slide.block([x, 130, 408, 2], PALE);
                    slide.text(
                        [x, 240, 408, 48],
                        &format!("现场照片 {} 待补", i + 1),
                        20,
                        AMBER,
                        true,
                    );
                }
                slide.text(
                    [x, 403, 398, 28],
                    &format!("现场记录  {:02}", i + 1),
                    13,
                    MUTED,
                    true,
                );
            }
        }
        PageKind::Deviation => {
            let tone = if field("计划偏差").starts_with('-') {
                AMBER
            } else {
                TEAL
            };
            slide.text([50, 147, 852, 93], field("偏差说明"), 43, tone, true);
            for (i, key) in ["计划偏差", "上期对比"].into_iter().enumerate() {
                let x = 50 + i as i32 * 442;
                let value = field(key);
                slide.block(
                    [x, 266, 408, 3],
                    if value.starts_with('-') { AMBER } else { TEAL },
                );
                slide.text([x, 284, 395, 37], key, 18, MUTED, false);
                slide.text([x, 324, 415, 77], value, 32, INK, true);
            }
        }
        PageKind::NextWeek => {
            let text = field("下周安排");
            let lines: Vec<_> = text.split('；').filter(|v| !v.is_empty()).collect();
            if lines.len() == 1 && text.chars().count() <= 36 {
                slide.block([51, 162, 78, 5], TEAL);
                slide.text(
                    [48, 177, 855, 180],
                    text,
                    if text.chars().count() <= 18 { 43 } else { 35 },
                    INK,
                    true,
                );
            } else if lines.len() <= 5 && lines.iter().all(|v| v.chars().count() <= 30) {
                let step = (290 / lines.len().max(1) as i32).min(105);
                for (i, line) in lines.iter().enumerate() {
                    let y = 142 + i as i32 * step;
                    slide.block([50, y, 854, 1], PALE);
                    slide.text(
                        [50, y + 1, 76, step - 1],
                        &format!("{:02}", i + 1),
                        23,
                        TEAL,
                        true,
                    );
                    slide.text(
                        [131, y + 1, 773, step - 1],
                        line,
                        if line.chars().count() <= 20 { 29 } else { 21 },
                        INK,
                        true,
                    );
                }
            } else {
                slide.block([50, 147, 5, 254], TEAL);
                slide.text([82, 136, 815, 277], text, 21, INK, false);
            }
        }
    }
    let note = field("补充说明");
    slide.block([50, 447, 855, 1], if cover { "478889" } else { PALE });
    if !note.is_empty() {
        slide.text([50, 453, 855, 62], note, 18, ink, false);
    } else if page.kind == PageKind::Photos && !field("缺项").is_empty() {
        slide.text([50, 453, 855, 62], field("缺项"), 16, AMBER, false);
    }
    slide.xml
}

/// 讲稿只使用所在页已经核对的事实。只改一页时不重写其他页的内容。
fn speaker_notes(page: &ReportPage) -> String {
    let field = |key: &str| page.fields.get(key).map(String::as_str).unwrap_or_default();
    let mut notes = match page.kind {
        PageKind::Cover => format!(
            "汇报项目为{}，本次报告周期为{}。",
            field("项目"),
            field("周期")
        ),
        PageKind::Overall => format!(
            "本期累计完成{}，上期完成{}，本期计划为{}。较上期变化{}，较计划变化{}。",
            field("本期完成率"),
            field("上期完成率"),
            field("计划完成率"),
            field("较上期"),
            field("较计划")
        ),
        PageKind::Breakdown => (1..=8)
            .take_while(|n| !field(&format!("分项{n}名称")).is_empty())
            .map(|n| {
                format!(
                    "{}的权重为{}，本期完成{}。",
                    field(&format!("分项{n}名称")),
                    field(&format!("分项{n}权重")),
                    field(&format!("分项{n}完成率"))
                )
            })
            .collect(),
        PageKind::Photos => format!(
            "本页共收录 {} 张现场照片。{}",
            page.photos.len(),
            field("缺项")
        ),
        PageKind::Deviation => format!(
            "按本期计划核对，{}。与上期相比变化{}。",
            field("偏差说明"),
            field("上期对比")
        ),
        PageKind::NextWeek => format!("下周安排为{}。", field("下周安排")),
    };
    if !field("补充说明").is_empty() {
        notes.push_str(field("补充说明"));
    }
    notes
}

fn notes_parts(owned: &mut Vec<(String, Vec<u8>)>, page: &ReportPage) {
    let num = page.index;
    let notes = xml_escape(&speaker_notes(page));
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
<p:sp><p:nvSpPr><p:cNvPr id="2" name="讲稿"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>
<p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="1400"/><a:t>{notes}</a:t></a:r></a:p></p:txBody></p:sp>
</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#
    );
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="../notesMasters/notesMaster1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide{num}.xml"/>
</Relationships>"#
    );
    owned.push((
        format!("ppt/notesSlides/notesSlide{num}.xml"),
        body.into_bytes(),
    ));
    owned.push((
        format!("ppt/notesSlides/_rels/notesSlide{num}.xml.rels"),
        rels.into_bytes(),
    ));
}

/// T26/T28b：生成真实 `.pptx` 六页工程周报演示文稿（不含媒体二进制的兼容入口）。
pub fn build_weekly_pptx(pages: &[ReportPage]) -> Result<Vec<u8>, String> {
    build_weekly_pptx_with_media(pages, &[])
}

/// T26/T28b：生成真实 `.pptx` 六页工程周报演示文稿，将已批准的 PNG 或 JPEG 现场照片嵌入第 4 页。
pub fn build_weekly_pptx_with_media(
    pages: &[ReportPage],
    media: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();

    let mut slide_overrides = String::new();
    let mut sld_id_lst = String::new();
    let mut pres_rels_extra = String::new();
    if pages.len() != 6 || media.len() > 2 {
        return Err("工程周报须为六页并最多包含两张照片".into());
    }
    let photos: Vec<Photo> = media
        .iter()
        .enumerate()
        .map(|(i, (name, bytes))| {
            Photo::read(name, bytes).ok_or_else(|| {
                format!(
                    "现场照片 {} 格式、尺寸或数据无效，请另存为 PNG 或 JPG 再选取",
                    i + 1
                )
            })
        })
        .collect::<Result<_, _>>()?;

    for (i, page) in pages.iter().enumerate() {
        let num = i + 1;
        if page.index as usize != num {
            return Err("周报页序异常，无法写入讲稿".into());
        }
        notes_parts(&mut owned, page);
        let rid = format!("rId{}", num + 2);
        let sld_id = 256 + num;
        slide_overrides.push_str(&format!(
            r#"  <Override PartName="/ppt/notesSlides/notesSlide{num}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/>
  <Override PartName="/ppt/slides/slide{num}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
"#
        ));
        sld_id_lst.push_str(&format!(
            r#"    <p:sldId id="{sld_id}" r:id="{rid}"/>
"#
        ));
        pres_rels_extra.push_str(&format!(
            r#"  <Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{num}.xml"/>
"#
        ));

        let mut extra_rels = String::new();
        if page.kind == PageKind::Photos {
            for (mi, photo) in photos.iter().enumerate() {
                let mnum = mi + 1;
                let ext = photo.extension;
                owned.push((format!("ppt/media/image{mnum}.{ext}"), photo.bytes.clone()));
                extra_rels.push_str(&format!(
                    r#"  <Relationship Id="rIdImg{mnum}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image{mnum}.{ext}"/>
"#
                ));
            }
        }
        let background = if page.kind == PageKind::Cover {
            INK
        } else {
            "F8FAF9"
        };
        let shapes = slide_content(page, &photos);
        let slide_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="{background}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
      {shapes}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"#
        );
        owned.push((format!("ppt/slides/slide{num}.xml"), slide_xml.into_bytes()));
        owned.push((
            format!("ppt/slides/_rels/slide{num}.xml.rels"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rIdNotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide{num}.xml"/>
{extra_rels}</Relationships>"#
            )
            .into_bytes(),
        ));
    }

    owned.push((
        "[Content_Types].xml".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Override PartName="/ppt/notesMasters/notesMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
{slide_overrides}</Types>"#
        )
        .into_bytes(),
    ));

    owned.push((
        "_rels/.rels".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#
            .to_vec(),
    ));

    owned.push((
        "ppt/presentation.xml".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:notesMasterIdLst><p:notesMasterId r:id="rIdNotes"/></p:notesMasterIdLst>
  <p:sldIdLst>
{sld_id_lst}  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"#
        )
        .into_bytes(),
    ));

    owned.push((
        "ppt/_rels/presentation.xml.rels".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
  <Relationship Id="rIdNotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="notesMasters/notesMaster1.xml"/>
{pres_rels_extra}</Relationships>"#
        )
        .into_bytes(),
    ));

    owned.push(("ppt/notesMasters/notesMaster1.xml".into(),br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notesMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
<p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>
<p:spPr><a:xfrm><a:off x="457200" y="4500000"/><a:ext cx="5943600" cy="3657600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp>
</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
</p:notesMaster>"#.to_vec()));
    owned.push(("ppt/notesMasters/_rels/notesMaster1.xml.rels".into(),br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"#.to_vec()));

    owned.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
</p:sldMaster>"#
            .to_vec(),
    ));

    owned.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"#
            .to_vec(),
    ));

    owned.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>"#
            .to_vec(),
    ));

    owned.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"#
            .to_vec(),
    ));

    owned.push((
        "ppt/theme/theme1.xml".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="RongHe">
  <a:themeElements>
    <a:clrScheme name="RongHe">
      <a:dk1><a:srgbClr val="0F172A"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="334155"/></a:dk2><a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="0EA5E9"/></a:accent1><a:accent2><a:srgbClr val="10B981"/></a:accent2>
      <a:accent3><a:srgbClr val="F59E0B"/></a:accent3><a:accent4><a:srgbClr val="6366F1"/></a:accent4>
      <a:accent5><a:srgbClr val="EC4899"/></a:accent5><a:accent6><a:srgbClr val="14B8A6"/></a:accent6>
      <a:hlink><a:srgbClr val="2563EB"/></a:hlink><a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="RongHe">
      <a:majorFont><a:latin typeface="Microsoft YaHei"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface="Microsoft YaHei"/></a:majorFont>
      <a:minorFont><a:latin typeface="Microsoft YaHei"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface="Microsoft YaHei"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="RongHe">
      <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"#
            .to_vec(),
    ));

    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    pack_entries(&refs)
}

/// 从生成的 PPTX 实际条目逐页检查标题、业务字段、讲稿和内嵌图片。
pub(crate) fn verify_pptx(
    bytes: &[u8],
    pages: &[ReportPage],
    media: &[(String, Vec<u8>)],
) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "无法复读工程周报")?;
    let mut xml = |path: &str| -> Result<String, String> {
        let mut content = String::new();
        archive
            .by_name(path)
            .map_err(|_| format!("缺少周报部件 {path}"))?
            .read_to_string(&mut content)
            .map_err(|_| "无法复读周报正文")?;
        Ok(content)
    };
    if pages.len() != 6 || xml("ppt/presentation.xml")?.matches("<p:sldId ").count() != 6 {
        return Err("周报成品页数异常".into());
    }
    for page in pages {
        let n = page.index;
        let slide = xml(&format!("ppt/slides/slide{n}.xml"))?;
        let notes = xml(&format!("ppt/notesSlides/notesSlide{n}.xml"))?;
        let rels = xml(&format!("ppt/slides/_rels/slide{n}.xml.rels"))?;
        let text = |value: &str| slide.contains(&format!("<a:t>{}</a:t>", xml_escape(value)));
        if !text(&page.title)
            || !notes.contains(&xml_escape(&speaker_notes(page)))
            || rels.contains("TargetMode=")
            || slide.matches("<p:pic>").count() != page.photos.len()
            || (n == 4 && page.photos.len() != media.len())
        {
            return Err(format!("周报第 {n} 页标题、讲稿或照片与预览不一致"));
        }
        for (key, value) in &page.fields {
            let ok = match key.as_str() {
                "项目" => page.title.contains(value) || text(value),
                "图片数量" => value == &media.len().to_string(),
                "缺项" => notes.contains(&xml_escape(value)),
                "下周安排" => {
                    text(value) || value.split('；').filter(|v| !v.is_empty()).all(text)
                }
                _ => text(value),
            };
            if !ok {
                return Err(format!("周报第 {n} 页「{key}」复读不一致"));
            }
        }
        if n == 4 {
            for (i, (name, _)) in media.iter().enumerate() {
                let j = i + 1;
                let ext = if name.to_ascii_lowercase().ends_with(".png") {
                    "png"
                } else {
                    "jpg"
                };
                if !rels.contains(&format!(r#"Target="../media/image{j}.{ext}""#))
                    || !slide.contains(&format!(r#"r:embed="rIdImg{j}""#))
                {
                    return Err(format!("现场照片 {j} 未正确关联"));
                }
            }
        }
    }
    for (i, (name, data)) in media.iter().enumerate() {
        let photo = Photo::read(name, data).ok_or("无法复核现场照片")?;
        let path = format!("ppt/media/image{}.{}", i + 1, photo.extension);
        let mut observed = Vec::new();
        archive
            .by_name(&path)
            .map_err(|_| "成品缺少现场照片")?
            .read_to_end(&mut observed)
            .map_err(|_| "无法复读现场照片")?;
        if observed != photo.bytes {
            return Err(format!("第 {} 张现场照片与原图不一致", i + 1));
        }
    }
    Ok(())
}

fn decode_text(raw: &str) -> Result<String, String> {
    let mut result = String::new();
    let mut rest = raw;
    while let Some((plain, tail)) = rest.split_once('&') {
        result.push_str(plain);
        let (entity, next) = tail.split_once(';').ok_or("DOCX 包含无效转义")?;
        let symbol = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            other => {
                let value = if let Some(hex) = other.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    other
                        .strip_prefix('#')
                        .and_then(|digits| digits.parse().ok())
                };
                value
                    .and_then(char::from_u32)
                    .filter(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'))
                    .ok_or("DOCX 包含无效字符引用")?
            }
        };
        result.push(symbol);
        rest = next;
    }
    result.push_str(rest);
    Ok(result)
}

/// 仅读取普通 Word 正文的 w:p/w:t、制表与换行符。限制结构深度和文本规模，
/// 含域、未接受的修订、隐藏文本或复杂嵌套内容时请用户先导出纯文本。
pub(crate) fn docx_paragraphs(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut archive = checked_archive(bytes)?;
    let doc = archive
        .by_name("word/document.xml")
        .map_err(|_| "DOCX 缺少正文")?;
    let mut xml = String::new();
    doc.take(4 * 1024 * 1024 + 1)
        .read_to_string(&mut xml)
        .map_err(|_| "DOCX 正文不是可读取的 UTF-8 文本")?;
    if xml.len() > 4 * 1024 * 1024 {
        return Err("DOCX 正文结构超过 4 MiB，请另存为纯文本".into());
    }
    let mut rest = xml.trim_start_matches('\u{feff}');
    let mut stack = Vec::new();
    let mut paragraphs = Vec::new();
    let mut current = String::new();
    let mut body_seen = false;
    let invalid = "DOCX 结构无法核验，请另存为纯文本后再试";
    while let Some((text, tag)) = rest.split_once('<') {
        if stack.last() == Some(&"w:t") && stack.contains(&"w:p") && stack.contains(&"w:body") {
            current.push_str(&decode_text(text)?);
        } else if !text.trim().is_empty() {
            return Err(invalid.into());
        }
        let (header, tail) = tag.split_once('>').ok_or(invalid)?;
        rest = tail;
        if header.starts_with("?xml ") && !body_seen && stack.is_empty() {
            continue;
        }
        let name = header
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .ok_or(invalid)?;
        if let Some(close) = name.strip_prefix('/') {
            if stack.pop() != Some(close) {
                return Err(invalid.into());
            }
            if close == "w:p" && !current.trim().is_empty() {
                if paragraphs.len() > 4000 {
                    return Err("DOCX 正文段落过多，请分批处理".into());
                }
                paragraphs.push(std::mem::take(&mut current));
            }
            continue;
        }
        match name {
            "w:body" if !body_seen && stack.as_slice() == ["w:document"] => body_seen = true,
            "w:body"
            | "w:instrText"
            | "w:fldSimple"
            | "w:fldChar"
            | "w:object"
            | "w:del"
            | "w:ins"
            | "w:moveFrom"
            | "w:moveTo"
            | "w:vanish"
            | "w:altChunk"
            | "w:txbxContent"
            | "mc:AlternateContent" => return Err(invalid.into()),
            "w:p" if stack.contains(&"w:p") => return Err(invalid.into()),
            "w:tab" if stack.contains(&"w:p") => current.push('\t'),
            "w:br" | "w:cr" if stack.contains(&"w:p") => current.push('\n'),
            _ if name.starts_with(['!', '?'])
                || stack.len() >= 96
                || (stack.is_empty() && (name != "w:document" || body_seen)) =>
            {
                return Err(invalid.into());
            }
            _ => {}
        }
        if !header.ends_with('/') {
            stack.push(name);
        }
    }
    if !stack.is_empty() || !rest.trim().is_empty() || !body_seen || paragraphs.is_empty() {
        return Err(invalid.into());
    }
    Ok(paragraphs)
}

/// T29：会议纪要的业务字段和来源摘录均来自同一条已核验记录。
pub fn build_minutes_docx(minutes: &RenderedMinutes) -> Result<Vec<u8>, String> {
    minutes_with_decisions(minutes, &[])
}

pub(crate) fn minutes_with_decisions(
    minutes: &RenderedMinutes,
    decisions: &[String],
) -> Result<Vec<u8>, String> {
    fn paragraph(text: &str, size: u8, color: &str, bold: bool, after: u16) -> String {
        let weight = if bold { "<w:b/>" } else { "" };
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="{after}" w:line="330" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:eastAsia="Microsoft YaHei" w:ascii="Calibri" w:hAnsi="Calibri"/>{weight}<w:color w:val="{color}"/><w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape(text)
        )
    }
    fn row(values: [&str; 4], is_header: bool) -> String {
        let mut line = String::from("<w:tr>");
        if is_header {
            line.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for (value, width) in values.into_iter().zip([850, 5800, 1360, 1736]) {
            let (color, fill) = if is_header {
                ("FFFFFF", "173D46")
            } else if value == "待补" {
                ("924A12", "FFF4DB")
            } else {
                ("1A3540", "FFFFFF")
            };
            let content = paragraph(value, 21, color, is_header, 0);
            line.push_str(&format!(r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/><w:shd w:val="clear" w:fill="{fill}"/><w:vAlign w:val="center"/></w:tcPr>{content}</w:tc>"#));
        }
        line.push_str("</w:tr>");
        line
    }
    let mut body = paragraph(&minutes.title, 38, "173D46", true, 240);
    body.push_str(&paragraph("会议决议", 26, "146855", true, 100));
    if decisions.is_empty() {
        body.push_str(&paragraph("待补", 22, "924A12", false, 140));
    }
    for (i, decision) in decisions.iter().enumerate() {
        body.push_str(&paragraph(
            &format!("{}.  {decision}", i + 1),
            22,
            "1A3540",
            false,
            100,
        ));
    }
    body.push_str(&paragraph("行动项", 26, "146855", true, 100));
    let mut rows_xml = row(["编号", "行动项", "责任人", "截止日期"], true);
    let mut sources = paragraph("来源摘录", 26, "146855", true, 100);
    for a in &minutes.actions {
        rows_xml.push_str(&row(
            [&a.index.to_string(), &a.text, &a.owner, &a.due],
            false,
        ));
        sources.push_str(&paragraph(
            &format!("[{}]  {}", a.index, a.source_quote),
            20,
            "485F68",
            false,
            80,
        ));
    }
    if minutes.actions.is_empty() {
        rows_xml.push_str(&row(["—", "待补", "待补", "待补"], false));
        sources.clear();
    }
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>{body}
    <w:tbl>
      <w:tblPr><w:tblW w:w="9746" w:type="dxa"/><w:tblBorders>
        <w:top w:val="single" w:sz="4" w:color="B9D0CE"/><w:left w:val="single" w:sz="4" w:color="B9D0CE"/>
        <w:bottom w:val="single" w:sz="4" w:color="B9D0CE"/><w:right w:val="single" w:sz="4" w:color="B9D0CE"/>
        <w:insideH w:val="single" w:sz="4" w:color="B9D0CE"/><w:insideV w:val="single" w:sz="4" w:color="B9D0CE"/>
      </w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="85" w:type="dxa"/><w:left w:w="90" w:type="dxa"/><w:bottom w:w="85" w:type="dxa"/><w:right w:w="90" w:type="dxa"/></w:tblCellMar></w:tblPr>
      <w:tblGrid><w:gridCol w:w="850"/><w:gridCol w:w="5800"/><w:gridCol w:w="1360"/><w:gridCol w:w="1736"/></w:tblGrid>{rows_xml}
    </w:tbl>
    <w:p><w:pPr><w:spacing w:after="100"/></w:pPr></w:p>{sources}
    <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1250" w:right="1080" w:bottom="1250" w:left="1080" w:header="600" w:footer="600" w:gutter="0"/></w:sectPr>
  </w:body>
</w:document>"#
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsia="Microsoft YaHei" w:ascii="Microsoft YaHei"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
</w:styles>"#;

    let doc_bytes = document.into_bytes();
    pack_entries(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("word/document.xml", &doc_bytes),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minutes::RenderedAction;
    use crate::recon::{GroupStatus, ReconGroup};
    use crate::weekly::{PageKind, ReportPage};
    use calamine::{Reader, Xlsx, open_workbook_from_rs};
    use std::collections::BTreeMap;
    use zip::ZipArchive;

    #[test]
    fn recon_xlsx_生成真实ooxml且calamine往返可读() {
        let result = ReconResult {
            groups: vec![
                ReconGroup {
                    store: "云栖庭院".into(),
                    date: "2026-12-01".into(),
                    doc_no: "001".into(),
                    flow_cents: 10000,
                    ledger_cents: 10000,
                    diff_cents: 0,
                    status: GroupStatus::Matched,
                    flow_rows: vec![2],
                    ledger_rows: vec![2],
                    reason: None,
                },
                ReconGroup {
                    store: "云栖庭院".into(),
                    date: "2026-12-02".into(),
                    doc_no: "002".into(),
                    flow_cents: 20000,
                    ledger_cents: 18000,
                    diff_cents: 2000,
                    status: GroupStatus::AmountDiff,
                    flow_rows: vec![3],
                    ledger_rows: vec![3],
                    reason: Some("同组多行（流水 2 行、台账 1 行），整组待复核，不自动合并".into()),
                },
            ],
            net_difference_cents: Some(2000),
            needs_review: false,
            review_rows: vec![],
        };
        let bytes = build_recon_xlsx(&result).unwrap();
        assert!(is_zip_ooxml(&bytes));
        {
            let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
            for sheet in 1..=3 {
                let mut xml = String::new();
                zip.by_name(&format!("xl/worksheets/sheet{sheet}.xml"))
                    .unwrap()
                    .read_to_string(&mut xml)
                    .unwrap();
                assert!(xml.contains(r#"<pageSetUpPr fitToPage="1"/>"#));
                assert!(xml.contains(r#"fitToWidth="1" fitToHeight="0" orientation="landscape""#));
                if sheet == 1 {
                    assert!(xml.contains(r#"<c r="C3" t="inlineStr" s="3">"#));
                    assert!(xml.contains(r#"<c r="J3" t="inlineStr" s="3">"#));
                    assert!(xml.contains(r#"<row r="3" ht="60" customHeight="1">"#));
                }
            }
            let mut book = String::new();
            zip.by_name("xl/workbook.xml")
                .unwrap()
                .read_to_string(&mut book)
                .unwrap();
            assert_eq!(book.matches("_xlnm.Print_Titles").count(), 3);
        }

        let mut wb: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).unwrap();
        let range = wb.worksheet_range("收款差异明细").unwrap();
        assert_eq!(range.height(), 4, "表头 + 2 条明细 + 合计行");
        assert_eq!(range.get_value((1, 0)).unwrap().to_string(), "云栖庭院");
        assert_eq!(range.get_value((3, 0)).unwrap().to_string(), "净差合计");
    }

    #[test]
    fn weekly_pptx_生成真实六页ooxml容器() {
        let kinds = [
            (1, PageKind::Cover, "封面"),
            (2, PageKind::Overall, "总体进度"),
            (3, PageKind::Breakdown, "分项完成率"),
            (4, PageKind::Photos, "现场照片"),
            (5, PageKind::Deviation, "偏差分析"),
            (6, PageKind::NextWeek, "下周安排"),
        ];
        let pages: Vec<ReportPage> = kinds
            .iter()
            .map(|(i, k, t)| {
                let mut fields = BTreeMap::new();
                fields.insert("完成率".into(), "74%".into());
                ReportPage {
                    index: *i,
                    kind: *k,
                    title: (*t).into(),
                    fields,
                    photos: if *i == 4 {
                        vec!["现场照片-1.jpg".into()]
                    } else {
                        vec![]
                    },
                }
            })
            .collect();
        let bytes = build_weekly_pptx(&pages).unwrap();
        assert!(is_zip_ooxml(&bytes));
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        for idx in 1..=6 {
            let entry = zip.by_name(&format!("ppt/slides/slide{idx}.xml")).unwrap();
            assert!(entry.size() > 100);
        }
    }

    #[test]
    fn minutes_docx_生成真实ooxml且含待补标记() {
        let rendered = RenderedMinutes {
            title: "云栖庭院周例会纪要".into(),
            actions: vec![
                RenderedAction {
                    index: 1,
                    text: "复核门窗到货清单".into(),
                    owner: "小林".into(),
                    due: "2026-12-29".into(),
                    source_quote: "原文".into(),
                },
                RenderedAction {
                    index: 2,
                    text: "整理庭院铺装样板照片".into(),
                    owner: "待补".into(),
                    due: "待补".into(),
                    source_quote: "原文".into(),
                },
            ],
        };
        let bytes = build_minutes_docx(&rendered).unwrap();
        assert!(is_zip_ooxml(&bytes));
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml)
            .unwrap();
        assert!(xml.contains("小林"));
        assert!(xml.contains("待补"));
        // 会议纪要样本的常见行动项不能只剩一个字换行，表格和单元格须等宽。
        assert!(xml.contains(r#"<w:gridCol w:w="5800"/>"#));
        assert_eq!(xml.matches(r#"<w:tcW w:w="5800" "#).count(), 3);
    }

    #[test]
    fn ooxml_导出确定性_连续两次生成字节与摘要完全一致() {
        let rendered = RenderedMinutes {
            title: "确定性测试".into(),
            actions: vec![],
        };
        let b1 = build_minutes_docx(&rendered).unwrap();
        let b2 = build_minutes_docx(&rendered).unwrap();
        assert_eq!(b1, b2);
        assert_eq!(
            crate::crypto::sha256_hex(&b1),
            crate::crypto::sha256_hex(&b2)
        );
    }
}
