//! 仅传递文件格式统计或经同意的数字汇总。模型不能声明、修改或执行文件操作。
use super::transport;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_never_contains_raw_notes_or_unverified_amounts() {
        let label = "客户文字不外发";
        let p = json!({"net_difference_cents":-8000,"source":label,"needs_review":false});
        assert_eq!(summary("recon", &p).unwrap(), json!({"diff_cents":-8000}));
        assert!(
            summary(
                "recon",
                &json!({"needs_review":true,"net_difference_cents":88})
            )
            .is_err()
        );
        assert!(
            summary(
                "weekly",
                &json!({"metrics":{"actual_pct":101,"planned_pct":1}})
            )
            .is_err()
        );
        assert_eq!(
            summary("minutes", &json!({"actions":[{"text":label}]})).unwrap(),
            json!({"action_count":1})
        );
        assert!(format_counts(&["txt".into(), label.into()]).is_err());
        assert!(proposal("recon,write").is_err());
        assert!(proposal("{\"kind\":\"recon\",\"path\":\"x\"}").is_err());
        assert!(proposal("unknown").is_err());
        assert_eq!(proposal("{\"kind\":\"weekly\"}").unwrap(), "weekly");
        assert!(
            decode(&json!({"choices":[{"message":{"content":"ok"},"finish_reason":"length"}]}))
                .is_err()
        );
    }
    #[test]
    #[ignore = "需手动启动既有回环模型，CI 不启动或下载模型"]
    fn actual_local_model_route_and_facts() {
        let cancelled = || false;
        for (kind, formats, fields) in [
            ("recon", vec!["csv", "xlsx"], json!({"diff_cents":-8000})),
            (
                "weekly",
                vec!["csv", "jpg", "png"],
                json!({"actual_pct":74,"plan_pct":79}),
            ),
            ("minutes", vec!["docx"], json!({"action_count":2})),
        ] {
            let formats = formats.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let (choice, report) = plan(18638, &formats, cancelled).unwrap();
            assert_eq!(choice, kind);
            let answer = advise(18638, &fields, cancelled).unwrap();
            assert!(!answer.text.is_empty());
            println!(
                "LOCAL_REAL {choice} planning_tokens={:?} summary_tokens={:?} {}",
                report.tokens, answer.tokens, answer.text
            );
        }
    }
}

const BAD: &str = "模型未给出完整且可核对的结果。请手动选技能，或检查模型设置";
const UNCONFIRMED: &str = "缺少已核实的汇总数据，未发送给模型";
const PLAN: &str = r#"按以下清单匹配文件种类与数量，选择对应的办公技能。只输出右侧 JSON，不要解释。
{"documents":1,"images":0,"tables":0} → {"kind":"minutes"}
{"documents":0,"images":0,"tables":2} → {"kind":"recon"}
{"documents":0,"images":0,"tables":1} → {"kind":"weekly"}
{"documents":0,"images":1,"tables":1} → {"kind":"weekly"}
{"documents":0,"images":2,"tables":1} → {"kind":"weekly"}
不在清单内则返回 {"kind":"unknown"}。"#;
const ADVICE: &str = "根据 JSON 中的数字生成一句简短中文复核建议，禁止补造人名、日期、原因或文件。diff_cents 为流水减台账的差额，单位分，除以 100 后用元表述。actual_pct 和 plan_pct 分别为实际与计划完成率，差值用百分点。action_count 为需要复核的行动项数量。只描述输入已有的这一类数据，不输出其他内容。";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Answer {
    pub text: String,
    pub tokens: Option<u64>,
}

fn decode(v: &Value) -> Result<Answer, String> {
    let c = &v["choices"][0];
    if c["finish_reason"] != "stop"
        || c["message"]["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty())
    {
        return Err(BAD.into());
    }
    let text = c["message"]["content"].as_str().ok_or(BAD)?.trim();
    if text.is_empty()
        || text.len() > 4096
        || text.chars().any(|c| c.is_control() && !c.is_whitespace())
    {
        return Err(BAD.into());
    }
    Ok(Answer {
        text: text.into(),
        tokens: v["usage"]["total_tokens"].as_u64(),
    })
}

fn complete(
    port: u16,
    task: &str,
    values: &Value,
    cancelled: impl Fn() -> bool,
) -> Result<Answer, String> {
    let body = json!({"model":"default_model","temperature":0,"max_tokens":192,"stream":false,
        "messages":[{"role":"system","content":task},{"role":"user","content":values.to_string()}],
        "chat_template_kwargs":{"enable_thinking":false}});
    let result = transport::request(
        port,
        "/v1/chat/completions",
        None,
        Some(&body),
        90,
        cancelled,
    )?;
    decode(&result)
}

fn format_counts(formats: &[String]) -> Result<Value, String> {
    let (mut tables, mut images, mut documents) = (0, 0, 0);
    if !(1..=3).contains(&formats.len()) {
        return Err("请先选择 1 至 3 个文件".into());
    }
    for ext in formats {
        match &**ext {
            "csv" | "xlsx" => tables += 1,
            "png" | "jpg" | "jpeg" => images += 1,
            "txt" | "md" | "docx" => documents += 1,
            _ => return Err("当前文件类型不支持模型规划".into()),
        }
    }
    Ok(json!({"tables":tables,"images":images,"documents":documents}))
}

fn proposal(text: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Choice {
        kind: String,
    }
    let Choice { kind } = serde_json::from_str(text).map_err(|_| BAD)?;
    if !matches!(kind.as_str(), "weekly" | "recon" | "minutes") {
        return Err(BAD.into());
    }
    Ok(kind)
}

pub(super) fn plan(
    port: u16,
    formats: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<(String, Answer), String> {
    let facts = format_counts(formats)?;
    let result = complete(port, PLAN, &facts, cancelled)?;
    Ok((proposal(&result.text)?, result))
}

pub(super) fn summary(kind: &str, p: &Value) -> Result<Value, String> {
    match kind {
        "recon" if p["needs_review"] == false => {
            let diff = p["net_difference_cents"]
                .as_i64()
                .filter(|v| v.unsigned_abs() <= 100_000_000_000)
                .ok_or(UNCONFIRMED)?;
            Ok(json!({"diff_cents":diff}))
        }
        "weekly" => {
            let m = &p["metrics"];
            for key in ["actual_pct", "planned_pct"] {
                if !m[key].as_f64().is_some_and(|v| (0.0..=100.0).contains(&v)) {
                    return Err(UNCONFIRMED.into());
                }
            }
            Ok(json!({"actual_pct":m["actual_pct"],"plan_pct":m["planned_pct"]}))
        }
        "minutes" => {
            let actions = p["actions"]
                .as_array()
                .filter(|v| v.len() <= 10000)
                .ok_or(UNCONFIRMED)?;
            Ok(json!({"action_count":actions.len()}))
        }
        _ => Err(UNCONFIRMED.into()),
    }
}

pub(super) fn advise(
    port: u16,
    summary: &Value,
    cancelled: impl Fn() -> bool,
) -> Result<Answer, String> {
    complete(port, ADVICE, summary, cancelled)
}
