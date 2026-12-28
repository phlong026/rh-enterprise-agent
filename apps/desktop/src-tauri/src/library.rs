//! 项目资料和显式记忆。只有用户通过原生选择器逐份授权的本机文件可被索引。
use crate::store::{MemoryRow, ProjectDocHit, Store};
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

async fn work<T: Send + 'static>(
    app: tauri::AppHandle,
    project: String,
    action: impl FnOnce(&Path, &str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = crate::trial::root(&app)?;
        check_project(&root, &project)?;
        let result = action(&root, &project)?;
        if crate::trial::root(&app)? != root {
            return Err("身份已变化，请重新进入项目".into());
        }
        Ok(result)
    })
    .await
    .map_err(|_| "资料操作未完成，请刷新核对".to_owned())?
}

#[tauri::command]
pub async fn list_project_library(
    app: tauri::AppHandle,
    project: String,
    query: String,
) -> Result<Snapshot, String> {
    work(app, project, move |root, project| {
        list(root, project, &query)
    })
    .await
}
#[tauri::command]
pub async fn index_library_file(
    app: tauri::AppHandle,
    project: String,
) -> Result<Option<Snapshot>, String> {
    let current = app.clone();
    work(app, project, move |root, project| {
        let Some(file) = crate::trial::files::pick_library_file()? else {
            return Ok(None);
        };
        if crate::trial::root(&current)? != root {
            return Err("身份已变化，未读取所选文件".into());
        }
        index(root, project, &file).map(Some)
    })
    .await
}
#[tauri::command]
pub async fn remove_library_source(
    app: tauri::AppHandle,
    project: String,
    doc_id: String,
    version: String,
) -> Result<Snapshot, String> {
    work(app, project, move |root, project| {
        remove(root, project, &doc_id, &version)
    })
    .await
}
#[tauri::command]
pub async fn save_project_memory(
    app: tauri::AppHandle,
    project: String,
    input: MemoryInput,
) -> Result<Snapshot, String> {
    work(app, project, move |root, project| {
        save(root, project, &input)
    })
    .await
}
#[tauri::command]
pub async fn remove_project_memory(
    app: tauri::AppHandle,
    project: String,
    memory_id: String,
    revision: String,
) -> Result<Snapshot, String> {
    work(app, project, move |root, project| {
        forget(root, project, &memory_id, &revision)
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

fn check_project(root: &Path, project: &str) -> Result<(), String> {
    if project.is_empty()
        || project.trim() != project
        || project.chars().count() > 120
        || project.chars().any(char::is_control)
    {
        return Err("请选择有效的项目".into());
    }
    if root
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|dir| dir == "managed")
        || crate::trial::managed_skill_policy(root)?.is_some()
    {
        return Err("受管身份暂未开放资料索引和记忆，请在本机个人工作区使用".into());
    }
    Ok(())
}

fn open(root: &Path, project: &str) -> Result<Store, String> {
    check_project(root, project)?;
    Store::open(&root.join("db"), "local", "default").map_err(|_| DB_ERROR.into())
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

fn index(root: &Path, project: &str, path: &Path) -> Result<Snapshot, String> {
    let db = open(root, project)?;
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
    transaction(&db, || {
        let mut rows = sources(&db, project)?;
        let doc_id = match rows.iter().find(|entry| entry.path == path) {
            Some(row) => row.source.doc_id.clone(),
            None => crate::crypto::random_token("doc")?,
        };
        rows.retain(|row| row.source.doc_id != doc_id);
        if rows.len() >= 100
            || rows.iter().map(|r| r.source.bytes).sum::<usize>() + raw.len() > MAX_PROJECT_BYTES
        {
            return Err("本项目最多索引 100 份资料，合计 32 MiB。请先撤销不再需要的索引。".into());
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
    list(root, project, "")
}

fn remove(root: &Path, project: &str, id: &str, version: &str) -> Result<Snapshot, String> {
    let db = open(root, project)?;
    transaction(&db, || {
        let mut rows = sources(&db, project)?;
        let index = rows
            .iter()
            .position(|s| s.source.doc_id == id && s.source.version == version)
            .ok_or(CHANGED)?;
        rows.remove(index);
        db.revoke_project_doc(id).map_err(|_| DB_ERROR)?;
        save_sources(&db, project, &rows)
    })?;
    list(root, project, "")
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

fn save(root: &Path, project: &str, input: &MemoryInput) -> Result<Snapshot, String> {
    let db = open(root, project)?;
    let scope = match input.scope.as_str() {
        "project" => project,
        "personal" => "",
        _ => return Err("仅能保存本项目或个人记忆".into()),
    };
    let value = input.value.trim();
    match input.key.as_str() {
        "format" if matches!(value, "xlsx" | "pptx" | "docx") => {}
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
    transaction(&db, || {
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
    list(root, project, "")
}

fn forget(root: &Path, project: &str, id: &str, revision: &str) -> Result<Snapshot, String> {
    let db = open(root, project)?;
    transaction(&db, || {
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
    list(root, project, "")
}

fn list(root: &Path, project: &str, query: &str) -> Result<Snapshot, String> {
    let db = open(root, project)?;
    if query.chars().count() > 200 {
        return Err("查询词最多 200 个字符".into());
    }
    let before = sources(&db, project)?;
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
    transaction(&db, || {
        if sources(&db, project)? != before {
            return Err(CHANGED.into());
        }
        for id in &removed {
            db.revoke_project_doc(id).map_err(|_| DB_ERROR)?;
        }
        if !removed.is_empty() {
            save_sources(&db, project, &valid)?;
        }
        let mut hits = db
            .search_project_docs(query, Some(project))
            .map_err(|_| DB_ERROR)?;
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
            memories: preferences(&db, project)?,
            invalidated: removed.len(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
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
