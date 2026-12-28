//! 按任务匹配技能（R14 / T14 / AC14A、AC14B、V2-06）。
//!
//! 流程：先按主体、岗位、项目与撤权策略过滤（只保留已授权且可使用版本），
//! 再本机排序产出只读清单。名称与描述只留本机，默认不送云（仅标识与版本可外发）。
//! 撤权策略生效后，最近任务、快捷入口与在途任务三个执行点均拒绝并留拦截记录。

use serde::Serialize;

use crate::skills::STATE_USABLE;

/// 目录条目（匹配输入）：状态沿用技能中心状态机（usable 才可被匹配）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillCandidate {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub version: String,
    pub state: String,
    /// 归属主体：具体主体标识，或 "shared" 表示共享
    pub owner: String,
    /// 岗位限制：None / "any" 表示不限，否则必须与当前岗位一致
    pub required_role: Option<String>,
    /// 适用项目：空表示所有项目
    pub projects: Vec<String>,
    pub mandatory: bool,
}

/// 匹配上下文（当前身份与任务输入）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchContext {
    pub subject: String,
    pub role: String,
    pub project: String,
    pub query: String,
    /// 当前有效的撤权策略：被撤权的技能 id 列表（V2-06）
    pub revoked: Vec<String>,
}

/// 匹配命中的技能（只读清单条目）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatchedSkill {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub version: String,
    pub score: u32,
    /// 同名候选冲突：来源或版本不同需显式选择（AC14B）
    pub name_conflict: bool,
}

/// 只读匹配结果：仅本机可用，默认不送云
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatchResult {
    pub candidates: Vec<MatchedSkill>,
    pub notice: Option<String>,
    pub local_only: bool,
}

/// 可外发到模型的技能引用：仅标识与版本，不含名称与描述（默认不送云）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudSkillRef {
    pub skill_id: String,
    pub version: String,
}

/// 撤权拦截记录（V2-06）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InterceptionRecord {
    pub skill_id: String,
    pub entry_point: String,
    pub subject: String,
    pub reason: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InterceptionLog {
    pub records: Vec<InterceptionRecord>,
}

/// 主体过滤：shared 对所有人可见；其余必须与当前主体一致。
fn subject_ok(candidate: &SkillCandidate, ctx: &MatchContext) -> bool {
    candidate.owner == "shared" || candidate.owner == ctx.subject
}

/// 岗位过滤：不限或与当前岗位一致。
fn role_ok(candidate: &SkillCandidate, ctx: &MatchContext) -> bool {
    match &candidate.required_role {
        None => true,
        Some(r) if r == "any" || r.is_empty() => true,
        Some(r) => r == &ctx.role,
    }
}

/// 项目过滤：空声明表示适用于所有项目。
fn project_ok(candidate: &SkillCandidate, ctx: &MatchContext) -> bool {
    candidate.projects.is_empty() || candidate.projects.iter().any(|p| p == &ctx.project)
}

/// 撤权策略：被撤权的技能不可被匹配或调用。
fn revoked(candidate: &SkillCandidate, ctx: &MatchContext) -> bool {
    ctx.revoked.iter().any(|r| r == &candidate.skill_id)
}

/// 中文/英文二元组重叠计分（确定性、无外部依赖）。
fn bigram_overlap(query_lower: &str, text_lower: &str) -> u32 {
    let q_chars: Vec<char> = query_lower.chars().filter(|c| !c.is_whitespace()).collect();
    let t_chars: Vec<char> = text_lower.chars().filter(|c| !c.is_whitespace()).collect();
    if q_chars.len() < 2 || t_chars.len() < 2 {
        return 0;
    }
    let mut seen: Vec<String> = Vec::new();
    let mut score = 0u32;
    for w in t_chars.windows(2) {
        let bg: String = w.iter().collect();
        if seen.contains(&bg) {
            continue;
        }
        seen.push(bg.clone());
        let q_has = q_chars.windows(2).any(|qw| qw[0] == w[0] && qw[1] == w[1]);
        if q_has {
            score += 12;
        }
    }
    score.min(60)
}

/// 本机排序打分：名称命中优先，其次描述重叠；同名冲突不影响分数。
fn score_candidate(candidate: &SkillCandidate, query: &str) -> u32 {
    let q = query.trim().to_lowercase();
    let name = candidate.name.to_lowercase();
    let desc = candidate.description.to_lowercase();
    if q.is_empty() {
        return 0;
    }
    let mut score = 0u32;
    if q.contains(&name) && !name.is_empty() {
        score += 100;
    } else if !q.is_empty() && name.contains(&q) {
        score += 80;
    }
    score += bigram_overlap(&q, &name) + bigram_overlap(&q, &desc);
    score
}

/// 按任务匹配技能：先过滤（主体/岗位/项目/可用状态/撤权），再本机排序。
pub fn match_skills(catalog: &[SkillCandidate], ctx: &MatchContext) -> MatchResult {
    let query = ctx.query.trim();
    let mut denied_role_names: Vec<String> = Vec::new();
    let mut revoked_names: Vec<String> = Vec::new();
    let mut matched: Vec<MatchedSkill> = Vec::new();

    for c in catalog {
        // 状态：只有可使用版本可被匹配；停用/待生效/已隔离/已安装一律不进模型上下文
        if c.state != STATE_USABLE {
            continue;
        }
        // 撤权：优先于其他过滤判定，记下名称便于提示
        if revoked(c, ctx) {
            if query_matches(c, query) {
                revoked_names.push(c.name.clone());
            }
            continue;
        }
        if !subject_ok(c, ctx) || !project_ok(c, ctx) {
            continue;
        }
        if !role_ok(c, ctx) {
            if query_matches(c, query) {
                denied_role_names.push(c.name.clone());
            }
            continue;
        }
        let score = score_candidate(c, query);
        matched.push(MatchedSkill {
            skill_id: c.skill_id.clone(),
            name: c.name.clone(),
            description: c.description.clone(),
            source: c.source.clone(),
            version: c.version.clone(),
            score,
            name_conflict: false,
        });
    }

    // 同名冲突检测（AC14B）：同名候选全部保留并标注，提示显式选择
    let names: Vec<String> = matched.iter().map(|m| m.name.clone()).collect();
    let mut conflict_names: Vec<String> = Vec::new();
    for m in matched.iter_mut() {
        let count = names.iter().filter(|n| **n == m.name).count();
        if count > 1 {
            m.name_conflict = true;
            if !conflict_names.contains(&m.name) {
                conflict_names.push(m.name.clone());
            }
        }
    }

    // 本机排序：分数高优先，其次强制技能，最后按名称/来源/版本稳定排序
    matched.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.version.cmp(&b.version))
    });

    // 无匹配时给出可解释的拒绝/提示
    let mut notice: Option<String> = None;
    if matched.is_empty() {
        if !denied_role_names.is_empty() {
            notice = Some(format!(
                "岗位无权使用：{}（当前岗位：{}）",
                denied_role_names.join("、"),
                ctx.role
            ));
        } else if !revoked_names.is_empty() {
            notice = Some(format!("技能已撤权：{}", revoked_names.join("、")));
        } else if !query.is_empty() {
            notice = Some("没有匹配的已授权技能".to_string());
        }
    } else if !conflict_names.is_empty() {
        notice = Some(format!(
            "存在同名候选：{}，请显式选择来源与版本",
            conflict_names.join("、")
        ));
    } else if matched[0].score == 0 && !query.is_empty() {
        notice = Some("未命中关键词，请显式选择技能".to_string());
    }

    MatchResult {
        candidates: matched,
        notice,
        local_only: true,
    }
}

fn query_matches(c: &SkillCandidate, query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    let q = query.to_lowercase();
    let name = c.name.to_lowercase();
    let desc = c.description.to_lowercase();
    q.contains(&name) || name.contains(&q) || bigram_overlap(&q, &desc) > 0
}

/// 交给模型的上下文清单：只含标识与版本，不含名称、描述或路径（默认不送云）。
pub fn model_context_payload(candidates: &[MatchedSkill]) -> Vec<CloudSkillRef> {
    candidates
        .iter()
        .map(|c| CloudSkillRef {
            skill_id: c.skill_id.clone(),
            version: c.version.clone(),
        })
        .collect()
}

/// 实际执行点复核（V2-06）：撤权、状态、岗位、项目逐项按当前策略重验。
/// 入口点：recent_task（最近任务）/ shortcut（快捷入口）/ inflight（在途任务）。
pub fn attempt_invoke(
    skill: &SkillCandidate,
    ctx: &MatchContext,
    entry_point: &str,
    log: &mut InterceptionLog,
) -> Result<(), String> {
    let reject = |reason: &str, log: &mut InterceptionLog| -> Result<(), String> {
        log.records.push(InterceptionRecord {
            skill_id: skill.skill_id.clone(),
            entry_point: entry_point.to_string(),
            subject: ctx.subject.clone(),
            reason: reason.to_string(),
        });
        Err(format!("{reason}（{}，{}）", skill.name, entry_point))
    };

    if revoked(skill, ctx) {
        return reject("已撤权策略生效，实际执行点拒绝", log);
    }
    if skill.state != STATE_USABLE {
        return reject("技能当前不可使用，实际执行点拒绝", log);
    }
    if !subject_ok(skill, ctx) {
        return reject("主体无权，实际执行点拒绝", log);
    }
    if !role_ok(skill, ctx) {
        return reject("岗位无权，实际执行点拒绝", log);
    }
    if !project_ok(skill, ctx) {
        return reject("项目不适用，实际执行点拒绝", log);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weekly_usable() -> SkillCandidate {
        SkillCandidate {
            skill_id: "s-weekly".into(),
            name: "项目周报".into(),
            description: "用进度表和现场照片生成项目周报".into(),
            source: "builtin".into(),
            version: "2.0.0".into(),
            state: STATE_USABLE.into(),
            owner: "shared".into(),
            required_role: None,
            projects: vec![],
            mandatory: false,
        }
    }

    fn ctx(query: &str) -> MatchContext {
        MatchContext {
            subject: "alice".into(),
            role: "工程".into(),
            project: "云栖庭院".into(),
            query: query.into(),
            revoked: vec![],
        }
    }

    #[test]
    fn ac14a_输入生成工程周报命中已授权周报版本且仅本机() {
        let mut old_disabled = weekly_usable();
        old_disabled.skill_id = "s-weekly-old".into();
        old_disabled.version = "1.0.0".into();
        old_disabled.state = "disabled".into();

        let mut recon = weekly_usable();
        recon.skill_id = "s-recon".into();
        recon.name = "财务对账".into();
        recon.description = "比对我行流水与收款台账".into();

        let catalog = vec![weekly_usable(), old_disabled, recon];
        let out = match_skills(&catalog, &ctx("生成工程周报"));

        assert!(out.local_only, "匹配清单只读且仅本机");
        assert!(!out.candidates.is_empty());
        assert_eq!(out.candidates[0].skill_id, "s-weekly", "命中已授权周报版本");
        assert_eq!(out.candidates[0].version, "2.0.0");
        // 停用旧版不在候选中
        assert!(out.candidates.iter().all(|c| c.skill_id != "s-weekly-old"));
        // 财务对账分数低或为 0
        let recon_hit = out.candidates.iter().find(|c| c.skill_id == "s-recon");
        assert!(recon_hit.map(|c| c.score).unwrap_or(0) < out.candidates[0].score);
    }

    #[test]
    fn ac14b_同名冲突提示显式选择() {
        let personal = SkillCandidate {
            skill_id: "s-weekly-dev".into(),
            name: "项目周报".into(),
            description: "个人版周报".into(),
            source: "personal".into(),
            version: "0.3.0".into(),
            state: STATE_USABLE.into(),
            owner: "alice".into(),
            required_role: None,
            projects: vec![],
            mandatory: false,
        };
        let out = match_skills(&[weekly_usable(), personal], &ctx("生成工程周报"));
        assert_eq!(out.candidates.len(), 2);
        assert!(out.candidates.iter().all(|c| c.name_conflict));
        let notice = out.notice.unwrap();
        assert!(notice.contains("同名候选") && notice.contains("请显式选择"), "实际: {notice}");
    }

    #[test]
    fn ac14b_岗位无权被拒绝且停用项不进模型上下文() {
        let mut finance_only = weekly_usable();
        finance_only.skill_id = "s-ledger".into();
        finance_only.name = "账簿核对".into();
        finance_only.description = "财务岗位专用账簿核对".into();
        finance_only.required_role = Some("财务".into());

        let mut disabled = weekly_usable();
        disabled.skill_id = "s-disabled".into();
        disabled.state = "disabled".into();

        let out = match_skills(&[finance_only.clone(), disabled.clone()], &ctx("核对账簿"));
        // 无可用候选，且提示岗位无权
        assert!(out.candidates.iter().all(|c| c.skill_id != "s-ledger"));
        let notice = out.notice.unwrap();
        assert!(notice.contains("岗位无权"), "实际: {notice}");

        // 财务岗位可命中
        let mut finance_ctx = ctx("核对账簿");
        finance_ctx.role = "财务".into();
        let ok = match_skills(&[finance_only], &finance_ctx);
        assert_eq!(ok.candidates[0].skill_id, "s-ledger");

        // 停用项不在候选，也不出现在模型上下文载荷
        let disabled_only = match_skills(&[disabled], &ctx("周报"));
        assert!(disabled_only.candidates.is_empty());
        let payload = model_context_payload(&disabled_only.candidates);
        assert!(payload.is_empty());

        // 正常候选的模型载荷只有标识与版本，不含名称/描述
        let normal = match_skills(&[weekly_usable()], &ctx("生成工程周报"));
        let payload = model_context_payload(&normal.candidates);
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("s-weekly") && json.contains("2.0.0"));
        assert!(!json.contains("项目周报"), "名称默认不送云");
        assert!(!json.contains("进度表"), "描述默认不送云");
    }

    #[test]
    fn 按主体与项目过滤() {
        let mut bob_only = weekly_usable();
        bob_only.skill_id = "s-bob".into();
        bob_only.owner = "bob".into();

        let mut other_project = weekly_usable();
        other_project.skill_id = "s-other".into();
        other_project.projects = vec!["望山别院".into()];

        let out = match_skills(&[bob_only, other_project, weekly_usable()], &ctx("生成工程周报"));
        assert_eq!(out.candidates.len(), 1);
        assert_eq!(out.candidates[0].skill_id, "s-weekly");

        let mut right_project = ctx("生成工程周报");
        right_project.project = "望山别院".into();
        let out2 = match_skills(
            &[SkillCandidate {
                skill_id: "s-other".into(),
                name: "项目周报".into(),
                description: "望山别院专用".into(),
                source: "enterprise".into(),
                version: "1.0.0".into(),
                state: STATE_USABLE.into(),
                owner: "shared".into(),
                required_role: None,
                projects: vec!["望山别院".into()],
                mandatory: false,
            }],
            &right_project,
        );
        assert_eq!(out2.candidates.len(), 1);
    }

    #[test]
    fn v2_06_注入撤权策略后三个入口的调用均被拒绝并留拦截记录() {
        let skill = weekly_usable();
        let mut log = InterceptionLog::default();

        // 撤权前：正常可调用
        attempt_invoke(&skill, &ctx("生成工程周报"), "recent_task", &mut log).unwrap();
        assert!(log.records.is_empty());

        // 注入有效撤权策略（技能被撤权）
        let mut revoked_ctx = ctx("生成工程周报");
        revoked_ctx.revoked = vec!["s-weekly".into()];

        // 匹配清单不再给出该技能
        let out = match_skills(&[skill.clone()], &revoked_ctx);
        assert!(out.candidates.is_empty());
        assert!(out.notice.unwrap().contains("已撤权"));

        // 三个入口尝试调用：全部拒绝
        for entry in ["recent_task", "shortcut", "inflight"] {
            let err = attempt_invoke(&skill, &revoked_ctx, entry, &mut log).unwrap_err();
            assert!(err.contains("已撤权"), "实际: {err}");
        }
        // 保留拦截记录：三条，含入口与原因
        assert_eq!(log.records.len(), 3);
        for (i, entry) in ["recent_task", "shortcut", "inflight"].iter().enumerate() {
            assert_eq!(log.records[i].entry_point, *entry);
            assert_eq!(log.records[i].skill_id, "s-weekly");
            assert_eq!(log.records[i].subject, "alice");
            assert!(log.records[i].reason.contains("撤权"));
        }
    }

    #[test]
    fn 空查询返回全部可用授权技能且分数为零() {
        let out = match_skills(&[weekly_usable()], &ctx(""));
        assert_eq!(out.candidates.len(), 1);
        assert_eq!(out.candidates[0].score, 0);
        assert!(out.notice.is_none());
    }
}
