//! 真实 OOXML 二进制文档生成器（.xlsx / .pptx / .docx）。
//!
//! 使用标准 `zip::ZipWriter` 打包符合 ECMA-376 规范的最小完整容器，
//! 所有动态文本均经过严格 XML 转义，并附带完整关系表、`[Content_Types].xml`
//! 与中文兼容字体声明（Microsoft YaHei / Noto Sans SC）。
//! 生成的 `.xlsx` 可直接被 `calamine`、`openpyxl` 与 Microsoft Excel / WPS 打开。

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::minutes::RenderedMinutes;
use crate::recon::ReconResult;
use crate::weekly::ReportPage;

/// 粗判字节流是否为 ZIP/OOXML 容器魔数（`PK\x03\x04`）。
pub fn is_zip_ooxml(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4B, 0x03, 0x04]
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
        r#"<c r="{ref_id}" t="inlineStr"><is><t>{}</t></is></c>"#,
        xml_escape(text)
    )
}

fn num_cell(ref_id: &str, val: f64) -> String {
    format!(r#"<c r="{ref_id}"><v>{val:.2}</v></c>"#)
}

fn join_rows(rows: &[u32]) -> String {
    rows.iter()
        .map(|r| r.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// T25：生成真实 `.xlsx` 收款差异对账工作簿（含明细行与独立复算合计公式）。
pub fn build_recon_xlsx(result: &ReconResult) -> Result<Vec<u8>, String> {
    let mut sheet_rows = String::new();

    let headers = [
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
    ];
    sheet_rows.push_str(r#"<row r="1">"#);
    for (ci, h) in headers.iter().enumerate() {
        sheet_rows.push_str(&inline_str_cell(&format!("{}1", col_letter(ci)), h));
    }
    sheet_rows.push_str("</row>");

    for (i, g) in result.groups.iter().enumerate() {
        let r = i + 2;
        sheet_rows.push_str(&format!(r#"<row r="{r}">"#));
        sheet_rows.push_str(&inline_str_cell(&format!("A{r}"), &g.store));
        sheet_rows.push_str(&inline_str_cell(&format!("B{r}"), &g.date));
        sheet_rows.push_str(&inline_str_cell(&format!("C{r}"), &g.doc_no));
        sheet_rows.push_str(&num_cell(&format!("D{r}"), g.flow_cents as f64 / 100.0));
        sheet_rows.push_str(&num_cell(&format!("E{r}"), g.ledger_cents as f64 / 100.0));
        sheet_rows.push_str(&num_cell(&format!("F{r}"), g.diff_cents as f64 / 100.0));
        sheet_rows.push_str(&inline_str_cell(&format!("G{r}"), g.status.as_str()));
        sheet_rows.push_str(&inline_str_cell(&format!("H{r}"), &join_rows(&g.flow_rows)));
        sheet_rows.push_str(&inline_str_cell(&format!("I{r}"), &join_rows(&g.ledger_rows)));
        sheet_rows.push_str(&inline_str_cell(
            &format!("J{r}"),
            g.reason.as_deref().unwrap_or(""),
        ));
        sheet_rows.push_str("</row>");
    }

    let last_data_row = result.groups.len() + 1;
    let total_row = last_data_row + 1;
    sheet_rows.push_str(&format!(r#"<row r="{total_row}">"#));
    sheet_rows.push_str(&inline_str_cell(&format!("A{total_row}"), "净差合计"));
    if result.needs_review {
        sheet_rows.push_str(&inline_str_cell(
            &format!("F{total_row}"),
            "待复核（净差留空）",
        ));
    } else if !result.groups.is_empty() {
        let net_yuan = result.net_difference_cents.unwrap_or(0) as f64 / 100.0;
        sheet_rows.push_str(&format!(
            r#"<c r="F{total_row}"><f>SUM(F2:F{last_data_row})</f><v>{net_yuan:.2}</v></c>"#
        ));
    } else {
        sheet_rows.push_str(&num_cell(&format!("F{total_row}"), 0.0));
    }
    sheet_rows.push_str("</row>");

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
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
  </sheets>
</workbook>"#;

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Microsoft YaHei"/></font></fonts>
  <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
  <cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
  <dxfs count="0"/>
</styleSheet>"#;

    let sheet1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>{sheet_rows}</sheetData>
</worksheet>"#
    );

    let s1 = sheet1.into_bytes();
    pack_entries(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", &s1),
    ])
}

/// T26/T28b：生成真实 `.pptx` 六页工程周报演示文稿（不含媒体二进制的兼容入口）。
pub fn build_weekly_pptx(pages: &[ReportPage]) -> Result<Vec<u8>, String> {
    build_weekly_pptx_with_media(pages, &[])
}

/// T26/T28b：生成真实 `.pptx` 六页工程周报演示文稿，可选将本地 PNG 现场照片真实嵌入第 4 页。
pub fn build_weekly_pptx_with_media(
    pages: &[ReportPage],
    media_pngs: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();

    let mut slide_overrides = String::new();
    let mut sld_id_lst = String::new();
    let mut pres_rels_extra = String::new();
    let mut has_png = false;

    for (i, page) in pages.iter().enumerate() {
        let num = i + 1;
        let rid = format!("rId{}", num + 2);
        let sld_id = 256 + num;
        slide_overrides.push_str(&format!(
            r#"  <Override PartName="/ppt/slides/slide{num}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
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

        let mut body_paras = String::new();
        for (k, v) in &page.fields {
            body_paras.push_str(&format!(
                r#"<a:p><a:r><a:rPr lang="zh-CN" sz="1600"><a:latin typeface="Microsoft YaHei"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>{}: {}</a:t></a:r></a:p>"#,
                xml_escape(k),
                xml_escape(v)
            ));
        }
        for photo in &page.photos {
            body_paras.push_str(&format!(
                r#"<a:p><a:r><a:rPr lang="zh-CN" sz="1400"><a:latin typeface="Microsoft YaHei"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>[现场照片] {}</a:t></a:r></a:p>"#,
                xml_escape(photo)
            ));
        }
        if body_paras.is_empty() {
            body_paras.push_str(r#"<a:p><a:r><a:rPr lang="zh-CN" sz="1400"/><a:t>（无明细）</a:t></a:r></a:p>"#);
        }

        // 第 4 页（Photos）：如提供了真实 PNG 字节，则写入 ppt/media/ 并生成 <p:pic>
        let mut pic_xml = String::new();
        let mut extra_rels = String::new();
        if num == 4 && !media_pngs.is_empty() {
            has_png = true;
            for (mi, (name, bytes)) in media_pngs.iter().enumerate() {
                let mnum = mi + 1;
                let media_path = format!("ppt/media/image{mnum}.png");
                owned.push((media_path, bytes.clone()));
                let rel_id = format!("rIdImg{mnum}");
                extra_rels.push_str(&format!(
                    r#"  <Relationship Id="{rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image{mnum}.png"/>
"#
                ));
                let x_off = 609_600 + (mi as i64) * 3_800_000;
                pic_xml.push_str(&format!(
                    r#"<p:pic>
        <p:nvPicPr><p:cNvPr id="{}" name="{}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>
        <p:blipFill><a:blip r:embed="{rel_id}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
        <p:spPr><a:xfrm><a:off x="{x_off}" y="3048000"/><a:ext cx="3429000" cy="2143125"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      </p:pic>"#,
                    10 + mnum,
                    xml_escape(name)
                ));
            }
        }

        let slide_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="609600" y="457200"/><a:ext cx="7924800" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="2800" b="1"><a:latin typeface="Microsoft YaHei"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>{}</a:t></a:r></a:p></p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Content"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="609600" y="1524000"/><a:ext cx="7924800" cy="1400000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/>{body_paras}</p:txBody>
      </p:sp>
      {pic_xml}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"#,
            xml_escape(&page.title)
        );

        owned.push((format!("ppt/slides/slide{num}.xml"), slide_xml.into_bytes()));
        owned.push((
            format!("ppt/slides/_rels/slide{num}.xml.rels"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
{extra_rels}</Relationships>"#
            )
            .into_bytes(),
        ));
    }

    let png_default = if has_png {
        "  <Default Extension=\"png\" ContentType=\"image/png\"/>\n"
    } else {
        ""
    };
    owned.push((
        "[Content_Types].xml".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
{png_default}  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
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
  <p:sldIdLst>
{sld_id_lst}  </p:sldIdLst>
  <p:sldSz cx="9144000" cy="6858000" type="screen4x3"/>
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
{pres_rels_extra}</Relationships>"#
        )
        .into_bytes(),
    ));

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
      <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"#
            .to_vec(),
    ));

    let refs: Vec<(&str, &[u8])> = owned.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    pack_entries(&refs)
}

/// T29：生成真实 `.docx` 会议纪要与行动项责任表（OOXML WordprocessingML）。
pub fn build_minutes_docx(minutes: &RenderedMinutes) -> Result<Vec<u8>, String> {
    let mut rows_xml = String::new();
    let header_cells = ["编号", "行动项", "责任人", "截止日期", "来源摘录"];
    rows_xml.push_str("<w:tr>");
    for h in header_cells {
        rows_xml.push_str(&format!(
            r#"<w:tc><w:p><w:r><w:rPr><w:b/><w:rFonts w:eastAsia="Microsoft YaHei" w:ascii="Microsoft YaHei"/></w:rPr><w:t>{}</w:t></w:r></w:p></w:tc>"#,
            xml_escape(h)
        ));
    }
    rows_xml.push_str("</w:tr>");

    for a in &minutes.actions {
        rows_xml.push_str("<w:tr>");
        for val in [
            a.index.to_string(),
            a.text.clone(),
            a.owner.clone(),
            a.due.clone(),
            a.source_quote.clone(),
        ] {
            rows_xml.push_str(&format!(
                r#"<w:tc><w:p><w:r><w:rPr><w:rFonts w:eastAsia="Microsoft YaHei" w:ascii="Microsoft YaHei"/></w:rPr><w:t>{}</w:t></w:r></w:p></w:tc>"#,
                xml_escape(&val)
            ));
        }
        rows_xml.push_str("</w:tr>");
    }

    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:rPr><w:b/><w:sz w:val="36"/><w:rFonts w:eastAsia="Microsoft YaHei" w:ascii="Microsoft YaHei"/></w:rPr><w:t>{}</w:t></w:r></w:p>
    <w:tbl>
      <w:tblPr><w:tblBorders>
        <w:top w:val="single" w:sz="4"/><w:left w:val="single" w:sz="4"/>
        <w:bottom w:val="single" w:sz="4"/><w:right w:val="single" w:sz="4"/>
        <w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/>
      </w:tblBorders></w:tblPr>
      {rows_xml}
    </w:tbl>
    <w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>
  </w:body>
</w:document>"#,
        xml_escape(&minutes.title)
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
    use calamine::{open_workbook_from_rs, Reader, Xlsx};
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
                    reason: Some("差异".into()),
                },
            ],
            net_difference_cents: Some(2000),
            needs_review: false,
        };
        let bytes = build_recon_xlsx(&result).unwrap();
        assert!(is_zip_ooxml(&bytes));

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
                    photos: if *i == 4 { vec!["现场照片-1.jpg".into()] } else { vec![] },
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
        assert_eq!(crate::crypto::sha256_hex(&b1), crate::crypto::sha256_hex(&b2));
    }
}
