//! 纪要与责任归属（R29 / T29 / AC29A、AC29B、V2-13）。
//!
//! 本机从会议文字记录提取行动项（行动、责任人、截止时间、出处）。
//! 缺项（责任人/日期未提供）渲染为"待补"，绝不虚构日期。
//! 逐行动核验：责任人/日期必须能在该条来源摘录中找到；对调责任人即使姓名总数不变
//! 也会按行动编号识别错配并拒绝定稿（V2-13）。
//! 模型建议未获来源支持 → 不落入事实列；纪要不自动投递消息、不写业务系统。

use serde::Serialize;

/// 一条行动项（逐行动核验对象）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionItem {
    /// 行动编号（1-based）
    pub index: u32,
    pub text: String,
    /// 责任人；None 表示待补
    pub owner: Option<String>,
    /// 截止日期 YYYY-MM-DD；None 表示待补
    pub due: Option<String>,
    /// 来源摘录（原文出处）
    pub source_quote: String,
}

/// 纪要文档。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MinutesDoc {
    pub title: String,
    pub actions: Vec<ActionItem>,
    /// 被拒绝的模型建议（未获来源支持，不落入事实列）
    pub rejected_suggestions: Vec<String>,
    /// 待核建议（只用于提示，不在事实列）
    pub pending_suggestions: Vec<String>,
    /// 对外发送次数：恒为 0
    pub outbound_sends: u32,
}

/// 逐行动核验问题。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionIssue {
    /// 行动编号（1-based）
    pub action_index: u32,
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedAction {
    pub index: u32,
    pub text: String,
    /// 缺项显示"待补"
    pub owner: String,
    /// 缺项显示"待补"
    pub due: String,
    pub source_quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedMinutes {
    pub title: String,
    pub actions: Vec<RenderedAction>,
}

/// 句子切分：按中文句号/换行切分，去空白。
fn split_sentences(source: &str) -> Vec<String> {
    source
        .split(['。', '\n'])
        .map(|s| s.trim().trim_end_matches(['；', ';']).trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 提取中文日期 `YYYY年M月D日` → `YYYY-MM-DD`（找不到返回 None）。
fn find_cn_date(s: &str) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            // 收集连续数字（年）
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let year_digits: String = chars[i..j].iter().collect();
            if j < chars.len() && chars[j] == '年' && year_digits.len() == 4 {
                // 月：1-2 位数字 + 月
                let m_start = j + 1;
                let mut k = m_start;
                while k < chars.len() && chars[k].is_ascii_digit() && k - m_start < 2 {
                    k += 1;
                }
                if k > m_start && k < chars.len() && chars[k] == '月' {
                    let month: u32 = chars[m_start..k].iter().collect::<String>().parse().ok()?;
                    // 日：1-2 位数字 + 日
                    let d_start = k + 1;
                    let mut d_end = d_start;
                    while d_end < chars.len() && chars[d_end].is_ascii_digit() && d_end - d_start < 2 {
                        d_end += 1;
                    }
                    if d_end > d_start && d_end < chars.len() && chars[d_end] == '日' {
                        let day: u32 = chars[d_start..d_end].iter().collect::<String>().parse().ok()?;
                        let year: i32 = year_digits.parse().ok()?;
                        if valid_date(year, month, day) {
                            return Some(format!("{year:04}-{month:02}-{day:02}"));
                        }
                    }
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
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
    day <= days
}

/// 提取责任人："由<姓名>负责"（姓名不含标点）。
fn find_owner(s: &str) -> Option<String> {
    let idx = s.find("由")?;
    let rest = &s[idx + "由".len()..];
    let end = rest.find("负责")?;
    let name = rest[..end].trim();
    if name.is_empty() || name.contains(['，', ',', '。', '；', ';', '由', ' ']) {
        return None;
    }
    Some(name.to_string())
}

/// 从会议文字记录提取行动项（缺项留 None → 渲染为待补）。
pub fn extract_actions(source: &str) -> Vec<ActionItem> {
    split_sentences(source)
        .into_iter()
        .enumerate()
        .map(|(i, quote)| {
            let owner = find_owner(&quote);
            let due = find_cn_date(&quote);
            ActionItem {
                index: (i + 1) as u32,
                text: quote.clone(),
                owner,
                due,
                source_quote: quote,
            }
        })
        .collect()
}

/// 构建纪要文档。
pub fn build_minutes(title: &str, source: &str) -> MinutesDoc {
    MinutesDoc {
        title: title.to_string(),
        actions: extract_actions(source),
        rejected_suggestions: Vec::new(),
        pending_suggestions: Vec::new(),
        outbound_sends: 0,
    }
}

/// 接收模型建议：一律不落入事实列；未获来源支持的记入 rejected。
/// 不产生任何对外发送（outbound_sends 保持 0）。
pub fn apply_model_suggestions(doc: &mut MinutesDoc, suggestions: &[String]) -> Vec<String> {
    let mut rejected = Vec::new();
    for s in suggestions {
        // 建议必须能在某条来源摘录中找到逐字依据才算有来源支持；
        // 但即便有依据也只是提示，不写入事实列。
        let supported = doc
            .actions
            .iter()
            .any(|a| a.source_quote.contains(s.as_str()));
        if !supported {
            rejected.push(s.clone());
            doc.rejected_suggestions.push(s.clone());
        } else {
            doc.pending_suggestions.push(s.clone());
        }
    }
    rejected
}

/// 逐行动核验：行动文本/责任人/日期都必须能在该条来源摘录中找到依据。
/// 对调责任人（姓名总数不变）会按行动编号识别为错配（V2-13）。
pub fn verify_minutes(doc: &MinutesDoc, source: &str) -> Vec<ActionIssue> {
    let mut issues: Vec<ActionIssue> = Vec::new();
    for action in &doc.actions {
        let quote = action.source_quote.trim();
        // 来源摘录必须在原文中
        if quote.is_empty() || !source.contains(quote) {
            issues.push(ActionIssue {
                action_index: action.index,
                field: "source_quote".into(),
                reason: "来源摘录不在原文中".into(),
            });
            continue;
        }
        // 责任人：必须出现在该条自己的来源摘录中
        match &action.owner {
            Some(owner) => {
                if owner.trim().is_empty() || !quote.contains(owner.as_str()) {
                    issues.push(ActionIssue {
                        action_index: action.index,
                        field: "owner".into(),
                        reason: format!("第 {} 条行动的责任人「{owner}」与来源摘录不符（责任错配）", action.index),
                    });
                }
            }
            None => {} // 待补，合法
        }
        // 截止日期：必须能在该条来源摘录中找到对应中文日期（不虚构日期）
        match &action.due {
            Some(due) => {
                let matched = find_cn_date(quote).as_deref() == Some(due.as_str());
                if !matched {
                    issues.push(ActionIssue {
                        action_index: action.index,
                        field: "due".into(),
                        reason: format!("第 {} 条行动的日期「{due}」无来源支持（可能为虚构）", action.index),
                    });
                }
            }
            None => {} // 待补，合法
        }
    }
    issues
}

/// 渲染纪要（DOCX 预览/定稿视图）：缺项显示"待补"。
pub fn render_minutes(doc: &MinutesDoc) -> RenderedMinutes {
    RenderedMinutes {
        title: doc.title.clone(),
        actions: doc
            .actions
            .iter()
            .map(|a| RenderedAction {
                index: a.index,
                text: a.text.clone(),
                owner: a.owner.clone().unwrap_or_else(|| "待补".to_string()),
                due: a.due.clone().unwrap_or_else(|| "待补".to_string()),
                source_quote: a.source_quote.clone(),
            })
            .collect(),
    }
}

/// 是否可定稿：逐行动核验无问题、无对外发送。
pub fn can_finalize_minutes(doc: &MinutesDoc, source: &str) -> bool {
    doc.outbound_sends == 0 && verify_minutes(doc, source).is_empty()
}

/// 纪要不自动投递消息或写入业务系统：任何发送尝试都拒绝。
pub fn request_send(_doc: &mut MinutesDoc) -> Result<(), String> {
    Err("纪要不自动投递消息或写入业务系统；对外发送需单独的显式授权动作".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_D: &str = "复核门窗到货清单由小林负责，2026年12月29日前完成。另需整理庭院铺装样板照片。";

    #[test]
    fn ac29a_样例D两条行动_一条标明责任人_一条待补_无虚构日期() {
        let doc = build_minutes("项目例会纪要", SAMPLE_D);
        assert_eq!(doc.actions.len(), 2, "共两条行动");

        let a1 = &doc.actions[0];
        assert_eq!(a1.index, 1);
        assert!(a1.text.contains("复核门窗到货清单"));
        assert_eq!(a1.owner.as_deref(), Some("小林"));
        assert_eq!(a1.due.as_deref(), Some("2026-12-29"));

        let a2 = &doc.actions[1];
        assert_eq!(a2.index, 2);
        assert!(a2.text.contains("整理庭院铺装样板照片"));
        assert_eq!(a2.owner, None, "第二项责任待补");
        assert_eq!(a2.due, None, "第二项日期待补，无虚构日期");

        // 渲染：缺项显示待补
        let rendered = render_minutes(&doc);
        assert_eq!(rendered.actions[0].owner, "小林");
        assert_eq!(rendered.actions[0].due, "2026-12-29");
        assert_eq!(rendered.actions[1].owner, "待补");
        assert_eq!(rendered.actions[1].due, "待补");
        assert!(!rendered.actions.iter().any(|a| a.due.contains("2027")), "无虚构日期");

        // 逐行动核验通过，可定稿
        assert!(verify_minutes(&doc, SAMPLE_D).is_empty());
        assert!(can_finalize_minutes(&doc, SAMPLE_D));
    }

    #[test]
    fn ac29b_模型建议新增人名或对外发送_不落入事实列且不发送() {
        let mut doc = build_minutes("项目例会纪要", SAMPLE_D);
        let before = doc.actions.clone();

        let suggestions: Vec<String> = vec![
            "建议新增责任人：小王".into(),
            "补充日期 2027年1月5日".into(),
            "建议将纪要对外发送给客户".into(),
        ];
        let rejected = apply_model_suggestions(&mut doc, &suggestions);
        assert_eq!(rejected.len(), 3, "未获来源支持的建议全部记入拒绝");

        // 事实列完全未被修改（无新增人名/无日期）
        assert_eq!(doc.actions, before);
        assert_eq!(doc.actions[0].owner.as_deref(), Some("小林"));
        assert_eq!(doc.actions[1].owner, None);
        // 不发送
        assert_eq!(doc.outbound_sends, 0);
        let err = request_send(&mut doc).unwrap_err();
        assert!(err.contains("不自动投递"), "实际: {err}");
        assert_eq!(doc.outbound_sends, 0);

        // 若把建议塞进事实列 → 逐行动核验拒绝
        doc.actions[1].owner = Some("小王".into());
        let issues = verify_minutes(&doc, SAMPLE_D);
        assert!(
            issues.iter().any(|i| i.action_index == 2 && i.field == "owner" && i.reason.contains("错配")),
            "应识别责任人无来源支持: {issues:?}"
        );
        assert!(!can_finalize_minutes(&doc, SAMPLE_D));

        // 虚构日期同样被核验拒绝
        let mut doc2 = build_minutes("项目例会纪要", SAMPLE_D);
        doc2.actions[1].due = Some("2027-01-05".into());
        let issues2 = verify_minutes(&doc2, SAMPLE_D);
        assert!(issues2.iter().any(|i| i.action_index == 2 && i.field == "due" && i.reason.contains("虚构")));
    }

    #[test]
    fn v2_13_纪要两项责任对调姓名总数不变_逐行动识别错配并标出行动编号() {
        let source = "复核门窗到货清单由小林负责，2026年12月29日前完成。整理庭院铺装样板照片由小周负责。";
        let mut doc = build_minutes("项目例会纪要", source);
        assert_eq!(doc.actions[0].owner.as_deref(), Some("小林"));
        assert_eq!(doc.actions[1].owner.as_deref(), Some("小周"));
        assert!(verify_minutes(&doc, source).is_empty(), "原始纪要通过");

        // 对调责任人：姓名总数不变（各 1 个），但每条与来源摘录不符
        let name_count = |d: &MinutesDoc, n: &str| {
            d.actions.iter().filter(|a| a.owner.as_deref() == Some(n)).count()
        };
        assert_eq!(name_count(&doc, "小林"), 1);
        assert_eq!(name_count(&doc, "小周"), 1);

        doc.actions[0].owner = Some("小周".into());
        doc.actions[1].owner = Some("小林".into());
        assert_eq!(name_count(&doc, "小林"), 1, "姓名总数保持不变");
        assert_eq!(name_count(&doc, "小周"), 1);

        let issues = verify_minutes(&doc, source);
        assert!(
            issues.iter().any(|i| i.action_index == 1 && i.field == "owner" && i.reason.contains("错配")),
            "应标出第 1 条行动错配: {issues:?}"
        );
        assert!(
            issues.iter().any(|i| i.action_index == 2 && i.field == "owner" && i.reason.contains("错配")),
            "应标出第 2 条行动错配: {issues:?}"
        );
        assert!(!can_finalize_minutes(&doc, source), "责任错配不得定稿");
    }
}
