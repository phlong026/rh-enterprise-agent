//! 仅处理调用方已授权的文件字节。这里不读取路径、不执行宏、不发起网络请求。
use crate::{minutes, ooxml, recon, table, weekly};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OfficeOptions {
    pub project: String,
    pub period: String,
    pub previous_pct: Option<u32>,
    pub planned_pct: Option<u32>,
    pub next_week: String,
    pub title: String,
    pub page_notes: Vec<String>,
    pub page_titles: Vec<String>,
}

#[derive(Debug)]
pub struct Draft {
    pub bytes: Vec<u8>,
    pub extension: String,
    pub preview: serde_json::Value,
    pub warnings: Vec<String>,
    pub can_finalize: bool,
}

pub fn build(
    kind: &str,
    files: &[(String, Vec<u8>)],
    options: &OfficeOptions,
) -> Result<Draft, String> {
    prepare(kind, files, options)?.render()
}

/// 只读解析和业务校验。保持选材快照，直至批次获准并实际进入生成步骤。
pub(crate) enum Prepared<'a> {
    Recon(table::ParsedTable, table::ParsedTable),
    Weekly {
        header: Vec<String>,
        input: weekly::WeeklyInput,
        report: weekly::WeeklyReport,
        media: &'a [(String, Vec<u8>)],
    },
    Minutes(minutes::MinutesDoc, Vec<String>),
}

impl Prepared<'_> {
    pub(crate) fn header(&self, source: usize) -> Option<&[String]> {
        match (self, source) {
            (Self::Recon(flow, _), 1) => Some(&flow.header),
            (Self::Recon(_, ledger), 2) => Some(&ledger.header),
            (Self::Weekly { header, .. }, 1) => Some(header),
            _ => None,
        }
    }

    pub(crate) fn photo_count(&self) -> usize {
        match self {
            Self::Weekly { media, .. } => media.len(),
            _ => 0,
        }
    }

    pub(crate) fn render(self) -> Result<Draft, String> {
        match self {
            Self::Recon(flow, ledger) => render_recon(flow, ledger),
            Self::Weekly {
                input,
                report,
                media,
                ..
            } => render_weekly(input, report, media),
            Self::Minutes(doc, decisions) => render_minutes(doc, decisions),
        }
    }
}

pub(crate) fn prepare<'a>(
    kind: &str,
    files: &'a [(String, Vec<u8>)],
    options: &OfficeOptions,
) -> Result<Prepared<'a>, String> {
    if files.is_empty() || files.len() > 3 {
        return Err("请选择本次任务所需的 1 至 3 个文件".into());
    }
    for field in [
        &options.project,
        &options.period,
        &options.title,
        &options.next_week,
    ]
    .into_iter()
    .chain(&options.page_notes)
    .chain(&options.page_titles)
    {
        if field.len() > 4096 || field.chars().any(|ch| !valid_char(ch)) {
            return Err("办公参数过长或包含无法写入文档的字符".into());
        }
    }
    let mut total = 0;
    for (name, bytes) in files {
        if name.trim().is_empty()
            || name.chars().count() > 255
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err("仅接受本次已选择的本地文件名，不接受目录或链接".into());
        }
        if bytes.is_empty() || bytes.len() > 16 * 1024 * 1024 {
            return Err(format!("{name} 为空或超过 16 MiB"));
        }
        total += bytes.len();
    }
    if total > 32 * 1024 * 1024 {
        return Err("本次任务文件合计超过 32 MiB".into());
    }
    match kind {
        "weekly" => prepare_weekly(files, options),
        "minutes" if files.len() == 1 => prepare_minutes(&files[0], options),
        "recon" if files.len() == 2 => prepare_recon(&files[0], &files[1]),
        "recon" => Err("请按顺序分别选择流水和台账".into()),
        _ => Err("不支持的办公任务或文件数量".into()),
    }
}

pub(crate) fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn valid_char(ch: char) -> bool {
    (!ch.is_control() || matches!(ch, '\t' | '\n' | '\r')) && !matches!(ch, '\u{fffe}' | '\u{ffff}')
}

pub(crate) fn utf8<'a>(name: &str, bytes: &'a [u8]) -> Result<&'a str, String> {
    let s = std::str::from_utf8(bytes)
        .map_err(|_| format!("{name} 请保存为 UTF-8 编码"))?
        .trim_start_matches('\u{feff}');
    if s.chars().any(|ch| !valid_char(ch)) {
        return Err(format!("{name} 含有无效文本符号，请重新另存为 UTF-8"));
    }
    Ok(s)
}

fn prepare_recon(
    flow: &(String, Vec<u8>),
    ledger: &(String, Vec<u8>),
) -> Result<Prepared<'static>, String> {
    let parse = |(name, bytes): &(String, Vec<u8>)| match extension(name).as_str() {
        "csv" => table::parse_csv(name, utf8(name, bytes)?).map_err(|e| e.to_string()),
        "xlsx" => table::parse_xlsx(name, bytes).map_err(|e| e.to_string()),
        _ => Err(format!("{name} 请使用 CSV 或 XLSX 表格")),
    };
    Ok(Prepared::Recon(parse(flow)?, parse(ledger)?))
}

fn render_recon(flow: table::ParsedTable, ledger: table::ParsedTable) -> Result<Draft, String> {
    let result = recon::reconcile(&flow, &ledger);
    let bytes = ooxml::build_recon_xlsx(&result)?;
    recon::verify_xlsx(&bytes, &flow, &ledger)?;
    let mut warnings = Vec::new();
    if result.needs_review {
        warnings
            .push("同一门店、日期和单据号存在多笔记录。请核对待复核分表，净差暂不确认。".into());
    }
    let mut preview = serde_json::to_value(&result).map_err(|e| e.to_string())?;
    if let Some(groups) = preview["groups"].as_array_mut() {
        for (group, source) in groups.iter_mut().zip(&result.groups) {
            if source.flow_rows.len() != 1 {
                group["flow_cents"] = serde_json::Value::Null;
            }
            if source.ledger_rows.len() != 1 {
                group["ledger_cents"] = serde_json::Value::Null;
            }
            if source.status == recon::GroupStatus::NeedsReview {
                group["diff_cents"] = serde_json::Value::Null;
            }
        }
    }
    for (key, table) in [("flow", &flow), ("ledger", &ledger)] {
        preview[key] = serde_json::json!({"row_count":table.rows.len(),"date_min":table.date_min,"date_max":table.date_max,"stores":table.stores,"currency":table.currency,"total_cents":table.total_cents});
    }
    Ok(Draft {
        bytes,
        extension: "xlsx".into(),
        preview,
        warnings,
        can_finalize: !result.needs_review,
    })
}

fn prepare_weekly<'a>(
    files: &'a [(String, Vec<u8>)],
    options: &OfficeOptions,
) -> Result<Prepared<'a>, String> {
    let (name, bytes) = &files[0];
    let rows = match extension(name).as_str() {
        "csv" => table::csv_rows(name, utf8(name, bytes)?),
        "xlsx" => table::xlsx_rows(name, bytes),
        _ => return Err("请先选择 CSV 或 XLSX 进度表，再选择两张本地照片".into()),
    }
    .map_err(|e| e.to_string())?;
    let sheet = weekly::progress_sheet(name, &rows)?;
    let header = rows
        .into_iter()
        .find(|(_, cells)| cells.iter().any(|cell| !cell.trim().is_empty()))
        .ok_or("表格缺少标题行")?
        .1;
    let source = |key: &str| sheet.labels.get(key).map(|s| s.as_str()).unwrap_or("");
    let label = |key: &str, provided: &str| {
        if provided.trim().is_empty() {
            source(key).to_string()
        } else {
            provided.trim().to_string()
        }
    };
    let pct = |key: &str, provided: Option<u32>| -> Result<Option<u32>, String> {
        if provided.is_some() || source(key).is_empty() {
            return Ok(provided);
        }
        weekly::percent(source(key))
            .map(Some)
            .map_err(|e| format!("{name}「{key}」{e}"))
    };
    let project = label("项目", &options.project);
    let period = label("周期", &options.period);
    let previous = pct("上期完成率", options.previous_pct)?;
    let planned = pct("计划完成率", options.planned_pct)?;
    let next_week = label("下周安排", &options.next_week);
    let missing: Vec<_> = [
        ("项目", project.is_empty()),
        ("周期", period.is_empty()),
        ("上期完成率", previous.is_none()),
        ("计划完成率", planned.is_none()),
    ]
    .into_iter()
    .filter_map(|(name, missing)| missing.then_some(name))
    .collect();
    let (Some(previous_pct), Some(planned_pct), true) = (previous, planned, missing.is_empty())
    else {
        return Err(format!("进度表或周报参数需补充{}", missing.join("、")));
    };
    if project.chars().count() > 26
        || period.chars().count() > 28
        || next_week.chars().count() > 160
    {
        return Err("项目、周期和下周安排分别最多 26、28、160 字".into());
    }
    if options.page_titles.len() > 6
        || options.page_notes.len() > 6
        || options.page_titles.iter().any(|s| s.chars().count() > 24)
        || options.page_notes.iter().any(|s| s.chars().count() > 64)
    {
        return Err("周报共 6 页，每页标题最多 24 字，补充说明最多 64 字".into());
    }
    if [&project, &period]
        .into_iter()
        .chain(&options.page_titles)
        .chain(&options.page_notes)
        .any(|s| s.chars().any(char::is_control))
    {
        return Err("周报项目、周期、标题和说明请使用单行文字".into());
    }
    let media = &files[1..];
    for (i, (filename, data)) in media.iter().enumerate() {
        if !ooxml::valid_photo(filename, data) {
            return Err(format!(
                "现场照片 {} 格式、尺寸或数据无效，请另存为 PNG 或 JPG 再选取",
                i + 1
            ));
        }
    }
    let input = weekly::WeeklyInput {
        project,
        period,
        items: sheet.items,
        previous_pct,
        planned_pct,
        photos: (1..=2)
            .map(|n| weekly::PhotoRef::Local {
                name: format!("现场照片 {n}"),
                exists: n <= media.len(),
            })
            .collect(),
        next_week: next_week
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    let mut report = weekly::build_report(&input)?;
    for (i, page) in report.pages.iter_mut().enumerate() {
        if let Some(title) = options
            .page_titles
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            page.title = title.into();
        }
        if let Some(note) = options
            .page_notes
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            page.fields.insert("补充说明".into(), note.into());
        }
    }
    if input.next_week.is_empty() {
        report.missing.push("下周安排待补".into());
        report.status = "missing_items".into();
    }
    if let Some(issue) = weekly::verify_report(&report, &input).first() {
        return Err(format!("第 {} 页{}", issue.page, issue.reason));
    }
    Ok(Prepared::Weekly {
        header,
        input,
        report,
        media,
    })
}

fn render_weekly(
    input: weekly::WeeklyInput,
    report: weekly::WeeklyReport,
    media: &[(String, Vec<u8>)],
) -> Result<Draft, String> {
    let bytes = ooxml::build_weekly_pptx_with_media(&report.pages, media)?;
    ooxml::verify_pptx(&bytes, &report.pages, media)?;
    let preview = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    Ok(Draft {
        bytes,
        extension: "pptx".into(),
        preview,
        warnings: report.missing.clone(),
        can_finalize: weekly::is_finalizable(&report, &input),
    })
}

fn prepare_minutes(
    (name, bytes): &(String, Vec<u8>),
    options: &OfficeOptions,
) -> Result<Prepared<'static>, String> {
    let source = match extension(name).as_str() {
        "txt" | "md" => utf8(name, bytes)?.to_string(),
        "docx" => ooxml::docx_paragraphs(bytes)
            .map_err(|e| format!("{name} {e}"))?
            .join("\n"),
        _ => return Err("请选择 TXT、Markdown 或普通文本 DOCX 会议记录".into()),
    };
    if source.len() > 256 * 1024 {
        return Err("会议正文超过 256 KiB，请按场次拆分".into());
    }
    utf8(name, source.as_bytes())?;
    let (doc, decisions) = minutes::from_notes(&options.title, &source)?;
    if !minutes::can_finalize_minutes(&doc, &source)
        || decisions.iter().any(|decision| !source.contains(decision))
    {
        return Err("会议行动或决议无法逐条核实，请检查来源摘录".into());
    }
    Ok(Prepared::Minutes(doc, decisions))
}

fn render_minutes(doc: minutes::MinutesDoc, decisions: Vec<String>) -> Result<Draft, String> {
    let rendered = minutes::render_minutes(&doc);
    let bytes = ooxml::minutes_with_decisions(&rendered, &decisions)?;
    let paragraphs = ooxml::docx_paragraphs(&bytes)?;
    if paragraphs.first() != Some(&rendered.title)
        || decisions
            .iter()
            .enumerate()
            .any(|(i, d)| !paragraphs.contains(&format!("{}.  {d}", i + 1)))
    {
        return Err("成品会议标题或决议与预览不一致".into());
    }
    let start = paragraphs
        .iter()
        .position(|s| s == "截止日期")
        .ok_or("成品缺少行动项表头")?
        + 1;
    let mut warnings = Vec::new();
    if doc.title == "会议纪要（标题待补）" {
        warnings.push("会议标题待补".into());
    }
    if decisions.is_empty() {
        warnings.push("原文未单独标明决议，已标为待补".into());
    }
    if rendered.actions.is_empty() {
        warnings.push("未提取到行动项，已标为待补".into());
    }
    for (i, a) in rendered.actions.iter().enumerate() {
        let pos = start + i * 4;
        let expected = [
            a.index.to_string(),
            a.text.clone(),
            a.owner.clone(),
            a.due.clone(),
        ];
        if paragraphs.get(pos..pos + 4) != Some(&expected[..])
            || !paragraphs.contains(&format!("[{}]  {}", a.index, a.source_quote))
        {
            return Err(format!("成品第 {} 条行动核验失败", a.index));
        }
        if a.owner == "待补" || a.due == "待补" {
            let field = match (a.owner == "待补", a.due == "待补") {
                (true, true) => "责任人和日期",
                (true, false) => "责任人",
                _ => "日期",
            };
            warnings.push(format!("第 {} 条行动{field}待补", a.index));
        }
    }
    let mut preview = serde_json::to_value(&rendered).map_err(|e| e.to_string())?;
    preview["decisions"] = serde_json::json!(decisions);
    Ok(Draft {
        bytes,
        extension: "docx".into(),
        preview,
        warnings,
        can_finalize: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read, Write};

    fn file(name: &str, content: &str) -> (String, Vec<u8>) {
        (name.to_owned(), content.as_bytes().to_vec())
    }

    fn part(bytes: &[u8], path: &str) -> String {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    fn flow(amount: &str) -> (String, Vec<u8>) {
        file(
            "上周流水.csv",
            &format!("门店,日期,单据号,币种,金额\n\"康桥,新苑\",2026-04-23,0001,CNY,{amount}\n"),
        )
    }

    fn weekly_options() -> OfficeOptions {
        OfficeOptions {
            project: "西苑 & 南门".into(),
            period: "五月第三周".into(),
            previous_pct: Some(61),
            planned_pct: Some(77),
            next_week: "复核进场计划".into(),
            page_notes: vec![String::new(), "二层先行".into()],
            ..Default::default()
        }
    }

    fn weekly_files() -> Vec<(String, Vec<u8>)> {
        vec![
            file(
                "现场表.CSV",
                "分项,权重,本期完成率\n水电,60%,80%\n墙面,40%,50%",
            ),
            (
                "水电.png".to_string(),
                include_bytes!("../../../../samples/现场照片-1.png").to_vec(),
            ),
            (
                "墙面.png".to_string(),
                include_bytes!("../../../../samples/现场照片-2.png").to_vec(),
            ),
        ]
    }

    #[test]
    fn input_preparation_rejects_unreadable_contents_and_exposes_checked_headers() {
        let mut files = weekly_files();
        let checked = prepare("weekly", &files, &weekly_options()).unwrap();
        assert_eq!(checked.header(1).unwrap(), ["分项", "权重", "本期完成率"]);
        assert!(checked.header(2).is_none());
        assert_eq!(checked.photo_count(), 2);
        let draft = checked.render().unwrap();
        assert_eq!(
            draft.bytes,
            build("weekly", &files, &weekly_options()).unwrap().bytes
        );
        files[1].1.truncate(8);
        assert!(prepare("weekly", &files, &weekly_options()).is_err());

        let tables = [flow("10"), flow("3")];
        let checked = prepare("recon", &tables, &Default::default()).unwrap();
        assert_eq!(checked.header(2).unwrap()[4], "金额");
        assert_eq!(
            checked.render().unwrap().preview["net_difference_cents"],
            700
        );
        assert!(
            prepare(
                "minutes",
                &[file("损坏.docx", "broken")],
                &Default::default()
            )
            .is_err()
        );
    }

    #[test]
    fn recon_from_user_bytes_tracks_rows_cents_and_omits_unconfirmed_net() {
        let mut ledger = flow("10.99");
        ledger.0 = "自定义台账.csv".to_string();
        let mut files = [flow("13.04"), ledger];
        let opts = OfficeOptions::default();
        let draft = build("recon", &files, &opts).unwrap();
        assert!(draft.can_finalize);
        assert_eq!(draft.extension, "xlsx");
        assert_eq!(draft.preview["groups"][0]["store"], "康桥,新苑");
        assert_eq!(draft.preview["groups"][0]["doc_no"], "0001");
        assert_eq!(draft.preview["net_difference_cents"], 205);
        assert!(part(&draft.bytes, "xl/worksheets/sheet1.xml").contains("SUM(F2:F2)"));
        files[0]
            .1
            .extend_from_slice("\"康桥,新苑\",2026-04-23,0001,CNY,3.09\n".as_bytes());
        let review = build("recon", &files, &opts).unwrap();
        assert!(!review.can_finalize);
        assert_eq!(
            review.preview["groups"][0]["flow_rows"],
            serde_json::json!([2, 3])
        );
        assert!(review.preview["net_difference_cents"].is_null());
        let sheet = part(&review.bytes, "xl/worksheets/sheet1.xml");
        assert!(!sheet.contains("SUM("));
        assert!(sheet.contains("待复核"));
        assert!(!sheet.contains(r#"r="F3""#));
        assert!(!sheet.contains(r#"r="F2""#));
    }

    #[test]
    fn bad_money_or_ambiguous_header_never_becomes_an_approved_result() {
        for amount in ["", "1.345", "=10+5", "92233720368547758.07", "1."] {
            let err =
                build("recon", &[flow(amount), flow("-100")], &Default::default()).unwrap_err();
            assert!(
                err.contains("上周流水.csv") && err.contains("金额"),
                "{err}"
            );
        }
        let bad = file(
            "重复列.csv",
            "门店,日期,单据号,币种,金额,金额\n店,2026-04-22,1,CNY,10,101",
        );
        assert!(
            build("recon", &[bad, flow("1")], &Default::default())
                .unwrap_err()
                .contains("重复")
        );
    }

    #[test]
    fn weekly_uses_supplied_progress_photos_and_only_the_selected_page_note() {
        let mut files = weekly_files();
        let opts = weekly_options();
        let draft = build("weekly", &files, &opts).unwrap();
        assert_eq!(draft.extension, "pptx");
        assert_eq!(draft.preview["metrics"]["actual_pct"], 68);
        assert_eq!(draft.preview["metrics"]["vs_previous_pp"], 7);
        assert_eq!(draft.preview["metrics"]["vs_planned_pp"], -9);
        assert_eq!(draft.preview["pages"].as_array().unwrap().len(), 6);
        for n in 1..=6 {
            let notes = part(&draft.bytes, &format!("ppt/notesSlides/notesSlide{n}.xml"));
            assert_eq!(notes.contains("二层先行"), n == 2);
            if n == 2 {
                assert!(notes.contains("68%") && notes.contains("-9 个百分点"));
            }
        }
        assert!(draft.can_finalize);
        for page in 1..=6 {
            let xml = part(&draft.bytes, &format!("ppt/slides/slide{page}.xml"));
            assert_eq!(xml.contains("二层先行"), page == 2);
            assert_eq!(
                xml.matches("<p:pic>").count(),
                if page == 4 { 2 } else { 0 }
            );
        }
        assert_eq!(build("weekly", &files, &opts).unwrap().bytes, draft.bytes);
        let mut changed = opts.clone();
        changed.page_titles = vec!["".into(), "本周施工总览".into()];
        let edited = build("weekly", &files, &changed).unwrap();
        for page in 1..=6 {
            let path = format!("ppt/slides/slide{page}.xml");
            let xml = part(&edited.bytes, &path);
            assert_eq!(xml.contains("本周施工总览"), page == 2);
            if page != 2 {
                assert_eq!(xml, part(&draft.bytes, &path));
            }
        }
        assert!(!edited.preview.to_string().contains("水电.png"));
        files.pop();
        let missing = build("weekly", &files, &opts).unwrap();
        assert!(!missing.can_finalize);
        assert!(!missing.warnings.is_empty());
        assert_eq!(
            missing.preview["pages"][3]["photos"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        files.push(file("伪图.jpg", "broken"));
        assert!(build("weekly", &files, &opts).is_err());
    }

    #[test]
    fn minutes_use_only_supplied_text_and_do_not_fabricate_names_or_dates() {
        let src = file(
            "例会.md",
            "主体复核由小方负责，2027年1月3日前完成。\n清点木料。",
        );
        let opts = OfficeOptions {
            title: "一期协调会".into(),
            ..Default::default()
        };
        let draft = build("minutes", &[src], &opts).unwrap();
        assert_eq!(draft.extension, "docx");
        assert!(draft.can_finalize);
        assert_eq!(draft.preview["actions"][0]["owner"], "小方");
        assert_eq!(draft.preview["actions"][0]["due"], "2027-01-03");
        assert_eq!(draft.preview["actions"][1]["owner"], "待补");
        assert_eq!(draft.preview["actions"][1]["due"], "待补");
        let xml = part(&draft.bytes, "word/document.xml");
        assert!(xml.contains("一期协调会") && xml.contains("小方") && xml.contains("待补"));
        assert!(!xml.contains("云栖庭院"));
    }

    #[test]
    fn docx_extracts_visible_runs_and_escapes_xml() {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        z.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        z.write_all(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>复核 A &amp; B 由</w:t></w:r><w:r><w:t>小李负责</w:t></w:r></w:p><w:p><w:r><w:t>查缺</w:t></w:r></w:p></w:body></w:document>"#.as_bytes()).unwrap();
        let input = ("输入.docx".into(), z.finish().unwrap().into_inner());
        let draft = build("minutes", &[input], &Default::default()).unwrap();
        assert_eq!(draft.preview["actions"][0]["owner"], "小李");
        assert_eq!(draft.preview["actions"][0]["text"], "复核 A & B 由小李负责");
        assert_eq!(draft.preview["actions"][1]["text"], "查缺");
    }

    #[test]
    fn three_sheets_leave_missing_sides_blank_and_duplicate_group_uncalculated() {
        let files = [
            file("流水.csv", include_str!("../../../../samples/A_流水.csv")),
            file("台账.csv", include_str!("../../../../samples/A_台账.csv")),
        ];
        let draft = build("recon", &files, &Default::default()).unwrap();
        let book = part(&draft.bytes, "xl/workbook.xml");
        for name in ["汇总", "差异明细", "待复核"] {
            assert!(book.contains(name));
        }
        let details = part(&draft.bytes, "xl/worksheets/sheet1.xml");
        assert!(!details.contains(r#"r="E4""#));
        assert!(!details.contains(r#"r="D5""#));
        assert_eq!(draft.preview["net_difference_cents"], -8000);
    }

    #[test]
    fn minutes_distinguish_title_decision_and_actions() {
        let input = file(
            "记录.md",
            "# 工程例会\n## 决议\n- 采用方案甲。\n## 行动项\n- 核对尺寸，责任人：小米，截止：2026-12-30。",
        );
        let draft = build("minutes", &[input], &Default::default()).unwrap();
        assert_eq!(draft.preview["title"], "工程例会");
        assert_eq!(draft.preview["decisions"][0], "采用方案甲");
        assert_eq!(draft.preview["actions"].as_array().unwrap().len(), 1);
        assert_eq!(draft.preview["actions"][0]["owner"], "小米");
        assert_eq!(draft.preview["actions"][0]["due"], "2026-12-30");
        assert!(part(&draft.bytes, "word/document.xml").contains("采用方案甲"));
    }

    #[test]
    fn weighted_fraction_metadata_and_missing_context_are_not_guessed() {
        let mut files = weekly_files();
        files[0] = file(
            "明细.csv",
            "分项,权重,本期完成率,项目,周期,上期完成率,计划完成率,下周安排\n放样,25%,37%,甲,一周,20%,40%,签认放样\n复核,75%,38%,甲,一周,20%,40%,签认放样",
        );
        let draft = build("weekly", &files, &Default::default()).unwrap();
        assert_eq!(draft.preview["metrics"]["actual_pct"], 37.75);
        assert_eq!(draft.preview["metrics"]["vs_planned_pp"], -2.25);
        assert!(draft.can_finalize);
        let error = build("weekly", &weekly_files(), &Default::default()).unwrap_err();
        assert!(error.contains("上期") && error.contains("计划"), "{error}");
        let mut options = weekly_options();
        options.next_week.clear();
        let missing = build("weekly", &weekly_files(), &options).unwrap();
        assert!(!missing.can_finalize);
        assert!(missing.warnings.iter().any(|w| w.contains("下周安排")));
    }

    #[test]
    fn presentation_rejects_invalid_progress_and_repeated_fields() {
        for line in [
            "基础,80%,102%",
            "基础,80%,90%",
            "基础,100%,=SUM(20)",
            "基础,100%,-1%",
        ] {
            let input = file("进度.csv", &format!("分项,权重,本期完成率\n{line}"));
            assert!(build("weekly", &[input], &weekly_options()).is_err());
        }
        let input = file(
            "进度.csv",
            "分项,权重,本期完成率,本期完成率\n放样,100%,90%,30%",
        );
        assert!(
            build("weekly", &[input], &weekly_options())
                .unwrap_err()
                .contains("重复")
        );
    }

    fn alter(bytes: &[u8], target: &str, replace: (&str, &str)) -> Vec<u8> {
        let mut src = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..src.len() {
            let mut entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            out.start_file(&name, zip::write::SimpleFileOptions::default())
                .unwrap();
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).unwrap();
            if name == target {
                let xml = String::from_utf8(contents).unwrap();
                assert!(xml.contains(replace.0));
                contents = xml.replace(replace.0, replace.1).into_bytes();
            }
            out.write_all(&contents).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn reopened_workbook_rejects_actual_range_cache_value_and_source_tampering() {
        let flow =
            table::parse_csv("流水", include_str!("../../../../samples/A_流水.csv")).unwrap();
        let ledger =
            table::parse_csv("台账", include_str!("../../../../samples/A_台账.csv")).unwrap();
        let data = ooxml::build_recon_xlsx(&recon::reconcile(&flow, &ledger)).unwrap();
        for patch in [
            ("SUM(F2:F5)", "SUM(F2:F4)"),
            ("<v>-80.00</v>", "<v>0.00</v>"),
            ("<v>20.00</v>", "<v>20.01</v>"),
            ("<t>001</t>", "<t>1</t>"),
        ] {
            let wrong = alter(&data, "xl/worksheets/sheet1.xml", patch);
            assert!(
                recon::verify_xlsx(&wrong, &flow, &ledger).is_err(),
                "{patch:?}"
            );
        }
    }

    #[test]
    fn read_only_docx_rejects_fields_revisions_and_hidden_text() {
        let original = build(
            "minutes",
            &[file("note.txt", "复核材料")],
            &Default::default(),
        )
        .unwrap();
        for special in ["<w:fldChar/>", "<w:del/>", "<w:vanish/>", "<w:altChunk/>"] {
            let bad = alter(
                &original.bytes,
                "word/document.xml",
                ("<w:body>", &format!("<w:body>{special}")),
            );
            assert!(build("minutes", &[("会议.docx".into(), bad)], &Default::default()).is_err());
        }
    }

    #[test]
    fn real_jpeg_and_png_are_checked_and_private_metadata_is_removed() {
        use base64::Engine;
        // cjpeg 将本地生成的两个纯色像素编码成一张 2×1 图片，未使用业务照片。
        let jpg=base64::engine::general_purpose::STANDARD.decode("/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAQDAwMDAgQDAwMEBAQFBgoGBgUFBgwICQcKDgwPDg4MDQ0PERYTDxAVEQ0NExoTFRcYGRkZDxIbHRsYHRYYGRj/2wBDAQQEBAYFBgsGBgsYEA0QGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBj/wAARCAABAAIDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAj/xAAbEAEAAAcAAAAAAAAAAAAAAAAAAQMFBjZ0sv/EABUBAQEAAAAAAAAAAAAAAAAAAAUG/8QAGxEAAgEFAAAAAAAAAAAAAAAAAAECBDIzcbH/2gAMAwEAAhEDEQA/AJSuDLapuTe4gFJ3MiafFDS4f//Z").unwrap();
        let mut tagged = vec![0xff, 0xd8, 0xff, 0xe1, 0, 13];
        tagged.extend_from_slice(b"GPS=private");
        tagged.extend_from_slice(&jpg[2..]);
        let mut inputs = weekly_files();
        inputs[1] = ("私人位置.JPEG".into(), tagged);
        let draft = build("weekly", &inputs, &weekly_options()).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&draft.bytes)).unwrap();
        let mut image = Vec::new();
        archive
            .by_name("ppt/media/image1.jpg")
            .unwrap()
            .read_to_end(&mut image)
            .unwrap();
        assert!(image.starts_with(&[255, 216]) && image.ends_with(&[255, 217]));
        assert!(!image.windows(3).any(|v| v == b"GPS"));
        assert!(!part(&draft.bytes, "ppt/slides/slide4.xml").contains("私人位置"));
        inputs[2].1[49] ^= 1;
        assert!(build("weekly", &inputs, &weekly_options()).is_err());
    }

    #[test]
    fn invalid_characters_and_ambiguous_assignment_remain_unconfirmed() {
        let input = file(
            "会.txt",
            "本周核量，责任人：待定，截止：2026-02-29。\n由小红和小海负责清单，2026年1月1日或2026年1月3日提交。",
        );
        let draft = build("minutes", std::slice::from_ref(&input), &Default::default()).unwrap();
        for action in draft.preview["actions"].as_array().unwrap() {
            assert_eq!(action["owner"], "待补");
            assert_eq!(action["due"], "待补");
        }
        let opts = OfficeOptions {
            title: "不能进入 XML 的 \u{ffff}".into(),
            ..Default::default()
        };
        assert!(build("minutes", &[input], &opts).is_err());
    }

    #[test]
    fn each_rejected_business_sample_identifies_source_column_and_row() {
        for (name, content, field, row) in [
            (
                "E1.csv",
                include_str!("../../../../samples/E1_缺金额列.csv"),
                "金额",
                1,
            ),
            (
                "E2.csv",
                include_str!("../../../../samples/E2_混合币种.csv"),
                "币种",
                3,
            ),
            (
                "E3.csv",
                include_str!("../../../../samples/E3_空单据号.csv"),
                "单据号",
                2,
            ),
            (
                "E4.csv",
                include_str!("../../../../samples/E4_错误金额精度.csv"),
                "金额",
                2,
            ),
            (
                "E5.csv",
                include_str!("../../../../samples/E5_无效日期.csv"),
                "日期",
                2,
            ),
        ] {
            let error = build(
                "recon",
                &[file(name, content), flow("1")],
                &Default::default(),
            )
            .unwrap_err();
            assert!(
                error.contains(name)
                    && error.contains(field)
                    && error.contains(&format!("第 {row} 行")),
                "{error}"
            );
        }
    }

    #[test]
    fn sample_c_from_selected_files_verifies_every_slide_and_rejects_changed_metrics() {
        let mut files = weekly_files();
        files[0] = file(
            "进度表.csv",
            include_str!("../../../../samples/C_进度表.csv"),
        );
        let opts = OfficeOptions {
            project: "云栖庭院".into(),
            period: "2026 年第 52 周".into(),
            previous_pct: Some(60),
            planned_pct: Some(79),
            next_week: "推进装饰装修".into(),
            ..Default::default()
        };
        let draft = build("weekly", &files, &opts).unwrap();
        assert_eq!(draft.preview["metrics"]["actual_pct"], 74);
        let input = weekly::WeeklyInput {
            project: opts.project,
            period: opts.period,
            previous_pct: 60,
            planned_pct: 79,
            items: weekly::progress_sheet(
                "进度",
                &table::csv_rows("进度", include_str!("../../../../samples/C_进度表.csv")).unwrap(),
            )
            .unwrap()
            .items,
            photos: (1..=2)
                .map(|n| weekly::PhotoRef::Local {
                    name: format!("现场照片 {n}"),
                    exists: true,
                })
                .collect(),
            next_week: vec![opts.next_week],
        };
        let pages = weekly::build_report(&input).unwrap().pages;
        let bad = alter(&draft.bytes, "ppt/slides/slide2.xml", ("74%", "79%"));
        assert!(
            ooxml::verify_pptx(&bad, &pages, &files[1..])
                .unwrap_err()
                .contains("第 2 页")
        );
    }

    #[test]
    fn no_implicit_files_or_unrequested_paths() {
        for kind in ["weekly", "recon", "minutes", "other"] {
            assert!(build(kind, &[], &Default::default()).is_err());
        }
        for name in [
            "../x.txt",
            "C:\\会议.txt",
            "https://ex/meeting.txt",
            "note.exe",
        ] {
            assert!(build("minutes", &[file(name, "草稿")], &Default::default()).is_err());
        }
    }
}
