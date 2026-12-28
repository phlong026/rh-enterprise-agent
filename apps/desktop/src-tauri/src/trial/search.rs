//! 搜索当前身份的真实任务投影，附件名必须经宿主复核原件后才能返回。
use super::{jobs, session};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::path::Path;

const PAGE: usize = 12;
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Project {
    name: String,
    tasks: usize,
    updated_at: u64,
}
#[derive(Debug, Serialize)]
pub struct Hit {
    id: String,
    title: String,
    project: String,
    skill_name: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fee_pending: Option<bool>,
    updated_at: u64,
    file_names: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct Results {
    hits: Vec<Hit>,
    notice: Option<String>,
    next_offset: Option<usize>,
}

async fn run<T: Send + 'static>(
    app: tauri::AppHandle,
    scope: String,
    action: impl FnOnce(&Path, &Store, &str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    super::blocking(move || {
        let root = super::root(&app)?;
        if session::scope(&root)? != scope {
            return Err("当前身份已变化，请重新搜索".into());
        }
        let value = action(&root, &jobs::open(&root)?, &scope)?;
        if session::scope(&root)? != scope {
            return Err("当前身份已变化，请重新搜索".into());
        }
        Ok(value)
    })
    .await
}

#[tauri::command]
pub async fn list_trial_projects(
    app: tauri::AppHandle,
    scope: String,
) -> Result<Vec<Project>, String> {
    run(app, scope, |_, db, _| projects(db)).await
}

#[tauri::command]
pub async fn create_trial_project(
    app: tauri::AppHandle,
    scope: String,
    name: String,
) -> Result<Vec<Project>, String> {
    run(app, scope, move |root, db, scope| {
        session::with_current(root, scope, || create(db, &name))
    })
    .await
}

#[tauri::command]
pub async fn search_trial_jobs(
    app: tauri::AppHandle,
    scope: String,
    query: String,
    project: Option<String>,
    offset: Option<usize>,
) -> Result<Results, String> {
    run(app, scope, move |_, db, _| {
        search(db, &query, project.as_deref(), offset.unwrap_or(0))
    })
    .await
}

const KEY: &str = "trial.projects.v1";
const DB: &str = "项目清单暂时不可用，请刷新重试";

fn stored(db: &Store) -> Result<Vec<Project>, String> {
    db.get_meta(KEY)
        .map_err(|_| DB)?
        .map(|value| {
            serde_json::from_str(&value).map_err(|_| "本机项目清单损坏，请检查备份".to_owned())
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

fn projects(db: &Store) -> Result<Vec<Project>, String> {
    let mut map = std::collections::BTreeMap::new();
    for mut row in stored(db)? {
        row.tasks = 0;
        map.insert(row.name.clone(), row);
    }
    for job in jobs::list(db)? {
        let row = map.entry(job.project.clone()).or_insert_with(|| Project {
            name: job.project,
            tasks: 0,
            updated_at: 0,
        });
        row.tasks += 1;
        row.updated_at = row.updated_at.max(job.updated_at);
    }
    let mut rows: Vec<_> = map.into_values().collect();
    rows.sort_by(|a, b| {
        a.name
            .is_empty()
            .cmp(&b.name.is_empty())
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(rows)
}

fn create(db: &Store, name: &str) -> Result<Vec<Project>, String> {
    if name.chars().any(char::is_control) {
        return Err("项目名称不能包含控制字符".into());
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("请填写 1 到 80 个字符的项目名称".into());
    }
    let tx =
        rusqlite::Transaction::new_unchecked(&db.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| DB)?;
    let mut projects = projects(db)?;
    if projects
        .iter()
        .any(|p| p.name.to_lowercase() == name.to_lowercase())
    {
        return Err("项目已存在，请在列表中选择".into());
    }
    let mut explicit = stored(db)?;
    let row = Project {
        name: name.into(),
        tasks: 0,
        updated_at: super::now(),
    };
    explicit.push(row.clone());
    db.set_meta(KEY, &serde_json::to_string(&explicit).map_err(|_| DB)?)
        .map_err(|_| DB)?;
    tx.commit().map_err(|_| DB)?;
    projects.insert(0, row);
    Ok(projects)
}

/// 先对任务投影做精确项目过滤和关键词筛选。只为当页命中的文件名复核原件，
/// 打开项目列表不会读取历史文件，也不把原文、历史路径或失效名称传给前端。
fn search(
    db: &Store,
    query: &str,
    project: Option<&str>,
    offset: usize,
) -> Result<Results, String> {
    if query.chars().count() > 200 || project.is_some_and(|p| p.chars().count() > 80) {
        return Err("关键词最多 200 个字符，项目名最多 80 个字符".into());
    }
    let q = query.trim().to_lowercase();
    if q.is_empty() && project.is_none() {
        return Ok(Results {
            hits: vec![],
            notice: Some("请输入关键词或选择项目".into()),
            next_offset: None,
        });
    }
    let mut hits = Vec::new();
    let mut invalidated = false;
    let mut candidates = jobs::list(db)?
        .into_iter()
        .filter(|h| project.is_none_or(|p| h.project == p))
        .filter(|h| {
            q.is_empty()
                || h.title.to_lowercase().contains(&q)
                || h.files.iter().any(|f| f.name.to_lowercase().contains(&q))
        })
        .skip(offset)
        .peekable();
    for head in candidates.by_ref().take(PAGE) {
        let mut file_names = Vec::new();
        let matched = head
            .files
            .iter()
            .filter(|f| !q.is_empty() && f.name.to_lowercase().contains(&q))
            .collect::<Vec<_>>();
        if !matched.is_empty() {
            let record = jobs::load(db, &head.id)?;
            for info in matched {
                let valid = record.sources.iter().any(|s| {
                    s.info.name == info.name
                        && s.info.sha256 == info.sha256
                        && s.info.size == info.size
                        && s.read().is_ok()
                });
                if valid {
                    if !file_names.contains(&info.name) {
                        file_names.push(info.name.clone());
                    }
                } else {
                    invalidated = true;
                }
            }
        }
        if !q.is_empty() && !head.title.to_lowercase().contains(&q) && file_names.is_empty() {
            continue;
        }
        hits.push(Hit {
            id: head.id,
            title: head.title,
            project: head.project,
            skill_name: head.skill_name,
            status: head.status,
            fee_pending: head.fee_pending,
            updated_at: head.updated_at,
            file_names,
        });
    }
    let notice = if invalidated {
        Some("部分原件发生变化、被移走或授权已收回，未显示对应文件名。".into())
    } else {
        None
    };
    let next_offset = candidates.peek().map(|_| offset + PAGE);
    Ok(Results {
        hits,
        notice,
        next_offset,
    })
}

#[cfg(test)]
mod tests {
    use super::super::files::Source;
    use super::*;
    use serde_json::json;
    use std::fs;

    fn store(root: &Path) -> Store {
        Store::open(&root.join("db"), "local", "default").unwrap()
    }

    fn job(db: &Store, id: &str, project: &str, title: &str, path: Option<&Path>) {
        let sources = path
            .map(|p| Source::open(p.to_owned()).unwrap())
            .into_iter()
            .collect::<Vec<_>>();
        let head = jobs::Header {
            id: id.to_owned(),
            title: title.to_owned(),
            project: project.to_owned(),
            updated_at: 10,
            status: "review".into(),
            generation: 1,
            files: sources.iter().map(|s| s.info.clone()).collect(),
            ..Default::default()
        };
        let details = jobs::Job {
            head: head.clone(),
            ..Default::default()
        };
        let data = json!({"job":details,"sources":sources,"request_hash":"test"});
        db.create_task(id, title).unwrap();
        db.conn
            .execute(
                "INSERT INTO office_jobs(task_id,generation,summary,data) VALUES(?1,1,?2,?3)",
                rusqlite::params![id, serde_json::to_string(&head).unwrap(), data.to_string()],
            )
            .unwrap();
    }

    #[test]
    fn fresh_project_list_is_empty_and_merges_implicit_real_tasks_on_reopen() {
        let tmp = tempfile::tempdir().unwrap();
        let db = store(tmp.path());
        assert!(projects(&db).unwrap().is_empty());
        let p = create(&db, "  新项目  ").unwrap();
        assert_eq!(p[0].name, "新项目");
        assert!(create(&db, "新项目").is_err());
        assert!(create(&db, " \t").is_err());
        assert!(create(&db, &"名".repeat(81)).is_err());
        job(&db, "first", "在建", "周报", None);
        job(&db, "second", "在建", "现场周报", None);
        job(&db, "third", "", "会议纪要", None);
        assert!(create(&db, "在建").is_err());
        drop(db);
        let again = store(tmp.path());
        let all = projects(&again).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all.iter().find(|p| p.name == "在建").unwrap().tasks, 2);
        assert_eq!(all.iter().find(|p| p.name == "新项目").unwrap().tasks, 0);
        assert_eq!(search(&again, "", Some(""), 0).unwrap().hits[0].id, "third");
        assert_eq!(search(&again, "周报", None, 0).unwrap().hits.len(), 2);
        assert!(search(&again, "", None, 0).unwrap().hits.is_empty());
    }

    #[test]
    fn scoped_attachment_matches_require_current_hash_and_never_return_content_or_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let db = store(root);
        let path = root.join("工程进度.CSV");
        fs::write(&path, "不应搜索正文").unwrap();
        job(&db, "one", "甲", "开工记录", Some(&path));
        job(&db, "two", "乙", "同名资料", Some(&path));
        let current = search(&db, "进度.csv", Some("甲"), 0).unwrap();
        assert_eq!(current.hits.len(), 1);
        assert_eq!(current.hits[0].id, "one");
        assert_eq!(current.hits[0].file_names, ["工程进度.CSV"]);
        let json = serde_json::to_string(&current).unwrap();
        assert!(!json.contains(&root.to_string_lossy().to_string()));
        assert!(!json.contains("不应搜索正文"));
        assert!(search(&db, "不应", None, 0).unwrap().hits.is_empty());
        fs::write(&path, "新版本").unwrap();
        let stale = search(&db, "进度", None, 0).unwrap();
        assert!(stale.hits.is_empty());
        assert!(stale.notice.unwrap().contains("变化"));
        let historical = search(&db, "开工", Some("甲"), 0).unwrap();
        assert_eq!(historical.hits.len(), 1);
        assert!(historical.hits[0].file_names.is_empty());
        fs::rename(&path, root.join("移动后.csv")).unwrap();
        assert!(search(&db, "进度", None, 0).unwrap().hits.is_empty());
    }

    #[test]
    fn pages_have_no_duplicates_and_another_identity_has_no_hits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let db = store(root);
        for i in 0..(PAGE + 1) {
            job(&db, &format!("id-{i}"), "工程", "同一待审任务", None);
        }
        let first = search(&db, "待审", None, 0).unwrap();
        assert_eq!(first.hits.len(), PAGE);
        let rest = search(&db, "待审", None, first.next_offset.unwrap()).unwrap();
        assert_eq!(rest.hits.len(), 1);
        assert!(rest.next_offset.is_none());
        assert!(!first.hits.iter().any(|h| h.id == rest.hits[0].id));
        let other = store(&root.join("separate"));
        assert!(projects(&other).unwrap().is_empty());
        assert!(search(&other, "待审", None, 0).unwrap().hits.is_empty());
    }
}
