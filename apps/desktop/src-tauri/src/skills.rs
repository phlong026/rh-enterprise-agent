//! 本地技能中心（R08 / T08 / AC08A、AC08B）。
//!
//! 状态机与生效回执对应 PDF《技能生效协议》：installed → pending_activation
//! →（回执校验通过）usable；明确不符 → quarantined。企业强制技能不可停用（AC08B）。
//! 状态全部落 T03 分库，重启保持（AC08A）。

use crate::store::{SkillRow, Store};
use crate::task_state::stable_digest64;

pub const SOURCE_BUILTIN: &str = "builtin";
pub const SOURCE_ENTERPRISE: &str = "enterprise";
pub const SOURCE_PERSONAL: &str = "personal";

pub const STATE_INSTALLED: &str = "installed";
pub const STATE_PENDING: &str = "pending_activation";
pub const STATE_USABLE: &str = "usable";
pub const STATE_QUARANTINED: &str = "quarantined";
pub const STATE_DISABLED: &str = "disabled";

/// 首次打开播种的受控目录：同名技能跨来源共存（AC08A 的数据基础）。
pub fn seed_catalog() -> Vec<SkillRow> {
    fn row(
        id: &str,
        name: &str,
        source: &str,
        version: &str,
        state: &str,
        mandatory: bool,
    ) -> SkillRow {
        SkillRow {
            skill_id: id.to_string(),
            name: name.to_string(),
            source: source.to_string(),
            version: version.to_string(),
            digest: format!("sha:{id}-{version}"),
            state: state.to_string(),
            mandatory,
            activation_request: None,
        }
    }
    vec![
        row("s-weekly", "项目周报", SOURCE_BUILTIN, "1.0.0", STATE_USABLE, false),
        row("s-recon", "财务对账", SOURCE_BUILTIN, "1.0.0", STATE_USABLE, false),
        row("s-review", "合同审阅", SOURCE_ENTERPRISE, "2026.12", STATE_USABLE, true),
        row("s-minutes", "会议纪要", SOURCE_ENTERPRISE, "2026.12", STATE_PENDING, true),
        row("s-weekly-dev", "项目周报", SOURCE_PERSONAL, "0.3.0", STATE_INSTALLED, false),
        row("s-trial-pack", "试用整理包", SOURCE_PERSONAL, "0.1.0", STATE_INSTALLED, false),
    ]
}

/// 技能表为空时播种受控目录；返回播种数量。
pub fn ensure_seeded(store: &Store) -> Result<usize, String> {
    if !store.list_skills().map_err(|e| e.to_string())?.is_empty() {
        return Ok(0);
    }
    let catalog = seed_catalog();
    for skill in &catalog {
        store.upsert_skill(skill).map_err(|e| e.to_string())?;
    }
    Ok(catalog.len())
}

/// 搜索：来源过滤（None = 全部）+ 名称包含匹配；同名技能按来源区分返回（AC08A）。
pub fn search(store: &Store, source: Option<&str>, query: &str) -> Result<Vec<SkillRow>, String> {
    let q = query.trim().to_lowercase();
    Ok(store
        .list_skills()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|s| source.is_none_or(|src| s.source == src))
        .filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q))
        .collect())
}

/// 停用/启用。企业强制技能停用被阻止并说明原因，其余技能不受影响（AC08B）。
pub fn set_enabled(store: &Store, skill_id: &str, enabled: bool) -> Result<SkillRow, String> {
    let skills = store.list_skills().map_err(|e| e.to_string())?;
    let skill = skills
        .iter()
        .find(|s| s.skill_id == skill_id)
        .ok_or_else(|| format!("技能不存在: {skill_id}"))?
        .clone();
    if !enabled && skill.mandatory {
        return Err(format!(
            "「{}」是企业强制技能，不可停用；如有问题请联系企业管理员",
            skill.name
        ));
    }
    let (next_state, next_request) = if enabled {
        if skill.state == STATE_DISABLED {
            // 重新启用回到已安装，需重新生效确认（协议：切回历史版本须获授权）
            (STATE_INSTALLED.to_string(), None)
        } else {
            (skill.state.clone(), skill.activation_request.clone())
        }
    } else {
        // 停用时作废待生效请求，防止迟到回执重新把技能激活为可用（修复 PR#8 P2）
        (STATE_DISABLED.to_string(), None)
    };
    store
        .set_skill_state(&skill.skill_id, &next_state, next_request.as_deref())
        .map_err(|e| e.to_string())?;
    Ok(SkillRow {
        state: next_state,
        activation_request: next_request,
        ..skill
    })
}

/// 请求生效：进入待生效并签发加载请求号（协议：落盘成功只说明有一份包）。
pub fn request_activation(store: &Store, skill_id: &str) -> Result<SkillRow, String> {
    let skills = store.list_skills().map_err(|e| e.to_string())?;
    let skill = skills
        .iter()
        .find(|s| s.skill_id == skill_id)
        .ok_or_else(|| format!("技能不存在: {skill_id}"))?
        .clone();
    let request = format!(
        "act-{:016x}",
        stable_digest64(format!("{}|{}|{}", skill.skill_id, skill.digest, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)).as_bytes())
    );
    store
        .set_skill_state(&skill.skill_id, STATE_PENDING, Some(&request))
        .map_err(|e| e.to_string())?;
    Ok(SkillRow {
        state: STATE_PENDING.to_string(),
        activation_request: Some(request),
        ..skill
    })
}

/// 确认生效回执：须仍处于待生效状态，且请求号与整包摘要都匹配才进入可用；
/// 明确不符即隔离；已停用/非待生效状态拒绝接收迟到回执（修复 PR#8 P2）。
pub fn confirm_receipt(
    store: &Store,
    skill_id: &str,
    request_id: &str,
    digest: &str,
) -> Result<SkillRow, String> {
    let skills = store.list_skills().map_err(|e| e.to_string())?;
    let skill = skills
        .iter()
        .find(|s| s.skill_id == skill_id)
        .ok_or_else(|| format!("技能不存在: {skill_id}"))?
        .clone();

    if skill.state != STATE_PENDING {
        return Err(format!(
            "技能当前状态为「{}」，未在等待生效回执，拒绝迟到回执",
            skill.state
        ));
    }

    let request_ok = skill.activation_request.as_deref() == Some(request_id);
    let digest_ok = skill.digest == digest;
    if !request_ok || !digest_ok {
        store
            .set_skill_state(&skill.skill_id, STATE_QUARANTINED, skill.activation_request.as_deref())
            .map_err(|e| e.to_string())?;
        return Err(format!(
            "生效回执校验失败（请求号{}、摘要{}），技能已隔离",
            if request_ok { "匹配" } else { "不符" },
            if digest_ok { "匹配" } else { "不符" }
        ));
    }
    store
        .set_skill_state(&skill.skill_id, STATE_USABLE, None)
        .map_err(|e| e.to_string())?;
    Ok(SkillRow {
        state: STATE_USABLE.to_string(),
        activation_request: None,
        ..skill
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path(), "local", "default").unwrap();
        ensure_seeded(&store).unwrap();
        (root, store)
    }

    #[test]
    fn ac08a_同名技能不同来源都可见且来源清晰() {
        let (_dir, store) = seeded();
        let hits = search(&store, None, "项目周报").unwrap();
        assert_eq!(hits.len(), 2, "内置与个人各一份同名技能");
        let mut sources: Vec<&str> = hits.iter().map(|s| s.source.as_str()).collect();
        sources.sort_unstable();
        assert_eq!(sources, vec![SOURCE_BUILTIN, SOURCE_PERSONAL]);

        // 分组过滤：只看个人技能
        let personal = search(&store, Some(SOURCE_PERSONAL), "").unwrap();
        assert!(personal.iter().all(|s| s.source == SOURCE_PERSONAL));
    }

    #[test]
    fn ac08a_状态重启保持() {
        let (dir, store) = seeded();
        set_enabled(&store, "s-trial-pack", false).unwrap();
        request_activation(&store, "s-weekly-dev").unwrap();
        drop(store);

        let reopened = Store::open(dir.path(), "local", "default").unwrap();
        let skills = reopened.list_skills().unwrap();
        let pack = skills.iter().find(|s| s.skill_id == "s-trial-pack").unwrap();
        assert_eq!(pack.state, STATE_DISABLED);
        let dev = skills.iter().find(|s| s.skill_id == "s-weekly-dev").unwrap();
        assert_eq!(dev.state, STATE_PENDING);
        assert!(dev.activation_request.is_some());
    }

    #[test]
    fn ac08b_停用企业强制被阻止且其他技能不变() {
        let (_dir, store) = seeded();
        let before = store.list_skills().unwrap();

        let err = set_enabled(&store, "s-review", false).unwrap_err();
        assert!(err.contains("企业强制技能"), "实际: {err}");

        let after = store.list_skills().unwrap();
        assert_eq!(before, after, "被拒绝后任何技能状态不得改变");

        // 非强制技能可正常停用，强制技能不受影响
        set_enabled(&store, "s-trial-pack", false).unwrap();
        let final_skills = store.list_skills().unwrap();
        assert_eq!(
            final_skills.iter().find(|s| s.skill_id == "s-trial-pack").unwrap().state,
            STATE_DISABLED
        );
        assert_eq!(
            final_skills.iter().find(|s| s.skill_id == "s-review").unwrap().state,
            before.iter().find(|s| s.skill_id == "s-review").unwrap().state
        );
    }

    #[test]
    fn 生效回执_请求号或摘要不符即隔离_匹配则可用() {
        let (_dir, store) = seeded();
        let pending = request_activation(&store, "s-minutes").unwrap();
        let request = pending.activation_request.clone().unwrap();

        // 摘要不符 → 隔离
        let err = confirm_receipt(&store, "s-minutes", &request, "sha:篡改").unwrap_err();
        assert!(err.contains("隔离"));
        assert_eq!(
            store.list_skills().unwrap().iter().find(|s| s.skill_id == "s-minutes").unwrap().state,
            STATE_QUARANTINED
        );

        // 重新请求后正确回执 → 可用
        request_activation(&store, "s-minutes").unwrap();
        let request2 = store
            .list_skills()
            .unwrap()
            .iter()
            .find(|s| s.skill_id == "s-minutes")
            .unwrap()
            .activation_request
            .clone()
            .unwrap();
        let digest = store
            .list_skills()
            .unwrap()
            .iter()
            .find(|s| s.skill_id == "s-minutes")
            .unwrap()
            .digest
            .clone();
        let ok = confirm_receipt(&store, "s-minutes", &request2, &digest).unwrap();
        assert_eq!(ok.state, STATE_USABLE);

        // 未知请求号 → 隔离
        request_activation(&store, "s-weekly").unwrap();
        let err = confirm_receipt(&store, "s-weekly", "act-别的请求", "sha:s-weekly-1.0.0").unwrap_err();
        assert!(err.contains("请求号"));
    }

    #[test]
    fn codex_p2_停用技能作废待生效请求并拒绝迟到回执() {
        let (_dir, store) = seeded();
        let pending = request_activation(&store, "s-weekly-dev").unwrap();
        let req_id = pending.activation_request.clone().unwrap();
        let digest = pending.digest.clone();

        let disabled = set_enabled(&store, "s-weekly-dev", false).unwrap();
        assert_eq!(disabled.state, STATE_DISABLED);
        assert!(disabled.activation_request.is_none());

        let err = confirm_receipt(&store, "s-weekly-dev", &req_id, &digest).unwrap_err();
        assert!(err.contains("未在等待生效回执"), "实际: {err}");
        let row = store
            .list_skills()
            .unwrap()
            .into_iter()
            .find(|s| s.skill_id == "s-weekly-dev")
            .unwrap();
        assert_eq!(row.state, STATE_DISABLED, "迟到回执不得覆盖停用状态");
    }
}
