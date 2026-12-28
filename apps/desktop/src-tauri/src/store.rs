//! 本地任务存储（R03 / T03 / AC03A、AC03B）。
//!
//! 按企业与用户分库：`<db 根>/<tenant>/<subject>.sqlite3`，互相不可见。
//! 迁移采用 SQLite 一致性快照和独立写事务：任何一步失败，
//! 原库文件字节不变且仍可按旧版本打开（AC03B）；旧程序遇新库版本直接拒绝写入。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

/// 当前程序支持的 schema 版本；降低版本号的迁移不支持（不可逆）。
pub const SCHEMA_VERSION: u32 = 5;

/// 标识约束：租户/用户只允许字母数字下划线连字符，防止路径穿越与跨库引用。
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[derive(Debug)]
pub enum StoreError {
    InvalidId(String),
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    Migration(String),
    /// 库版本比当前程序新：拒绝打开，绝不降级写坏数据
    TooNew { found: u32 },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId(s) => write!(f, "非法标识: {s}"),
            Self::Io(e) => write!(f, "文件错误: {e}"),
            Self::Sqlite(e) => write!(f, "SQLite 错误: {e}"),
            Self::Migration(s) => write!(f, "迁移失败: {s}"),
            Self::TooNew { found } => write!(f, "库版本 {found} 高于程序支持版本 {SCHEMA_VERSION}，拒绝打开"),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

/// 单库路径：`<root>/<tenant>/<subject>.sqlite3`
pub fn db_path(root: &Path, tenant: &str, subject: &str) -> Result<PathBuf, StoreError> {
    for id in [tenant, subject] {
        if !valid_id(id) {
            return Err(StoreError::InvalidId(id.to_string()));
        }
    }
    Ok(root.join(tenant).join(format!("{subject}.sqlite3")))
}

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tasks (
  task_id TEXT NOT NULL,
  tenant TEXT NOT NULL,
  subject TEXT NOT NULL,
  title TEXT NOT NULL,
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (task_id)
);
CREATE TABLE IF NOT EXISTS events (
  task_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  type TEXT NOT NULL,
  protocol_major INTEGER NOT NULL,
  revision INTEGER NOT NULL,
  payload TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (task_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_tasks_subject ON tasks (tenant, subject, updated_at);
"#;

/// v2：本地技能登记（T08）。状态与生效回执持久化，重启保持（AC08A）。
const SCHEMA_V2: &str = r#"
CREATE TABLE IF NOT EXISTS skills (
  skill_id TEXT NOT NULL,
  tenant TEXT NOT NULL,
  subject TEXT NOT NULL,
  name TEXT NOT NULL,
  source TEXT NOT NULL,
  version TEXT NOT NULL,
  digest TEXT NOT NULL,
  state TEXT NOT NULL,
  mandatory INTEGER NOT NULL DEFAULT 0,
  activation_request TEXT,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (tenant, subject, skill_id)
);
"#;

/// v3：分离恢复与操作查单（T21 / AC21A、AC21B、V2-11）。
/// 请求号为幂等主键，持久化意图、载荷摘要、目标路径与回执，重启可查单防重发。
const SCHEMA_V3: &str = r#"
CREATE TABLE IF NOT EXISTS recovery_intents (
  request_id TEXT NOT NULL,
  tenant TEXT NOT NULL,
  subject TEXT NOT NULL,
  task_id TEXT NOT NULL,
  action TEXT NOT NULL,
  payload_digest TEXT NOT NULL,
  target_path TEXT NOT NULL,
  status TEXT NOT NULL,
  receipt_id TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (tenant, subject, request_id)
);
CREATE INDEX IF NOT EXISTS idx_intents_task ON recovery_intents (tenant, subject, task_id);
"#;

/// v4：项目资料检索（T37）与可控记忆（T38）持久化。
/// 撤权/删除直接清理派生文本；个人/项目记忆严格隔离，企业规则优先。
const SCHEMA_V4: &str = r#"
CREATE TABLE IF NOT EXISTS project_docs (
  doc_id TEXT NOT NULL,
  tenant TEXT NOT NULL,
  subject TEXT NOT NULL,
  project TEXT NOT NULL,
  title TEXT NOT NULL,
  content TEXT NOT NULL,
  version TEXT NOT NULL,
  authorized INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (tenant, subject, doc_id)
);
CREATE TABLE IF NOT EXISTS user_memories (
  memory_id TEXT NOT NULL,
  tenant TEXT NOT NULL,
  subject TEXT NOT NULL,
  project TEXT NOT NULL DEFAULT '',
  scope TEXT NOT NULL CHECK (scope IN ('enterprise', 'project', 'personal')),
  mem_key TEXT NOT NULL,
  mem_value TEXT NOT NULL,
  source TEXT NOT NULL,
  expires_at INTEGER,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (tenant, subject, memory_id)
);
"#;

/// 只保存本机工作流元数据、结果草稿，不复制用户的输入原件。
const SCHEMA_V5: &str = r#"
CREATE TABLE IF NOT EXISTS office_jobs (
  task_id TEXT PRIMARY KEY REFERENCES tasks(task_id),
  generation INTEGER NOT NULL,
  summary TEXT NOT NULL,
  data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS office_drafts (
  task_id TEXT NOT NULL REFERENCES office_jobs(task_id),
  revision INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  payload BLOB NOT NULL,
  PRIMARY KEY (task_id, revision)
);
"#;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn read_schema_version(conn: &Connection) -> Result<u32, StoreError> {
    // v0（旧库）可能没有 meta 表
    let exists: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='meta'",
            [],
            |r| r.get(0),
        )
        .map_err(StoreError::from)?;
    if !exists {
        return Ok(0);
    }
    let v: String = conn
        .query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0))
        .map_err(StoreError::from)?;
    v.parse::<u32>()
        .map_err(|e| StoreError::Migration(format!("schema_version 无法解析: {e}")))
}

/// 打开或创建分库，执行迁移后返回连接。
///
/// `migrate_hook` 仅供测试注入失败（每完成一步调用一次，返回 Err 即中断）。
fn open_connection(
    path: &Path,
    migrate_hook: Option<&dyn Fn(u32) -> Result<(), String>>,
) -> Result<Connection, StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let current = read_schema_version(&conn)?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::TooNew { found: current });
    }
    if current == SCHEMA_VERSION {
        return Ok(conn);
    }

    // 先锁定写入者，再用第二个连接读取同一时点的一致性快照，包含已提交的 WAL。
    // 其他进程在等待写锁期间可能已完成迁移，务必重新读取。
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut v = read_schema_version(&tx)?;
    if v > SCHEMA_VERSION {
        return Err(StoreError::TooNew { found: v });
    }
    let populated: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')", [], |r| r.get(0),
    )?;
    if v < SCHEMA_VERSION && populated {
        let backup = path.with_extension("sqlite3.bak");
        let tmp = path.with_extension(format!("sqlite3.{}.snapshot", crate::crypto::random_token("v").map_err(StoreError::Migration)?));
        let snapshot = Connection::open(path)?;
        let destination = tmp.to_str().ok_or_else(|| StoreError::Migration("备份路径格式错误".into()))?;
        snapshot.execute("VACUUM INTO ?1", [destination])?;
        let check = Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let integrity: String = check.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if integrity != "ok" || read_schema_version(&check)? != v {
            return Err(StoreError::Migration("迁移前备份校验失败".into()));
        }
        drop(check);
        if backup.exists() {
            let prior = tmp.with_extension("prior.bak");
            fs::rename(&backup, prior)?;
        }
        fs::rename(tmp, backup)?;
    }
    while v < SCHEMA_VERSION {
        let next = v + 1;
        tx.execute_batch(match next {
            1 => SCHEMA_V1,
            2 => SCHEMA_V2,
            3 => SCHEMA_V3,
            4 => SCHEMA_V4,
            5 => SCHEMA_V5,
            other => return Err(StoreError::Migration(format!("未知迁移步骤 {other}"))),
        }).map_err(|e| StoreError::Migration(format!("v{v}→v{next} 失败: {e}")))?;
        set_schema_version(&tx, next)?;
        if let Some(hook) = migrate_hook {
            hook(next).map_err(StoreError::Migration)?;
        }
        v = next;
    }
    tx.commit()?;
    Ok(conn)
}

fn set_schema_version(conn: &Connection, v: u32) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [v.to_string()],
    )
    .map_err(StoreError::from)?;
    Ok(())
}

/// 某企业某用户的本地库；跨主体不可见（AC03A）。
pub struct Store {
    pub(crate) conn: Connection,
    tenant: String,
    subject: String,
    path: PathBuf,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("tenant", &self.tenant)
            .field("subject", &self.subject)
            .field("path", &self.path)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub task_id: String,
    pub title: String,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub task_id: String,
    pub seq: i64,
    pub kind: String,
    pub protocol_major: u32,
    pub revision: i64,
    pub payload: String,
}

impl Store {
    pub fn open(root: &Path, tenant: &str, subject: &str) -> Result<Self, StoreError> {
        Self::open_with_hook(root, tenant, subject, None)
    }

    /// 测试入口：注入迁移失败钩子
    pub fn open_with_hook(
        root: &Path,
        tenant: &str,
        subject: &str,
        migrate_hook: Option<&dyn Fn(u32) -> Result<(), String>>,
    ) -> Result<Self, StoreError> {
        let path = db_path(root, tenant, subject)?;
        let conn = open_connection(&path, migrate_hook)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        Ok(Self {
            conn,
            tenant: tenant.to_string(),
            subject: subject.to_string(),
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        read_schema_version(&self.conn)
    }

    /// 迁移前备份路径（仅发生过迁移时存在）
    pub fn backup_path(&self) -> PathBuf {
        self.path.with_extension("sqlite3.bak")
    }

    pub fn create_task(&self, task_id: &str, title: &str) -> Result<(), StoreError> {
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO tasks (task_id, tenant, subject, title, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'created', ?5, ?5)",
                rusqlite::params![task_id, self.tenant, self.subject, title, now],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    /// 追加事件；同 (task_id, seq) 重复写入直接报错（去重与补齐语义由 T04 在此之上实现）。
    #[allow(clippy::too_many_arguments)]
    pub fn append_event(
        &self,
        task_id: &str,
        seq: i64,
        kind: &str,
        protocol_major: u32,
        revision: i64,
        payload_json: &str,
    ) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO events (task_id, seq, type, protocol_major, revision, payload, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![task_id, seq, kind, protocol_major, revision, payload_json, now_ms()],
            )
            .map_err(StoreError::from)?;
        // 同步维护任务索引的最新时间
        self.conn
            .execute(
                "UPDATE tasks SET updated_at = ?2, status = 'active' WHERE task_id = ?1",
                rusqlite::params![task_id, now_ms()],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT task_id, title, status, updated_at FROM tasks ORDER BY updated_at DESC")
            .map_err(StoreError::from)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TaskRow {
                    task_id: r.get(0)?,
                    title: r.get(1)?,
                    status: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .map_err(StoreError::from)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::from)?;
        Ok(rows)
    }

    pub fn list_events(&self, task_id: &str) -> Result<Vec<EventRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT task_id, seq, type, protocol_major, revision, payload
                 FROM events WHERE task_id = ?1 ORDER BY seq ASC",
            )
            .map_err(StoreError::from)?;
        let rows = stmt
            .query_map([task_id], |r| {
                Ok(EventRow {
                    task_id: r.get(0)?,
                    seq: r.get(1)?,
                    kind: r.get(2)?,
                    protocol_major: r.get(3)?,
                    revision: r.get(4)?,
                    payload: r.get(5)?,
                })
            })
            .map_err(StoreError::from)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::from)?;
        Ok(rows)
    }

    // ---- 本地技能登记（T08）----

    /// 写入或更新技能登记（同 tenant+subject+skill_id 覆盖）。
    pub fn upsert_skill(&self, skill: &SkillRow) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO skills (skill_id, tenant, subject, name, source, version, digest, state, mandatory, activation_request, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(tenant, subject, skill_id) DO UPDATE SET
                   name = excluded.name, source = excluded.source, version = excluded.version,
                   digest = excluded.digest, state = excluded.state, mandatory = excluded.mandatory,
                   activation_request = excluded.activation_request, updated_at = excluded.updated_at",
                rusqlite::params![
                    skill.skill_id,
                    self.tenant,
                    self.subject,
                    skill.name,
                    skill.source,
                    skill.version,
                    skill.digest,
                    skill.state,
                    skill.mandatory as i64,
                    skill.activation_request,
                    now_ms()
                ],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT skill_id, name, source, version, digest, state, mandatory, activation_request
                 FROM skills WHERE tenant = ?1 AND subject = ?2 ORDER BY source, name",
            )
            .map_err(StoreError::from)?;
        let rows = stmt
            .query_map(rusqlite::params![self.tenant, self.subject], |r| {
                Ok(SkillRow {
                    skill_id: r.get(0)?,
                    name: r.get(1)?,
                    source: r.get(2)?,
                    version: r.get(3)?,
                    digest: r.get(4)?,
                    state: r.get(5)?,
                    mandatory: r.get::<_, i64>(6)? != 0,
                    activation_request: r.get(7)?,
                })
            })
            .map_err(StoreError::from)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::from)?;
        Ok(rows)
    }

    /// 更新技能状态与生效回执请求号（状态持久化，重启保持）。
    pub fn set_skill_state(
        &self,
        skill_id: &str,
        state: &str,
        activation_request: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE skills SET state = ?3, activation_request = ?4, updated_at = ?5
                 WHERE tenant = ?1 AND subject = ?2 AND skill_id = ?6",
                rusqlite::params![
                    self.tenant,
                    self.subject,
                    state,
                    activation_request,
                    now_ms(),
                    skill_id
                ],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    /// 读取元数据键（设置等小型持久化状态）。
    pub fn get_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [key],
                |r| r.get::<_, String>(0),
            )
            .map(|v| Some(v));
        match row {
            Ok(v) => Ok(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    /// 写入元数据键。
    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [key, value],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    // ---- T21 持久化意图与操作查单（AC21A/B、V2-11）----

    /// 记录操作意图：同请求号同摘要幂等返回；同请求号异载荷直接拒绝。
    pub fn record_intent(
        &self,
        request_id: &str,
        task_id: &str,
        action: &str,
        payload_digest: &str,
        target_path: &str,
    ) -> Result<RecoveryIntentRow, StoreError> {
        if let Some(existing) = self.get_intent(request_id)? {
            if existing.payload_digest != payload_digest || existing.target_path != target_path {
                return Err(StoreError::Migration(format!(
                    "幂等键冲突：请求号 {request_id} 已绑定不同载荷或目标"
                )));
            }
            return Ok(existing);
        }
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO recovery_intents
                 (request_id, tenant, subject, task_id, action, payload_digest, target_path, status, receipt_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', NULL, ?8, ?8)",
                rusqlite::params![
                    request_id,
                    self.tenant,
                    self.subject,
                    task_id,
                    action,
                    payload_digest,
                    target_path,
                    now
                ],
            )
            .map_err(StoreError::from)?;
        self.get_intent(request_id)?
            .ok_or_else(|| StoreError::Migration("写入意图后读取失败".into()))
    }

    pub fn get_intent(&self, request_id: &str) -> Result<Option<RecoveryIntentRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT request_id, task_id, action, payload_digest, target_path, status, receipt_id
                 FROM recovery_intents
                 WHERE tenant = ?1 AND subject = ?2 AND request_id = ?3",
            )
            .map_err(StoreError::from)?;
        let res = stmt.query_row(rusqlite::params![self.tenant, self.subject, request_id], |r| {
            Ok(RecoveryIntentRow {
                request_id: r.get(0)?,
                task_id: r.get(1)?,
                action: r.get(2)?,
                payload_digest: r.get(3)?,
                target_path: r.get(4)?,
                status: r.get(5)?,
                receipt_id: r.get(6)?,
            })
        });
        match res {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    pub fn update_intent_status(
        &self,
        request_id: &str,
        status: &str,
        receipt_id: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE recovery_intents
                 SET status = ?1, receipt_id = ?2, updated_at = ?3
                 WHERE tenant = ?4 AND subject = ?5 AND request_id = ?6",
                rusqlite::params![status, receipt_id, now_ms(), self.tenant, self.subject, request_id],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    pub fn list_intents(&self, task_id: Option<&str>) -> Result<Vec<RecoveryIntentRow>, StoreError> {
        let mut out = Vec::new();
        if let Some(tid) = task_id {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT request_id, task_id, action, payload_digest, target_path, status, receipt_id
                     FROM recovery_intents
                     WHERE tenant = ?1 AND subject = ?2 AND task_id = ?3
                     ORDER BY created_at ASC",
                )
                .map_err(StoreError::from)?;
            let rows = stmt
                .query_map(rusqlite::params![self.tenant, self.subject, tid], |r| {
                    Ok(RecoveryIntentRow {
                        request_id: r.get(0)?,
                        task_id: r.get(1)?,
                        action: r.get(2)?,
                        payload_digest: r.get(3)?,
                        target_path: r.get(4)?,
                        status: r.get(5)?,
                        receipt_id: r.get(6)?,
                    })
                })
                .map_err(StoreError::from)?;
            for row in rows {
                out.push(row.map_err(StoreError::from)?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT request_id, task_id, action, payload_digest, target_path, status, receipt_id
                     FROM recovery_intents
                     WHERE tenant = ?1 AND subject = ?2
                     ORDER BY created_at ASC",
                )
                .map_err(StoreError::from)?;
            let rows = stmt
                .query_map(rusqlite::params![self.tenant, self.subject], |r| {
                    Ok(RecoveryIntentRow {
                        request_id: r.get(0)?,
                        task_id: r.get(1)?,
                        action: r.get(2)?,
                        payload_digest: r.get(3)?,
                        target_path: r.get(4)?,
                        status: r.get(5)?,
                        receipt_id: r.get(6)?,
                    })
                })
                .map_err(StoreError::from)?;
            for row in rows {
                out.push(row.map_err(StoreError::from)?);
            }
        }
        Ok(out)
    }

    // ---- T37 项目资料检索（AC37A/B）----

    pub fn upsert_project_doc(
        &self,
        doc_id: &str,
        project: &str,
        title: &str,
        content: &str,
        version: &str,
    ) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO project_docs (doc_id, tenant, subject, project, title, content, version, authorized, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8)
                 ON CONFLICT(tenant, subject, doc_id) DO UPDATE SET
                   project = excluded.project,
                   title = excluded.title,
                   content = excluded.content,
                   version = excluded.version,
                   authorized = 1,
                   updated_at = excluded.updated_at",
                rusqlite::params![doc_id, self.tenant, self.subject, project, title, content, version, now_ms()],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    /// 撤权并物理清除派生正文数据（AC37B：不留旧摘要/旧引用）。
    pub fn revoke_project_doc(&self, doc_id: &str) -> Result<usize, StoreError> {
        let changed = self
            .conn
            .execute(
                "DELETE FROM project_docs WHERE tenant = ?1 AND subject = ?2 AND doc_id = ?3",
                rusqlite::params![self.tenant, self.subject, doc_id],
            )
            .map_err(StoreError::from)?;
        Ok(changed)
    }

    pub fn search_project_docs(
        &self,
        keyword: &str,
        project: Option<&str>,
    ) -> Result<Vec<ProjectDocHit>, StoreError> {
        let q = keyword.trim().to_lowercase();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        // 兼容未指定或空项目的全局检索。限定项目时在排序和读取正文前过滤。
        let project = project.filter(|name| !name.is_empty());
        let mut stmt = self
            .conn
            .prepare(
                "SELECT doc_id, project, title, content, version
                 FROM project_docs
                 WHERE tenant = ?1 AND subject = ?2 AND authorized = 1
                   AND (?3 IS NULL OR project = ?3)
                 ORDER BY updated_at DESC",
            )
            .map_err(StoreError::from)?;
        let rows = stmt
            .query_map(rusqlite::params![self.tenant, self.subject, project], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(StoreError::from)?;
        let mut out = Vec::new();
        for row in rows {
            let (doc_id, doc_proj, title, content, version) = row.map_err(StoreError::from)?;
            for (idx, line) in content.lines().enumerate() {
                if line.to_lowercase().contains(&q) || title.to_lowercase().contains(&q) {
                    out.push(ProjectDocHit {
                        doc_id: doc_id.clone(),
                        project: doc_proj.clone(),
                        title: title.clone(),
                        version: version.clone(),
                        snippet: line.trim().to_string(),
                        citation: format!("{doc_id}#L{}", idx + 1),
                    });
                    break;
                }
            }
        }
        Ok(out)
    }

    // ---- T38 可控记忆（AC38A/B）----

    pub fn upsert_memory(&self, row: &MemoryRow) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO user_memories (memory_id, tenant, subject, project, scope, mem_key, mem_value, source, expires_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(tenant, subject, memory_id) DO UPDATE SET
                   project = excluded.project,
                   scope = excluded.scope,
                   mem_key = excluded.mem_key,
                   mem_value = excluded.mem_value,
                   source = excluded.source,
                   expires_at = excluded.expires_at,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    row.memory_id,
                    self.tenant,
                    self.subject,
                    row.project,
                    row.scope,
                    row.key,
                    row.value,
                    row.source,
                    row.expires_at,
                    now_ms()
                ],
            )
            .map_err(StoreError::from)?;
        Ok(())
    }

    pub fn delete_memory(&self, memory_id: &str) -> Result<usize, StoreError> {
        self.conn
            .execute(
                "DELETE FROM user_memories WHERE tenant = ?1 AND subject = ?2 AND memory_id = ?3",
                rusqlite::params![self.tenant, self.subject, memory_id],
            )
            .map_err(StoreError::from)
    }

    /// 返回当前身份 + 项目下生效的记忆，同名键严格按 enterprise > project > personal 优先，自动剔除过期项。
    pub fn list_effective_memories(&self, project: &str, now_ms_val: i64) -> Result<Vec<MemoryRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT memory_id, project, scope, mem_key, mem_value, source, expires_at
                 FROM user_memories
                 WHERE tenant = ?1 AND subject = ?2
                 ORDER BY updated_at DESC",
            )
            .map_err(StoreError::from)?;
        let rows = stmt
            .query_map(rusqlite::params![self.tenant, self.subject], |r| {
                Ok(MemoryRow {
                    memory_id: r.get(0)?,
                    project: r.get(1)?,
                    scope: r.get(2)?,
                    key: r.get(3)?,
                    value: r.get(4)?,
                    source: r.get(5)?,
                    expires_at: r.get(6)?,
                })
            })
            .map_err(StoreError::from)?;

        let mut best: std::collections::BTreeMap<String, (u8, MemoryRow)> = std::collections::BTreeMap::new();
        for row in rows {
            let m = row.map_err(StoreError::from)?;
            if let Some(exp) = m.expires_at {
                if now_ms_val > exp {
                    continue;
                }
            }
            if m.scope == "project" && m.project != project {
                continue;
            }
            let prio: u8 = match m.scope.as_str() {
                "enterprise" => 3,
                "project" => 2,
                _ => 1,
            };
            match best.get(&m.key) {
                Some((existing_prio, _)) if *existing_prio >= prio => {}
                _ => {
                    best.insert(m.key.clone(), (prio, m));
                }
            }
        }
        Ok(best.into_values().map(|(_, m)| m).collect())
    }
}

/// T37 项目资料检索命中记录（含原段引用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProjectDocHit {
    pub doc_id: String,
    pub project: String,
    pub title: String,
    pub version: String,
    pub snippet: String,
    pub citation: String,
}

/// T38 可控记忆行。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemoryRow {
    pub memory_id: String,
    pub project: String,
    /// enterprise | project | personal
    pub scope: String,
    pub key: String,
    pub value: String,
    pub source: String,
    pub expires_at: Option<i64>,
}

/// T21 操作意图持久化记录。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RecoveryIntentRow {
    pub request_id: String,
    pub task_id: String,
    pub action: String,
    pub payload_digest: String,
    pub target_path: String,
    /// pending | executed | needs_review
    pub status: String,
    pub receipt_id: Option<String>,
}

/// 本地技能登记行。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRow {
    pub skill_id: String,
    pub name: String,
    /// builtin / enterprise / personal
    pub source: String,
    pub version: String,
    pub digest: String,
    /// installed / pending_activation / usable / quarantined / disabled
    pub state: String,
    /// 企业强制：不可停用（AC08B）
    pub mandatory: bool,
    pub activation_request: Option<String>,
}

#[cfg(test)]
mod project_search_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_migration_preserves_committed_wal_and_rollback_point() {
        let root = tempfile::tempdir().unwrap();
        let path = db_path(root.path(), "acme", "trial").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch(SCHEMA_V1).unwrap();
        writer.execute_batch(SCHEMA_V2).unwrap();
        writer.execute_batch(SCHEMA_V3).unwrap();
        writer.execute_batch(SCHEMA_V4).unwrap();
        set_schema_version(&writer, 4).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            INSERT INTO meta VALUES ('last_receipt','before-migration')").unwrap();
        let db = Store::open(root.path(), "acme", "trial").unwrap();
        let version = db.schema_version().unwrap();
        assert_eq!(version, 5);
        assert_eq!(db.get_meta("last_receipt").unwrap().as_deref(), Some("before-migration"));
        let snapshot = Connection::open(db.backup_path()).unwrap();
        assert_eq!(read_schema_version(&snapshot).unwrap(), 4);
        let prior: String = snapshot.query_row("SELECT value FROM meta WHERE key='last_receipt'", [], |r| r.get(0)).unwrap();
        assert_eq!(prior, "before-migration");
        db.conn.execute_batch("SELECT * FROM office_jobs LIMIT 1").unwrap();
    }

    fn sha1_hex(data: &[u8]) -> String {
        use std::fmt::Write;
        // 测试用轻量指纹：直接对字节长度与简单滚动哈希编码，避免引入依赖
        let mut h: u64 = 0xcbf29ce484222325;
        for b in data {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        let mut s = String::new();
        let _ = write!(s, "{h:016x}-{:x}", data.len());
        s
    }

    fn file_fingerprint(p: &Path) -> String {
        sha1_hex(&fs::read(p).unwrap())
    }

    #[test]
    fn ac03a_两名用户同名任务相互隔离且重启保持() {
        let root = tempfile::tempdir().unwrap();
        let alice = Store::open(root.path(), "acme", "alice").unwrap();
        let bob = Store::open(root.path(), "acme", "bob").unwrap();

        // 同名任务写入两个库
        alice.create_task("整理项目周报", "整理项目周报").unwrap();
        bob.create_task("整理项目周报", "整理项目周报（bob 的副本）").unwrap();
        alice
            .append_event("整理项目周报", 1, "task.event", 1, 1, r#"{"step":"plan"}"#)
            .unwrap();

        // 各自只见自己的记录
        let a_tasks = alice.list_tasks().unwrap();
        let b_tasks = bob.list_tasks().unwrap();
        assert_eq!(a_tasks.len(), 1);
        assert_eq!(b_tasks.len(), 1);
        assert_eq!(a_tasks[0].title, "整理项目周报");
        assert_eq!(b_tasks[0].title, "整理项目周报（bob 的副本）");
        assert_eq!(alice.list_events("整理项目周报").unwrap().len(), 1);
        assert_eq!(bob.list_events("整理项目周报").unwrap().len(), 0);

        // 重启（关闭后重新打开）记录保持
        drop(alice);
        drop(bob);
        let alice2 = Store::open(root.path(), "acme", "alice").unwrap();
        let bob2 = Store::open(root.path(), "acme", "bob").unwrap();
        assert_eq!(alice2.list_tasks().unwrap().len(), 1);
        assert_eq!(alice2.list_events("整理项目周报").unwrap().len(), 1);
        assert_eq!(bob2.list_events("整理项目周报").unwrap().len(), 0);
    }

    #[test]
    fn ac03b_迁移中断时原件未改动且旧库仍可打开() {
        let root = tempfile::tempdir().unwrap();
        let path = db_path(root.path(), "acme", "carol").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        // 构造 v0 旧库：带数据的旧任务表（无 meta 表）
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE tasks_legacy (name TEXT); INSERT INTO tasks_legacy VALUES ('旧数据');",
            )
            .unwrap();
        }
        let before = file_fingerprint(&path);

        // 注入迁移失败：完成第 1 步即失败
        let hook = |_v: u32| -> Result<(), String> { Err("注入的迁移中断".into()) };
        let err = Store::open_with_hook(root.path(), "acme", "carol", Some(&hook)).unwrap_err();
        assert!(matches!(err, StoreError::Migration(_)), "实际: {err}");

        // 原件字节未变
        assert_eq!(file_fingerprint(&path), before, "迁移失败后原库不得被改动");
        // 旧库仍可读（可恢复）
        let conn = Connection::open(&path).unwrap();
        let legacy: String = conn
            .query_row("SELECT name FROM tasks_legacy LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(legacy, "旧数据");
    }

    #[test]
    fn ac03b_迁移成功后版本更新且有迁移前备份() {
        let root = tempfile::tempdir().unwrap();
        let path = db_path(root.path(), "acme", "dave").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE tasks_legacy (name TEXT);")
                .unwrap();
        }

        let store = Store::open(root.path(), "acme", "dave").unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        // 迁移前备份保留旧 schema（tasks_legacy 表存在）
        let bak = store.backup_path();
        assert!(bak.exists(), "迁移前备份应存在: {}", bak.display());
        let bak_conn = Connection::open(&bak).unwrap();
        let has_legacy: bool = bak_conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='tasks_legacy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(has_legacy, "备份应保留迁移前的旧 schema");
    }

    #[test]
    fn 同任务同序号重复写入被拒绝() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::open(root.path(), "acme", "erin").unwrap();
        s.create_task("t1", "任务一").unwrap();
        s.append_event("t1", 1, "task.event", 1, 1, "{}").unwrap();
        let err = s
            .append_event("t1", 1, "task.event", 1, 1, "{}")
            .unwrap_err();
        assert!(matches!(err, StoreError::Sqlite(_)), "主键冲突必须显式报错");
    }

    #[test]
    fn 非法租户或用户标识被拒绝防路径穿越() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["../escape", "a/b", "..", "", "a\\b", &"x".repeat(65)] {
            assert!(
                Store::open(root.path(), bad, "u").is_err(),
                "标识 {bad:?} 应被拒绝"
            );
        }
        assert!(Store::open(root.path(), "acme", "../bob").is_err());
        // 合法标识正常
        assert!(Store::open(root.path(), "acme-01", "user_9").is_ok());
    }

    #[test]
    fn 高于程序版本的库被拒绝打开() {
        let root = tempfile::tempdir().unwrap();
        let path = db_path(root.path(), "acme", "fred").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('schema_version', '99')",
                [],
            )
            .unwrap();
        }
        let err = Store::open(root.path(), "acme", "fred").unwrap_err();
        assert!(matches!(err, StoreError::TooNew { found: 99 }), "实际: {err}");
    }

    #[test]
    fn v1_库迁移到_v2_保留任务数据且技能表可用() {
        let root = tempfile::tempdir().unwrap();
        let path = db_path(root.path(), "acme", "gina").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            // 构造 v1 库并写入一条任务
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('schema_version', '1')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (task_id, tenant, subject, title, status, created_at, updated_at)
                 VALUES ('t-1', 'acme', 'gina', '旧任务', 'created', 1, 1)",
                [],
            )
            .unwrap();
        }

        let store = Store::open(root.path(), "acme", "gina").unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        // 旧任务数据保留
        assert_eq!(store.list_tasks().unwrap().len(), 1);
        // v2 技能表立即可用且状态持久
        store
            .upsert_skill(&SkillRow {
                skill_id: "s-weekly".into(),
                name: "项目周报".into(),
                source: "builtin".into(),
                version: "1.0.0".into(),
                digest: "d1".into(),
                state: "usable".into(),
                mandatory: false,
                activation_request: None,
            })
            .unwrap();
        drop(store);
        let reopened = Store::open(root.path(), "acme", "gina").unwrap();
        let skills = reopened.list_skills().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].state, "usable");
    }

    #[test]
    fn t21_操作意图落sqlite重启可查单且拒绝同键异载荷() {
        let root = tempfile::tempdir().unwrap();
        {
            let s = Store::open(root.path(), "acme", "alice").unwrap();
            let row = s
                .record_intent("req-1", "t-1", "export_xlsx", "sha256:aaa", "/tmp/a.xlsx")
                .unwrap();
            assert_eq!(row.status, "pending");
            let dup = s
                .record_intent("req-1", "t-1", "export_xlsx", "sha256:aaa", "/tmp/a.xlsx")
                .unwrap();
            assert_eq!(dup.request_id, "req-1");
            assert!(s
                .record_intent("req-1", "t-1", "export_xlsx", "sha256:bbb", "/tmp/a.xlsx")
                .is_err());
            s.update_intent_status("req-1", "executed", Some("pub-1")).unwrap();
        }
        let reopened = Store::open(root.path(), "acme", "alice").unwrap();
        let found = reopened.get_intent("req-1").unwrap().unwrap();
        assert_eq!(found.status, "executed");
        assert_eq!(found.receipt_id.as_deref(), Some("pub-1"));
        assert_eq!(reopened.list_intents(Some("t-1")).unwrap().len(), 1);
    }

    #[test]
    fn t37_t38_检索撤权清除与记忆隔离企业规则优先() {
        let root = tempfile::tempdir().unwrap();
        {
            let s = Store::open(root.path(), "acme", "alice").unwrap();
            s.upsert_project_doc("doc-1", "云栖庭院", "进度说明", "基础工程完成率 100%\n装饰装修 60%", "v1").unwrap();
            s.upsert_project_doc("doc-2", "望山别院", "进度说明", "基础工程完成率 80%", "v1").unwrap();
            let hits = s.search_project_docs("基础工程", Some("云栖庭院")).unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].citation, "doc-1#L1");

            s.revoke_project_doc("doc-1").unwrap();
            assert!(s.search_project_docs("基础工程", Some("云栖庭院")).unwrap().is_empty());

            // 记忆：企业规则优先于个人/项目偏好，项目隔离，过期过滤
            s.upsert_memory(&MemoryRow {
                memory_id: "m-ent".into(),
                project: "".into(),
                scope: "enterprise".into(),
                key: "format".into(),
                value: "docx".into(),
                source: "admin-policy".into(),
                expires_at: None,
            }).unwrap();
            s.upsert_memory(&MemoryRow {
                memory_id: "m-pers".into(),
                project: "".into(),
                scope: "personal".into(),
                key: "format".into(),
                value: "txt".into(),
                source: "user".into(),
                expires_at: None,
            }).unwrap();
            s.upsert_memory(&MemoryRow {
                memory_id: "m-proj".into(),
                project: "云栖庭院".into(),
                scope: "project".into(),
                key: "tone".into(),
                value: "formal".into(),
                source: "user".into(),
                expires_at: None,
            }).unwrap();
            s.upsert_memory(&MemoryRow {
                memory_id: "m-exp".into(),
                project: "".into(),
                scope: "personal".into(),
                key: "old".into(),
                value: "x".into(),
                source: "user".into(),
                expires_at: Some(100),
            }).unwrap();
        }
        let reopened = Store::open(root.path(), "acme", "alice").unwrap();
        let mems_a = reopened.list_effective_memories("云栖庭院", 500).unwrap();
        assert_eq!(mems_a.iter().find(|m| m.key == "format").unwrap().value, "docx");
        assert!(mems_a.iter().any(|m| m.key == "tone"));
        assert!(!mems_a.iter().any(|m| m.key == "old"));

        let mems_b = reopened.list_effective_memories("望山别院", 500).unwrap();
        assert!(!mems_b.iter().any(|m| m.key == "tone"));
    }
}
