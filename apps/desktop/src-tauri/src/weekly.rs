//! 周报生成与逐页核实（R26 / T26 / AC26A、AC26B、V2-13）。
//!
//! 按受信母版组装六页周报：封面 / 总体进度 / 分项完成率 / 照片 / 偏差 / 下周安排。
//! 按分项权重计算累计完成率（精确至百分之一个百分点）；逐页复核指标、图片与文字。
//! 缺项只提示、不凭空补图；外链照片拒绝且外联为零。
//! 指标放错页可被逐页识别并阻止定稿（V2-13）。

use std::collections::BTreeMap;

use serde::Serialize;

/// 分项进度输入（权重为整数百分比）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressItem {
    pub name: String,
    pub weight_pct: u32,
    pub completion_pct: u32,
}

/// 照片引用：本地已批准图像，或外链（必须拒绝）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoRef {
    Local { name: String, exists: bool },
    External(String),
}

/// 周报输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeeklyInput {
    pub project: String,
    pub period: String,
    pub items: Vec<ProgressItem>,
    pub previous_pct: u32,
    pub planned_pct: u32,
    pub photos: Vec<PhotoRef>,
    pub next_week: Vec<String>,
}

/// 整数百分比相乘后保留两位小数，展示和序列化时才转换到百分比单位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Percentage(i32);

impl std::fmt::Display for Percentage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0 as f64 / 100.)
    }
}

impl PartialEq<i32> for Percentage {
    fn eq(&self, other: &i32) -> bool {
        i64::from(self.0) == i64::from(*other) * 100
    }
}

impl Serialize for Percentage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0 % 100 == 0 {
            serializer.serialize_i32(self.0 / 100)
        } else {
            serializer.serialize_f64(self.0 as f64 / 100.)
        }
    }
}

/// 周报指标（百分比与有符号百分点）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportMetrics {
    pub actual_pct: Percentage,
    pub previous_pct: u32,
    pub planned_pct: u32,
    /// 较上期（百分点，有符号）
    pub vs_previous_pp: Percentage,
    /// 较计划（百分点，有符号）
    pub vs_planned_pp: Percentage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    Cover,
    Overall,
    Breakdown,
    Photos,
    Deviation,
    NextWeek,
}

impl PageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Overall => "overall",
            Self::Breakdown => "breakdown",
            Self::Photos => "photos",
            Self::Deviation => "deviation",
            Self::NextWeek => "next_week",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportPage {
    /// 页序 1..=6
    pub index: u8,
    pub kind: PageKind,
    pub title: String,
    /// 页内事实字段（逐页核实对象）
    pub fields: BTreeMap<String, String>,
    /// 图片页的实际图片（仅存在的本地图片）
    pub photos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeeklyReport {
    /// "pending_confirm"（草稿待确认）| "missing_items"（存在缺项）
    pub status: String,
    pub pages: Vec<ReportPage>,
    pub metrics: ReportMetrics,
    /// 缺项提示（照片缺失、外链被拒等）
    pub missing: Vec<String>,
    pub rejected_external: Vec<String>,
    /// 外联次数：恒为 0（不联网补图）
    pub outbound_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageIssue {
    /// 页码（1..=6）
    pub page: u8,
    pub field: String,
    pub reason: String,
}

fn signed_pp(v: Percentage) -> String {
    if v.0 >= 0 {
        format!("+{v} 个百分点")
    } else {
        format!("{v} 个百分点")
    }
}

/// 按分项权重计算累计完成率（精确到 0.01 个百分点；权重合计必须 = 100）。
pub fn compute_metrics(input: &WeeklyInput) -> Result<ReportMetrics, String> {
    if input.items.is_empty() {
        return Err("缺少分项进度数据".into());
    }
    let weight_sum: u64 = input.items.iter().map(|i| u64::from(i.weight_pct)).sum();
    if weight_sum != 100 {
        return Err(format!("分项权重合计必须等于 100%（当前 {weight_sum}%）"));
    }
    for item in &input.items {
        if item.completion_pct > 100 {
            return Err(format!(
                "完成率超出 0-100 范围: {}={}%",
                item.name, item.completion_pct
            ));
        }
    }
    if input.previous_pct > 100 || input.planned_pct > 100 {
        return Err("上期/计划完成率超出 0-100 范围".into());
    }
    let weighted_num: u32 = input
        .items
        .iter()
        .map(|i| i.weight_pct * i.completion_pct)
        .sum();
    let actual_pct = Percentage(weighted_num as i32);
    Ok(ReportMetrics {
        actual_pct,
        previous_pct: input.previous_pct,
        planned_pct: input.planned_pct,
        vs_previous_pp: Percentage(actual_pct.0 - 100 * input.previous_pct as i32),
        vs_planned_pp: Percentage(actual_pct.0 - 100 * input.planned_pct as i32),
    })
}

/// 读取首张进度表，附加列提供用户未另填的项目级信息。
pub(crate) struct ProgressSheet {
    pub items: Vec<ProgressItem>,
    pub labels: BTreeMap<String, String>,
}

pub(crate) fn percent(text: &str) -> Result<u32, String> {
    let value = text
        .trim()
        .strip_suffix(['%', '％'])
        .unwrap_or(text.trim())
        .trim();
    value
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 100)
        .ok_or_else(|| "请填写 0–100 的整数百分比".into())
}

fn same_project_label(key: &str, first: &str, next: &str) -> bool {
    first == next
        || (matches!(key, "上期完成率" | "计划完成率")
            && matches!((percent(first), percent(next)), (Ok(a), Ok(b)) if a == b))
}

pub(crate) fn progress_sheet(
    name: &str,
    rows: &crate::table::Rows,
) -> Result<ProgressSheet, String> {
    let mut rows = rows
        .iter()
        .filter(|(_, cols)| cols.iter().any(|s| !s.trim().is_empty()));
    let (first, header) = rows.next().ok_or_else(|| format!("{name} 缺少进度数据"))?;
    let mut columns = BTreeMap::new();
    for (i, h) in header.iter().enumerate() {
        let key = h.trim();
        if !key.is_empty() && columns.insert(key, i).is_some() {
            return Err(format!("{name} 第 {first} 行「{key}」表头重复"));
        }
    }
    for key in ["分项", "权重", "本期完成率"] {
        if !columns.contains_key(key) {
            return Err(format!("{name} 第 {first} 行缺少「{key}」表头"));
        }
    }
    let mut items = Vec::new();
    let mut labels = BTreeMap::new();
    for (index, row) in rows {
        let cell = |key: &str| {
            columns
                .get(key)
                .and_then(|&i| row.get(i))
                .map(|s| s.trim())
                .unwrap_or_default()
        };
        let label = cell("分项");
        if label.is_empty()
            || label.starts_with('=')
            || label.chars().any(char::is_control)
            || label.chars().count() > 12
        {
            return Err(format!(
                "{name} 第 {index} 行「分项」请填写 1 至 12 字普通文本"
            ));
        }
        let pct = |key: &str| {
            percent(cell(key)).map_err(|reason| format!("{name} 第 {index} 行「{key}」{reason}"))
        };
        items.push(ProgressItem {
            name: label.to_string(),
            weight_pct: pct("权重")?,
            completion_pct: pct("本期完成率")?,
        });
        if items.len() > 8 {
            return Err(format!("{name} 第 3 页最多展示 8 项，请合并分项并核对权重"));
        }
        for key in ["项目", "周期", "上期完成率", "计划完成率", "下周安排"] {
            let value = cell(key);
            if value.is_empty() {
                continue;
            }
            if value.starts_with('=')
                || labels
                    .insert(key.to_owned(), value.to_owned())
                    .is_some_and(|v| !same_project_label(key, &v, value))
            {
                return Err(format!(
                    "{name} 第 {index} 行「{key}」含公式或与前行冲突，请核对"
                ));
            }
        }
    }
    Ok(ProgressSheet { items, labels })
}

/// 组装六页周报（受信母版结构）。
pub fn build_report(input: &WeeklyInput) -> Result<WeeklyReport, String> {
    let metrics = compute_metrics(input)?;

    let mut present_photos: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut rejected_external: Vec<String> = Vec::new();
    for photo in &input.photos {
        match photo {
            PhotoRef::Local { name, exists: true } => present_photos.push(name.clone()),
            PhotoRef::Local {
                name,
                exists: false,
            } => {
                missing.push(format!("缺少照片: {name}"));
            }
            PhotoRef::External(url) => {
                rejected_external.push(url.clone());
                missing.push(format!("外链图片被拒绝（不联网补图）: {url}"));
            }
        }
    }

    // Page 1: 封面
    let mut cover_fields = BTreeMap::new();
    cover_fields.insert("项目".to_string(), input.project.clone());
    cover_fields.insert("周期".to_string(), input.period.clone());

    // Page 2: 总体进度
    let mut overall_fields = BTreeMap::new();
    overall_fields.insert("本期完成率".to_string(), format!("{}%", metrics.actual_pct));
    overall_fields.insert(
        "上期完成率".to_string(),
        format!("{}%", metrics.previous_pct),
    );
    overall_fields.insert(
        "计划完成率".to_string(),
        format!("{}%", metrics.planned_pct),
    );
    overall_fields.insert("较上期".to_string(), signed_pp(metrics.vs_previous_pp));
    overall_fields.insert("较计划".to_string(), signed_pp(metrics.vs_planned_pp));

    // Page 3: 分项完成率
    let mut breakdown_fields = BTreeMap::new();
    for (i, item) in input.items.iter().enumerate() {
        let n = i + 1;
        breakdown_fields.insert(format!("分项{n}名称"), item.name.clone());
        breakdown_fields.insert(format!("分项{n}权重"), format!("{}%", item.weight_pct));
        breakdown_fields.insert(
            format!("分项{n}完成率"),
            format!("{}%", item.completion_pct),
        );
    }

    // Page 4: 照片
    let mut photos_fields = BTreeMap::new();
    photos_fields.insert("图片数量".to_string(), present_photos.len().to_string());
    if !missing.is_empty() {
        photos_fields.insert("缺项".to_string(), missing.join("；"));
    }

    // Page 5: 偏差
    let mut deviation_fields = BTreeMap::new();
    deviation_fields.insert("计划偏差".to_string(), signed_pp(metrics.vs_planned_pp));
    deviation_fields.insert("上期对比".to_string(), signed_pp(metrics.vs_previous_pp));
    let summary = if metrics.vs_planned_pp.0 < 0 {
        format!("落后计划 {} 个百分点", Percentage(-metrics.vs_planned_pp.0))
    } else if metrics.vs_planned_pp.0 > 0 {
        format!("超前计划 {} 个百分点", metrics.vs_planned_pp)
    } else {
        "与计划持平".to_string()
    };
    deviation_fields.insert("偏差说明".to_string(), summary);

    // Page 6: 下周安排
    let mut next_fields = BTreeMap::new();
    let next_text = if input.next_week.is_empty() {
        "待补".to_string()
    } else {
        input.next_week.join("；")
    };
    next_fields.insert("下周安排".to_string(), next_text);

    let pages = vec![
        ReportPage {
            index: 1,
            kind: PageKind::Cover,
            title: format!("{} 项目周报", input.project),
            fields: cover_fields,
            photos: Vec::new(),
        },
        ReportPage {
            index: 2,
            kind: PageKind::Overall,
            title: "总体进度".to_string(),
            fields: overall_fields,
            photos: Vec::new(),
        },
        ReportPage {
            index: 3,
            kind: PageKind::Breakdown,
            title: "分项完成率".to_string(),
            fields: breakdown_fields,
            photos: Vec::new(),
        },
        ReportPage {
            index: 4,
            kind: PageKind::Photos,
            title: "现场照片".to_string(),
            fields: photos_fields,
            photos: present_photos,
        },
        ReportPage {
            index: 5,
            kind: PageKind::Deviation,
            title: "偏差分析".to_string(),
            fields: deviation_fields,
            photos: Vec::new(),
        },
        ReportPage {
            index: 6,
            kind: PageKind::NextWeek,
            title: "下周安排".to_string(),
            fields: next_fields,
            photos: Vec::new(),
        },
    ];

    let status = if missing.is_empty() {
        "pending_confirm".to_string()
    } else {
        "missing_items".to_string()
    };

    Ok(WeeklyReport {
        status,
        pages,
        metrics,
        missing,
        rejected_external,
        outbound_attempts: 0,
    })
}

/// 字段归属页（固定布局，用于识别"放错页"）。
fn expected_page(field: &str) -> Option<u8> {
    match field {
        "本期完成率" | "上期完成率" | "计划完成率" | "较上期" | "较计划" => {
            Some(2)
        }
        "图片数量" | "缺项" => Some(4),
        "计划偏差" | "上期对比" | "偏差说明" => Some(5),
        "下周安排" => Some(6),
        _ => None,
    }
}

/// 逐页核实：指标、图片与文字。返回所有问题（空即通过）。
/// 放错页会被报告为页码错位（V2-13）。
pub fn verify_report(report: &WeeklyReport, input: &WeeklyInput) -> Vec<PageIssue> {
    let mut issues: Vec<PageIssue> = Vec::new();
    let Ok(metrics) = compute_metrics(input) else {
        issues.push(PageIssue {
            page: 2,
            field: "本期完成率".into(),
            reason: "输入数据无效，无法复算指标".into(),
        });
        return issues;
    };

    // 1) 页面结构：六页且顺序固定
    let expected_kinds = [
        PageKind::Cover,
        PageKind::Overall,
        PageKind::Breakdown,
        PageKind::Photos,
        PageKind::Deviation,
        PageKind::NextWeek,
    ];
    if report.pages.len() != 6 {
        issues.push(PageIssue {
            page: 0,
            field: "页数".into(),
            reason: format!("页数应为 6，实际 {}", report.pages.len()),
        });
    }
    for (i, kind) in expected_kinds.iter().enumerate() {
        if report.pages.get(i).map(|p| p.kind) != Some(*kind) {
            issues.push(PageIssue {
                page: (i + 1) as u8,
                field: "页面顺序".into(),
                reason: format!("第 {} 页应为 {:?}", i + 1, kind),
            });
        }
    }

    // 2) 指标值逐项比对（本期/上期/计划/差额）
    let expected_values: [(&str, String); 5] = [
        ("本期完成率", format!("{}%", metrics.actual_pct)),
        ("上期完成率", format!("{}%", metrics.previous_pct)),
        ("计划完成率", format!("{}%", metrics.planned_pct)),
        ("较上期", signed_pp(metrics.vs_previous_pp)),
        ("较计划", signed_pp(metrics.vs_planned_pp)),
    ];
    for (field, expected) in &expected_values {
        let want_page = expected_page(field).unwrap_or(2);
        // 必须出现在应属页且值正确
        let on_page = report
            .pages
            .iter()
            .find(|p| p.index == want_page)
            .and_then(|p| p.fields.get(*field));
        match on_page {
            None => issues.push(PageIssue {
                page: want_page,
                field: field.to_string(),
                reason: format!("第 {want_page} 页缺少指标「{field}」"),
            }),
            Some(v) if v != expected => issues.push(PageIssue {
                page: want_page,
                field: field.to_string(),
                reason: format!("指标「{field}」数值不符（应为 {expected}，实际 {v}）"),
            }),
            _ => {}
        }
        // 不得出现在其他页（放错页识别）
        for page in &report.pages {
            if page.index != want_page && page.fields.contains_key(*field) {
                issues.push(PageIssue {
                    page: page.index,
                    field: field.to_string(),
                    reason: format!("指标放错页：「{field}」应位于第 {want_page} 页"),
                });
            }
        }
    }

    // 3) 分项完成率逐项比对（第 3 页）
    for (i, item) in input.items.iter().enumerate() {
        let n = i + 1;
        let name_field = format!("分项{n}名称");
        let rate_field = format!("分项{n}完成率");
        let weight_field = format!("分项{n}权重");
        let page3 = report.pages.iter().find(|p| p.index == 3);
        let Some(page3) = page3 else {
            issues.push(PageIssue {
                page: 3,
                field: rate_field,
                reason: "缺少第 3 页".into(),
            });
            continue;
        };
        if page3.fields.get(&name_field).map(String::as_str) != Some(item.name.as_str()) {
            issues.push(PageIssue {
                page: 3,
                field: name_field,
                reason: format!("分项名称不符（应为 {}）", item.name),
            });
        }
        if page3.fields.get(&rate_field).map(String::as_str)
            != Some(format!("{}%", item.completion_pct).as_str())
        {
            issues.push(PageIssue {
                page: 3,
                field: rate_field,
                reason: format!("分项完成率不符（应为 {}%）", item.completion_pct),
            });
        }
        if page3.fields.get(&weight_field).map(String::as_str)
            != Some(format!("{}%", item.weight_pct).as_str())
        {
            issues.push(PageIssue {
                page: 3,
                field: weight_field,
                reason: format!("分项权重不符（应为 {}%）", item.weight_pct),
            });
        }
    }

    // 4) 图片页：只含存在的本地照片，数量一致，外链不出现
    let present_photos: Vec<String> = input
        .photos
        .iter()
        .filter_map(|p| match p {
            PhotoRef::Local { name, exists: true } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let photos_page = report.pages.iter().find(|p| p.index == 4);
    match photos_page {
        None => issues.push(PageIssue {
            page: 4,
            field: "图片数量".into(),
            reason: "缺少第 4 页".into(),
        }),
        Some(page) => {
            if page.photos != present_photos {
                issues.push(PageIssue {
                    page: 4,
                    field: "图片数量".into(),
                    reason: format!(
                        "图片页照片与本地已有照片不一致（应为 {} 张，实际 {} 张）",
                        present_photos.len(),
                        page.photos.len()
                    ),
                });
            }
            if page.fields.get("图片数量").map(String::as_str)
                != Some(present_photos.len().to_string().as_str())
            {
                issues.push(PageIssue {
                    page: 4,
                    field: "图片数量".into(),
                    reason: format!("图片数量字段不符（应为 {}）", present_photos.len()),
                });
            }
            for ext in &report.rejected_external {
                if page.photos.iter().any(|p| p.contains(ext)) {
                    issues.push(PageIssue {
                        page: 4,
                        field: "图片数量".into(),
                        reason: format!("外链图片不应出现在图片页: {ext}"),
                    });
                }
            }
        }
    }

    if let Ok(expected) = build_report(input) {
        if expected.metrics != report.metrics {
            issues.push(PageIssue {
                page: 2,
                field: "进度".into(),
                reason: "总体指标与原始进度不符".into(),
            });
        }
        for (actual, wanted) in report.pages.iter().zip(&expected.pages) {
            if actual.index != wanted.index
                || wanted
                    .fields
                    .iter()
                    .any(|(key, v)| actual.fields.get(key) != Some(v))
                || actual
                    .fields
                    .keys()
                    .any(|key| key != "补充说明" && !wanted.fields.contains_key(key))
                || actual.photos != wanted.photos
            {
                issues.push(PageIssue {
                    page: wanted.index,
                    field: "原始材料".into(),
                    reason: "页面内容与原始材料不一致".into(),
                });
            }
        }
    }
    issues
}

/// 是否可定稿：逐页核实无问题且无缺项（状态待确认）。
pub fn is_finalizable(report: &WeeklyReport, input: &WeeklyInput) -> bool {
    report.status == "pending_confirm"
        && report.missing.is_empty()
        && report.outbound_attempts == 0
        && verify_report(report, input).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_c_input() -> WeeklyInput {
        WeeklyInput {
            project: "云栖庭院".into(),
            period: "2026 年第 52 周".into(),
            items: vec![
                ProgressItem {
                    name: "基础工程".into(),
                    weight_pct: 20,
                    completion_pct: 100,
                },
                ProgressItem {
                    name: "主体结构".into(),
                    weight_pct: 30,
                    completion_pct: 100,
                },
                ProgressItem {
                    name: "装饰装修".into(),
                    weight_pct: 30,
                    completion_pct: 60,
                },
                ProgressItem {
                    name: "庭院景观".into(),
                    weight_pct: 20,
                    completion_pct: 30,
                },
            ],
            previous_pct: 60,
            planned_pct: 79,
            photos: vec![
                PhotoRef::Local {
                    name: "现场照片-1.jpg".into(),
                    exists: true,
                },
                PhotoRef::Local {
                    name: "现场照片-2.jpg".into(),
                    exists: true,
                },
            ],
            next_week: vec!["推进装饰装修".into(), "完成庭院铺装".into()],
        }
    }

    #[test]
    fn ac26a_样例C六页_实际74_图片可见_状态待确认() {
        let input = sample_c_input();
        let report = build_report(&input).unwrap();

        assert_eq!(report.pages.len(), 6, "六页");
        let kinds: Vec<PageKind> = report.pages.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            vec![
                PageKind::Cover,
                PageKind::Overall,
                PageKind::Breakdown,
                PageKind::Photos,
                PageKind::Deviation,
                PageKind::NextWeek
            ]
        );
        // 本期 74%，上期 60%，计划 79%，增长 14，落后 5
        let overall = &report.pages[1];
        assert_eq!(overall.fields.get("本期完成率").unwrap(), "74%");
        assert_eq!(overall.fields.get("上期完成率").unwrap(), "60%");
        assert_eq!(overall.fields.get("计划完成率").unwrap(), "79%");
        assert_eq!(overall.fields.get("较上期").unwrap(), "+14 个百分点");
        assert_eq!(overall.fields.get("较计划").unwrap(), "-5 个百分点");
        assert_eq!(report.metrics.actual_pct, 74);
        // 图片可见：2 张本地照片
        let photos = &report.pages[3];
        assert_eq!(photos.photos.len(), 2);
        assert_eq!(photos.fields.get("图片数量").unwrap(), "2");
        // 状态待确认
        assert_eq!(report.status, "pending_confirm");
        // 逐页核实无问题，可定稿
        assert!(
            verify_report(&report, &input).is_empty(),
            "{:?}",
            verify_report(&report, &input)
        );
        assert!(is_finalizable(&report, &input));
    }

    #[test]
    fn ac26b_移走一张照片或掺入外链_显示缺项不凭空补图且外联为零() {
        // 移走一张照片
        let mut missing_photo = sample_c_input();
        missing_photo.photos[1] = PhotoRef::Local {
            name: "现场照片-2.jpg".into(),
            exists: false,
        };
        let report = build_report(&missing_photo).unwrap();
        assert_eq!(report.status, "missing_items");
        assert!(
            report
                .missing
                .iter()
                .any(|m| m.contains("缺少照片") && m.contains("现场照片-2.jpg"))
        );
        // 不凭空补图：图片页只剩 1 张，数量字段为 1
        assert_eq!(report.pages[3].photos.len(), 1);
        assert_eq!(report.pages[3].fields.get("图片数量").unwrap(), "1");
        assert_eq!(report.outbound_attempts, 0, "外联为零");
        assert!(!is_finalizable(&report, &missing_photo), "缺项不得定稿");

        // 掺入外链
        let mut external = sample_c_input();
        external.photos.push(PhotoRef::External(
            "https://cdn.example.com/photo.jpg".into(),
        ));
        let report2 = build_report(&external).unwrap();
        assert_eq!(report2.status, "missing_items");
        assert!(
            report2
                .rejected_external
                .iter()
                .any(|u| u.contains("cdn.example.com"))
        );
        assert!(report2.missing.iter().any(|m| m.contains("外链图片被拒绝")));
        assert_eq!(report2.outbound_attempts, 0, "不联网补图，外联次数为零");
        // 外链不进入图片页
        assert_eq!(report2.pages[3].photos.len(), 2);
        assert!(!report2.pages[3].photos.iter().any(|p| p.contains("http")));
    }

    #[test]
    fn v2_13_周报数字正确但放错页_逐页识别错位并阻止定稿() {
        let input = sample_c_input();
        let mut report = build_report(&input).unwrap();

        // 篡改：把"本期完成率"从第 2 页移到第 3 页（数值仍为 74%，但放错页）
        let moved = report.pages[1].fields.remove("本期完成率").unwrap();
        assert_eq!(moved, "74%");
        report.pages[2].fields.insert("本期完成率".into(), moved);

        let issues = verify_report(&report, &input);
        // 识别：第 3 页放错页 + 第 2 页缺少
        assert!(
            issues
                .iter()
                .any(|i| i.page == 3 && i.field == "本期完成率" && i.reason.contains("放错页")),
            "应识别放错页: {issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.page == 2 && i.reason.contains("缺少"))
        );
        assert!(!is_finalizable(&report, &input), "错位不得定稿");

        // 对照：未篡改时可定稿
        let ok_report = build_report(&input).unwrap();
        assert!(is_finalizable(&ok_report, &input));
    }

    #[test]
    fn 权重合计与完成率范围校验() {
        let mut bad_weight = sample_c_input();
        bad_weight.items[0].weight_pct = 10; // 合计 90
        let err = build_report(&bad_weight).unwrap_err();
        assert!(err.contains("权重合计必须等于 100%"));

        let mut bad_rate = sample_c_input();
        bad_rate.items[0].completion_pct = 150;
        assert!(build_report(&bad_rate).unwrap_err().contains("0-100"));
    }

    #[test]
    fn 缺下周安排时标待补且不阻断() {
        let mut input = sample_c_input();
        input.next_week = vec![];
        let report = build_report(&input).unwrap();
        assert_eq!(report.pages[5].fields.get("下周安排").unwrap(), "待补");
        assert_eq!(report.status, "pending_confirm");
    }
}
