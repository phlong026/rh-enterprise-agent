//! 项目资料和显式记忆。只有用户通过原生选择器逐份授权的本机文件可被索引。
use crate::skill_runtime::ManagedSkillPolicy;
use crate::store::{MemoryRow, ProjectDocHit, Store};
use crate::trial::session;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    doc_id: String,
    title: String,
    version: String,
    bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Preference {
    #[serde(flatten)]
    row: MemoryRow,
    revision: String,
    effective: bool,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    access: Access,
    applied_skill: Option<String>,
    project: String,
    sources: Vec<Source>,
    hits: Vec<ProjectDocHit>,
    memories: Vec<Preference>,
    invalidated: usize,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct MemoryInput {
    scope: String,
    key: String,
    value: String,
    days: Option<u32>,
    expected: Option<String>,
}

const NOT_ALLOWED: &str = "当前岗位未开放这项功能，请联系管理员";
const STALE: &str = "企业授权已变化，请重新进入项目";
const FORMATS: [(&str, &str); 3] = [("pptx", "weekly"), ("xlsx", "recon"), ("docx", "minutes")];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Access {
    library: bool,
    memory: bool,
    formats: Vec<&'static str>,
    #[serde(skip)]
    sequence: Option<u64>,
}

impl Access {
    fn from_policy(policy: Option<&ManagedSkillPolicy>) -> Result<Self, String> {
        if policy.is_some_and(|p| now_ms() as u64 >= p.expires_at_ms) {
            return Err(STALE.into());
        }
        let allows = |tool: &str| policy.is_none_or(|p| p.allowed_tools.iter().any(|t| t == tool));
        let memory = allows("project_memory");
        let formats = FORMATS
            .into_iter()
            .filter(|(_, kind)| {
                memory
                    && allows("validate_office_result")
                    && (*kind == "minutes" || allows("inspect_table_header"))
                    && policy.is_none_or(|p| p.allowed_skills.contains(&format!("s-{kind}")))
            })
            .map(|(format, _)| format)
            .collect();
        Ok(Self {
            library: allows("project_library"),
            memory,
            formats,
            sequence: policy.map(|p| p.revocation_seq),
        })
    }

    fn require_library(&self) -> Result<(), String> {
        self.library.then_some(()).ok_or_else(|| NOT_ALLOWED.into())
    }

    fn require_memory(&self) -> Result<(), String> {
        self.memory.then_some(()).ok_or_else(|| NOT_ALLOWED.into())
    }
}

/// 每次 IPC 单独绑定受管会话。根目录按租户、员工及受信公钥隔离，
/// 同一员工重新登录后即使目录相同，旧请求也不能沿用新会话。
pub(crate) struct Workspace<'a> {
    root: &'a Path,
    scope: &'a str,
    project: &'a str,
    access: Access,
}

impl<'a> Workspace<'a> {
    pub(crate) fn bind(root: &'a Path, scope: &'a str, project: &'a str) -> Result<Self, String> {
        if project.trim() != project
            || project.is_empty()
            || project.chars().count() > 120
            || project.chars().any(char::is_control)
        {
            return Err("请选择有效的项目".into());
        }
        if session::scope(root)? != scope {
            return Err(STALE.into());
        }
        let access = Access::from_policy(crate::trial::managed_skill_policy(root)?.as_ref())?;
        session::with_current(root, scope, || Ok(()))?;
        Ok(Self {
            root,
            scope,
            project,
            access,
        })
    }

    // 获取签名策略时不持有会话锁或数据库写锁。最终事务在会话检查下提交。
    fn guarded<T>(&self, action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let policy = crate::trial::managed_skill_policy(self.root)?;
        if Access::from_policy(policy.as_ref())? != self.access {
            return Err(STALE.into());
        }
        session::with_current(self.root, self.scope, action)
    }

    fn open(&self) -> Result<Store, String> {
        session::with_current(self.root, self.scope, || {
            Store::open(&self.root.join("db"), "local", "default").map_err(|_| DB_ERROR.into())
        })
    }

    fn transaction<T>(
        &self,
        db: &Store,
        op: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        self.guarded(|| transaction(db, op))
    }
}

async fn work<T: Send + 'static>(
    app: tauri::AppHandle,
    scope: String,
    project: String,
    action: impl FnOnce(&Workspace<'_>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    crate::trial::blocking(move || {
        let root = crate::trial::root(&app)?;
        let workspace = Workspace::bind(&root, &scope, &project)?;
        let result = action(&workspace)?;
        workspace.guarded(|| Ok(result))
    })
    .await
}

#[tauri::command]
pub async fn list_project_library(
    app: tauri::AppHandle,
    scope: String,
    project: String,
    query: String,
    use_revision: Option<String>,
    preference_only: Option<bool>,
) -> Result<Snapshot, String> {
    work(app, scope, project, move |w| {
        if preference_only == Some(true) {
            if !query.is_empty() {
                return Err(CHANGED.into());
            }
            return w.check_choice(use_revision.as_deref().ok_or(CHANGED)?);
        }
        w.list(&query, use_revision.as_deref())
    })
    .await
}
#[tauri::command]
pub async fn index_library_file(
    app: tauri::AppHandle,
    scope: String,
    project: String,
) -> Result<Option<Snapshot>, String> {
    work(app, scope, project, |w| {
        w.access.require_library()?;
        let Some(file) = crate::trial::files::pick_library_file()? else {
            return Ok(None);
        };
        w.index(&file).map(Some)
    })
    .await
}
#[tauri::command]
pub async fn remove_library_source(
    app: tauri::AppHandle,
    scope: String,
    project: String,
    doc_id: String,
    version: String,
) -> Result<Snapshot, String> {
    work(app, scope, project, move |w| w.remove(&doc_id, &version)).await
}
#[tauri::command]
pub async fn save_project_memory(
    app: tauri::AppHandle,
    scope: String,
    project: String,
    input: MemoryInput,
) -> Result<Snapshot, String> {
    work(app, scope, project, move |w| w.save(&input)).await
}
#[tauri::command]
pub async fn remove_project_memory(
    app: tauri::AppHandle,
    scope: String,
    project: String,
    memory_id: String,
    revision: String,
) -> Result<Snapshot, String> {
    work(app, scope, project, move |w| {
        w.forget(&memory_id, &revision)
    })
    .await
}

const DB_ERROR: &str = "本机资料库暂时不可用，请刷新后重试";
const CHANGED: &str = "资料或偏好已经变化，请刷新后重新确认";
const MAX_PROJECT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Indexed {
    // 完整路径只在 Rust 与本机 SQLite 之间传递。
    path: PathBuf,
    source: Source,
}

fn transaction<T>(db: &Store, op: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let tx =
        rusqlite::Transaction::new_unchecked(&db.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| DB_ERROR)?;
    let value = op()?;
    tx.commit().map_err(|_| DB_ERROR)?;
    Ok(value)
}

fn meta_key(project: &str) -> String {
    format!(
        "trial.library.v1.{}",
        crate::crypto::sha256_hex(project.as_bytes())
    )
}

fn sources(db: &Store, project: &str) -> Result<Vec<Indexed>, String> {
    let value = db.get_meta(&meta_key(project)).map_err(|_| DB_ERROR)?;
    value
        .map(|s| serde_json::from_str(&s).map_err(|_| "项目资料清单损坏，请联系管理员".to_owned()))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn save_sources(db: &Store, project: &str, rows: &[Indexed]) -> Result<(), String> {
    db.set_meta(
        &meta_key(project),
        &serde_json::to_string(rows).map_err(|_| DB_ERROR)?,
    )
    .map_err(|_| DB_ERROR.into())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(i64::MAX, |d| d.as_millis() as i64)
}

fn preferences(db: &Store, project: &str) -> Result<Vec<Preference>, String> {
    let now = now_ms();
    let effective = db
        .list_effective_memories(project, now)
        .map_err(|_| DB_ERROR)?;
    let mut all = effective.clone();
    // 同一偏好被项目值覆盖时仍可查看和删除个人默认值。
    for row in db.list_effective_memories("", now).map_err(|_| DB_ERROR)? {
        if row.scope == "personal" && !all.iter().any(|m| m.memory_id == row.memory_id) {
            all.push(row);
        }
    }
    all.into_iter()
        .filter(|row| matches!(row.key.as_str(), "format" | "note"))
        .map(|row| {
            let revision =
                crate::crypto::sha256_hex(&serde_json::to_vec(&row).map_err(|_| DB_ERROR)?);
            let effective = effective.iter().any(|m| m.memory_id == row.memory_id);
            Ok(Preference {
                row,
                revision,
                effective,
            })
        })
        .collect()
}

impl Workspace<'_> {
    pub(crate) fn index(&self, path: &Path) -> Result<Snapshot, String> {
        self.access.require_library()?;
        self.guarded(|| Ok(()))?;
        let project = self.project;
        let db = self.open()?;
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "txt" | "md" | "csv") {
            return Err("资料索引仅支持 TXT、MD 和 CSV".into());
        }
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("请选择有文件名的资料")?
            .to_string();
        let raw = crate::trial::files::read_library(path)?;
        let text = std::str::from_utf8(&raw)
            .map_err(|_| "请先将资料另存为 UTF-8 文本")?
            .trim_start_matches('\u{feff}');
        if text.trim().is_empty()
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err("请选择内容非空的 UTF-8 纯文本资料".into());
        }
        let version = crate::publish::content_digest(&raw);
        self.transaction(&db, || {
            let mut rows = sources(&db, project)?;
            let doc_id = match rows.iter().find(|entry| entry.path == path) {
                Some(row) => row.source.doc_id.clone(),
                None => crate::crypto::random_token("doc")?,
            };
            rows.retain(|row| row.source.doc_id != doc_id);
            if rows.len() >= 100
                || rows.iter().map(|r| r.source.bytes).sum::<usize>() + raw.len()
                    > MAX_PROJECT_BYTES
            {
                return Err(
                    "本项目最多索引 100 份资料，合计 32 MiB。请先撤销不再需要的索引。".into(),
                );
            }
            db.upsert_project_doc(&doc_id, project, &title, text, &version)
                .map_err(|_| DB_ERROR)?;
            rows.push(Indexed {
                path: path.to_owned(),
                source: Source {
                    doc_id,
                    title,
                    version,
                    bytes: raw.len(),
                },
            });
            save_sources(&db, project, &rows)
        })?;
        self.list("", None)
    }

    pub(crate) fn remove(&self, id: &str, version: &str) -> Result<Snapshot, String> {
        self.access.require_library()?;
        let project = self.project;
        let db = self.open()?;
        self.transaction(&db, || {
            let mut rows = sources(&db, project)?;
            let index = rows
                .iter()
                .position(|s| s.source.doc_id == id && s.source.version == version)
                .ok_or(CHANGED)?;
            rows.remove(index);
            db.revoke_project_doc(id).map_err(|_| DB_ERROR)?;
            save_sources(&db, project, &rows)
        })?;
        self.list("", None)
    }

    pub(crate) fn save(&self, input: &MemoryInput) -> Result<Snapshot, String> {
        self.access.require_memory()?;
        let project = self.project;
        let db = self.open()?;
        let scope = match input.scope.as_str() {
            "project" => project,
            "personal" => "",
            _ => return Err("仅能保存本项目或个人记忆".into()),
        };
        let value = input.value.trim();
        match input.key.as_str() {
            "format" if self.access.formats.contains(&value) => {}
            "format" => return Err("该成果格式尚未获得岗位授权".into()),
            "note"
                if !value.is_empty()
                    && value.chars().count() <= 300
                    && !value.chars().any(char::is_control) => {}
            _ => return Err("请选用内置格式，或填写 1 至 300 个字符的单行备注".into()),
        }
        let expires_at = match input.days {
            None => None,
            Some(days @ (1 | 7 | 30 | 90)) => Some(
                now_ms()
                    .checked_add(i64::from(days) * 86_400_000)
                    .ok_or("有效期超限")?,
            ),
            _ => return Err("请选择支持的有效期".into()),
        };
        self.transaction(&db, || {
            let rows = preferences(&db, project)?;
            if rows
                .iter()
                .any(|m| m.row.key == input.key && m.row.scope == "enterprise")
            {
                return Err("该项已有企业规则，不能覆盖".into());
            }
            let old = rows
                .iter()
                .find(|m| m.row.scope == input.scope && m.row.key == input.key);
            if old.map(|m| &m.revision) != input.expected.as_ref() {
                return Err(CHANGED.into());
            }
            let memory_id = match old {
                Some(m) => m.row.memory_id.clone(),
                None => crate::crypto::random_token("memory")?,
            };
            db.upsert_memory(&MemoryRow {
                memory_id,
                project: scope.into(),
                scope: input.scope.clone(),
                key: input.key.clone(),
                value: value.into(),
                source: "用户在本机确认".into(),
                expires_at,
            })
            .map_err(|_| DB_ERROR.to_owned())
        })?;
        self.list("", None)
    }

    pub(crate) fn forget(&self, id: &str, revision: &str) -> Result<Snapshot, String> {
        self.access.require_memory()?;
        let project = self.project;
        let db = self.open()?;
        self.transaction(&db, || {
            let rows = preferences(&db, project)?;
            let current = rows
                .iter()
                .find(|m| m.row.memory_id == id && m.revision == revision)
                .ok_or(CHANGED)?;
            if !matches!(current.row.scope.as_str(), "project" | "personal") {
                return Err("企业规则不可删除".into());
            }
            if db.delete_memory(id).map_err(|_| DB_ERROR)? != 1 {
                return Err(CHANGED.into());
            }
            Ok(())
        })?;
        self.list("", None)
    }

    pub(crate) fn list(&self, query: &str, use_revision: Option<&str>) -> Result<Snapshot, String> {
        if !query.is_empty() {
            self.access.require_library()?;
        }
        if use_revision.is_some() {
            self.access.require_memory()?;
        }
        let project = self.project;
        if query.chars().count() > 200 {
            return Err("查询词最多 200 个字符".into());
        }
        // 默认关闭的岗位只接收可用能力，不碰项目资料库和原件。
        if !self.access.library && !self.access.memory {
            return Ok(Snapshot {
                project: project.into(),
                access: self.access.clone(),
                applied_skill: None,
                sources: vec![],
                hits: vec![],
                memories: vec![],
                invalidated: 0,
            });
        }
        let db = self.open()?;
        let before = if self.access.library {
            sources(&db, project)?
        } else {
            vec![]
        };
        // 在获取 SQLite 写锁之前检查原件，防止慢磁盘长时间阻塞任务库。
        let mut valid = Vec::new();
        let mut removed = Vec::new();
        for row in &before {
            let verified = crate::trial::files::read_library(&row.path).is_ok_and(|bytes| {
                row.source.bytes == bytes.len()
                    && crate::publish::content_digest(&bytes) == row.source.version
            });
            if verified {
                valid.push(row.clone());
            } else {
                removed.push(&row.source.doc_id);
            }
        }
        let mut snapshot = self.transaction(&db, || {
            if self.access.library && sources(&db, project)? != before {
                return Err(CHANGED.into());
            }
            for id in &removed {
                db.revoke_project_doc(id).map_err(|_| DB_ERROR)?;
            }
            if !removed.is_empty() {
                save_sources(&db, project, &valid)?;
            }
            let mut hits = if self.access.library && !query.trim().is_empty() {
                db.search_project_docs(query, Some(project))
                    .map_err(|_| DB_ERROR)?
            } else {
                vec![]
            };
            hits.retain(|h| {
                valid
                    .iter()
                    .any(|row| h.doc_id == row.source.doc_id && h.version == row.source.version)
            });
            for hit in &mut hits {
                if hit.snippet.chars().count() > 360 {
                    let lower = hit.snippet.to_lowercase();
                    let q = query.trim().to_lowercase();
                    let center = lower.find(&q).map_or(0, |idx| lower[..idx].chars().count());
                    let start = center.saturating_sub(80);
                    let excerpt = hit
                        .snippet
                        .chars()
                        .skip(start)
                        .take(360)
                        .collect::<String>();
                    hit.snippet = format!(
                        "{}{}{}",
                        if start > 0 { "…" } else { "" },
                        excerpt,
                        if hit.snippet.chars().count() > start + 360 {
                            "…"
                        } else {
                            ""
                        }
                    );
                }
            }
            Ok(Snapshot {
                project: project.into(),
                sources: valid.into_iter().map(|row| row.source).collect(),
                hits,
                access: self.access.clone(),
                applied_skill: None,
                memories: if self.access.memory {
                    preferences(&db, project)?
                } else {
                    vec![]
                },
                invalidated: removed.len(),
            })
        })?;
        if let Some(revision) = use_revision {
            snapshot.applied_skill = self.resolve_choice(&db, &snapshot.memories, revision)?;
        }
        Ok(snapshot)
    }

    // 首页恢复与提交前只需复核格式，不能顺带打开项目资料或返回备注正文。
    fn check_choice(&self, expected: &str) -> Result<Snapshot, String> {
        self.access.require_memory()?;
        let db = self.open()?;
        let rows = preferences(&db, self.project)?;
        Ok(Snapshot {
            project: self.project.into(),
            access: self.access.clone(),
            applied_skill: self.resolve_choice(&db, &rows, expected)?,
            memories: vec![],
            sources: vec![],
            hits: vec![],
            invalidated: 0,
        })
    }

    fn format_target(
        &self,
        memories: &[Preference],
        expected: &str,
    ) -> Result<Option<(String, &'static str)>, String> {
        self.access.require_memory()?;
        let Some(format) = memories
            .iter()
            .find(|m| m.effective && m.row.key == "format" && m.revision == expected)
        else {
            return Ok(None);
        };
        let value = format.row.value.as_str();
        if !self.access.formats.contains(&value) {
            return Err("岗位已不允许该格式，请修改或删除原偏好".into());
        }
        let (_, kind) = FORMATS
            .iter()
            .find(|(key, _)| *key == value)
            .ok_or(CHANGED)?;
        let prefix = if self.access.sequence.is_some() {
            "s-"
        } else {
            "builtin-"
        };
        Ok(Some((format!("{prefix}{kind}"), *kind)))
    }

    // 领取业务文件前再次使用当前工作区、有效偏好和已经核实的技能。调用方不能用
    // 同名技能或另一项目的版本代替选择，也不能借此重新激活已经撤销的技能。
    pub(crate) fn verify_choice(
        &self,
        db: &Store,
        expected: &str,
        skill: &crate::skill_runtime::ResolvedSkill,
    ) -> Result<(), String> {
        self.guarded(|| {
            let rows = preferences(db, self.project)?;
            let (id, kind) = self.format_target(&rows, expected)?.ok_or(CHANGED)?;
            if skill.skill_id != id
                || skill.kind != kind
                || (!skill.project.is_empty() && skill.project != self.project)
            {
                return Err(CHANGED.into());
            }
            Ok(())
        })
    }

    fn resolve_choice(
        &self,
        db: &Store,
        memories: &[Preference],
        expected: &str,
    ) -> Result<Option<String>, String> {
        let Some((skill_id, _)) = self.format_target(memories, expected)? else {
            return Ok(None);
        };
        // 只解析获准且已生效的同源版本，受管偏好不能回退到个人或内置技能。
        let skill = crate::skill_runtime::resolve(self.root, &skill_id)
            .map_err(|reason| format!("请先核对技能的同步和生效状态。{reason}"))?;
        // 核对技能期间另一窗口可能已删除、覆盖偏好或超过有效期。
        self.verify_choice(db, expected, &skill)?;
        Ok(Some(skill_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    // 所有旧版行为用例也必须经过与 IPC 相同的工作区绑定。
    fn open(root: &Path, project: &str) -> Result<Store, String> {
        Workspace::bind(root, "local", project)?.open()
    }
    fn list(root: &Path, project: &str, query: &str) -> Result<Snapshot, String> {
        Workspace::bind(root, "local", project)?.list(query, None)
    }
    fn index(root: &Path, project: &str, file: &Path) -> Result<Snapshot, String> {
        Workspace::bind(root, "local", project)?.index(file)
    }
    fn remove(root: &Path, project: &str, id: &str, version: &str) -> Result<Snapshot, String> {
        Workspace::bind(root, "local", project)?.remove(id, version)
    }
    fn save(root: &Path, project: &str, input: &MemoryInput) -> Result<Snapshot, String> {
        Workspace::bind(root, "local", project)?.save(input)
    }
    fn forget(root: &Path, project: &str, id: &str, version: &str) -> Result<Snapshot, String> {
        Workspace::bind(root, "local", project)?.forget(id, version)
    }

    fn memory(scope: &str, value: &str) -> MemoryInput {
        MemoryInput {
            scope: scope.into(),
            key: "format".into(),
            value: value.into(),
            days: Some(7),
            expected: None,
        }
    }

    #[test]
    fn draft_recheck_never_reads_project_index_or_returns_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let w = Workspace::bind(tmp.path(), "local", "甲").unwrap();
        let saved = w.save(&memory("project", "docx")).unwrap();
        let revision = &saved.memories[0].revision;
        let mut note = memory("personal", "仅测试用的私人说明");
        note.key = "note".into();
        w.save(&note).unwrap();
        let db = w.open().unwrap();
        db.set_meta(&meta_key("甲"), "broken-index").unwrap();
        assert!(w.list("", None).is_err());
        let checked = w.check_choice(revision).unwrap();
        assert_eq!(checked.applied_skill.as_deref(), Some("builtin-minutes"));
        assert!(
            checked.sources.is_empty() && checked.hits.is_empty() && checked.memories.is_empty()
        );
        assert_eq!(checked.invalidated, 0);
        assert!(w.check_choice("old").unwrap().applied_skill.is_none());
        assert!(w.list("", None).is_err());
    }

    #[test]
    fn only_explicitly_indexed_sources_are_locatable_and_scoped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("开工说明.txt");
        fs::write(&file, "第一条\n节点 2 月 1 日\n第三条").unwrap();
        assert!(list(root, "甲", "节点").unwrap().hits.is_empty());
        let first = index(root, "甲", &file).unwrap();
        assert_eq!(first.sources.len(), 1);
        assert_eq!(index(root, "甲", &file).unwrap().sources.len(), 1);
        assert!(list(root, "乙", "节点").unwrap().hits.is_empty());
        let a = list(root, "甲", "节点").unwrap();
        assert_eq!(a.hits.len(), 1);
        assert!(a.hits[0].citation.ends_with("#L2"));
        assert_eq!(a.hits[0].snippet, "节点 2 月 1 日");
        assert!(
            !serde_json::to_string(&a)
                .unwrap()
                .contains(&root.to_string_lossy().to_string())
        );
        let id = &a.sources[0].doc_id;
        let v = &a.sources[0].version;
        assert!(remove(root, "乙", id, v).is_err());
        assert!(remove(root, "甲", id, "old").is_err());
        assert!(remove(root, "甲", id, v).unwrap().sources.is_empty());
        assert!(list(root, "甲", "节点").unwrap().hits.is_empty());
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            "第一条\n节点 2 月 1 日\n第三条"
        );
    }

    #[test]
    fn a_replaced_or_missing_original_removes_the_derived_body_before_search() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("资料.md");
        fs::write(&path, "旧日期").unwrap();
        index(root, "甲", &path).unwrap();
        fs::write(&path, "新日期").unwrap();
        let removed = list(root, "甲", "旧日期").unwrap();
        assert_eq!(removed.invalidated, 1);
        assert!(removed.sources.is_empty() && removed.hits.is_empty());
        let db = Store::open(&root.join("db"), "local", "default").unwrap();
        assert!(
            db.search_project_docs("旧日期", Some("甲"))
                .unwrap()
                .is_empty()
        );
        assert!(list(root, "甲", "新日期").unwrap().hits.is_empty());
        index(root, "甲", &path).unwrap();
        fs::rename(&path, root.join("另存.md")).unwrap();
        assert!(list(root, "甲", "新日期").unwrap().hits.is_empty());
        assert!(db.search_project_docs("新日期", None).unwrap().is_empty());
    }

    #[test]
    fn default_personal_and_project_preferences_require_confirmation_for_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let first = save(root, "甲", &memory("personal", "docx")).unwrap();
        assert_eq!(first.memories[0].row.value, "docx");
        let second = save(root, "甲", &memory("project", "pptx")).unwrap();
        assert_eq!(second.memories.len(), 2);
        assert_eq!(list(root, "乙", "").unwrap().memories[0].row.value, "docx");
        let scoped = second.memories.iter().find(|m| m.effective).unwrap();
        assert_eq!(scoped.row.value, "pptx");
        let mut change = memory("project", "xlsx");
        assert!(save(root, "甲", &change).is_err());
        change.expected = Some(scoped.revision.clone());
        let updated = save(root, "甲", &change).unwrap();
        assert!(save(root, "甲", &change).is_err());
        assert!(forget(root, "甲", &scoped.row.memory_id, &scoped.revision).is_err());
        let latest = updated.memories.iter().find(|m| m.effective).unwrap();
        assert!(forget(root, "乙", &latest.row.memory_id, &latest.revision).is_err());
        let after = forget(root, "甲", &latest.row.memory_id, &latest.revision).unwrap();
        assert_eq!(after.memories.len(), 1);
        assert!(after.memories[0].effective);
        assert_eq!(after.memories[0].row.value, "docx");
    }

    #[test]
    fn expired_memory_has_no_effect_and_enterprise_rules_are_immutable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let db = Store::open(&root.join("db"), "local", "default").unwrap();
        let mut sample = MemoryRow {
            memory_id: "expired".into(),
            project: "甲".into(),
            scope: "project".into(),
            key: "format".into(),
            value: "docx".into(),
            source: "测试".into(),
            expires_at: Some(1),
        };
        db.upsert_memory(&sample).unwrap();
        assert!(list(root, "甲", "").unwrap().memories.is_empty());
        sample.scope = "enterprise".into();
        sample.memory_id = "rule".into();
        sample.expires_at = None;
        db.upsert_memory(&sample).unwrap();
        assert!(save(root, "甲", &memory("project", "xlsx")).is_err());
        let visible = list(root, "甲", "").unwrap();
        assert_eq!(visible.memories[0].row.value, "docx");
        assert!(forget(root, "甲", "rule", &visible.memories[0].revision).is_err());
    }

    #[test]
    fn scope_and_file_boundaries_fail_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let managed = root.join("managed/subject");
        assert!(list(&managed, "甲", "").is_err());
        assert!(save(&managed, "甲", &memory("project", "docx")).is_err());
        assert!(list(root, "   ", "").is_err());
        assert!(save(root, "甲", &memory("enterprise", "docx")).is_err());
        assert!(save(root, "甲", &memory("project", "exe")).is_err());
        for (file, bytes) in [
            ("bad.pdf", b"testing".as_slice()),
            ("broken.txt", b"\xff"),
            ("bad.md", b"\0x"),
        ] {
            let path = root.join(file);
            fs::write(&path, bytes).unwrap();
            assert!(index(root, "甲", &path).is_err());
        }
        assert!(list(root, "甲", "").unwrap().sources.is_empty());
    }
    #[test]
    fn same_revision_in_two_windows_can_only_be_replaced_once() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let original = save(root, "同一项目", &memory("project", "pptx")).unwrap();
        let revision = original.memories[0].revision.clone();
        let barrier = std::sync::Barrier::new(2);
        let count = std::thread::scope(|scope| {
            let update = |value: &str| {
                let mut input = memory("project", value);
                input.expected = Some(revision.clone());
                barrier.wait();
                save(root, "同一项目", &input).is_ok()
            };
            let a = scope.spawn(move || update("xlsx"));
            let b = scope.spawn(move || update("docx"));
            usize::from(a.join().unwrap()) + usize::from(b.join().unwrap())
        });
        assert_eq!(count, 1);
        let updated = list(root, "同一项目", "").unwrap();
        assert_eq!(updated.memories.len(), 1);
        assert_ne!(updated.memories[0].row.value, "pptx");
    }

    #[test]
    fn failure_persisting_source_metadata_rolls_back_derived_body() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("摘要.txt");
        fs::write(&file, "尚未入库").unwrap();
        let db = open(root, "样例").unwrap();
        db.conn
            .execute_batch(
                "CREATE TRIGGER interrupt_meta BEFORE INSERT ON meta
            WHEN NEW.key LIKE 'trial.library.v1.%'
            BEGIN SELECT RAISE(ABORT,'test-only interruption'); END;",
            )
            .unwrap();
        assert!(index(root, "样例", &file).is_err());
        assert!(
            db.search_project_docs("尚未入库", Some("样例"))
                .unwrap()
                .is_empty()
        );
        assert!(sources(&db, "样例").unwrap().is_empty());
    }

    #[test]
    fn a_long_utf8_row_has_a_bounded_excerpt_around_the_requested_words() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("进度.csv");
        fs::write(
            &file,
            format!(
                "字段,备注\n甲,{}工程验收{}",
                "进展".repeat(4000),
                "记录".repeat(4000)
            ),
        )
        .unwrap();
        index(root, "样例", &file).unwrap();
        let view = list(root, "样例", "工程验收").unwrap();
        let hit = &view.hits[0];
        assert!(hit.citation.ends_with("#L2"));
        assert!(hit.snippet.contains("工程验收"));
        assert!(hit.snippet.chars().count() <= 362);
        assert!(list(root, "样例", &"词".repeat(201)).is_err());
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use crate::skill_runtime::ManagedSkillPolicy;

    #[test]
    fn enterprise_opt_ins_are_independent_and_bound_to_role_skills() {
        let mut policy = ManagedSkillPolicy {
            isolated: None,
            mandatory_skills: vec![],
            public_key_hex: String::new(),
            role: "工程".into(),
            allowed_skills: vec!["s-weekly".into(), "s-minutes".into()],
            allowed_tools: vec![
                "inspect_table_header".into(),
                "validate_office_result".into(),
            ],
            revocation_seq: 7,
            expires_at_ms: u64::MAX,
        };
        let none = Access::from_policy(Some(&policy)).unwrap();
        assert!(!none.library && !none.memory && none.formats.is_empty());
        policy.allowed_tools.push("project_memory".into());
        let memory_only = Access::from_policy(Some(&policy)).unwrap();
        assert!(!memory_only.library && memory_only.memory);
        assert_eq!(memory_only.formats, ["pptx", "docx"]);
        policy.allowed_tools = vec!["project_library".into()];
        let index_only = Access::from_policy(Some(&policy)).unwrap();
        assert!(index_only.library && !index_only.memory && index_only.formats.is_empty());
        policy.expires_at_ms = 0;
        assert!(Access::from_policy(Some(&policy)).is_err());
    }

    #[test]
    fn stale_workspace_is_rejected_before_opening_local_data_or_picker() {
        let base = tempfile::tempdir().unwrap();
        assert!(Workspace::bind(base.path(), "old-session", "甲").is_err());
        assert!(!base.path().join("db").exists());
        assert!(Workspace::bind(&base.path().join("managed/account"), "local", "甲").is_err());
    }

    #[test]
    fn preference_recheck_resolves_only_the_current_project_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let current = Workspace::bind(tmp.path(), "local", "甲").unwrap();
        let input = MemoryInput {
            scope: "project".into(),
            key: "format".into(),
            value: "pptx".into(),
            days: Some(7),
            expected: None,
        };
        let saved = current.save(&input).unwrap();
        assert!(saved.applied_skill.is_none());
        let memory = &saved.memories[0];
        let read = |lib: &Workspace| lib.list("", Some(&memory.revision)).unwrap().applied_skill;
        let peer = Workspace::bind(tmp.path(), "local", "乙").unwrap();
        assert_eq!(read(&current).as_deref(), Some("builtin-weekly"));
        assert!(read(&peer).is_none());
        current
            .forget(&memory.row.memory_id, &memory.revision)
            .unwrap();
        assert!(read(&current).is_none());
    }
}
