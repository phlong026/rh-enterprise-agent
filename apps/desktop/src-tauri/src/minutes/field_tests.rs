//! 从合成原文生成真实 DOCX，逐条检查预览、行动表和来源摘录。
use super::*;
use crate::{office, ooxml};

fn assert_document(source: &str, expected: &[(&str, &str, &str)]) -> office::Draft {
    let input = ("合成会议记录.txt".into(), source.as_bytes().to_vec());
    assert_office_file(input, source, expected)
}

fn assert_office_file(
    input: (String, Vec<u8>),
    source: &str,
    expected: &[(&str, &str, &str)],
) -> office::Draft {
    let draft = office::build("minutes", &[input], &Default::default()).unwrap();
    assert!(draft.can_finalize);
    assert_eq!(draft.extension, "docx");
    let actions = draft.preview["actions"].as_array().unwrap();
    assert_eq!(actions.len(), expected.len());
    let paragraphs = ooxml::docx_paragraphs(&draft.bytes).unwrap();
    let start = paragraphs.iter().position(|p| p == "截止日期").unwrap() + 1;
    for (i, &(quote, owner, due)) in expected.iter().enumerate() {
        let n = i + 1;
        assert!(source.contains(quote));
        assert_eq!(actions[i]["text"], quote);
        assert_eq!(actions[i]["source_quote"], quote);
        assert_eq!(actions[i]["owner"], owner, "第 {n} 项 {quote}");
        assert_eq!(actions[i]["due"], due, "第 {n} 项 {quote}");
        let row = start + i * 4;
        assert_eq!(
            &paragraphs[row..row + 4],
            [n.to_string(), quote.into(), owner.into(), due.into()]
        );
        assert!(paragraphs.contains(&format!("[{n}]  {quote}")));
    }
    draft
}

#[test]
fn docx_input_keeps_confirmed_fields_independent_of_adjacent_alternatives() {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:t>行动项：安排复核，责任人：张三，截止：2026-12-29，或2026-12-30。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：核对尺寸，截止：2026-12-29，责任人：小林，或李四。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：由小</w:t></w:r><w:r><w:t>林负责，2026年12月29日前完成。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：由张三负责，尚未</w:t></w:r><w:r><w:t>确认，截止：2026-12-29。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：由小林负责，截止：2026-12-29，待领导确认。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：由小林负责，截止：2026-12-29，延</w:t></w:r><w:r><w:t>期至2027-01-08。</w:t></w:r></w:p>
      <w:p><w:r><w:t>行动项：若2026年12月29日获</w:t></w:r><w:r><w:t>批，由小林负责。</w:t></w:r></w:p>
    </w:body></w:document>"#.as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let source = ooxml::docx_paragraphs(&bytes).unwrap().join("\n");
    let draft = assert_office_file(
        ("现场会议.docx".into(), bytes),
        &source,
        &[
            (
                "安排复核，责任人：张三，截止：2026-12-29，或2026-12-30",
                "张三",
                "待补",
            ),
            (
                "核对尺寸，截止：2026-12-29，责任人：小林，或李四",
                "待补",
                "2026-12-29",
            ),
            ("由小林负责，2026年12月29日前完成", "小林", "2026-12-29"),
            (
                "由张三负责，尚未确认，截止：2026-12-29",
                "待补",
                "2026-12-29",
            ),
            ("由小林负责，截止：2026-12-29，待领导确认", "小林", "待补"),
            (
                "由小林负责，截止：2026-12-29，延期至2027-01-08",
                "小林",
                "待补",
            ),
            ("若2026年12月29日获批，由小林负责", "待补", "待补"),
        ],
    );
    assert!(draft.warnings.iter().any(|w| w == "第 1 条行动日期待补"));
    assert!(draft.warnings.iter().any(|w| w == "第 2 条行动责任人待补"));
    assert!(draft.warnings.iter().any(|w| w == "第 6 条行动日期待补"));
    assert!(
        draft
            .warnings
            .iter()
            .any(|w| w == "第 7 条行动责任人和日期待补")
    );
}

#[test]
fn corrected_dates_do_not_preserve_an_obsolete_deadline_or_erase_an_owner() {
    for correction in [
        "延期至2027-01-08",
        "推迟到2027年1月8日",
        "提前至2026-12-24",
        "改至2027-01-08",
        "更正为2027-01-08",
        "调整为2027-01-08",
        "顺延至下周",
        "改到下周五",
        "调整为下周五",
        "已延期",
    ] {
        for quote in [
            format!("由小林负责，截止：2026-12-29，{correction}"),
            format!("截止：2026-12-29，由小林负责，{correction}"),
        ] {
            assert_document(&format!("行动项：{quote}。"), &[(&quote, "小林", "待补")]);
        }
    }
}

#[test]
fn dated_conditions_gate_only_the_dependent_field() {
    for (quote, owner, due) in [
        ("若2026年12月29日获批，由小林负责", "待补", "待补"),
        ("若2026年12月29日前获批，由小林负责", "待补", "待补"),
        (
            "截止：2027-01-08，若2026-12-29获批，由小林负责",
            "待补",
            "2027-01-08",
        ),
        (
            "由小林负责，若2026年12月29日获批，截止：2027-01-08",
            "小林",
            "待补",
        ),
        (
            "由小林负责，2026-12-29已获批，截止：2027-01-08",
            "小林",
            "2027-01-08",
        ),
        (
            "由小林负责，截止：2027-01-08，请提前准备材料",
            "小林",
            "2027-01-08",
        ),
        (
            "由小林负责，截止：2027-01-08，请提前到场",
            "小林",
            "2027-01-08",
        ),
        (
            "由小林负责，截止：2027-01-08，材料已提前到货",
            "小林",
            "2027-01-08",
        ),
        (
            "由小林负责，截止：2027-01-08，场地改至二楼",
            "小林",
            "2027-01-08",
        ),
        (
            "由小林负责，截止：2027-01-08，无需延期",
            "小林",
            "2027-01-08",
        ),
    ] {
        assert_document(&format!("行动项：{quote}。"), &[(quote, owner, due)]);
    }
}

#[test]
fn verification_rejects_an_overridden_date_and_a_conditional_assignment() {
    let source = "行动项：由小林负责，截止：2026-12-29，延期至2027-01-08。\n行动项：若2026年12月29日获批，由小林负责。";
    let (mut doc, _) = from_notes("", source).unwrap();
    doc.actions[0].due = Some("2026-12-29".into());
    doc.actions[1].owner = Some("小林".into());
    let issues = verify_minutes(&doc, source);
    assert!(
        issues
            .iter()
            .any(|issue| issue.action_index == 1 && issue.field == "due")
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.action_index == 2 && issue.field == "owner")
    );
    assert!(!can_finalize_minutes(&doc, source));
}

#[test]
fn negative_assignment_and_past_meeting_are_not_facts_in_preview_or_docx() {
    let quote = "小林不负责此项，2026年12月1日已开会，需重新安排";
    let draft = assert_document(&format!("行动项：{quote}。"), &[(quote, "待补", "待补")]);
    assert!(
        draft
            .warnings
            .iter()
            .any(|w| w == "第 1 条行动责任人和日期待补")
    );
}

#[test]
fn two_possible_owners_and_undecided_deadline_keep_the_entire_quote() {
    let quote = "安排复核，责任人：张三/李四，截止待定";
    assert_document(&format!("行动项：{quote}。"), &[(quote, "待补", "待补")]);
}

#[test]
fn pending_or_cancelled_owner_does_not_invalidate_a_separate_deadline() {
    for status in [
        "尚未确认",
        "暂未确定",
        "待领导确认",
        "待项目经理审批",
        "已取消",
        "改由李四",
        "改为李四",
    ] {
        let quote = format!("由张三负责，{status}，截止：2026-12-29");
        assert_document(
            &format!("行动项：{quote}。"),
            &[(&quote, "待补", "2026-12-29")],
        );
    }
}

#[test]
fn pending_or_cancelled_deadline_does_not_invalidate_a_separate_owner() {
    for status in [
        "尚未确认",
        "暂未确定",
        "待领导确认",
        "待项目经理审批",
        "已取消",
        "改为2026-12-30",
    ] {
        let quote = format!("由小林负责，截止：2026-12-29，{status}");
        assert_document(&format!("行动项：{quote}。"), &[(&quote, "小林", "待补")]);
    }
}

#[test]
fn conditional_assignment_is_not_promoted_to_a_fact() {
    for quote in [
        "如果由张三负责，需另行审批",
        "若由小林负责，需审批",
        "如经批准由小林负责",
        "假如由小林负责",
        "由小林负责的话，需领导确认",
        "若项目获批，由小林负责",
        "此项若由小林负责",
        "小林另行负责",
    ] {
        assert_document(&format!("行动项：{quote}。"), &[(quote, "待补", "待补")]);
    }
}

#[test]
fn explicit_field_references_override_adjacency_for_corrections() {
    for (quote, owner, due) in [
        (
            "由张三负责，截止：2026-12-29，改由李四负责",
            "待补",
            "2026-12-29",
        ),
        (
            "由张三负责，截止：2026-12-29，改由李四",
            "待补",
            "2026-12-29",
        ),
        ("由张三负责，截止日期尚未确定", "张三", "待补"),
        ("截止：2026-12-29，责任人待领导确认", "待补", "2026-12-29"),
        (
            "由小林负责，截止：2026-12-29，责任人改为待定",
            "待补",
            "2026-12-29",
        ),
        ("由小林负责，若获批，截止：2026-12-29", "小林", "待补"),
        (
            "由小林负责，需确认材料，截止：2026-12-29",
            "小林",
            "2026-12-29",
        ),
        (
            "截止：2026-12-29，由小林负责，改为2026-12-30",
            "小林",
            "待补",
        ),
        (
            "责任人：小林，已确认，截止：2026-12-29，已确认",
            "小林",
            "2026-12-29",
        ),
    ] {
        assert_document(&format!("行动项：{quote}。"), &[(quote, owner, due)]);
    }
}

#[test]
fn forcing_a_pending_or_conditional_field_blocks_finalization() {
    let source = "行动项：由张三负责，尚未确认，截止：2026-12-29。\n行动项：由小林负责，截止：2026-12-29，已取消。\n行动项：如果由张三负责，需另行审批。";
    let (mut doc, _) = from_notes("", source).unwrap();
    doc.actions[0].owner = Some("张三".into());
    doc.actions[1].due = Some("2026-12-29".into());
    doc.actions[2].owner = Some("张三".into());
    let issues = verify_minutes(&doc, source);
    assert_eq!(issues.len(), 3);
    for (index, field) in [(1, "owner"), (2, "due"), (3, "owner")] {
        assert!(
            issues
                .iter()
                .any(|i| i.action_index == index && i.field == field)
        );
    }
    assert!(!can_finalize_minutes(&doc, source));
}

#[test]
fn sample_d_keeps_the_documented_two_actions() {
    let source = include_str!("../../../../../samples/D_会议记录.txt");
    assert_document(
        source,
        &[
            (
                "复核门窗到货清单由小林负责，2026年12月29日前完成",
                "小林",
                "2026-12-29",
            ),
            ("另需整理庭院铺装样板照片", "待补", "待补"),
        ],
    );
}

#[test]
fn uncertain_owners_are_not_promoted_but_a_clear_deadline_survives() {
    for clause in [
        "小林不负责此项",
        "小林暂不负责",
        "小林没负责",
        "小林没有负责",
        "小林拒绝负责",
        "不能由小林负责",
        "无需由小林负责",
        "不由小林负责",
        "不是由小林负责",
        "由小林负责吗",
        "建议由小林负责",
        "暂定由小林负责",
        "责任人：待确认",
        "安排专人负责",
        "有人负责",
        "我来负责",
        "负责人：尚未确定",
        "责任人：张三或李四",
        "责任人：张三／李四",
        "负责人：张三 李四",
        "责任人：张三、李四",
        "由张三和李四负责",
        "由张三负责，由李四负责",
        "责任人：张三，李四",
        "责任人：张三（待确认）",
        "责任人：张三，责任人待定",
        "责任人：张三，或由李四负责",
    ] {
        let quote = format!("安排复核，{clause}，截止：2026-12-29");
        let action = extract_actions(&quote).remove(0);
        assert_eq!(action.owner, None, "{clause}");
        assert_eq!(action.due.as_deref(), Some("2026-12-29"), "{clause}");
        assert_eq!(action.source_quote, quote);
    }
}

#[test]
fn only_clear_complete_deadlines_are_facts_without_using_the_system_date() {
    for clause in [
        "2026年12月1日已开会",
        "于2026-12-01已处理",
        "记录日期：2026-12-01",
        "截止待定，会议时间2026年12月1日",
        "截止：暂定2026-12-29",
        "原截止日期：2026-12-30",
        "截止：2026-12-30或2026-12-31",
        "2026年12月29日或2026年12月31日前完成",
        "截止：2026-12-29，截止：2026-12-30",
        "截止：2026-12-29，实际期限待定",
        "2026年12月1日前已完成",
        "截止：2026-02-29",
        "12月30日前完成",
    ] {
        let action = extract_actions(&format!("由小林负责，{clause}")).remove(0);
        assert_eq!(action.owner.as_deref(), Some("小林"), "{clause}");
        assert_eq!(action.due, None, "{clause}");
    }
    for (clause, expected) in [
        ("2026年12月29日前完成", "2026-12-29"),
        ("截止时间：2024年2月29日", "2024-02-29"),
        ("最迟2027-01-02提交", "2027-01-02"),
        ("2026年12月29日截止", "2026-12-29"),
        ("2026年12月1日已开会，截止日期：2026-12-29", "2026-12-29"),
    ] {
        let action = extract_actions(&format!("责任人：小林，{clause}")).remove(0);
        assert_eq!(action.owner.as_deref(), Some("小林"), "{clause}");
        assert_eq!(action.due.as_deref(), Some(expected), "{clause}");
    }
}

#[test]
fn verification_rejects_forced_owner_or_dates_even_when_the_string_appears() {
    let quote = "小林不负责此项，2026年12月1日已开会，需重新安排";
    let mut doc = build_minutes("现场例会", quote);
    doc.actions[0].owner = Some("小林不".into());
    doc.actions[0].due = Some("2026-12-01".into());
    let issues = verify_minutes(&doc, quote);
    for field in ["owner", "due"] {
        assert!(
            issues
                .iter()
                .any(|issue| issue.action_index == 1 && issue.field == field)
        );
    }
    assert!(!can_finalize_minutes(&doc, quote));
}

#[test]
fn trailing_alternatives_or_qualification_cannot_turn_into_a_person() {
    for clause in [
        "责任人：张三，或李四",
        "责任人：张三，待确认",
        "由张三负责或李四接手",
        "小林曾负责",
        "由小林负责过",
        "未决定由小林负责",
        "负责人：待通知",
    ] {
        assert_eq!(find_owner(clause), None, "{clause}");
    }
    assert_eq!(
        find_owner("责任人：小林，复核清单").as_deref(),
        Some("小林")
    );
    assert_eq!(
        find_owner("责任人：小林，截止待定").as_deref(),
        Some("小林")
    );
}

#[test]
fn dated_suggestions_and_corrections_are_not_deadlines() {
    for clause in [
        "截止：2026-12-29，或2026-12-30",
        "截止：2026-12-29，待确认",
        "暂拟在2026年12月29日前完成",
        "不要求2026年12月29日前完成",
        "2026年12月1日前完成了检查",
        "2026年12月1日已开会，2026年12月3日已复核",
    ] {
        assert_eq!(find_cn_date(clause), None, "{clause}");
    }
    for clause in [
        "不晚于2026-12-29",
        "请在2026 年 12 月 29 日前完成",
        "截止日期为2026-12-29",
    ] {
        assert_eq!(
            find_cn_date(clause).as_deref(),
            Some("2026-12-29"),
            "{clause}"
        );
    }
}

#[test]
fn excerpt_cannot_drop_a_negation_or_remove_an_action_during_verification() {
    let source = "决议：先核实。\n行动项：不由小林负责。\n行动项：复核到货清单。";
    let (mut doc, _) = from_notes("", source).unwrap();
    assert!(can_finalize_minutes(&doc, source));
    doc.actions[0].source_quote = "由小林负责".to_string();
    doc.actions[0].text = doc.actions[0].source_quote.clone();
    doc.actions[0].owner = Some("小林".into());
    doc.actions.pop();
    let issues = verify_minutes(&doc, source);
    for n in [1, 2] {
        assert!(
            issues
                .iter()
                .any(|i| i.field == "source_quote" && i.action_index == n)
        );
    }
    assert!(!can_finalize_minutes(&doc, source));
}

#[test]
fn meeting_title_does_not_create_a_third_task_in_the_selected_docx() {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>云栖庭院项目</w:t></w:r><w:r><w:t>例会记录</w:t></w:r></w:p>
      <w:p><w:r><w:t>复核门窗到货清单由小林负责，2026年12月29日前完成。</w:t></w:r></w:p>
      <w:p><w:r><w:t>另需整理庭院铺装样板照片。</w:t></w:r></w:p>
    </w:body></w:document>"#.as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let source = ooxml::docx_paragraphs(&bytes).unwrap().join("\n");
    let draft = assert_office_file(
        ("项目例会记录.docx".into(), bytes),
        &source,
        &[
            (
                "复核门窗到货清单由小林负责，2026年12月29日前完成",
                "小林",
                "2026-12-29",
            ),
            ("另需整理庭院铺装样板照片", "待补", "待补"),
        ],
    );
    assert_eq!(draft.preview["title"], "云栖庭院项目例会记录");
    for title in ["项目例会纪要", "工程会议记录", "施工例会", "会议纪要"] {
        let source = format!("\n{title}\n核对尺寸。");
        let draft = assert_document(&source, &[("核对尺寸", "待补", "待补")]);
        assert_eq!(draft.preview["title"], title);
    }
}

#[test]
fn meeting_title_suffix_never_hides_list_items_or_explicit_work() {
    for (source, action) in [
        ("行动项\n整理例会记录", "整理例会记录"),
        ("- 审阅会议纪要", "审阅会议纪要"),
        ("- 确认上次例会记录", "确认上次例会记录"),
        ("+ 确认上次例会记录", "确认上次例会记录"),
        ("* 检查例会纪要", "检查例会纪要"),
        ("• 传阅会议纪要", "传阅会议纪要"),
        ("1. 转交会议记录", "1. 转交会议记录"),
        ("二、传阅例会纪要", "二、传阅例会纪要"),
        ("（3）起草例会记录", "（3）起草例会记录"),
        ("明天参加工程例会", "明天参加工程例会"),
        ("请整理本周会议记录", "请整理本周会议记录"),
        ("补交上次例会纪要", "补交上次例会纪要"),
        ("由小林负责整理会议记录", "由小林负责整理会议记录"),
        ("复核门窗。整理会议纪要", "复核门窗"),
    ] {
        let (doc, _) = from_notes("", source).unwrap_or_else(|e| panic!("{source}: {e}"));
        assert_eq!(doc.actions[0].text, action);
        assert_eq!(doc.actions.len(), if source.contains('。') { 2 } else { 1 });
    }
    let (doc, decisions) = from_notes("", "决议\n通过上次会议纪要").unwrap();
    assert_eq!(decisions, ["通过上次会议纪要"]);
    assert!(doc.actions.is_empty());
    assert!(from_notes("", "云栖庭院项目例会记录").is_err());
}

#[test]
fn meeting_title_subheadings_keep_the_following_unlabelled_actions() {
    for title in [
        "项目例会记录",
        "云栖庭院项目会议纪要",
        "项目例会纪要",
        "施工复核例会",
    ] {
        for depth in 2..=6 {
            let source = format!(
                "{} {title}\n- 审阅会议纪要\n- 核对尺寸\n行动项：提交清单",
                "#".repeat(depth)
            );
            let draft = assert_document(
                &source,
                &[
                    ("审阅会议纪要", "待补", "待补"),
                    ("核对尺寸", "待补", "待补"),
                    ("提交清单", "待补", "待补"),
                ],
            );
            assert_eq!(draft.preview["title"], title);
        }
    }
}
