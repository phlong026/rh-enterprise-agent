//! 技能只能给材料检查、草稿排版和复核清单传入参数。先预审整个计划，
//! 再逐步执行并持久化真实回执。所有产物均留在内存，直至完整校验成功。
use super::*;
use crate::{
    batch::{ActionKind, BatchExecutor, ProposedAction, action_signature},
    grant::ParamValue,
    skill_runtime::WorkflowStep as Tool,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    label: String,
    receipt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Batch {
    pub digest: String,
    pub started: u64,
    pub(super) actions: Vec<String>,
    pub completed: Vec<Receipt>,
    pub rejected: String,
    pub checklist: Vec<String>,
    pub confirmed: bool,
}

#[derive(Serialize)]
enum Action {
    Read,
    Step(Tool),
    Build,
    Verify,
}

pub(super) const VERIFY: &str = "独立复核草稿关键数据";

impl Action {
    fn label(&self) -> String {
        match self {
            Self::Read => "核对所选原件的内容摘要".into(),
            Self::Build => "生成本机办公草稿".into(),
            Self::Verify => VERIFY.into(),
            Self::Step(step) => match step {
                Tool::RequireColumns { source, .. } => format!("检查表格 {source} 的必需列"),
                Tool::RequirePhotos { count } => format!("检查 {count} 张现场照片"),
                Tool::SetSlide { page, .. } => format!("核对第 {page} 页标题与说明"),
                Tool::CheckProgress { lag_pp } => format!("判断进度是否落后至少 {lag_pp} 个百分点"),
                Tool::CheckOwners => "核实行动项是否指定责任人".into(),
                Tool::CheckVariance { limit_cents } => {
                    format!("按 {limit_cents} 分阈值检查净差绝对值")
                }
                Tool::AddChecklist { .. } => "加入人工检查项".into(),
            },
        }
    }

    fn unavailable(&self, files: &[FileInfo]) -> Option<String> {
        match self {
            Self::Step(Tool::RequireColumns { source, .. }) => {
                let valid = files
                    .get(source - 1)
                    .is_some_and(|f| matches!(office::extension(&f.name).as_str(), "csv" | "xlsx"));
                (!valid).then(|| format!("请将第 {source} 份材料更换为所需的 CSV 或 XLSX 表格"))
            }
            Self::Step(Tool::RequirePhotos { count }) => {
                let photos = files
                    .iter()
                    .skip(1)
                    .filter(|f| {
                        matches!(office::extension(&f.name).as_str(), "png" | "jpg" | "jpeg")
                    })
                    .count();
                (photos < *count)
                    .then(|| format!("技能要求至少 {count} 张现场照片，当前仅有 {photos} 张"))
            }
            _ => None,
        }
    }
}

/// 允许的材料组合互斥。先绑定本机候选技能，模型只能在通过预检后提出一致的建议。
pub(super) fn automatic_skill_id(files: &[FileInfo]) -> Result<&'static str, String> {
    let table = |f: &FileInfo| matches!(office::extension(&f.name).as_str(), "csv" | "xlsx");
    match files {
        [a, b] if table(a) && table(b) => Ok("builtin-recon"),
        [doc] if matches!(office::extension(&doc.name).as_str(), "txt" | "md" | "docx") => {
            Ok("builtin-minutes")
        }
        [sheet, photos @ ..]
            if table(sheet)
                && photos.len() <= 2
                && photos.iter().all(|f| {
                    matches!(office::extension(&f.name).as_str(), "png" | "jpg" | "jpeg")
                }) =>
        {
            Ok("builtin-weekly")
        }
        _ => Err("当前材料组合不支持模型规划，请核对所选文件和顺序".into()),
    }
}

fn reject(r: &mut Record, key: &str, reason: String) -> String {
    if !r.denied_inputs.iter().any(|denied| denied == key) {
        r.denied_inputs.push(key.to_owned());
    }
    let message = format!("整批预审未通过，{reason}。没有执行任何一步");
    if let Some(batch) = &mut r.job.batch {
        batch.rejected = reason;
    }
    message
}

fn plan(steps: Vec<Tool>) -> Vec<Action> {
    let (before, after): (Vec<_>, Vec<_>) = steps.into_iter().partition(|s| {
        matches!(
            s,
            Tool::RequireColumns { .. } | Tool::RequirePhotos { .. } | Tool::SetSlide { .. }
        )
    });
    let mut actions = vec![Action::Read];
    actions.extend(before.into_iter().map(Action::Step));
    actions.push(Action::Build);
    actions.push(Action::Verify);
    actions.extend(after.into_iter().map(Action::Step));
    actions
}

fn preflight(
    root: &Path,
    r: &mut Record,
    skill: &ResolvedSkill,
    actions: &[Action],
) -> Result<String, String> {
    if !skill.project.is_empty() && skill.project != r.job.head.project {
        return Err("技能限定了其他项目，请核对项目或更换技能".into());
    }
    // 保留旧版仅按技能和文件拦截的记录。新版同时绑定参数和可信步骤，允许改正必填项。
    let legacy = sha256_hex(encoded(&(&r.job.skill, &r.job.head.files))?.as_bytes());
    let key =
        sha256_hex(encoded(&("rh-office-input-v2", &legacy, &r.job.options, actions))?.as_bytes());
    let policy = super::super::managed_skill_policy(root)?.map(|p| p.revocation_seq);
    let digest = sha256_hex(
        encoded(&(
            "rh-office-plan-v1",
            &r.job.head.id,
            r.job.head.revision + 1,
            &key,
            policy,
            &r.job.options,
            actions,
        ))?
        .as_bytes(),
    );
    r.job.batch = Some(Batch {
        digest: digest.clone(),
        started: r.job.head.generation,
        actions: actions.iter().map(Action::label).collect(),
        ..Batch::default()
    });
    if r.denied_inputs.contains(&key) || r.denied_inputs.contains(&legacy) {
        let message = "相同技能和材料的批次已拒绝。请更正材料或参数后再试，未请求模型";
        r.job.batch.as_mut().ok_or(INVALID)?.rejected = message.into();
        return Err(message.into());
    }
    let mut executor = BatchExecutor::new();
    let mut items = Vec::new();
    let mut denied = None;
    for (n, action) in actions.iter().enumerate() {
        let item = ProposedAction {
            action_id: format!("step-{}", n + 1),
            kind: ActionKind::ReadOnly,
            target: action.label(),
            params: BTreeMap::from([
                ("plan".into(), ParamValue::Text(digest.clone())),
                ("step".into(), ParamValue::Count(n as i64)),
            ]),
            atomic_group: Some(digest.clone()),
            missing_items: vec![],
        };
        if let Some(reason) = action.unavailable(&r.job.head.files) {
            denied.get_or_insert(reason);
            executor.denied_signatures.push(action_signature(&item));
        }
        items.push(item);
    }
    let (accepted, refused) = executor.pre_review(&items, &BTreeMap::new());
    if !refused.is_empty() || accepted.len() != items.len() {
        return Err(reject(
            r,
            &key,
            denied.unwrap_or_else(|| "有步骤未获准".to_owned()),
        ));
    }
    // 岗位调整后由刷新后的策略重新判断。临时离线或权限变化不永久作废输入。
    let permission = (|| {
        if matches!(skill.kind.as_str(), "weekly" | "recon") {
            session::check_tool(root, "inspect_table_header")?;
        }
        session::check_tool(root, "validate_office_result")
    })();
    if let Err(reason) = &permission {
        r.job.batch.as_mut().ok_or(INVALID)?.rejected = reason.clone();
    }
    permission.map(|()| key)
}

fn check_inputs(step: &Tool, prepared: &office::Prepared<'_>) -> Result<(), String> {
    match step {
        Tool::RequireColumns { source, columns } => {
            let header = prepared.header(*source).ok_or("表格缺少标题行")?;
            for column in columns {
                if header.iter().filter(|s| s.trim() == column).count() != 1 {
                    return Err(format!("表格 {source} 标题行必须包含唯一的「{column}」列"));
                }
            }
        }
        Tool::RequirePhotos { count } if prepared.photo_count() < *count => {
            return Err(format!(
                "请提供至少 {count} 张可读取的 PNG 或 JPEG 现场照片"
            ));
        }
        _ => {}
    }
    Ok(())
}

fn set_slide(options: &mut OfficeOptions, page: usize, title: &str, note: &str) {
    let set = |items: &mut Vec<String>, text: &str| {
        if !text.is_empty() {
            items.resize(6, String::new());
            if items[page - 1].trim().is_empty() {
                items[page - 1] = text.to_owned();
            }
        }
    };
    set(&mut options.page_titles, title);
    set(&mut options.page_notes, note);
}

/// 在独立的参数副本中验证所有排版要求，失败时不把半成品或未执行步骤写回任务。
fn prepare<'a>(
    skill: &ResolvedSkill,
    actions: &[Action],
    files: &'a [(String, Vec<u8>)],
    options: &OfficeOptions,
) -> Result<office::Prepared<'a>, String> {
    let mut options = options.clone();
    for action in actions {
        if let Action::Step(Tool::SetSlide { page, title, note }) = action {
            set_slide(&mut options, *page, title, note);
        }
    }
    let prepared = office::prepare(&skill.kind, files, &options)?;
    for action in actions {
        if let Action::Step(step) = action {
            check_inputs(step, &prepared)?;
        }
    }
    Ok(prepared)
}

fn apply(
    step: &Tool,
    prepared: Option<&office::Prepared<'_>>,
    job: &mut Job,
    draft: Option<&office::Draft>,
) -> Result<(), String> {
    let preview = || draft.map(|d| &d.preview).ok_or(INVALID);
    let list = &mut job.batch.as_mut().ok_or(INVALID)?.checklist;
    match step {
        Tool::RequireColumns { .. } | Tool::RequirePhotos { .. } => {
            check_inputs(step, prepared.ok_or(INVALID)?)?;
        }
        Tool::SetSlide { page, title, note } => {
            set_slide(&mut job.options, *page, title, note);
        }
        Tool::CheckProgress { lag_pp } => {
            let delta = preview()?["metrics"]["vs_planned_pp"]
                .as_f64()
                .ok_or(INVALID)?;
            if -delta >= f64::from(*lag_pp) {
                list.push(format!("实际比计划落后 {} 个百分点，达到 {lag_pp} 个百分点的提醒线。请核实进度及纠偏安排。",-delta));
            }
        }
        Tool::CheckVariance { limit_cents } => {
            let value = preview()?;
            if value["needs_review"] == false {
                let diff = value["net_difference_cents"]
                    .as_i64()
                    .ok_or(INVALID)?
                    .unsigned_abs();
                if diff >= *limit_cents as u64 {
                    let yuan = |n: u64| format!("{}.{:02}", n / 100, n % 100);
                    list.push(format!(
                        "净差绝对值 {} 元，达到 {} 元的提醒线。请核对差异明细。",
                        yuan(diff),
                        yuan(*limit_cents as u64)
                    ));
                }
            }
        }
        Tool::CheckOwners => {
            let count = preview()?["actions"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .filter(|a| {
                    a["owner"]
                        .as_str()
                        .is_none_or(|s| s.trim().is_empty() || s == "待补")
                })
                .count();
            if count > 0 {
                list.push(format!(
                    "{count} 项行动尚无明确责任人。请确认保留待补标记。"
                ));
            }
        }
        Tool::AddChecklist { text } => list.push(text.clone()),
    }
    Ok(())
}

fn checkpoint(
    root: &Path,
    scope: &str,
    store: &Store,
    r: &mut Record,
    label: &str,
    artifact_digest: &str,
) -> Result<(), String> {
    let batch = r.job.batch.as_mut().ok_or(INVALID)?;
    let receipt = sha256_hex(
        encoded(&(
            "rh-office-step-v1",
            &batch.digest,
            batch.completed.len(),
            label,
            &batch.checklist,
            artifact_digest,
            &r.job.options,
        ))?
        .as_bytes(),
    );
    batch.completed.push(Receipt {
        label: label.to_owned(),
        receipt,
    });
    session::with_current(root, scope, || {
        persist(store, r, "preparing", "batch.completed_step", label, None)
    })
}

pub(super) fn execute_checked(
    root: &Path,
    scope: &str,
    rt: &Runtime,
    store: &Store,
    r: &mut Record,
    port: Option<u16>,
    mut after_step: impl FnMut(usize) -> Result<(), String>,
) -> Result<(office::Draft, bool), String> {
    let skill = r.job.skill.clone().ok_or(INVALID)?;
    let actions = plan(skill_runtime::workflow(root, &skill)?);
    let key = preflight(root, r, &skill, &actions)?;
    let cancelled = || !current(store, root, scope, &r.job.head.id, r.job.head.generation);
    let mut files = Vec::with_capacity(r.sources.len());
    for item in &r.sources {
        if cancelled() {
            return Err(STALE.into());
        }
        files.push((item.info.name.clone(), item.read()?));
    }
    let checked = prepare(&skill, &actions, &files, &r.job.options);
    let mut prepared = match checked {
        Ok(inputs) => Some(inputs),
        Err(reason) => return Err(reject(r, &key, reason)),
    };
    skill_runtime::resolve_pinned(root, &skill)?;
    if cancelled() {
        return Err(STALE.into());
    }
    let expected = if let Some(port) = port {
        let formats = files
            .iter()
            .map(|(name, _)| office::extension(name))
            .collect::<Vec<_>>();
        session::with_current(root, scope, || {
            persist(
                store,
                r,
                "preparing",
                "model.planning",
                "材料预审通过，向本机模型核对处理方案",
                None,
            )
        })?;
        let cancelled = || !current(store, root, scope, &r.job.head.id, r.job.head.generation);
        let (kind, response) = model::plan(port, &formats, cancelled)?;
        if kind != skill.kind {
            return Err("模型建议与指定技能冲突。请核对文件后使用指定技能".into());
        }
        let expected = rt.plan(root, &kind, &formats)?;
        // 模型等待期间用户可以取消、停用技能或替换原件。复核摘要后仍使用原先已解析的快照。
        if cancelled() {
            return Err(STALE.into());
        }
        skill_runtime::resolve_pinned(root, &skill)?;
        for item in &r.sources {
            item.read()?;
        }
        r.job.planning = Some(Planning {
            kind,
            tokens: response.tokens,
        });
        r.step(format!(
            "本机模型按文件类型规划，已校验提案（{}）",
            response
                .tokens
                .map(|n| format!("{n} tokens"))
                .unwrap_or_else(|| "用量未返回".into())
        ));
        Some(expected)
    } else {
        None
    };
    session::with_current(root, scope, || {
        persist(
            store,
            r,
            "preparing",
            "batch.approved",
            &format!("整批预审通过，共 {} 步，仅生成本机草稿", actions.len()),
            None,
        )
    })?;
    let mut draft = None;
    let mut verified = false;
    let mut artifact_digest = String::new();
    for (index, action) in actions.iter().enumerate() {
        if !current(store, root, scope, &r.job.head.id, r.job.head.generation) {
            return Err(STALE.into());
        }
        let mut label = action.label();
        match action {
            Action::Read => {
                label = format!("已核对 {} 份原件的内容摘要", files.len());
            }
            Action::Step(step) => apply(step, prepared.as_ref(), &mut r.job, draft.as_ref())?,
            Action::Build => {
                let built = prepared.take().ok_or(INVALID)?.render()?;
                if expected.as_ref().is_some_and(|ext| ext != &built.extension) {
                    return Err(UNSAFE.into());
                }
                artifact_digest = sha256_hex(&built.bytes);
                draft = Some(built);
            }
            Action::Verify => {
                let d = draft.as_ref().ok_or(INVALID)?;
                verified = rt.verify(root, &skill.kind, d)?;
                if !verified && d.can_finalize {
                    return Err(UNSAFE.into());
                }
                label = if verified {
                    "独立办公进程已复核数值或行动编号".into()
                } else {
                    "有待复核的单据，未确认净差".into()
                };
            }
        }
        checkpoint(root, scope, store, r, &label, &artifact_digest)?;
        after_step(index + 1)?;
    }
    skill_runtime::resolve_pinned(root, &skill)?;
    Ok((draft.ok_or(INVALID)?, verified))
}

pub(super) fn pending(job: &Job) -> bool {
    job.batch
        .as_ref()
        .is_some_and(|b| !b.checklist.is_empty() && !b.confirmed)
}

pub(super) fn acknowledge(root: &Path, id: &str, generation: u64) -> Result<Job, String> {
    let scope = session::scope(root)?;
    let store = open(root)?;
    let mut r = load(&store, id)?;
    review(&r, generation, &r.job.sha256)?;
    if !pending(&r.job) {
        return Err(STALE.into());
    }
    skill_runtime::resolve_pinned(root, r.job.skill.as_ref().ok_or(UNSAFE)?)?;
    r.check_sources(&r.job)?;
    artifact(&store, &r.job)?;
    let b = r.job.batch.as_mut().ok_or(UNSAFE)?;
    if !b.rejected.is_empty() || b.completed.len() != b.actions.len() {
        return Err(UNSAFE.into());
    }
    b.confirmed = true;
    session::with_current(root, &scope, || {
        persist(
            &store,
            &mut r,
            "review",
            "batch.acknowledged",
            "已确认当前草稿的全部技能检查项",
            None,
        )
    })?;
    Ok(r.job)
}
