//! PPTX 定稿与回执（T28b；重验发布接口与六页成品，核实原件未改，丢回执可恢复）。
//!
//! 复用 T28a 共用发布接口（原子换名、无覆盖、崩溃只补回执、离线回执）。
//! 定稿前重验六页成品：页数/页序/逐页事实（指标、图片、文字、放错页）全部通过才允许发布；
//! 原件摘要不符或草稿与成品不一致时拒绝。

use std::path::PathBuf;

use serde::Serialize;

use crate::deck_review::DeckDraft;
use crate::publish::{
    content_digest, publish, verify_receipt_offline, PublishEnv, PublishLedger, PublishReceipt,
    PublishRequest,
};
use crate::weekly::{verify_report, PageIssue, WeeklyInput, WeeklyReport};

/// PPTX 定稿发布参数。
#[derive(Debug, Clone)]
pub struct DeckPublishArgs {
    pub request_id: String,
    pub task_id: String,
    pub version: String,
    pub source_path: PathBuf,
    pub expected_source_digest: String,
    pub target_path: PathBuf,
    pub now: u64,
    pub expires_at: u64,
    pub grant_valid: bool,
}

/// 合成真实六页 `.pptx` OOXML 二进制容器（ECMA-376 PresentationML，不再输出 JSON 冒充 .pptx）。
pub fn compose_deck_bytes(deck: &DeckDraft) -> Result<Vec<u8>, String> {
    crate::ooxml::build_weekly_pptx(&deck.pages)
}

/// 六页成品重验：页数=6、页序固定、逐页事实通过（含放错页/缺项）、草稿与页面一致。
pub fn verify_six_page_deck(
    input: &WeeklyInput,
    report: &WeeklyReport,
    deck: &DeckDraft,
) -> Result<(), Vec<PageIssue>> {
    let mut issues: Vec<PageIssue> = Vec::new();

    // 用草稿页重建视图后逐页核实（草稿可能已在 T27b 中修订过个别页字段）
    let draft_report = WeeklyReport {
        status: report.status.clone(),
        pages: deck.pages.clone(),
        metrics: report.metrics.clone(),
        missing: report.missing.clone(),
        rejected_external: report.rejected_external.clone(),
        outbound_attempts: report.outbound_attempts,
    };
    issues.extend(verify_report(&draft_report, input));

    // 页数必须为 6，页序固定
    if deck.pages.len() != 6 {
        issues.push(PageIssue {
            page: 0,
            field: "页数".into(),
            reason: format!("PPTX 成品必须为六页，实际 {} 页", deck.pages.len()),
        });
    }
    let expected_kinds = [
        crate::weekly::PageKind::Cover,
        crate::weekly::PageKind::Overall,
        crate::weekly::PageKind::Breakdown,
        crate::weekly::PageKind::Photos,
        crate::weekly::PageKind::Deviation,
        crate::weekly::PageKind::NextWeek,
    ];
    for (i, kind) in expected_kinds.iter().enumerate() {
        if deck.pages.get(i).map(|p| p.kind) != Some(*kind) {
            issues.push(PageIssue {
                page: (i + 1) as u8,
                field: "页序".into(),
                reason: format!("第 {} 页应为 {:?}", i + 1, kind),
            });
        }
    }

    // 缺项/状态：PPTX 定稿要求无缺项（状态待确认）
    if !report.missing.is_empty() {
        issues.push(PageIssue {
            page: 4,
            field: "缺项".into(),
            reason: format!("存在缺项，不得定稿: {}", report.missing.join("；")),
        });
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

/// 发布 PPTX 定稿：重验六页成品 → 合成字节 → 共用发布接口（AC28A/B 的 PPTX 分支）。
pub fn publish_deck(
    input: &WeeklyInput,
    report: &WeeklyReport,
    deck: &DeckDraft,
    args: &DeckPublishArgs,
    ledger: &mut PublishLedger,
    env: &PublishEnv,
) -> Result<PublishReceipt, String> {
    // 六页成品重验（任何逐页问题都视为不可定稿）
    verify_six_page_deck(input, report, deck).map_err(|issues| {
        format!(
            "六页成品重验未通过，禁止定稿: {}",
            issues
                .iter()
                .map(|i| format!("第{}页 {}: {}", i.page, i.field, i.reason))
                .collect::<Vec<_>>()
                .join("；")
        )
    })?;

    let draft_bytes = compose_deck_bytes(deck)?;
    if !crate::ooxml::is_zip_ooxml(&draft_bytes) {
        return Err("生成的 PPTX 非合法 OOXML 容器，禁止定稿".into());
    }
    let req = PublishRequest {
        request_id: args.request_id.clone(),
        task_id: args.task_id.clone(),
        version: args.version.clone(),
        format: "pptx".into(),
        source_path: args.source_path.clone(),
        expected_source_digest: args.expected_source_digest.clone(),
        draft_digest: content_digest(&draft_bytes),
        draft_bytes,
        target_path: args.target_path.clone(),
        now: args.now,
        expires_at: args.expires_at,
        grant_valid: args.grant_valid,
    };
    publish(&req, ledger, env)
}

/// 离线复核 PPTX 回执（任务/版本/目标文件摘要）。
pub fn verify_deck_receipt(
    receipt: &PublishReceipt,
    task_id: &str,
    version: &str,
    target_path: &std::path::Path,
) -> Result<(), String> {
    if receipt.format != "pptx" {
        return Err("回执不是 PPTX 格式".into());
    }
    verify_receipt_offline(receipt, task_id, version, target_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_review::open_draft;
    use crate::publish::recover_publish;
    use crate::weekly::{build_report, PageKind, PhotoRef, ProgressItem, WeeklyInput};
    use std::fs;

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

    fn setup_target(dir: &std::path::Path) -> (PathBuf, String, PathBuf) {
        let source = dir.join("周报母版.pptx");
        fs::write(&source, b"PPTX-SOURCE-TEMPLATE").unwrap();
        let expected_source_digest = content_digest(b"PPTX-SOURCE-TEMPLATE");
        let target = dir.join("周报定稿.pptx");
        (source, expected_source_digest, target)
    }

    fn args_for(
        source: PathBuf,
        expected_source_digest: String,
        target: PathBuf,
    ) -> DeckPublishArgs {
        DeckPublishArgs {
            request_id: "req-deck-1".into(),
            task_id: "t-weekly".into(),
            version: "2.0.0".into(),
            source_path: source,
            expected_source_digest,
            target_path: target,
            now: 1_000,
            expires_at: 10_000,
            grant_valid: true,
        }
    }

    #[test]
    fn ac28a_pptx_六页成品定稿_强退丢回执可恢复同一回执且离线可核验() {
        let dir = tempfile::tempdir().unwrap();
        let input = sample_c_input();
        let report = build_report(&input).unwrap();
        let deck = open_draft(&report, &input, 1).unwrap();

        let (source, source_digest, target) = setup_target(dir.path());
        let args = args_for(source.clone(), source_digest.clone(), target.clone());
        let mut ledger = PublishLedger::new();

        // 发布后回执前强退
        let crash_env = PublishEnv { disk_full: false, crash_before_receipt: true };
        let err = publish_deck(&input, &report, &deck, &args, &mut ledger, &crash_env).unwrap_err();
        assert!(err.contains("强退模拟"), "实际: {err}");
        assert!(target.exists(), "成品已落盘");

        // 重建同参请求并恢复回执（只补回执，不重复写）
        let recovered_req = PublishRequest {
            request_id: args.request_id.clone(),
            task_id: args.task_id.clone(),
            version: args.version.clone(),
            format: "pptx".into(),
            source_path: args.source_path.clone(),
            expected_source_digest: args.expected_source_digest.clone(),
            draft_digest: content_digest(&compose_deck_bytes(&deck).unwrap()),
            draft_bytes: compose_deck_bytes(&deck).unwrap(),
            target_path: args.target_path.clone(),
            now: args.now,
            expires_at: args.expires_at,
            grant_valid: args.grant_valid,
        };
        let receipt = recover_publish(&recovered_req, &mut ledger).unwrap();
        assert_eq!(receipt.format, "pptx");

        // 六页成品：页数 6、页序正确
        assert_eq!(deck.pages.len(), 6);
        let kinds: Vec<PageKind> = deck.pages.iter().map(|p| p.kind).collect();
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
        // 成品为真实 OOXML .pptx ZIP 容器，包含 6 张幻灯片与核心指标 "74%"
        let bytes = fs::read(&target).unwrap();
        assert!(crate::ooxml::is_zip_ooxml(&bytes), "必须是真实 OOXML ZIP 容器");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut slide2 = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("ppt/slides/slide2.xml").unwrap(), &mut slide2).unwrap();
        assert!(slide2.contains("74%"), "第 2 页应含 74%，实际: {slide2}");
        for idx in 1..=6 {
            assert!(archive.by_name(&format!("ppt/slides/slide{idx}.xml")).is_ok());
        }

        // 原件未改
        assert_eq!(fs::read(&source).unwrap(), b"PPTX-SOURCE-TEMPLATE");
        // 离线复核回执
        verify_deck_receipt(&receipt, "t-weekly", "2.0.0", &target).unwrap();
    }

    #[test]
    fn ac28b_pptx_原件变化或成品缺页错位均拒绝定稿() {
        let dir = tempfile::tempdir().unwrap();
        let input = sample_c_input();
        let report = build_report(&input).unwrap();
        let mut deck = open_draft(&report, &input, 1).unwrap();
        let (source, source_digest, target) = setup_target(dir.path());
        let args = args_for(source.clone(), source_digest, target.clone());

        // 改原件 → 拒绝且不生成目标
        fs::write(&source, b"PPTX-SOURCE-CHANGED").unwrap();
        let mut ledger = PublishLedger::new();
        let err = publish_deck(&input, &report, &deck, &args, &mut ledger, &PublishEnv::default()).unwrap_err();
        assert!(err.contains("原件已变化"), "实际: {err}");
        assert!(!target.exists());
        fs::write(&source, b"PPTX-SOURCE-TEMPLATE").unwrap();

        // 六页成品错位（第 2 页指标放第 3 页）→ 定稿前重验拒绝
        let moved = deck.pages[1].fields.remove("本期完成率").unwrap();
        deck.pages[2].fields.insert("本期完成率".into(), moved);
        let err2 = publish_deck(&input, &report, &deck, &args, &mut ledger, &PublishEnv::default()).unwrap_err();
        assert!(err2.contains("六页成品重验未通过") && err2.contains("放错页"), "实际: {err2}");
        assert!(!target.exists(), "未定稿");
        assert!(ledger.receipts.is_empty());

        // 少一页（只有五页）→ 拒绝
        let mut five_pages = open_draft(&report, &input, 1).unwrap();
        five_pages.pages.pop();
        let err3 = publish_deck(&input, &report, &five_pages, &args, &mut ledger, &PublishEnv::default()).unwrap_err();
        assert!(err3.contains("六页"), "实际: {err3}");
        assert!(!target.exists());
    }

    #[test]
    fn 六页成品重验_缺项或状态异常拒绝定稿() {
        let mut input = sample_c_input();
        input.photos[1] = PhotoRef::Local { name: "现场照片-2.jpg".into(), exists: false };
        let report = build_report(&input).unwrap();
        assert_eq!(report.status, "missing_items");
        // 缺项时 open_draft 仍返回（页事实本身无错），但六页重验因缺项失败
        let deck = open_draft(&report, &input, 1).unwrap();
        let err = verify_six_page_deck(&input, &report, &deck).unwrap_err();
        assert!(err.iter().any(|i| i.reason.contains("缺项") && i.reason.contains("不得定稿")));
    }
}
