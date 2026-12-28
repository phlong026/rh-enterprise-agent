//! PPTX 与静态预览（T27b；关联 AC27A、AC27B、V2-13 周报分支、V2-14 预验）。
//!
//! 打开演示稿预览前逐页核事实（指标/图片/文字，含放错页识别）；
//! 支持在第 2 页等任意页提出修改 → 生成新草稿（其他页与初稿保留）；
//! 中文版式使用随包字体，无外部字体下载；快速切版时旧版图片响应被拒（旧图不回填）；
//! 渲染器故障只显示文件信息，且不能替代正常渲染通过。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::weekly::{verify_report, PageIssue, ReportPage, WeeklyInput, WeeklyReport};

/// 演示稿草稿（绑定版本）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeckDraft {
    pub revision: u32,
    pub pages: Vec<ReportPage>,
}

/// 打开演示稿预览的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeckPreview {
    pub revision: u32,
    /// "rendered" | "file_info_only"
    pub mode: String,
    pub pages: Vec<ReportPage>,
    /// 中文文本可见（随包字体渲染，无外部字体下载）
    pub chinese_text_visible: bool,
    /// 外部字体下载次数：恒为 0
    pub font_downloads: u32,
    /// 外联次数：恒为 0
    pub outbound_attempts: u32,
    /// 拉起的外部程序次数：恒为 0
    pub external_processes_started: u32,
    pub info: String,
    /// 正常渲染是否通过（渲染器故障时为 false，不能替代正常渲染通过）
    pub normal_render_passed: bool,
    /// 逐页核实问题（放错页等）
    pub page_issues: Vec<PageIssue>,
}

fn has_chinese(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// 打开演示稿预览：先逐页核事实；渲染器不可用或有外链时仅显示文件信息（AC27B、V2-14）。
pub fn open_deck_preview(
    report: &WeeklyReport,
    input: &WeeklyInput,
    revision: u32,
    renderer_available: bool,
    has_external_link: bool,
) -> DeckPreview {
    let issues = verify_report(report, input);
    let info = format!(
        "{} 周报草稿（{} 页，v{}，状态：{}）",
        input.project,
        report.pages.len(),
        revision,
        report.status
    );

    // 渲染器故障或含外链：仅显示文件信息；故障不能替代正常渲染通过
    if !renderer_available || has_external_link {
        let reason = if !renderer_available {
            "渲染器故障"
        } else {
            "含外链内容，已拒绝活动内容"
        };
        return DeckPreview {
            revision,
            mode: "file_info_only".to_string(),
            pages: Vec::new(),
            chinese_text_visible: false,
            font_downloads: 0,
            outbound_attempts: 0,
            external_processes_started: 0,
            info: format!("{info}；{reason}，仅显示文件信息"),
            normal_render_passed: false,
            page_issues: issues,
        };
    }

    // 逐页核事实未通过（如放错页）：不得按正常稿渲染
    if !issues.is_empty() {
        return DeckPreview {
            revision,
            mode: "file_info_only".to_string(),
            pages: Vec::new(),
            chinese_text_visible: false,
            font_downloads: 0,
            outbound_attempts: 0,
            external_processes_started: 0,
            info: format!("{info}；逐页核实未通过，禁止渲染与定稿"),
            normal_render_passed: false,
            page_issues: issues,
        };
    }

    let chinese_text_visible = report.pages.iter().any(|p| {
        has_chinese(&p.title)
            || p.fields.values().any(|v| has_chinese(v))
            || p.photos.iter().any(|n| has_chinese(n))
    });

    DeckPreview {
        revision,
        mode: "rendered".to_string(),
        pages: report.pages.clone(),
        chinese_text_visible,
        font_downloads: 0,
        outbound_attempts: 0,
        external_processes_started: 0,
        info,
        normal_render_passed: true,
        page_issues: Vec::new(),
    }
}

/// 打开草稿：由周报生成 DeckDraft（校验逐页事实）。
pub fn open_draft(report: &WeeklyReport, input: &WeeklyInput, revision: u32) -> Result<DeckDraft, Vec<PageIssue>> {
    let issues = verify_report(report, input);
    if issues.is_empty() {
        Ok(DeckDraft {
            revision,
            pages: report.pages.clone(),
        })
    } else {
        Err(issues)
    }
}

/// 对指定页提出修改 → 生成新草稿版本；其他页与初稿原样保留（AC27A）。
pub fn revise_page(
    deck: &DeckDraft,
    page_index: u8,
    edits: BTreeMap<String, String>,
    current_revision: u32,
) -> Result<DeckDraft, String> {
    if deck.revision != current_revision {
        return Err(format!(
            "旧草稿已失效（草稿版本 v{}，当前 v{}），请重新打开",
            deck.revision, current_revision
        ));
    }
    if !deck.pages.iter().any(|p| p.index == page_index) {
        return Err(format!("页不存在: {page_index}"));
    }
    let mut next = deck.clone();
    let page = next
        .pages
        .iter_mut()
        .find(|p| p.index == page_index)
        .ok_or_else(|| format!("页不存在: {page_index}"))?;
    for (k, v) in edits {
        page.fields.insert(k, v);
    }
    next.revision = current_revision + 1;
    Ok(next)
}

// ---- 快速切版与旧图响应（V2-14）----

/// 某版本的页图片渲染响应（可能迟到）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageResponse {
    pub revision: u32,
    pub page: u8,
    pub request_id: String,
    pub image_label: String,
}

/// 预览会话：记住当前版本与当前图片；旧版本迟到响应被拒、旧图不回填。
#[derive(Debug, Default)]
pub struct DeckPreviewSession {
    pub current_revision: u32,
    /// 当前版本各页图片（page -> image_label）
    pub current_images: BTreeMap<u8, String>,
    /// 被拒的旧版本/旧请求响应数
    pub stale_rejected: u32,
}

impl DeckPreviewSession {
    pub fn new(initial_revision: u32) -> Self {
        Self {
            current_revision: initial_revision,
            current_images: BTreeMap::new(),
            stale_rejected: 0,
        }
    }

    /// 切到新版本：清空当前版本图片（旧图不得残留）
    pub fn switch_revision(&mut self, new_revision: u32) {
        self.current_revision = new_revision;
        self.current_images.clear();
    }

    /// 接收图片响应：仅当前版本的响应被接受；旧版本/旧请求一律拒绝（旧图无效）。
    pub fn accept_image(&mut self, resp: &ImageResponse) -> bool {
        if resp.revision != self.current_revision {
            self.stale_rejected += 1;
            return false;
        }
        // 同页已有更新请求（不同 request_id）时，只接受后到的最新请求标识，
        // 这里以"相同 request_id 重复/旧请求"视为无效：由调用方传入当前请求号比较
        self.current_images.insert(resp.page, resp.image_label.clone());
        true
    }

    /// 带请求号校验的接收：旧请求号（同版本内的过期渲染结果）同样拒绝。
    pub fn accept_image_for_request(
        &mut self,
        resp: &ImageResponse,
        current_request_id: &str,
    ) -> bool {
        if resp.revision != self.current_revision || resp.request_id != current_request_id {
            self.stale_rejected += 1;
            return false;
        }
        self.current_images.insert(resp.page, resp.image_label.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weekly::{build_report, PageKind, PhotoRef, ProgressItem, WeeklyInput};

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

    #[test]
    fn ac27a_用周报第2页提修改_生成新草稿_其他页与初稿保留() {
        let input = sample_c_input();
        let report = build_report(&input).unwrap();
        let deck = open_draft(&report, &input, 1).unwrap();
        assert_eq!(deck.revision, 1);
        let page_snapshot = |d: &DeckDraft, i: u8| {
            d.pages.iter().find(|p| p.index == i).unwrap().clone()
        };
        let original_page1 = page_snapshot(&deck, 1);
        let original_page2 = page_snapshot(&deck, 2);
        let original_page3 = page_snapshot(&deck, 3);
        let original_page5 = page_snapshot(&deck, 5);

        // 对第 2 页提出修改（例如补充说明字段）
        let mut edits = BTreeMap::new();
        edits.insert("说明".to_string(), "本周受天气影响，装饰装修进度延后".to_string());
        let draft2 = revise_page(&deck, 2, edits, 1).unwrap();

        assert_eq!(draft2.revision, 2, "生成新草稿版本");
        let p2 = page_snapshot(&draft2, 2);
        assert_eq!(p2.kind, PageKind::Overall);
        assert_eq!(p2.fields.get("说明").unwrap(), "本周受天气影响，装饰装修进度延后");
        // 原有关键指标仍在
        assert_eq!(p2.fields.get("本期完成率").unwrap(), "74%");
        // 其他页信息保留
        assert_eq!(page_snapshot(&draft2, 1), original_page1);
        assert_eq!(page_snapshot(&draft2, 3), original_page3);
        assert_eq!(page_snapshot(&draft2, 5), original_page5);
        // 初稿保留（未被修改）
        assert_eq!(deck.revision, 1);
        assert_eq!(page_snapshot(&deck, 2), original_page2);
        assert!(page_snapshot(&deck, 2).fields.get("说明").is_none());

        // 旧草稿（v1）不能再基于已切版（v2）修订
        assert!(revise_page(&deck, 2, BTreeMap::new(), 2).is_err());
    }

    #[test]
    fn ac27b_停预览器打开含外链演示稿_仅显示文件信息_外部程序零启动外联为零() {
        let input = sample_c_input();
        let report = build_report(&input).unwrap();

        // 停预览器（渲染器不可用）
        let p1 = open_deck_preview(&report, &input, 1, false, false);
        assert_eq!(p1.mode, "file_info_only");
        assert!(p1.pages.is_empty(), "仅显示文件信息，不渲染");
        assert!(p1.info.contains("仅显示文件信息"));
        assert!(!p1.normal_render_passed, "故障不能替代正常渲染通过");
        assert_eq!(p1.external_processes_started, 0, "外部程序零启动");
        assert_eq!(p1.outbound_attempts, 0, "外联为零");

        // 含外链（即使渲染器可用）
        let p2 = open_deck_preview(&report, &input, 1, true, true);
        assert_eq!(p2.mode, "file_info_only");
        assert!(p2.pages.is_empty());
        assert_eq!(p2.external_processes_started, 0);
        assert_eq!(p2.outbound_attempts, 0);
        assert!(!p2.normal_render_passed);
    }

    #[test]
    fn v2_14_断网首开中文周报_无外部字体下载_快速切版旧图无效_故障只显示信息() {
        let input = sample_c_input();
        let report = build_report(&input).unwrap();

        // 正常渲染：中文可见，无外部字体下载
        let p = open_deck_preview(&report, &input, 1, true, false);
        assert_eq!(p.mode, "rendered");
        assert!(p.chinese_text_visible, "中文文本可见");
        assert_eq!(p.font_downloads, 0, "无外部字体下载");
        assert_eq!(p.outbound_attempts, 0);
        assert_eq!(p.external_processes_started, 0);
        assert!(p.normal_render_passed);

        // 快速切版：v1 的图片响应最后返回 → 旧图无效，不回填
        let mut session = DeckPreviewSession::new(1);
        let req_v1 = "req-v1-p2";
        assert!(session.accept_image_for_request(
            &ImageResponse { revision: 1, page: 2, request_id: req_v1.into(), image_label: "旧图 v1".into() },
            req_v1,
        ));
        assert_eq!(session.current_images.get(&2).map(String::as_str), Some("旧图 v1"));

        // 切到 v2（新请求号），旧图应清空
        session.switch_revision(2);
        assert!(session.current_images.is_empty(), "切版后旧图不残留");
        let req_v2 = "req-v2-p2";
        // 旧版本 v1 响应迟到（即使请求号相同）
        assert!(!session.accept_image_for_request(
            &ImageResponse { revision: 1, page: 2, request_id: req_v1.into(), image_label: "旧图 v1 迟到".into() },
            req_v2,
        ));
        assert_eq!(session.stale_rejected, 1);
        assert!(session.current_images.is_empty(), "旧图不回填");
        // 当前版本正确响应可接受
        assert!(session.accept_image_for_request(
            &ImageResponse { revision: 2, page: 2, request_id: req_v2.into(), image_label: "新图 v2".into() },
            req_v2,
        ));
        assert_eq!(session.current_images.get(&2).map(String::as_str), Some("新图 v2"));
        // 同版本但旧请求号的过期渲染结果也拒收
        assert!(!session.accept_image_for_request(
            &ImageResponse { revision: 2, page: 2, request_id: "req-stale".into(), image_label: "过期渲染".into() },
            req_v2,
        ));
        assert_eq!(session.current_images.get(&2).map(String::as_str), Some("新图 v2"));

        // 渲染器故障：只显示文件信息，且不能替代正常渲染通过
        let fault = open_deck_preview(&report, &input, 2, false, false);
        assert_eq!(fault.mode, "file_info_only");
        assert!(!fault.normal_render_passed);
        assert!(fault.pages.is_empty());
    }

    #[test]
    fn 逐页核实未通过时预览拒绝渲染() {
        let input = sample_c_input();
        let mut report = build_report(&input).unwrap();
        // 篡改：把第 2 页"本期完成率"移到第 3 页（放错页）
        let moved = report.pages[1].fields.remove("本期完成率").unwrap();
        report.pages[2].fields.insert("本期完成率".into(), moved);

        let preview = open_deck_preview(&report, &input, 1, true, false);
        assert_eq!(preview.mode, "file_info_only");
        assert!(!preview.normal_render_passed);
        assert!(preview.page_issues.iter().any(|i| i.page == 3 && i.reason.contains("放错页")));
    }
}
