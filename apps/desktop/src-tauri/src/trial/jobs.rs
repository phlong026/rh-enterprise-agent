//! 主任务投影、只读历史、文件授权与发布。只有校验完实际输出后才进入完成状态。
use super::{
    files::{self, FileInfo, Source},
    model, now,
    runtime::Runtime,
    session,
};
use crate::{
    crypto::{random_token, sha256_hex},
    office::{self, OfficeOptions},
    skill_runtime::{self, ResolvedSkill},
    store::Store,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
pub(super) mod installed;
mod negative;
pub(super) mod preparation;
mod progress;
pub(crate) use progress::observe_changes;
use progress::{Progress, Reviewing};
pub(super) mod restart;
#[cfg(test)]
mod tests;
mod workflow;

const STALE: &str = "任务版本已更新，请重新打开后核对";
const INVALID: &str = "任务未找到或记录不完整";
const DB: &str = "任务库暂时无法保存，请检查磁盘空间并重新打开任务";
const LOCKED: &str = "操作仍有待核对的结果，请先查询原请求";
const UNSAFE: &str = "当前草稿尚不满足另存条件";
const LIMIT: usize = 200;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct FormatChoice {
    project: String,
    revision: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct NewJob {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) skill_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) skill_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) skill_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) preference: Option<FormatChoice>,
    pub(super) files: Vec<String>,
    pub(super) options: OfficeOptions,
    pub(super) model_port: Option<u16>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Header {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) preparation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_pending: Option<bool>,
    pub title: String,
    pub project: String,
    pub status: String,
    pub skill_name: String,
    pub files: Vec<FileInfo>,
    pub generation: u64,
    pub revision: u32,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Step {
    at: u64,
    revision: u32,
    label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Publication {
    pub request_id: String,
    pub target: String,
    pub sha256: String,
    pub revision: u32,
    pub receipt_id: String,
    pub inputs: Vec<String>,
    pub skill_digest: String,
    pub at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Inference {
    pub request_id: String,
    pub route: String,
    #[serde(default)]
    pub model: String,
    pub status: String,
    pub fields: Value,
    pub output: String,
    pub error: String,
    pub tokens: Option<u64>,
    pub cost_cents: Option<i64>,
    pub revision: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Job {
    pub head: Header,
    /// 仅界面读取时标记，绝不持久化替换原任务。
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<bool>,
    pub skill: Option<ResolvedSkill>,
    pub options: OfficeOptions,
    pub preview: Value,
    pub sha256: String,
    pub extension: String,
    pub warnings: Vec<String>,
    pub can_finalize: bool,
    pub error: String,
    pub steps: Vec<Step>,
    pub receipt: Option<Publication>,
    pub inference: Option<Inference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning: Option<Planning>,
    pub approved_fields: Option<Value>,
    #[serde(default)]
    pub batch: Option<workflow::Batch>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Planning {
    pub kind: String,
    pub tokens: Option<u64>,
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Record {
    pub(super) job: Job,
    pub(super) sources: Vec<Source>,
    request_hash: String,
    #[serde(default)]
    denied_inputs: Vec<String>,
}
impl Record {
    fn check_sources(&self, draft: &Job) -> Result<(), String> {
        if self.sources.is_empty() || self.sources.len() != draft.head.files.len() {
            return Err("草稿未绑定完整材料，请重新选择原件".into());
        }
        for (source, expected) in self.sources.iter().zip(&draft.head.files) {
            if source.info.sha256 != expected.sha256
                || source.info.size != expected.size
                || source.info.name != expected.name
            {
                return Err("该版本对应的原件已更换，请核对当前材料".into());
            }
            source.read()?;
        }
        Ok(())
    }

    fn check(&self, generation: u64) -> Result<(), String> {
        if self.job.head.generation != generation {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn locked(&self) -> bool {
        self.job.head.status == "publishing"
            || self
                .job
                .inference
                .as_ref()
                .is_some_and(|i| matches!(i.status.as_str(), "pending" | "needs_review"))
    }
    // 本机文件不含模型说明。独立另存不替换原请求，仍禁止改稿、取消和再次发送。
    fn missing_advice(&self) -> bool {
        self.job.inference.as_ref().is_some_and(|i| {
            i.route == "enterprise"
                && i.status == "needs_review"
                && !i.request_id.is_empty()
                && i.revision == self.job.head.revision
                && i.cost_cents.is_none()
                && i.output.is_empty()
                && Some(&i.fields) == self.job.approved_fields.as_ref()
        })
    }
    fn step(&mut self, label: impl Into<String>) {
        self.job.steps.push(Step {
            at: now(),
            revision: self.job.head.revision,
            label: label.into(),
        });
    }
}

pub(super) fn open(root: &Path) -> Result<Store, String> {
    Store::open(&root.join("db"), "local", "default").map_err(|_| DB.to_string())
}
fn encoded(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|_| "任务记录无法编码".into())
}
fn find(store: &Store, id: &str) -> Result<Option<Record>, String> {
    let data = store
        .conn
        .query_row("SELECT data FROM office_jobs WHERE task_id=?1", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .map_err(|_| DB)?;
    data.map(|s| serde_json::from_str(&s).map_err(|_| INVALID.into()))
        .transpose()
}
pub(super) fn load(store: &Store, id: &str) -> Result<Record, String> {
    find(store, id)?.ok_or_else(|| INVALID.to_owned())
}
pub(super) fn list(store: &Store) -> Result<Vec<Header>, String> {
    let mut stmt=store.conn.prepare("SELECT j.summary FROM office_jobs j JOIN tasks t ON t.task_id=j.task_id ORDER BY t.updated_at DESC, t.rowid DESC").map_err(|_|DB)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|_| DB)?;
    let mut heads = rows
        .map(|r| serde_json::from_str(&r.map_err(|_| DB)?).map_err(|_| INVALID.to_owned()))
        .collect::<Result<Vec<Header>, String>>()?;
    Reviewing::display(store, &mut heads)?;
    for head in &mut heads {
        preparation::display(store, head)?;
    }
    Ok(heads)
}

fn artifact(store: &Store, job: &Job) -> Result<Vec<u8>, String> {
    let bytes = store
        .conn
        .query_row(
            "SELECT payload FROM office_drafts WHERE task_id=?1 AND revision=?2 AND sha256=?3",
            params![&job.head.id, job.head.revision, &job.sha256],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .map_err(|_| INVALID)?;
    if sha256_hex(&bytes) != job.sha256 {
        return Err("草稿内容已变化，请重新生成并核对".into());
    }
    Ok(bytes)
}

/// 版本号比较、事件和不可变草稿共同提交。旧页面或迟到的模型回复不能覆盖当前记录。
fn persist(
    store: &Store,
    record: &mut Record,
    status: &str,
    event: &str,
    description: &str,
    bytes: Option<&[u8]>,
) -> Result<(), String> {
    let prior = record.job.head.generation;
    record.job.head.generation += 1;
    record.job.head.status = status.to_owned();
    if status != "preparing" {
        record.job.head.preparation = None;
    }
    record.job.head.progress = Progress::committed(&record.job, status, event);
    record.job.head.fee_pending = record
        .job
        .inference
        .as_ref()
        .is_some_and(|i| {
            i.route == "enterprise" && matches!(i.status.as_str(), "pending" | "needs_review")
        })
        .then_some(true);
    record.job.head.updated_at = now();
    record.step(description);
    let h = &record.job.head;
    let tx = store.conn.unchecked_transaction().map_err(|_| DB)?;
    // 目标确定未产生时才可回到待确认。意图、任务和失败事件必须一并提交。
    let failed = if event == "publish.failed" {
        let p = record.job.receipt.take().ok_or(INVALID)?;
        if status != "review"
            || !p.receipt_id.is_empty()
            || p.revision != h.revision
            || p.sha256 != record.job.sha256
        {
            return Err(INVALID.into());
        }
        let changed = tx
            .execute(
                "UPDATE recovery_intents SET status='failed',updated_at=?1
             WHERE request_id=?2 AND task_id=?3 AND payload_digest=?4 AND target_path=?5
             AND action='publish' AND status='pending' AND receipt_id IS NULL",
                params![h.updated_at, p.request_id, h.id, p.sha256, p.target],
            )
            .map_err(|_| DB)?;
        if changed != 1 {
            return Err(INVALID.into());
        }
        Some(p)
    } else {
        None
    };
    if prior == 0 {
        if tx.execute("INSERT OR IGNORE INTO tasks(task_id,tenant,subject,title,status,created_at,updated_at) VALUES(?1,'local','default',?2,?3,?4,?5)",
            params![h.id,h.title,status,h.created_at,h.updated_at]).map_err(|_|DB)?!=1 {return Err(STALE.into());}
        tx.execute(
            "INSERT INTO office_jobs VALUES(?1,?2,?3,?4)",
            params![h.id, h.generation, encoded(h)?, encoded(record)?],
        )
        .map_err(|_| DB)?;
    } else {
        let changed=tx.execute("UPDATE office_jobs SET generation=?2,summary=?3,data=?4 WHERE task_id=?1 AND generation=?5",
            params![h.id,h.generation,encoded(h)?,encoded(record)?,prior]).map_err(|_|DB)?;
        if changed != 1 {
            return Err(STALE.into());
        }
        tx.execute(
            "UPDATE tasks SET status=?2,updated_at=?3 WHERE task_id=?1",
            params![h.id, status, h.updated_at],
        )
        .map_err(|_| DB)?;
    }
    if let Some(bytes) = bytes {
        tx.execute(
            "INSERT INTO office_drafts VALUES(?1,?2,?3,?4)",
            params![h.id, h.revision, record.job.sha256, bytes],
        )
        .map_err(|_| DB)?;
        tx.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2)",
            params![
                format!("draft.{}.{}", h.id, h.revision),
                encoded(&record.job)?
            ],
        )
        .map_err(|_| DB)?;
    }
    if status == "review"
        && matches!(
            event,
            "batch.acknowledged" | "model.intent" | "model.result" | "model.query"
        )
    {
        // 只更新当前版本的复核状态，同版成果字节和摘要必须仍与草稿归档一致。
        let changed = tx.execute(
            "UPDATE meta SET value=?1 WHERE key=?2 AND EXISTS(SELECT 1 FROM office_drafts WHERE task_id=?3 AND revision=?4 AND sha256=?5)",
            params![encoded(&record.job)?,format!("draft.{}.{}",h.id,h.revision),h.id,h.revision,record.job.sha256]
        ).map_err(|_|DB)?;
        if changed != 1 {
            return Err(INVALID.into());
        }
    }
    if let Some(p) = &record.job.receipt {
        if event == "publish.intent" {
            tx.execute("INSERT INTO recovery_intents(request_id,tenant,subject,task_id,action,payload_digest,target_path,status,created_at,updated_at) VALUES(?1,'local','default',?2,'publish',?3,?4,'pending',?5,?5)",
                params![p.request_id,h.id,p.sha256,p.target,h.updated_at]).map_err(|_|DB)?;
        } else if event == "publish.done" {
            let count=tx.execute("UPDATE recovery_intents SET status='confirmed',receipt_id=?1,updated_at=?2 WHERE request_id=?3 AND task_id=?4 AND payload_digest=?5 AND target_path=?6 AND status='pending'",
                params![p.receipt_id,h.updated_at,p.request_id,h.id,p.sha256,p.target]).map_err(|_|DB)?;
            if count != 1 {
                return Err(INVALID.into());
            }
        }
    }
    let fact = json!({"label":description,"sha256":record.job.sha256,
        "skill":record.job.skill.as_ref().map(|s|&s.digest),
        "batch":record.job.batch.as_ref().map(|b|(&b.digest,b.completed.last(),&b.rejected,b.confirmed)),
        "inference":record.job.inference.as_ref().map(|i|(&i.request_id,&i.status,i.cost_cents)),
        "publication":record.job.receipt.as_ref().or(failed.as_ref()).map(|p|(&p.request_id,&p.receipt_id))});
    tx.execute(
        "INSERT INTO events VALUES(?1,?2,?3,1,?4,?5,?6)",
        params![
            h.id,
            h.generation,
            event,
            h.revision,
            fact.to_string(),
            h.updated_at
        ],
    )
    .map_err(|_| DB)?;
    tx.commit().map_err(|_| DB.to_owned())?;
    progress::changed();
    Ok(())
}

fn snapshot(store: &Store, id: &str, revision: u32) -> Result<Job, String> {
    let raw = store
        .get_meta(&format!("draft.{id}.{revision}"))
        .map_err(|_| DB)?
        .ok_or(INVALID)?;
    let mut job: Job = serde_json::from_str(&raw).map_err(|_| INVALID)?;
    if job.head.id != id || job.head.revision != revision {
        return Err(INVALID.into());
    }
    artifact(store, &job)?;
    job.can_finalize = false;
    Ok(job)
}

fn check_options(opts: &OfficeOptions) -> Result<(), String> {
    if encoded(opts)?.len() > 8192
        || opts.project.chars().count() > 80
        || opts.title.chars().count() > 120
        || opts.project.chars().any(char::is_control)
        || opts.page_titles.len() > 6
        || opts.page_notes.len() > 6
    {
        return Err("请缩短项目名称、标题或补充文字".into());
    }
    Ok(())
}

fn create(root: &Path, rt: &Runtime, request: NewJob, sources: Vec<Source>) -> Result<Job, String> {
    create_new(root, rt, request, Some(sources))
}

// 只有宿主内部的合成自检可以直接提供文件。桌面选择必须绑定生效回执和原件摘要。
fn create_new(
    root: &Path,
    rt: &Runtime,
    request: NewJob,
    prepared: Option<Vec<Source>>,
) -> Result<Job, String> {
    if request.id.len() < 12
        || request.id.len() > 104
        || !request
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || request.title.trim().is_empty()
        || request.title.chars().count() > 2000
        || request.skill_id.len() > 160
    {
        return Err("请填写任务要求，最多 2000 字".into());
    }
    check_options(&request.options)?;
    let scope = session::scope(root)?;
    session::require_task(root, &request.skill_id, request.model_port)?;
    let store = open(root)?;
    let request_hash = sha256_hex(encoded(&request)?.as_bytes());
    if let Some(record) = find(&store, &request.id)? {
        return if record.request_hash == request_hash {
            read_view(root, &request.id, None)
        } else {
            Err("同一请求已绑定其他材料或任务".into())
        };
    }
    let mut job = Job::default();
    job.head.id = request.id;
    job.head.title = request.title.trim().to_owned();
    job.head.created_at = now();
    let bound = request.skill_pin.is_some() || request.skill_digest.is_some();
    if !request.skill_id.is_empty() {
        let skill = skill_runtime::resolve(root, &request.skill_id)?;
        if prepared.is_none() || bound {
            verify_selection(&skill, &request.skill_pin, &request.skill_digest)?;
        }
        job.skill = Some(skill);
    } else if bound {
        return Err(SELECTION_CHANGED.into());
    }
    if let Some(choice) = &request.preference {
        const RESELECT: &str = "项目或偏好已变化，请重新选择技能。";
        if choice.project != request.options.project.trim() || choice.revision.len() != 64 {
            return Err(RESELECT.into());
        }
        let project = crate::library::Workspace::bind(root, &scope, &choice.project)?;
        project.verify_choice(
            &store,
            &choice.revision,
            job.skill.as_ref().ok_or(RESELECT)?,
        )?;
    }
    // 在确认所选版本后才消耗一次性材料，换版被拦时员工可以重新选择并继续提交。
    let sources = match prepared {
        Some(sources) => sources,
        None if request.files.is_empty() => Vec::new(),
        None => files::take(&scope, &request.files)?,
    };
    let mut record = Record {
        job,
        sources,
        request_hash,
        denied_inputs: Vec::new(),
    };
    run(
        root,
        &scope,
        rt,
        &store,
        &mut record,
        request.options,
        request.model_port,
    )
}

const SELECTION_CHANGED: &str = "技能内容或生效回执已变化，请重新选择技能。";

fn verify_selection(
    skill: &ResolvedSkill,
    pin: &Option<String>,
    digest: &Option<String>,
) -> Result<(), String> {
    let activation = if skill.activation_id.is_empty() {
        &skill.digest
    } else {
        &skill.activation_id
    };
    if pin.as_ref() != Some(activation) || digest.as_ref() != Some(&skill.digest) {
        return Err(SELECTION_CHANGED.into());
    }
    Ok(())
}

fn revise_request(root: &Path, rt: &Runtime, request: RevisionRequest) -> Result<Job, String> {
    check_options(&request.options)?;
    let scope = session::scope(root)?;
    let store = open(root)?;
    let mut record = load(&store, &request.id)?;
    record.check(request.generation)?;
    if record.job.head.status == "preparing" && preparation::live(&store, &record.job.head)? {
        return Err("原任务仍在处理中，请等待或先停止该任务".into());
    }
    if record.locked() {
        return Err(LOCKED.into());
    }
    if matches!(
        record.job.head.status.as_str(),
        "cancelled" | "done" | "publishing"
    ) {
        return Err("该任务已结束，请新建任务".into());
    }
    if record.job.head.revision >= LIMIT as u32 {
        return Err("草稿版本已达上限，请新建任务".into());
    }
    let bound = request.skill_pin.is_some() || request.skill_digest.is_some();
    if !request.skill_id.is_empty() {
        // 沿用原任务时复核历史回执。只有改选时才使用目录里的当前生效版。
        let original = record
            .job
            .skill
            .as_ref()
            .filter(|s| s.skill_id == request.skill_id);
        let skill = match original {
            Some(s) => skill_runtime::resolve_pinned(root, s)?,
            None => skill_runtime::resolve(root, &request.skill_id)?,
        };
        if original.is_none() || bound {
            verify_selection(&skill, &request.skill_pin, &request.skill_digest)?;
        }
        record.job.skill = Some(skill);
    } else if bound {
        return Err(SELECTION_CHANGED.into());
    }
    session::require_task(
        root,
        record
            .job
            .skill
            .as_ref()
            .map_or("", |s| s.skill_id.as_str()),
        request.model_port,
    )?;
    if !request.files.is_empty() {
        record.sources = files::take(&scope, &request.files)?;
    }
    run(
        root,
        &scope,
        rt,
        &store,
        &mut record,
        request.options,
        request.model_port,
    )
}

fn current(store: &Store, root: &Path, scope: &str, id: &str, generation: u64) -> bool {
    session::scope(root).ok().as_deref() == Some(scope)
        && store
            .conn
            .query_row(
                "SELECT generation FROM office_jobs WHERE task_id=?1",
                [id],
                |r| r.get::<_, u64>(0),
            )
            .ok()
            == Some(generation)
}

fn run(
    root: &Path,
    scope: &str,
    rt: &Runtime,
    store: &Store,
    r: &mut Record,
    options: OfficeOptions,
    port: Option<u16>,
) -> Result<Job, String> {
    let job = &mut r.job;
    job.head.files = r.sources.iter().map(|f| f.info.clone()).collect();
    job.head.project = options.project.trim().into();
    job.head.skill_name = job
        .skill
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_default();
    job.options = options;
    job.preview = Value::Null;
    job.extension.clear();
    job.sha256.clear();
    job.can_finalize = false;
    job.warnings.clear();
    job.error.clear();
    job.approved_fields = None;
    job.inference = None;
    job.planning = None;
    job.batch = None;
    if r.sources.is_empty() || (job.skill.is_none() && port.is_none()) {
        session::with_current(root, scope, || {
            persist(
                store,
                r,
                "awaiting",
                "task.created",
                "任务已保存，等待选择技能和所需材料",
                None,
            )
        })?;
        return Ok(r.job.clone());
    }
    let _preparing = preparation::Preparing::begin(store, &mut r.job.head)?;
    session::with_current(root, scope, || {
        persist(
            store,
            r,
            "preparing",
            "draft.started",
            "已记录本次输入与参数，开始生成只读草稿",
            None,
        )
    })?;
    let id = r.job.head.id.clone();
    let result = (|| {
        if port.is_some() && super::is_managed(root) {
            return Err("受管任务请手动选择获准技能，生成后可使用企业模型复核".to_owned());
        }
        if r.job.skill.is_none() {
            let candidate = workflow::automatic_skill_id(&r.job.head.files)?;
            let matches = skill_runtime::matching(root, &r.job.head.title, &r.job.head.project)?;
            if matches
                .candidates
                .iter()
                .any(|item| item.skill_id == candidate && item.name_conflict)
            {
                return Err("存在同名技能，请明确选择来源和版本，未请求模型".into());
            }
            r.job.skill = Some(skill_runtime::resolve(root, candidate)?);
        }
        let skill = skill_runtime::resolve_pinned(root, r.job.skill.as_ref().ok_or(UNSAFE)?)?;
        r.job.head.skill_name = skill.name.clone();
        r.step(format!(
            "已载入 {} v{}，核对技能包及生效回执",
            skill.name, skill.version
        ));
        let mut options = r.job.options.clone();
        if !skill.title.is_empty() {
            match skill.kind.as_str() {
                "minutes" if options.title.trim().is_empty() => options.title = skill.title.clone(),
                "weekly"
                    if options
                        .page_titles
                        .first()
                        .is_none_or(|s| s.trim().is_empty()) =>
                {
                    options.page_titles.resize(6, String::new());
                    options.page_titles[0] = skill.title.clone();
                }
                _ => {}
            }
        }
        if skill.kind == "weekly"
            && !skill.note.is_empty()
            && options
                .page_notes
                .first()
                .is_none_or(|s| s.trim().is_empty())
        {
            options.page_notes.resize(6, String::new());
            options.page_notes[0] = skill.note.clone();
        }
        r.job.options = options;
        let (draft, verified) = workflow::execute_checked(root, scope, rt, store, r, port, |_| {
            if session::scope(root)? != scope {
                return Err(STALE.into());
            }
            Ok(())
        })?;
        if !skill.note.is_empty() {
            r.job.warnings.push(format!("技能提醒 · {}", skill.note));
        }
        r.job.warnings.extend(draft.warnings);
        r.job.approved_fields = model::summary(&skill.kind, &draft.preview).ok();
        r.job.preview = draft.preview;
        r.job.extension = draft.extension;
        r.job.sha256 = sha256_hex(&draft.bytes);
        r.job.can_finalize = draft.can_finalize && verified;
        r.job.head.revision += 1;
        Ok(draft.bytes)
    })();
    session::with_current(root, scope, || {
        if let Some(stopped) = find(store, &id)?.filter(|x| x.job.head.status == "cancelled") {
            return Ok(stopped.job);
        }
        match result {
            Ok(bytes) => {
                let step = if r.job.can_finalize {
                    "草稿已生成，等待人工核对"
                } else {
                    "已生成预览，需要补充或复核材料"
                };
                persist(store, r, "review", "draft.ready", step, Some(&bytes))?;
            }
            Err(message) => {
                r.job.error = message;
                persist(
                    store,
                    r,
                    "failed",
                    "draft.failed",
                    "生成中止，未写入成果文件",
                    None,
                )?;
            }
        }
        Ok(r.job.clone())
    })
}

fn cancel(root: &Path, id: &str, generation: u64) -> Result<Job, String> {
    let scope = session::scope(root)?;
    let store = open(root)?;
    session::with_current(root, &scope, || {
        let mut record = load(&store, id)?;
        // 同一批次的读步骤会连续产生新回执，允许用本轮已显示的处理进度停止。
        let same_run =
            record.job.head.status == "preparing"
                && record.job.batch.as_ref().is_some_and(|b| {
                    (b.started..=record.job.head.generation).contains(&generation)
                });
        if !same_run {
            record.check(generation)?;
        }
        if record.locked() {
            return Err(LOCKED.into());
        }
        if matches!(record.job.head.status.as_str(), "done" | "cancelled") {
            return Err("该任务已结束".into());
        }
        record.job.can_finalize = false;
        persist(
            &store,
            &mut record,
            "cancelled",
            "task.cancelled",
            "已取消，保留只读历史",
            None,
        )?;
        Ok(record.job)
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct Ticket {
    pub id: String,
    pub task_id: String,
    pub revision: u32,
    pub generation: u64,
    pub sha256: String,
    pub target: String,
    pub bytes: u64,
    pub expires_at: u64,
    #[serde(skip)]
    scope: String,
    #[serde(skip)]
    folder: PathBuf,
    #[serde(skip)]
    policy: Option<u64>,
    #[serde(skip)]
    binding: String,
}
static GRANTS: LazyLock<Mutex<HashMap<String, Ticket>>> = LazyLock::new(Mutex::default);
const EXPIRED: &str = "这次另存确认已失效，请重新检查当前版本";

fn review(r: &Record, expected_generation: u64, digest: &str) -> Result<(), String> {
    r.check(expected_generation)?;
    if r.job.skill.as_ref().is_some_and(|skill| {
        !skill.project.is_empty()
            && (skill.project != r.job.head.project
                || skill.project != r.job.options.project.trim())
    }) {
        return Err("当前技能与草稿项目不匹配，请重新选择".into());
    }
    if r.locked() && !r.missing_advice() {
        return Err(LOCKED.into());
    }
    if r.job.head.status != "review"
        || !r.job.can_finalize
        || r.job.sha256 != digest
        || r.job.receipt.is_some()
    {
        return Err(UNSAFE.into());
    }
    Ok(())
}
fn prepare(
    root: &Path,
    id: &str,
    expected_generation: u64,
    digest: &str,
    path: PathBuf,
) -> Result<Ticket, String> {
    let scope = session::scope(root)?;
    let store = open(root)?;
    let r = load(&store, id)?;
    review(&r, expected_generation, digest)?;
    let job = &r.job;
    if workflow::pending(job) {
        return Err("请先逐项确认当前草稿的技能检查项".into());
    }
    files::check_target(&path, &job.extension)?;
    session::require_task(root, &job.skill.as_ref().ok_or(UNSAFE)?.skill_id, None)?;
    skill_runtime::resolve_pinned(root, job.skill.as_ref().ok_or(UNSAFE)?)?;
    r.check_sources(job)?;
    let policy = super::managed_skill_policy(root)?.map(|p| p.revocation_seq);
    let bytes = artifact(&store, job)?.len() as u64;
    let folder = path
        .parent()
        .ok_or(UNSAFE)?
        .canonicalize()
        .map_err(|_| "无法核对目标文件夹")?;
    let ticket = Ticket {
        id: random_token("publish")?,
        task_id: id.into(),
        revision: job.head.revision,
        generation: expected_generation,
        sha256: digest.to_owned(),
        bytes,
        expires_at: now() + 300_000,
        target: path.to_str().ok_or(UNSAFE)?.into(),
        scope,
        folder,
        policy,
        binding: sha256_hex(encoded(&r)?.as_bytes()),
    };
    let mut book = GRANTS.lock().map_err(|_| EXPIRED)?;
    book.retain(|_, v| v.expires_at > now() && !(v.scope == ticket.scope && v.task_id == id));
    if book.len() >= 64 {
        return Err("待确认的任务过多，请稍后再试".into());
    }
    book.insert(ticket.id.clone(), ticket.clone());
    Ok(ticket)
}

fn confirm(root: &Path, ticket_id: &str) -> Result<Job, String> {
    confirm_with_writer(root, ticket_id, crate::publish::write_new_verified)
}

fn confirm_with_writer(
    root: &Path,
    ticket_id: &str,
    write: impl FnOnce(&Path, &[u8]) -> Result<(), String>,
) -> Result<Job, String> {
    let ticket = GRANTS
        .lock()
        .map_err(|_| EXPIRED)?
        .remove(ticket_id)
        .ok_or(EXPIRED)?;
    if ticket.expires_at <= now() || ticket.scope != session::scope(root)? {
        return Err(EXPIRED.into());
    }
    let store = open(root)?;
    let mut r = load(&store, &ticket.task_id)?;
    review(&r, ticket.generation, &ticket.sha256)?;
    if workflow::pending(&r.job) {
        return Err(UNSAFE.into());
    }
    if sha256_hex(encoded(&r)?.as_bytes()) != ticket.binding {
        return Err(STALE.into());
    }
    let skill = skill_runtime::resolve_pinned(root, r.job.skill.as_ref().ok_or(UNSAFE)?)?;
    let path = PathBuf::from(&ticket.target);
    session::require_task(root, &skill.skill_id, None)?;
    let bytes = artifact(&store, &r.job)?;
    r.check_sources(&r.job)?;
    session::check_tool(root, "validate_office_result")?;
    if super::managed_skill_policy(root)?.map(|p| p.revocation_seq) != ticket.policy {
        return Err(EXPIRED.into());
    }
    session::with_current(root, &ticket.scope, || {
        if ticket.expires_at <= now()
            || path
                .parent()
                .ok_or(UNSAFE)?
                .canonicalize()
                .map_err(|_| EXPIRED)?
                != ticket.folder
        {
            return Err(EXPIRED.into());
        }
        files::check_target(&path, &r.job.extension)?;
        r.job.can_finalize = false;
        r.job.error.clear();
        r.job.receipt = Some(Publication {
            request_id: ticket.id,
            target: ticket.target,
            sha256: ticket.sha256,
            revision: ticket.revision,
            inputs: r.sources.iter().map(|s| s.info.sha256.clone()).collect(),
            skill_digest: skill.digest,
            at: now(),
            receipt_id: String::new(),
        });
        persist(
            &store,
            &mut r,
            "publishing",
            "publish.intent",
            "已确认新文件位置，登记另存请求",
            None,
        )?;
        if let Err(reason) = write(&path, &bytes) {
            if matches!(path.try_exists(), Ok(false)) {
                r.job.can_finalize = true;
                r.job.error = reason;
                persist(
                    &store,
                    &mut r,
                    "review",
                    "publish.failed",
                    "未写入目标，请另选支持无覆盖写入的本地文件夹",
                    None,
                )?;
                return Ok(r.job);
            }
            return Err(format!("另存状态待核对，未重试。{reason}"));
        }
        #[cfg(test)]
        restart::interrupt::published();
        settle(&store, r)
    })
}

fn settle(store: &Store, mut r: Record) -> Result<Job, String> {
    let p = r.job.receipt.as_mut().ok_or(INVALID)?;
    let existing = store
        .get_intent(&p.request_id)
        .map_err(|_| DB)?
        .ok_or(INVALID)?;
    if existing.action != "publish"
        || existing.task_id != r.job.head.id
        || existing.target_path != p.target
        || existing.payload_digest != p.sha256
        || p.sha256 != r.job.sha256
        || p.revision != r.job.head.revision
    {
        return Err(INVALID.into());
    }
    files::verified_output(Path::new(&p.target), &p.sha256)?;
    match r.job.head.status.as_str() {
        "publishing" if p.receipt_id.is_empty() && existing.status == "pending" => {
            p.receipt_id = format!("receipt-{}", sha256_hex(encoded(&p)?.as_bytes()));
            r.job.error.clear();
            persist(
                store,
                &mut r,
                "done",
                "publish.done",
                "成果已另存并复读核对，已登记本机回执",
                None,
            )?;
        }
        "done"
            if existing.status == "confirmed"
                && existing.receipt_id.as_ref() == Some(&p.receipt_id) => {}
        _ => return Err(INVALID.into()),
    }
    Ok(r.job)
}
pub(super) fn check_publication(root: &Path, id: &str) -> Result<Job, String> {
    let store = open(root)?;
    settle(&store, load(&store, id)?)
}

fn read_inference(i: &mut Inference, response: &Value) -> Result<(), String> {
    // 旧版受管回执仅支持首个内网模型，兼容恢复时仍核对这一固定值。
    let expected = if i.model.is_empty() && i.route == "enterprise" {
        "intranet-qwen"
    } else {
        &i.model
    };
    if response["request_id"] != i.request_id
        || response["model"] != expected
        || response["status"] != "settled"
    {
        return Err(LOCKED.into());
    }
    let amount = response["cost_cents"]
        .as_i64()
        .filter(|v| *v >= 0)
        .ok_or(LOCKED)?;
    i.status = "settled".into();
    i.tokens = response["usage"]["total_tokens"].as_u64();
    i.cost_cents = Some(amount);
    if let Some(output) = response["result"]["output"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
    {
        i.output = output.to_owned();
    }
    i.error = if i.output.is_empty() {
        "原请求已结算，未取回建议正文。系统不会再次调用".into()
    } else {
        String::new()
    };
    Ok(())
}

fn read_decline(root: &Path, i: &mut Inference, row: &Value) -> Result<(), String> {
    if i.route != "enterprise"
        || !i.output.is_empty()
        || i.cost_cents.is_some()
        || i.tokens.is_some()
    {
        return Err(LOCKED.into());
    }
    let reason = session::verified_decline(root, &i.request_id, &i.model, &i.fields, row)?;
    i.status = "failed".into();
    i.cost_cents = Some(0);
    i.error = format!("{reason}。企业网关确认未受理，未调用模型或扣除试用分。");
    Ok(())
}

fn review_model(
    root: &Path,
    id: &str,
    generation: u64,
    sha: &str,
    port: Option<u16>,
) -> Result<Job, String> {
    let scope = session::scope(root)?;
    let store = open(root)?;
    let mut r = load(&store, id)?;
    review(&r, generation, sha)?;
    if port.is_some() == super::is_managed(root) || port.is_some_and(|p| p < 1024) {
        return Err("模型路线与当前工作区不符".into());
    }
    if r.job
        .inference
        .as_ref()
        .is_some_and(|i| !matches!(i.status.as_str(), "failed" | "cancelled"))
    {
        return Err("本版本已有模型请求，请核对现有结果".into());
    }
    let skill = skill_runtime::resolve_pinned(root, r.job.skill.as_ref().ok_or(UNSAFE)?)?;
    artifact(&store, &r.job)?;
    let fields = model::summary(&skill.kind, &r.job.preview)?;
    if Some(&fields) != r.job.approved_fields.as_ref() {
        return Err(STALE.into());
    }
    let selected_model = if port.is_none() {
        session::choose_model(root)?
    } else {
        "default_model".to_owned()
    };
    // 模型意图、待结算记录和请求都必须晚于原件的最后一次核对。
    r.check_sources(&r.job)?;
    let request_id = random_token("review")?;
    let managed = port.is_none();
    r.job.inference = Some(Inference {
        model: selected_model.clone(),
        route: if managed {
            "enterprise".into()
        } else {
            "local".into()
        },
        request_id: request_id.clone(),
        fields: fields.clone(),
        status: "pending".into(),
        output: String::new(),
        error: String::new(),
        tokens: None,
        cost_cents: None,
        revision: r.job.head.revision,
    });
    let _running = Reviewing::begin(&store, &r.job.head)?;
    session::with_current(root, &scope, || {
        persist(
            &store,
            &mut r,
            "review",
            "model.intent",
            "已记录模型请求号与获准的数字汇总",
            None,
        )
    })?;
    let run_gen = r.job.head.generation;
    let cancelled = || !current(&store, root, &scope, id, run_gen);
    let i = r.job.inference.as_mut().ok_or(INVALID)?;
    let result = if let Some(port) = port {
        model::advise(port, &fields, cancelled).map(|a| {
            i.output = a.text;
            i.tokens = a.tokens;
            i.status = "settled".into();
            i.cost_cents = Some(0);
        })
    } else {
        session::infer(root, &request_id, &selected_model, &fields, cancelled).and_then(|data| {
            if data["status"] == "not_accepted" {
                read_decline(root, i, &data)
            } else {
                read_inference(i, &data)
            }
        })
    };
    let step = if let Err(e) = result {
        i.error = e;
        i.status = if managed {
            "needs_review".into()
        } else {
            "failed".into()
        };
        if managed {
            "企业模型说明缺失，费用待核对。保留本机草稿，未自动重试"
        } else {
            "本机模型暂不可用，原有草稿已保留"
        }
    } else if i.status == "failed" {
        "企业已确认未受理，未预占或扣除试用分。可继续修改草稿，未自动重试"
    } else {
        "模型已返回独立建议，未改动草稿"
    };
    session::with_current(root, &scope, || {
        persist(&store, &mut r, "review", "model.result", step, None)
    })?;
    Ok(r.job)
}

fn query_or_stop(root: &Path, id: &str, generation: u64) -> Result<Job, String> {
    let scope = session::scope(root)?;
    let store = open(root)?;
    let mut r = load(&store, id)?;
    r.check(generation)?;
    // 另存提交中只能核对文件回执，避免查单推进代次干扰写入。
    let status = match r.job.head.status.as_str() {
        "review" => "review",
        "done"
            if r.job
                .receipt
                .as_ref()
                .is_some_and(|p| !p.receipt_id.is_empty()) =>
        {
            "done"
        }
        _ => return Err(LOCKED.into()),
    };
    let i = r.job.inference.as_mut().ok_or(INVALID)?;
    if i.revision != r.job.head.revision || !matches!(i.status.as_str(), "needs_review" | "pending")
    {
        return Err(STALE.into());
    }
    let label = if i.route == "enterprise" {
        let row = session::query(root, &i.request_id)?;
        if row["status"] == "not_accepted" {
            if Some(&i.fields) != r.job.approved_fields.as_ref() {
                return Err(LOCKED.into());
            }
            read_decline(root, i, &row)?;
            "已核验原请求的未受理凭证，未扣除试用分，未重发"
        } else if row["request_id"] == i.request_id
            && row["model"] == i.model
            && row["status"] == "needs_review"
        {
            if i.status == "needs_review" {
                return Err("原请求仍待企业管理员核对，未重新发送".into());
            }
            i.status = "needs_review".into();
            i.error = "未取回模型建议，请联系企业管理员查询原请求".into();
            "说明缺失，原请求仍待核对，未重发"
        } else {
            read_inference(i, &row)?;
            "已查询企业结算回执，未重新发起模型请求"
        }
    } else {
        i.status = "cancelled".into();
        i.error = "已停止等待本机模型，丢弃迟到回复".into();
        "已停止本机模型复核"
    };
    session::with_current(root, &scope, || {
        persist(&store, &mut r, status, "model.query", label, None)
    })?;
    Ok(r.job)
}

/// 在全新临时工作区演练实际导入、执行、逐版复核、另存和回执查验。
pub(super) fn smoke_business(
    root: &Path,
    rt: &Runtime,
    port: Option<u16>,
) -> Result<Value, String> {
    let mut outcomes = Vec::new();
    for (id, kind, ext) in [
        ("A", "recon", "xlsx"),
        ("C", "weekly", "pptx"),
        ("D", "minutes", "docx"),
    ] {
        let sources = rt
            .sample_files(id)?
            .into_iter()
            .map(Source::open)
            .collect::<Result<Vec<_>, _>>()?;
        let mut options = OfficeOptions::default();
        if kind == "weekly" {
            options.project = "云栖庭院".into();
            options.period = "2026 年第 52 周".into();
            options.previous_pct = Some(60);
            options.planned_pct = Some(79);
            options.next_week = "完成庭院铺装并核对工程量".into();
        }
        let task_id = random_token("check")?;
        let personal = skill_runtime::smoke_import(root, &rt.sample_skill(kind)?)?;
        let skill_id = personal.skill_id.clone();
        let mut j = create(
            root,
            rt,
            NewJob {
                id: task_id.clone(),
                title: format!("{kind} 安装核对"),
                skill_id,
                skill_pin: Some(personal.activation_id.clone()),
                skill_digest: Some(personal.digest.clone()),
                preference: None,
                files: vec![],
                options,
                model_port: port,
            },
            sources,
        )?;
        if !j.can_finalize || j.extension != ext {
            return Err(format!("样例 {id} 未通过。{}", j.error));
        }
        let p = &j.preview;
        let verified = match kind {
            "recon" => {
                p["net_difference_cents"] == -8000
                    && j.batch
                        .as_ref()
                        .is_some_and(|b| b.checklist.len() == 2 && b.completed.len() == 7)
            }
            "weekly" => {
                p["pages"][0]["title"] == personal.title
                    && p["pages"][4]["title"] == "现场复核"
                    && j.batch
                        .as_ref()
                        .is_some_and(|b| b.checklist.len() == 2 && b.completed.len() == 8)
                    && p["metrics"]["actual_pct"] == 74
                    && p["metrics"]["vs_planned_pp"] == -5
            }
            "minutes" => {
                p["actions"].as_array().is_some_and(|rows| rows.len() == 2)
                    && j.batch
                        .as_ref()
                        .is_some_and(|b| b.checklist.len() == 2 && b.completed.len() == 5)
            }
            _ => false,
        };
        if !verified {
            return Err(format!("样例 {id} 数字或模板不一致"));
        }
        if port.is_some() {
            j = review_model(root, &task_id, j.head.generation, &j.sha256, port)?;
            if !j
                .inference
                .as_ref()
                .is_some_and(|answer| answer.status == "settled" && !answer.output.is_empty())
            {
                return Err(format!("样例 {id} 未完成模型复核"));
            }
        }
        if workflow::pending(&j) {
            j = workflow::acknowledge(root, &task_id, j.head.generation)?;
        }
        let file = format!("荣赫试用-{id}.{ext}");
        let ticket = prepare(
            root,
            &task_id,
            j.head.generation,
            &j.sha256,
            root.join("artifacts").join(&file),
        )?;
        let saved = confirm(root, &ticket.id)?;
        if saved.head.status != "done" {
            return Err(saved.error);
        }
        let proof = check_publication(root, &task_id)?;
        let report = restart::summary(&proof, &file, kind)?;
        #[cfg(test)]
        println!("TRIAL_SMOKE {report}");
        outcomes.push(report);
    }
    for bad in negative::CASES {
        let sources = rt
            .sample_files(bad)?
            .into_iter()
            .map(Source::open)
            .collect::<Result<Vec<_>, _>>()?;
        create(
            root,
            rt,
            NewJob {
                id: random_token("check")?,
                title: format!("异常样例 {bad}"),
                skill_id: "builtin-recon".into(),
                skill_pin: None,
                skill_digest: None,
                preference: None,
                files: vec![],
                options: Default::default(),
                model_port: None,
            },
            sources,
        )?;
    }
    let negative_evidence = negative::collect(&open(root)?.conn, rt)?;
    Ok(json!({
        "artifacts":outcomes, "negative_cases":negative_evidence.len(),
        "negative_evidence":negative_evidence, "verified":true,
        "architecture":std::env::consts::ARCH,"os":std::env::consts::OS
    }))
}

fn photos(root: &Path, id: &str, revision: u32, sha: &str) -> Result<Vec<String>, String> {
    use base64::Engine;
    use std::io::Read;
    let store = open(root)?;
    let job = snapshot(&store, id, revision)?;
    if job.sha256 != sha || job.extension != "pptx" {
        return Err(STALE.into());
    }
    verify_preview(root, &load(&store, id)?, &job)?;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(artifact(&store, &job)?)).map_err(|_| INVALID)?;
    let mut images = vec![];
    for n in 1..=2 {
        for (ext, mime) in [("png", "png"), ("jpg", "jpeg"), ("jpeg", "jpeg")] {
            if let Ok(file) = archive.by_name(&format!("ppt/media/image{n}.{ext}")) {
                let mut bytes = Vec::new();
                file.take(16 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| INVALID)?;
                if bytes.len() > 16 * 1024 * 1024
                    || !(bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                        || bytes.starts_with(&[255, 216, 255]))
                {
                    return Err(INVALID.into());
                }
                images.push(format!(
                    "data:image/{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                ));
                break;
            }
        }
    }
    Ok(images)
}

async fn command<T: Send + 'static>(
    app: tauri::AppHandle,
    scope: String,
    op: impl FnOnce(&Path, &tauri::AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    super::blocking(move || {
        let root = super::root(&app)?;
        if session::scope(&root)? != scope {
            return Err(STALE.into());
        }
        let value = op(&root, &app)?;
        if session::scope(&root)? != scope {
            return Err(STALE.into());
        }
        Ok(value)
    })
    .await
}

#[tauri::command]
pub async fn sample_attachments(
    app: tauri::AppHandle,
    scope: String,
    example: String,
) -> Result<Vec<files::Pick>, String> {
    command(app, scope, move |root, app| {
        files::issue(
            root,
            &session::scope(root)?,
            Runtime::from_app(app)?.sample_files(&example)?,
        )
    })
    .await
}

#[tauri::command]
pub async fn trial_history(app: tauri::AppHandle, scope: String) -> Result<Vec<Header>, String> {
    command(app, scope, move |root, _| list(&open(root)?)).await
}

#[tauri::command]
pub async fn trial_job(
    app: tauri::AppHandle,
    scope: String,
    id: String,
    revision: Option<u32>,
) -> Result<Job, String> {
    command(app, scope, move |root, _| read_view(root, &id, revision)).await
}

fn verify_preview(root: &Path, record: &Record, draft: &Job) -> Result<(), String> {
    let skill = draft.skill.as_ref().ok_or(UNSAFE)?;
    session::require_task(root, &skill.skill_id, None)?;
    skill_runtime::resolve_pinned(root, skill)?;
    record.check_sources(draft)
}

fn read_view(root: &Path, id: &str, revision: Option<u32>) -> Result<Job, String> {
    let store = open(root)?;
    let record = load(&store, id)?;
    if let Some(revision) = revision {
        let draft = snapshot(&store, id, revision)?;
        verify_preview(root, &record, &draft)?;
        return Ok(draft);
    }
    let current = &record.job;
    if current.sha256.is_empty() && current.preview.is_null() {
        let mut job = record.job;
        preparation::display(&store, &mut job.head)?;
        if job.head.status == "interrupted" {
            job.error = preparation::INTERRUPTED.into();
        }
        return Ok(job);
    }
    let check =
        verify_preview(root, &record, current).and_then(|_| artifact(&store, current).map(|_| ()));
    let mut job = record.job;
    Reviewing::display(&store, std::slice::from_mut(&mut job.head))?;
    if let Err(reason) = check {
        // 只清理本次显示副本。避免读取缓存的数字、正文、模板说明与照片，同时保留查单能力。
        job.unavailable = Some(true);
        job.can_finalize = false;
        job.preview = Value::Null;
        job.approved_fields = None;
        job.batch = None;
        job.warnings.clear();
        job.steps.clear();
        job.options = OfficeOptions {
            project: job.head.project.clone(),
            ..Default::default()
        };
        if let Some(skill) = &mut job.skill {
            skill.title.clear();
            skill.note.clear();
        }
        if let Some(i) = &mut job.inference {
            i.fields = json!({});
            i.output.clear();
            i.error.clear();
        }
        job.error = format!("{reason}。预览已关闭，请核对授权、重新选择材料或新建任务。");
    }
    Ok(job)
}

#[tauri::command]
pub async fn trial_photos(
    app: tauri::AppHandle,
    scope: String,
    id: String,
    revision: u32,
    sha: String,
) -> Result<Vec<String>, String> {
    command(app, scope, move |root, _| photos(root, &id, revision, &sha)).await
}

#[tauri::command]
pub async fn trial_create(
    app: tauri::AppHandle,
    scope: String,
    request: NewJob,
) -> Result<Job, String> {
    command(app, scope, move |root, app| {
        let rt = Runtime::from_app(app)?;
        create_new(root, &rt, request, None)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionRequest {
    id: String,
    generation: u64,
    skill_id: String,
    skill_pin: Option<String>,
    skill_digest: Option<String>,
    files: Vec<String>,
    options: OfficeOptions,
    model_port: Option<u16>,
}

#[tauri::command]
pub async fn trial_revise(
    app: tauri::AppHandle,
    scope: String,
    request: RevisionRequest,
) -> Result<Job, String> {
    command(app, scope, move |root, app| {
        let rt = Runtime::from_app(app)?;
        revise_request(root, &rt, request)
    })
    .await
}

#[tauri::command]
pub async fn trial_model(
    app: tauri::AppHandle,
    scope: String,
    id: String,
    generation: u64,
    sha: String,
    port: Option<u16>,
) -> Result<Job, String> {
    command(app, scope, move |root, _| {
        review_model(root, &id, generation, &sha, port)?;
        read_view(root, &id, None)
    })
    .await
}

#[tauri::command]
pub async fn trial_action(
    app: tauri::AppHandle,
    scope: String,
    id: String,
    generation: u64,
    action: String,
) -> Result<Job, String> {
    command(app, scope, move |root, _| {
        let result = act(root, &id, generation, &action)?;
        if result.sha256.is_empty() {
            return Ok(result);
        }
        read_view(root, &id, None)
    })
    .await
}

fn act(root: &Path, id: &str, generation: u64, action: &str) -> Result<Job, String> {
    if action == "cancel" {
        return cancel(root, id, generation);
    }
    load(&open(root)?, id)?.check(generation)?;
    match action {
        "acknowledge" => workflow::acknowledge(root, id, generation),
        "check_model" => query_or_stop(root, id, generation),
        "check_output" => check_publication(root, id),
        "reveal" => {
            let j = check_publication(root, id)?;
            files::reveal(Path::new(&j.receipt.as_ref().ok_or(INVALID)?.target))?;
            Ok(j)
        }
        _ => Err("未知任务操作".into()),
    }
}

#[tauri::command]
pub async fn trial_prepare(
    app: tauri::AppHandle,
    scope: String,
    id: String,
    generation: u64,
    sha: String,
    internal: bool,
) -> Result<Option<Ticket>, String> {
    command(app, scope, move |root, _| {
        let r = load(&open(root)?, &id)?;
        review(&r, generation, &sha)?;
        if !internal {
            verify_preview(root, &r, &r.job)?;
        }
        let ext = &r.job.extension;
        let label = match ext.as_str() {
            "xlsx" => "收款对账",
            "pptx" => "工程周报",
            "docx" => "会议纪要",
            _ => return Err(UNSAFE.into()),
        };
        let name = format!("{label}-{}-V{}.{}", now(), r.job.head.revision, ext);
        let dest = if internal {
            Some(root.join("artifacts").join(name))
        } else {
            files::save_as(&name, ext)?
        };
        dest.map(|path| prepare(root, &id, generation, &sha, path))
            .transpose()
    })
    .await
}

#[tauri::command]
pub async fn trial_confirm(
    app: tauri::AppHandle,
    scope: String,
    ticket: String,
) -> Result<Job, String> {
    command(app, scope, move |root, _| confirm(root, &ticket)).await
}
