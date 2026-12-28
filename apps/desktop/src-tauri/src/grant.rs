//! 一次性文件与动作授权（R17 / T17 / AC17A、AC17B、V2-05、V2-08）。
//!
//! 宿主绑定身份、任务、版本、最终参数、输入、资源、草稿、目标及到期时间，
//! 提交前逐项复核；任何一项变化都拒绝且目标零写入。
//! 动作授权一次性消费：成功提交即失效，不可复用。
//! 最终参数做类型化规范化：数值与同形文本（100 vs "100"）必不相等（V2-08）。

use std::collections::BTreeMap;

use serde::Serialize;

// ---- 文件句柄授权（AC17A）----

/// 一次性文件读取授权：绑定主体、任务与唯一允许路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileGrant {
    pub grant_id: String,
    pub subject: String,
    pub task_id: String,
    /// 唯一允许读取的路径（同目录其他文件不在授权范围）
    pub allowed_path: String,
    pub expires_at: u64,
    pub consumed: bool,
}

/// 受控读取：仅授权路径可读；越权、过期、消费后、身份不符一律拒绝。
pub fn read_with_grant(
    grant: &FileGrant,
    subject: &str,
    path: &str,
    now: u64,
    fs: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    if grant.consumed {
        return Err("文件句柄授权已消费或已吊销".into());
    }
    if now > grant.expires_at {
        return Err("文件授权已到期".into());
    }
    if subject != grant.subject {
        return Err(format!("身份不符，拒绝读取: {subject}"));
    }
    if path != grant.allowed_path {
        return Err(format!("未授权访问：仅授权读取指定文件，拒绝 {path}"));
    }
    fs.get(path)
        .cloned()
        .ok_or_else(|| format!("文件不存在: {path}"))
}

// ---- 动作参数（V2-08 同形文本与规范化金额）----

/// 动作参数值：类型化，数值与同形文本不相等。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamValue {
    /// 规范化金额（分）
    AmountCents(i64),
    /// 文本（即使内容长得像数字，也与数值类型不等价）
    Text(String),
    /// 计数
    Count(i64),
}

/// 最终参数集合（键有序，规范化稳定）。
pub type ActionParams = BTreeMap<String, ParamValue>;

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('=', "\\=")
}

/// 规范化最终参数：类型前缀 + 转义；`AmountCents(100)` ≠ `Text("100")`。
pub fn canonical_params(params: &ActionParams) -> String {
    let mut parts = Vec::new();
    for (k, v) in params {
        let val = match v {
            ParamValue::AmountCents(c) => format!("cents:{c}"),
            ParamValue::Text(t) => format!("text:{}", escape(t)),
            ParamValue::Count(n) => format!("count:{n}"),
        };
        parts.push(format!("{}={}", escape(k), val));
    }
    parts.join("|")
}

// ---- 一次性动作授权（AC17B、V2-05、V2-08）----

/// 动作授权：绑定身份、任务、版本、最终参数、输入、资源、草稿、目标与到期时间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionGrant {
    pub grant_id: String,
    pub subject: String,
    pub task_id: String,
    pub skill_version: String,
    pub action: String,
    /// 审批时确定的规范化最终参数（canonical_params 输出）
    pub final_params: String,
    pub input_digest: String,
    /// 资源摘要（母版/图片）；仅替换母版也使其变化（V2-05）
    pub resource_digest: String,
    pub draft_digest: String,
    pub target: String,
    pub expires_at: u64,
    pub consumed: bool,
}

/// 提交动作时的实际尝试（执行点重验对象）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantAttempt {
    pub grant_id: String,
    pub subject: String,
    pub task_id: String,
    pub skill_version: String,
    pub action: String,
    pub params: ActionParams,
    pub input_digest: String,
    pub resource_digest: String,
    pub draft_digest: String,
    pub target: String,
    pub now: u64,
}

/// 副作用账本：目标写入次数与计费请求数（拒绝时均为零）。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct WriteLedger {
    pub writes: u32,
    pub billed_requests: u32,
}

/// 提交前复核：九项绑定 + 一次性 + 到期，任一不符即拒绝。
pub fn verify_attempt(grant: &ActionGrant, attempt: &GrantAttempt) -> Result<(), String> {
    if grant.consumed {
        return Err("一次性授权已消费或已吊销，拒绝复用".into());
    }
    if attempt.now > grant.expires_at {
        return Err("授权已到期，拒绝执行".into());
    }
    if attempt.grant_id != grant.grant_id {
        return Err("授权句柄不符".into());
    }
    if attempt.subject != grant.subject {
        return Err("身份不符：换用户后不得复用凭证".into());
    }
    if attempt.task_id != grant.task_id {
        return Err("任务不符".into());
    }
    if attempt.skill_version != grant.skill_version {
        return Err("技能版本不符".into());
    }
    if attempt.action != grant.action {
        return Err("动作不符".into());
    }
    if attempt.target != grant.target {
        return Err("目标已变更：与审批目标不符，执行点拒绝".into());
    }
    if attempt.input_digest != grant.input_digest {
        return Err("原件已变化：输入摘要不符，拒绝执行".into());
    }
    if attempt.resource_digest != grant.resource_digest {
        return Err("资源摘要已变化：原审批作废，须重新审批".into());
    }
    if attempt.draft_digest != grant.draft_digest {
        return Err("草稿已变化：原审批作废，须重新审批".into());
    }
    let canonical = canonical_params(&attempt.params);
    if canonical != grant.final_params {
        return Err(format!(
            "最终参数与审批不符（期望 {}，实际 {}），执行点拒绝",
            grant.final_params, canonical
        ));
    }
    Ok(())
}

/// 提交动作：复核通过才写入并消费授权（一次性）；失败零写入零计费。
pub fn submit_action(
    grant: &mut ActionGrant,
    attempt: &GrantAttempt,
    ledger: &mut WriteLedger,
) -> Result<(), String> {
    verify_attempt(grant, attempt)?;
    grant.consumed = true;
    ledger.writes += 1;
    Ok(())
}

/// 吊销句柄：停用后续写入（回退动作）。
pub fn revoke_grant(grant: &mut ActionGrant) {
    grant.consumed = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ActionParams {
        let mut p = BTreeMap::new();
        p.insert("amount".to_string(), ParamValue::AmountCents(10_000));
        p.insert("target".to_string(), ParamValue::Text("outputs/report.docx".into()));
        p
    }

    fn make_grant() -> ActionGrant {
        ActionGrant {
            grant_id: "gr-001".into(),
            subject: "alice".into(),
            task_id: "t-weekly".into(),
            skill_version: "s-weekly@2.0.0".into(),
            action: "finalize".into(),
            final_params: canonical_params(&params()),
            input_digest: "in-d1".into(),
            resource_digest: "res-d1".into(),
            draft_digest: "draft-d1".into(),
            target: "outputs/report.docx".into(),
            expires_at: 10_000,
            consumed: false,
        }
    }

    fn make_attempt() -> GrantAttempt {
        GrantAttempt {
            grant_id: "gr-001".into(),
            subject: "alice".into(),
            task_id: "t-weekly".into(),
            skill_version: "s-weekly@2.0.0".into(),
            action: "finalize".into(),
            params: params(),
            input_digest: "in-d1".into(),
            resource_digest: "res-d1".into(),
            draft_digest: "draft-d1".into(),
            target: "outputs/report.docx".into(),
            now: 5_000,
        }
    }

    #[test]
    fn ac17a_仅授权A读取可读A不能访问同目录B() {
        let mut fs = BTreeMap::new();
        fs.insert("samples/A.xlsx".to_string(), b"AAA".to_vec());
        fs.insert("samples/B.xlsx".to_string(), b"BBB".to_vec());
        fs.insert("samples/sub/C.xlsx".to_string(), b"CCC".to_vec());

        let grant = FileGrant {
            grant_id: "fg-1".into(),
            subject: "alice".into(),
            task_id: "t-1".into(),
            allowed_path: "samples/A.xlsx".into(),
            expires_at: 10_000,
            consumed: false,
        };

        // 授权 A：可读
        assert_eq!(read_with_grant(&grant, "alice", "samples/A.xlsx", 5_000, &fs).unwrap(), b"AAA");
        // 同目录 B：拒绝
        let err = read_with_grant(&grant, "alice", "samples/B.xlsx", 5_000, &fs).unwrap_err();
        assert!(err.contains("未授权访问"), "实际: {err}");
        // 子目录 C 也拒绝
        assert!(read_with_grant(&grant, "alice", "samples/sub/C.xlsx", 5_000, &fs).is_err());
        // 换用户拒绝
        assert!(read_with_grant(&grant, "bob", "samples/A.xlsx", 5_000, &fs).is_err());
        // 到期拒绝
        assert!(read_with_grant(&grant, "alice", "samples/A.xlsx", 20_000, &fs).is_err());
    }

    #[test]
    fn ac17b_换用户换目标或原件变化后复用凭证均拒绝且目标零写入() {
        let mut grant = make_grant();
        let base = make_attempt();
        let mut ledger = WriteLedger::default();

        // 换用户
        let mut a = base.clone();
        a.subject = "bob".into();
        assert!(submit_action(&mut grant, &a, &mut ledger).is_err());
        assert_eq!(ledger.writes, 0);

        // 换目标
        let mut a = base.clone();
        a.target = "outputs/other.docx".into();
        assert!(submit_action(&mut grant, &a, &mut ledger).is_err());
        assert_eq!(ledger.writes, 0);

        // 原件（输入）变化
        let mut a = base.clone();
        a.input_digest = "in-d2".into();
        assert!(submit_action(&mut grant, &a, &mut ledger).is_err());
        assert_eq!(ledger.writes, 0);

        // 以上失败均未消费授权；原始一致尝试仍可成功一次
        assert!(!grant.consumed);
        submit_action(&mut grant, &base, &mut ledger).unwrap();
        assert_eq!(ledger.writes, 1);
        assert!(grant.consumed);
        // 复用同一凭证：拒绝（一次性）
        assert!(submit_action(&mut grant, &base, &mut ledger).is_err());
        assert_eq!(ledger.writes, 1);
    }

    #[test]
    fn v2_05_仅替换母版或图片后原审批作废原件未写入() {
        let mut grant = make_grant();
        let mut asset_changed = make_attempt();
        // 主文档（草稿/输入/目标）不变，仅资源摘要变化（母版/图片被替换）
        asset_changed.resource_digest = "res-d2".into();
        let mut ledger = WriteLedger::default();

        let err = submit_action(&mut grant, &asset_changed, &mut ledger).unwrap_err();
        assert!(err.contains("资源摘要已变化"), "实际: {err}");
        assert!(err.contains("重新审批"));
        assert_eq!(ledger.writes, 0, "原件未写入");
        assert!(!grant.consumed, "审批作废但未消费");

        // 用新资源摘要重新审批（新 grant）→ 可正常提交
        let mut regrant = make_grant();
        regrant.grant_id = "gr-002".into();
        regrant.resource_digest = "res-d2".into();
        let mut retry = asset_changed.clone();
        retry.grant_id = "gr-002".into();
        submit_action(&mut regrant, &retry, &mut ledger).unwrap();
        assert_eq!(ledger.writes, 1);
    }

    #[test]
    fn v2_08_上游预检允许后更换目标或同形文本或金额变化均拒绝且零写入零计费() {
        let mut grant = make_grant();
        let base = make_attempt();
        let mut ledger = WriteLedger::default();

        // 更换目标
        let mut change_target = base.clone();
        change_target.target = "outputs/hijack.docx".into();
        assert!(submit_action(&mut grant, &change_target, &mut ledger).is_err());

        // 数值改成同形文本：AmountCents(10000) → Text("10000")
        let mut same_look_text = base.clone();
        same_look_text.params.insert("amount".to_string(), ParamValue::Text("10000".into()));
        let err = submit_action(&mut grant, &same_look_text, &mut ledger).unwrap_err();
        assert!(err.contains("最终参数与审批不符"), "实际: {err}");

        // 改变规范化后的金额：10000 分 → 10001 分
        let mut amount_changed = base.clone();
        amount_changed
            .params
            .insert("amount".to_string(), ParamValue::AmountCents(10_001));
        assert!(submit_action(&mut grant, &amount_changed, &mut ledger).is_err());

        // 所有拒绝均未写入、未新增计费
        assert_eq!(ledger.writes, 0);
        assert_eq!(ledger.billed_requests, 0);

        // 原参数一致 → 通过一次
        submit_action(&mut grant, &base, &mut ledger).unwrap();
        assert_eq!(ledger.writes, 1);
    }

    #[test]
    fn 参数规范化区分类型与转义() {
        let mut p1 = BTreeMap::new();
        p1.insert("amount".to_string(), ParamValue::AmountCents(100));
        let mut p2 = BTreeMap::new();
        p2.insert("amount".to_string(), ParamValue::Text("100".into()));
        assert_ne!(canonical_params(&p1), canonical_params(&p2));

        // 键顺序无关
        let mut a = BTreeMap::new();
        a.insert("b".to_string(), ParamValue::Count(1));
        a.insert("a".to_string(), ParamValue::Text("x".into()));
        let mut b = BTreeMap::new();
        b.insert("a".to_string(), ParamValue::Text("x".into()));
        b.insert("b".to_string(), ParamValue::Count(1));
        assert_eq!(canonical_params(&a), canonical_params(&b));

        // 特殊字符转义不产生碰撞
        let mut c = BTreeMap::new();
        c.insert("k".to_string(), ParamValue::Text("a|b=c".into()));
        assert!(canonical_params(&c).contains("a\\|b\\=c"));
    }

    #[test]
    fn 吊销后不可写入且到期拒绝() {
        let mut grant = make_grant();
        let base = make_attempt();
        let mut ledger = WriteLedger::default();

        revoke_grant(&mut grant);
        assert!(submit_action(&mut grant, &base, &mut ledger).is_err());
        assert_eq!(ledger.writes, 0);

        let mut expired_grant = make_grant();
        let mut late = base.clone();
        late.now = 10_001;
        assert!(submit_action(&mut expired_grant, &late, &mut ledger).is_err());
        assert_eq!(ledger.writes, 0);
    }
}
