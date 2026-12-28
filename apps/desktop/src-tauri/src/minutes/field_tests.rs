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
        ],
    );
    assert!(draft.warnings.iter().any(|w| w == "第 1 条行动日期待补"));
    assert!(draft.warnings.iter().any(|w| w == "第 2 条行动责任人待补"));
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
