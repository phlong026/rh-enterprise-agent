//! 每项事实只看当前行动内的明确表述。无法区分人选、历史记录或建议时保留原文待补。

fn clauses(text: &str) -> impl Iterator<Item = &str> {
    text.split(['，', ',', '。', ';', '；', '|', '\t'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn contains_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

const DEADLINE_LABELS: &[&str] = &[
    "截止",
    "截止日期",
    "截止时间",
    "截止到",
    "期限",
    "完成期限",
    "最迟",
    "最晚",
    "不晚于",
    "到期日",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Owner,
    Due,
}

// 这些更正本身已点明时间，即使新期限只写“下周”或尚未给出，也不再沿用原日期。
fn rescheduled(part: &str) -> bool {
    let change = part.trim_start_matches(['已', '现', '又']);
    if ["延期", "顺延", "推迟", "延后"]
        .iter()
        .any(|word| change.starts_with(word))
    {
        return true;
    }
    // “提前到场”“场地改至二楼”不涉及已确认的期限。
    contains_any(
        part,
        &[
            "延期",
            "顺延",
            "推迟",
            "延后",
            "延至",
            "提前至",
            "提前到",
            "改至",
            "改到",
            "调整至",
            "调整到",
            "调整为",
            "更正为",
            "改为",
        ],
    ) && (contains_any(part, DEADLINE_LABELS)
        || dates_in(part).next().is_some()
        || contains_any(part, &["下周", "本周", "下月", "月底", "明天", "后天"]))
}

fn referenced_field(part: &str) -> Option<Field> {
    if contains_any(part, &["责任人", "负责", "人选", "改由"]) {
        Some(Field::Owner)
    } else if contains_any(part, DEADLINE_LABELS)
        || rescheduled(part)
        // “若某日获批”中的日期属于前置条件，不能打断条件对下一分句的限定。
        || (!conditional(part)
            && (contains_any(part, &["日期", "时间", "日前"]) || dates_in(part).next().is_some()))
    {
        Some(Field::Due)
    } else {
        None
    }
}

fn conditional(part: &str) -> bool {
    (part.starts_with(['若', '如']) && !part.starts_with("如期"))
        || part
            .split_once('由')
            .is_some_and(|(context, _)| context.ends_with(['若', '如']))
        || contains_any(
            part,
            &["如果", "假如", "倘若", "假设", "一旦", "除非", "的话"],
        )
}

fn uncertain(text: &str) -> bool {
    // “待…确认”可带审批人或部门。“需确认材料”另有宾语，不能取消已明确的指派。
    let steps = &["确认", "确定", "决定", "核实", "审批", "批准"];
    text.split_once(['待', '未'])
        .is_some_and(|(_, rest)| contains_any(rest, steps))
        || text
            .split_once('需')
            .is_some_and(|(_, rest)| steps.iter().any(|step| rest.ends_with(step)))
        || contains_any(
            text,
            &[
                "待定", "未定", "暂定", "暂未", "待核", "待补", "另定", "取消", "改为", "改由",
                "建议", "可能", "拟由", "是否", "?", "？",
            ],
        )
}

/// 更正明确点名字段时按该字段处理，单独的状态只限定紧邻的前一项。
/// 前置条件可单列为一个短句，例如“若获批，由小林负责”。
fn qualified(text: &str, field: Field) -> bool {
    let mut previous = None;
    let mut conditional_prefix = false;
    for part in clauses(text) {
        let target = referenced_field(part);
        let condition = conditional(part);
        if target == Some(field)
            && (condition || conditional_prefix || field == Field::Due && rescheduled(part))
            || !condition
                && target.or(previous) == Some(field)
                && (uncertain(part) || part.starts_with('或'))
        {
            return true;
        }
        previous = target;
        conditional_prefix = condition && target.is_none();
    }
    false
}

fn single_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains([
            '和', '或', '及', '与', '由', '等', '不', '未', '暂', '待', '无', '非', '谁', '没',
            '拒',
        ])
        || name.ends_with(['曾', '已', '将', '仍', '应', '拟', '来'])
        || name.ends_with("专人")
        || name.ends_with("另行")
        || name.starts_with('请')
        || matches!(
            name,
            "有人"
                | "某人"
                | "他们"
                | "我们"
                | "本人"
                | "他人"
                | "其他人"
                | "相关人员"
                | "大家"
                | "未知"
                | "多人"
                | "另议"
        )
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "tbd" | "none" | "null" | "unknown"
        )
    {
        return false;
    }
    // 使用整个字段，不从斜杠、空格、括号或其他附加文字中截取第一个人。
    (name.len() <= 16 && name.bytes().all(|b| b.is_ascii_alphabetic()))
        || ((2..=4).contains(&name.chars().count())
            && name.chars().all(|c| ('\u{3400}'..='\u{9fff}').contains(&c)))
}

pub(super) fn find_owner(text: &str) -> Option<String> {
    if qualified(text, Field::Owner) {
        return None;
    }
    let mut found = None;
    let mut parts = clauses(text).peekable();
    while let Some(part) = parts.next() {
        let label = part
            .strip_prefix("责任人")
            .or_else(|| part.strip_prefix("负责人"));
        let name = if let Some(value) = label {
            value
                .trim_start()
                .trim_start_matches(['：', ':', '为', '是'])
                .trim()
        } else if let Some((prefix, rest)) = part.split_once("负责") {
            let (context, name) = prefix.rsplit_once('由').unwrap_or(("", prefix));
            if context
                .trim_end()
                .ends_with(['不', '未', '非', '暂', '或', '原', '拟'])
                || [
                    "不是",
                    "不再",
                    "不应",
                    "不能",
                    "不得",
                    "不用",
                    "不必",
                    "无需",
                    "未能",
                    "没有",
                    "不确定",
                    "原先",
                    "原定",
                ]
                .iter()
                .any(|w| context.trim_end().ends_with(w))
                || rest.starts_with(['吗', '人', '过'])
                || contains_any(rest, &["负责", "或", "还是"])
            {
                return None;
            }
            name.trim()
        } else {
            if part.contains("责任人") {
                return None;
            }
            continue;
        };
        if !single_name(name)
            || found.is_some_and(|other| other != name)
            || parts.peek().is_some_and(|next| {
                label.is_some()
                    && single_name(next)
                    && referenced_field(next).is_none()
                    && !action_verb(next.strip_prefix('已').unwrap_or(next))
            })
        {
            return None;
        }
        found = Some(name);
    }
    found.map(str::to_owned)
}

/// 解析一处完整日期，并保留后面的文字以核对它是不是截止要求。
fn date_at(text: &str) -> Option<(String, &str)> {
    let year = text.get(..4)?;
    if !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (value, tail) = if let Some(rest) = text[4..].trim_start().strip_prefix('年') {
        let (month, rest) = rest.split_once('月')?;
        let (day, rest) = rest.split_once('日')?;
        let (month, day) = (month.trim(), day.trim());
        if !(1..=2).contains(&month.len()) || !(1..=2).contains(&day.len()) {
            return None;
        }
        (format!("{year}-{month:0>2}-{day:0>2}"), rest)
    } else {
        (text.get(..10)?.to_owned(), text.get(10..)?)
    };
    crate::table::valid_date(&value).then_some((value, tail.trim_start()))
}

fn dates_in(part: &str) -> impl Iterator<Item = (&str, String, &str)> {
    part.char_indices().filter_map(|(i, c)| {
        if !c.is_ascii_digit() || (i > 0 && part.as_bytes()[i - 1].is_ascii_digit()) {
            return None;
        }
        date_at(&part[i..]).map(|(value, tail)| (&part[..i], value, tail))
    })
}

fn action_verb(tail: &str) -> bool {
    [
        "完成", "提交", "交付", "回复", "反馈", "报送", "上报", "落实", "办结", "复核", "确认",
        "发出", "整理", "核对", "安排", "检查", "处理",
    ]
    .iter()
    .any(|verb| tail.starts_with(verb))
}

fn deadline_action(tail: &str) -> bool {
    tail.is_empty() || (action_verb(tail) && !tail.contains(['了', '过', '或']))
}

pub(super) fn find_cn_date(text: &str) -> Option<String> {
    if qualified(text, Field::Due) {
        return None;
    }
    let mut found = None;
    for part in clauses(text) {
        let deadline = contains_any(part, DEADLINE_LABELS);
        let mut dates = dates_in(part);
        let Some((prefix, date, tail)) = dates.next() else {
            if deadline {
                return None;
            }
            continue;
        };
        let label = prefix
            .trim_end()
            .trim_end_matches(['：', ':', '为'])
            .trim_end();
        let marked = DEADLINE_LABELS.contains(&label)
            || label
                .strip_suffix('于')
                .is_some_and(|v| DEADLINE_LABELS.contains(&v));
        let by = tail
            .strip_prefix("之前")
            .or_else(|| tail.strip_prefix('前'));
        // 只接受明确标签或“请在…前完成”一类期限，会议日期和完成记录不推断为期限。
        let directive = matches!(
            label,
            "" | "于"
                | "在"
                | "请在"
                | "请于"
                | "须在"
                | "须于"
                | "需在"
                | "需于"
                | "应在"
                | "应于"
                | "务必在"
                | "务必于"
        );
        if !(marked && deadline_action(tail)
            || directive && matches!(tail, "截止" | "到期")
            || (marked || directive)
                && by.is_some_and(|action| deadline_action(action.trim_start())))
        {
            if deadline {
                return None;
            }
            continue;
        }
        if dates.next().is_some() || found.as_ref().is_some_and(|d| d != &date) {
            return None;
        }
        found = Some(date);
    }
    found
}
