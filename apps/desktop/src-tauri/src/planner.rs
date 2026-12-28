//! 当前工作区的只读计划（T39）。调度库保存权限、计划和统计回执，业务统计只读。
//! 只用进程内 MCP JSON-RPC 传输，桌面 IPC 不能传入地址、路径、参数或命令。
use std::{
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde_json::{Value, json};
mod access;
use access::{Access, Target};

const TOOLS: [&str; 2] = ["task_status", "recent_drafts"];
const PROTOCOL: &str = "2025-06-18";
const DAY: i64 = 86_400;
const SESSION_CHANGED: &str = "工作区或岗位权限已变更，请刷新或重新配对";
const DISK: &str = "计划存储不可用，请检查本机工作区后重试";
const FORBIDDEN: &str = "此工具未授权或授权已过期";
const DATABASE: &str = "planner-v1.sqlite3";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS grants(tool TEXT PRIMARY KEY,expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS jobs(
 id INTEGER PRIMARY KEY AUTOINCREMENT,tool TEXT NOT NULL,slot TEXT NOT NULL,
 enabled INTEGER NOT NULL,next TEXT NOT NULL,UNIQUE(tool,slot)
);
CREATE TABLE IF NOT EXISTS history(
 id INTEGER PRIMARY KEY,tool TEXT NOT NULL,source TEXT NOT NULL,
 due TEXT,at TEXT NOT NULL,state TEXT NOT NULL,detail TEXT NOT NULL,UNIQUE(tool,due)
);";

#[derive(Debug)]
pub(crate) enum Action {
    Tick,
    Grant { tool: String, enabled: bool },
    Create { tool: String, slot: String },
    Update { id: i64, action: String },
    Probe { tool: String },
}

fn clean_path(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(info) if info.file_type().is_symlink() => Err(DISK.into()),
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(DISK.into()),
    }
}

fn database(target: &Target) -> Result<Connection, String> {
    let dir = target.data.join("db");
    if !clean_path(&dir)? {
        return Err(DISK.into());
    }
    clean_path(&target.file)?;
    let db = Connection::open_with_flags(
        &target.file,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| DISK)?;
    db.busy_timeout(Duration::from_millis(900))
        .map_err(|_| DISK)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")
        .map_err(|_| DISK)?;
    Ok(db)
}

// 不建立、迁移、修改任何业务表，不取标题、原文、路径和草稿二进制。
fn statistics(root: &Path, tool: &str, now: i64) -> Result<String, String> {
    let dir = root.join("db");
    let file = crate::store::db_path(&dir, "local", "default").map_err(|_| DISK)?;
    let has_data = clean_path(&dir.join("local"))? && clean_path(&file)?;
    let source = if has_data {
        let db = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| DISK)?;
        db.busy_timeout(Duration::from_millis(350))
            .map_err(|_| DISK)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
            .map_err(|_| DISK)?;
        Some(db)
    } else {
        None
    };
    match tool {
        "task_status" => {
            let (total, review, done, cancelled): (i64, i64, i64, i64) = if let Some(db) = source {
                db.query_row(
                    "SELECT COUNT(*),COUNT(*) FILTER(WHERE status='review'),COUNT(*) FILTER(WHERE status='done'),COUNT(*) FILTER(WHERE status='cancelled')
                     FROM tasks WHERE tenant='local' AND subject='default'",[],
                    |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(|_|DISK)?
            } else {
                (0, 0, 0, 0)
            };
            Ok(format!(
                "共 {total} 项，待复核 {review}，已完成 {done}，已取消 {cancelled}，其他 {}",
                total - review - done - cancelled
            ))
        }
        "recent_drafts" => {
            let count: i64 = if let Some(db) = source {
                db.query_row("SELECT COUNT(*) FROM office_drafts d JOIN tasks t ON t.task_id=d.task_id
                    WHERE t.tenant='local' AND t.subject='default' AND t.updated_at BETWEEN ?1 AND ?2",
                    params![(now-7*DAY)*1000, now*1000+999],|r|r.get(0)).map_err(|_|DISK)?
            } else {
                0
            };
            Ok(format!("近 7 天更新的任务关联草稿共 {count} 个版本"))
        }
        _ => Err(FORBIDDEN.into()),
    }
}

fn permitted(db: &Connection, tool: &str, clock: &Clock) -> Result<bool, String> {
    clock.access.validate()?;
    if !clock.access.available.contains(&tool) {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM grants WHERE tool=?1 AND expires>?2)",
        params![clock.access.key(tool), clock.now],
        |r| r.get(0),
    )
    .map_err(|_| DISK.to_string())
}

#[derive(Default)]
enum Stage {
    #[default]
    New,
    Negotiated,
    Ready,
}

/// 私有传输不开放任意 JSON-RPC 调用。即便客户端请求列表外的名称，服务端也会再次核对。
#[derive(Default)]
struct LocalMcp {
    stage: Stage,
}

impl LocalMcp {
    fn dispatch(
        &mut self,
        root: &Path,
        db: &Connection,
        clock: &Clock,
        input: Value,
    ) -> Result<Value, String> {
        if input["jsonrpc"] != "2.0" {
            return Err("MCP 消息格式无效".into());
        }
        let params = &input["params"];
        let id = &input["id"];
        if input["method"] == "notifications/initialized"
            && input.get("id").is_none()
            && matches!(self.stage, Stage::Negotiated)
        {
            self.stage = Stage::Ready;
            return Ok(Value::Null);
        }
        if !id.is_u64() {
            return Err("MCP 请求编号无效".into());
        }
        let error = |code: i32, msg: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}});
        let result = match (input["method"].as_str(), &self.stage) {
            (Some("initialize"), Stage::New) if params["protocolVersion"] == PROTOCOL => {
                self.stage = Stage::Negotiated;
                json!({"protocolVersion":PROTOCOL,"capabilities":{"tools":{"listChanged":false}},
                    "serverInfo":{"name":"rh-workspace","version":"1.0.0"}})
            }
            (Some("tools/list"), Stage::Ready) => {
                let mut tools = Vec::new();
                for name in TOOLS {
                    if permitted(db, name, clock)? {
                        tools.push(json!({"name":name,"description":if name=="task_status"{"本机任务状态计数"}else{"近期任务关联草稿版本数"},
                            "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
                            "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}}));
                    }
                }
                json!({"tools":tools})
            }
            (Some("tools/call"), Stage::Ready) => {
                let name = params["name"].as_str().unwrap_or_default();
                if !permitted(db, name, clock)?
                    || params["arguments"] != json!({})
                    || !params.as_object().is_some_and(|obj| obj.len() == 2)
                {
                    return Ok(error(-32602, "只允许已授权的无参数统计"));
                }
                match statistics(root, name, clock.now) {
                    Ok(text) => json!({"content":[{"type":"text","text":text}],"isError":false}),
                    Err(_) => {
                        json!({"content":[{"type":"text","text":"无法读取本机统计"}],"isError":true})
                    }
                }
            }
            _ => return Ok(error(-32601, "未开放该方法或尚未完成初始化")),
        };
        Ok(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn mcp_read(root: &Path, db: &Connection, tool: &str, clock: &Clock) -> Result<String, String> {
    let mut mcp = LocalMcp::default();
    let mut send = |request: Value| mcp.dispatch(root, db, clock, request);
    let init = send(
        json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{
        "protocolVersion":PROTOCOL,"capabilities":{},"clientInfo":{"name":"rh-planner","version":"1.0.0"}}}),
    )?;
    if init["result"]["protocolVersion"] != PROTOCOL {
        return Err("MCP 协议版本不符".into());
    }
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
    let list = send(json!({"jsonrpc":"2.0","method":"tools/list","id":2,"params":{}}))?;
    if !list["result"]["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|t| t["name"] == tool))
    {
        return Err(FORBIDDEN.into());
    }
    let reply = send(
        json!({"jsonrpc":"2.0","method":"tools/call","id":3,"params":{"name":tool,"arguments":{}}}),
    )?;
    if reply["id"] != 3 || reply["result"]["isError"] != false {
        return Err(DISK.into());
    }
    reply["result"]["content"][0]["text"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| DISK.into())
}

struct Clock {
    access: Access,
    now: i64,
    minute: String,
    tomorrow: String,
}

impl Clock {
    fn new(db: &Connection, now: i64, access: Access) -> Result<Self, String> {
        db.query_row(
            "SELECT strftime('%Y-%m-%d %H:%M',?1,'unixepoch','localtime'),
            date(?1,'unixepoch','localtime','+1 day')",
            [now],
            |r| {
                Ok(Self {
                    access,
                    now,
                    minute: r.get(0)?,
                    tomorrow: r.get(1)?,
                })
            },
        )
        .map_err(|_| DISK.into())
    }

    fn next(&self, slot: &str, include_current: bool) -> String {
        let later = slot > &self.minute[11..] || (include_current && slot == &self.minute[11..]);
        let date = if later {
            &self.minute[..10]
        } else {
            &self.tomorrow
        };
        format!("{date} {slot}")
    }
}

fn valid_slot(slot: &str) -> bool {
    let b = slot.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && b[..2].iter().all(u8::is_ascii_digit)
        && b[3..].iter().all(u8::is_ascii_digit)
        && &slot[..2] < "24"
        && &slot[3..] < "60"
}

fn record(
    db: &Connection,
    clock: &Clock,
    tool: &str,
    due: Option<&str>,
    state: &str,
    detail: &str,
) -> Result<(), String> {
    let source = if due.is_some() { "timer" } else { "manual" };
    let name = if TOOLS.contains(&tool) {
        tool
    } else {
        "blocked"
    };
    db.execute(
        "INSERT INTO history(tool,source,due,at,state,detail) VALUES (?1,?2,?3,?4,?5,?6)
        ON CONFLICT(tool,due) DO NOTHING",
        params![name, source, due, clock.minute, state, detail],
    )
    .map_err(|_| DISK)?;
    Ok(())
}

fn run_tool(
    db: &Connection,
    root: &Path,
    clock: &Clock,
    tool: &str,
    due: Option<&str>,
) -> Result<(), String> {
    if !permitted(db, tool, clock)? {
        let state = if due.is_some() { "expired" } else { "denied" };
        return record(
            db,
            clock,
            tool,
            due,
            state,
            "未授权或授权过期，未执行。请检查工具授权。",
        );
    }
    match mcp_read(root, db, tool, clock) {
        Ok(detail) => record(db, clock, tool, due, "done", &detail),
        Err(_) => record(
            db,
            clock,
            tool,
            due,
            "failed",
            "本机统计不可用，未自动重试。请检查工作区。",
        ),
    }
}

fn tick(db: &Connection, root: &Path, clock: &Clock) -> Result<(), String> {
    let mut statement = db
        .prepare("SELECT id,tool,slot,next FROM jobs WHERE enabled=1 AND next<=?1 ORDER BY id")
        .map_err(|_| DISK)?;
    let due = statement
        .query_map([&clock.minute], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|_| DISK)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| DISK)?;
    for (id, tool, slot, mut next) in due {
        if !valid_slot(&slot) || !TOOLS.contains(&tool.as_str()) {
            return Err(DISK.into());
        }
        if !clock.access.available.contains(&tool.as_str()) {
            continue;
        }
        if next < clock.minute {
            record(
                db,
                clock,
                &tool,
                Some(&next),
                "missed",
                "错过时段，未补跑。可手动查看当前统计。",
            )?;
            next = clock.next(&slot, true);
        }
        if next == clock.minute {
            // 同一分钟重建同一工具的计划，也不能绕过此前已完成的回执。
            let fired: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM history WHERE tool=?1 AND due=?2)",
                    params![tool, next],
                    |r| r.get(0),
                )
                .map_err(|_| DISK)?;
            if !fired {
                run_tool(db, root, clock, &tool, Some(&next))?;
            }
            next = clock.next(&slot, false);
        }
        db.execute("UPDATE jobs SET next=?1 WHERE id=?2", params![next, id])
            .map_err(|_| DISK)?;
    }
    Ok(())
}

fn apply(db: &Connection, root: &Path, clock: &Clock, action: Action) -> Result<(), String> {
    match action {
        Action::Tick => {}
        Action::Grant { tool, enabled } => {
            if !clock.access.available.contains(&tool.as_str()) {
                return Err(FORBIDDEN.into());
            }
            let key = clock.access.key(&tool);
            if enabled {
                db.execute("INSERT INTO grants VALUES (?1,?2) ON CONFLICT(tool) DO UPDATE SET expires=excluded.expires",
                    params![key,clock.access.until(clock.now)]).map_err(|_|DISK)?;
            } else {
                db.execute("DELETE FROM grants WHERE tool=?1", [key])
                    .map_err(|_| DISK)?;
            }
        }
        Action::Create { tool, slot } => {
            if !valid_slot(&slot) {
                return Err("请设置有效的每日时间".into());
            }
            if !permitted(db, &tool, clock)? {
                return Err(FORBIDDEN.into());
            }
            let count: i64 = db
                .query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))
                .map_err(|_| DISK)?;
            if count >= 32 {
                return Err("最多保留 32 个计划，请先删除不用的计划".into());
            }
            let inserted=db.execute("INSERT INTO jobs(tool,slot,enabled,next) VALUES (?1,?2,1,?3) ON CONFLICT(tool,slot) DO NOTHING",
                params![tool,slot,clock.next(&slot,false)]).map_err(|_|DISK)?;
            if inserted != 1 {
                return Err("该工具在此时间已有计划".into());
            }
        }
        Action::Update { id, action } => {
            let changed = match action.as_str() {
                "delete" => db.execute("DELETE FROM jobs WHERE id=?1", [id]),
                "pause" => db.execute("UPDATE jobs SET enabled=0 WHERE id=?1 AND enabled=1", [id]),
                "resume" => {
                    let (tool, slot): (String, String) = db
                        .query_row(
                            "SELECT tool,slot FROM jobs WHERE id=?1 AND enabled=0",
                            [id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .map_err(|_| "请刷新计划")?;
                    if !permitted(db, &tool, clock)? {
                        return Err(FORBIDDEN.into());
                    }
                    db.execute(
                        "UPDATE jobs SET enabled=1,next=?1 WHERE id=?2",
                        params![clock.next(&slot, false), id],
                    )
                }
                _ => return Err("仅支持暂停、恢复和删除".into()),
            }
            .map_err(|_| DISK)?;
            if changed != 1 {
                return Err("计划状态已变更，请刷新".into());
            }
        }
        Action::Probe { tool } => run_tool(db, root, clock, &tool, None)?,
    }
    Ok(())
}

fn snapshot(db: &Connection, clock: &Clock) -> Result<Value, String> {
    let mut grants = Vec::new();
    for tool in TOOLS {
        if permitted(db, tool, clock)? {
            let until:String=db.query_row("SELECT strftime('%Y-%m-%d %H:%M',expires,'unixepoch','localtime') FROM grants WHERE tool=?1",
                [clock.access.key(tool)],|r|r.get(0)).map_err(|_|DISK)?;
            grants.push(json!({"tool":tool,"until":until}));
        }
    }
    let allowed = &clock.access.available;
    let mut jobs = db
        .prepare("SELECT id,tool,slot,next,enabled FROM jobs WHERE tool IN (?1,?2) ORDER BY enabled DESC,next,id")
        .map_err(|_| DISK)?;
    let jobs = jobs
        .query_map(params![allowed.first(), allowed.get(1)], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"tool":r.get::<_,String>(1)?,
        "slot":r.get::<_,String>(2)?,"next":r.get::<_,String>(3)?,"enabled":r.get::<_,bool>(4)?}))
        })
        .map_err(|_| DISK)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| DISK)?;
    let mut history = db
        .prepare("SELECT id,tool,source,at,state,detail,due FROM history WHERE tool IN (?1,?2) OR (?3 AND tool='blocked') ORDER BY id DESC LIMIT 50")
        .map_err(|_| DISK)?;
    let history=history.query_map(params![allowed.first(),allowed.get(1),!clock.access.managed()],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"tool":r.get::<_,String>(1)?,
        "source":r.get::<_,String>(2)?,"at":r.get::<_,String>(3)?,"state":r.get::<_,String>(4)?,"detail":r.get::<_,String>(5)?,
        "due":r.get::<_,Option<String>>(6)?}))).map_err(|_|DISK)?.collect::<Result<Vec<_>,_>>().map_err(|_|DISK)?;
    Ok(json!({"available":allowed,"jobs":jobs,"grants":grants,"history":history}))
}

fn wall_ms() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .map_err(|_| "请核对系统时间".to_owned())
}

fn perform(target: &Target, action: Action, time: Option<i64>) -> Result<Value, String> {
    transaction(target, action, time, || target.policy())
}

fn transaction(
    target: &Target,
    action: Action,
    time: Option<i64>,
    recheck: impl FnOnce() -> Result<Access, String>,
) -> Result<Value, String> {
    let access = target.policy()?;
    if access.available.is_empty() {
        if !matches!(action, Action::Tick) {
            return Err(FORBIDDEN.into());
        }
        // 尚未开放工具时不新建调度库，也不读取其他岗位以前的回执。
        return target.checked(|| {
            access.validate()?;
            Ok(json!({"available":[],"jobs":[],"grants":[],"history":[]}))
        });
    }
    let mut db = target.checked(|| database(target))?;
    // 先取得调度库的写事务，再短暂核对会话。等待数据库期间不占用会话锁。
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| DISK)?;
    let clock = Clock::new(&tx, time.unwrap_or((wall_ms()? / 1000) as i64), access)?;
    let result = target.checked(|| {
        tx.execute_batch(SCHEMA).map_err(|_| DISK)?;
        clock.access.authorize(&tx, &action)?;
        if clock.access.managed() {
            // 只保留当前配对的授权摘要，下一次配对必须再次明确选择。
            tx.execute(
                "DELETE FROM grants WHERE tool NOT IN (?1,?2)",
                params![clock.access.key(TOOLS[0]), clock.access.key(TOOLS[1])],
            )
            .map_err(|_| DISK)?;
        }
        let root = &target.data;
        // 用户撤权、暂停和删除先于同分钟的时钟。新授权/恢复不补跑上次错过的任务。
        if matches!(&action, Action::Grant { enabled: false, .. })
            || matches!(&action, Action::Update{action,..} if action != "resume")
        {
            apply(&tx, root, &clock, action)?;
            tick(&tx, root, &clock)?;
        } else {
            tick(&tx, root, &clock)?;
            apply(&tx, root, &clock, action)?;
        }
        snapshot(&tx, &clock)
    })?;
    // 此时已释放会话锁。在线重新验签失败、岗位或设备撤权均回滚调度事务，不返回旧统计。
    if clock.access.managed() && recheck()? != clock.access {
        return Err(SESSION_CHANGED.into());
    }
    target.checked(|| {
        clock.access.validate()?;
        tx.commit().map_err(|_| DISK)?;
        Ok(result)
    })
}

#[cfg(test)]
pub(crate) fn interrupt_before_commit(
    local: &Path,
    action: Action,
    interrupt: impl FnOnce(),
) -> Result<Value, String> {
    let target = Target::current(local)?;
    transaction(&target, action, None, || {
        interrupt();
        target.policy()
    })
}

#[cfg(test)]
fn execute(root: &Path, action: Action, time: i64) -> Result<Value, String> {
    perform(&Target::local(root)?, action, Some(time))
}

pub(crate) fn in_session(local: &Path, expected: &str, action: Action) -> Result<Value, String> {
    let target = Target::current(local)?;
    if target.scope() != expected {
        return Err(SESSION_CHANGED.into());
    }
    perform(&target, action, None)
}

async fn command(app: tauri::AppHandle, scope: String, action: Action) -> Result<Value, String> {
    let local = crate::trial::local_root(&app)?;
    crate::trial::blocking(move || in_session(&local, &scope, action)).await
}

#[tauri::command]
pub async fn schedule_state(app: tauri::AppHandle, scope: String) -> Result<Value, String> {
    command(app, scope, Action::Tick).await
}
#[tauri::command]
pub async fn schedule_grant(
    app: tauri::AppHandle,
    scope: String,
    tool: String,
    enabled: bool,
) -> Result<Value, String> {
    command(app, scope, Action::Grant { tool, enabled }).await
}
#[tauri::command]
pub async fn schedule_probe(
    app: tauri::AppHandle,
    scope: String,
    tool: String,
) -> Result<Value, String> {
    command(app, scope, Action::Probe { tool }).await
}
#[tauri::command]
pub async fn schedule_create(
    app: tauri::AppHandle,
    scope: String,
    tool: String,
    slot: String,
) -> Result<Value, String> {
    command(app, scope, Action::Create { tool, slot }).await
}
#[tauri::command]
pub async fn schedule_update(
    app: tauri::AppHandle,
    scope: String,
    id: i64,
    action: String,
) -> Result<Value, String> {
    command(app, scope, Action::Update { id, action }).await
}

pub(crate) fn wake(local: &Path, time: Option<i64>) -> Result<bool, String> {
    let target = Target::current(local)?;
    if !target.checked(|| target.due(time.unwrap_or((wall_ms()? / 1000) as i64)))? {
        return Ok(false);
    }
    perform(&target, Action::Tick, time)?;
    Ok(true)
}

/// 常驻轻量线程只在应用运行期间存活，无系统自启动或外部守护进程。
pub fn start(app: tauri::AppHandle) -> Result<(), String> {
    let local = crate::trial::local_root(&app)?;
    thread::Builder::new()
        .name("rh-local-schedules".into())
        .spawn(move || {
            let mut alerted = false;
            loop {
                match wake(&local, None) {
                    Ok(_) => alerted = false,
                    Err(error) if error == DISK && !alerted => {
                        eprintln!("[planner] 计划存储暂不可用，请在定时计划中核对运行记录。");
                        alerted = true;
                    }
                    Err(_) => {}
                }
                thread::sleep(Duration::from_secs(15));
            }
        })
        .map_err(|_| "无法启动本机计划时钟")?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use rusqlite::{Connection, params};
    use std::path::PathBuf;
    use tempfile::TempDir;

    const TASKS: &str = "task_status";
    const DRAFTS: &str = "recent_drafts";
    fn base() -> (TempDir, PathBuf, i64) {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::paths::ensure_data_layout(dir.path()).unwrap();
        let clock = Connection::open_in_memory().unwrap();
        let at: i64 = clock
            .query_row("SELECT unixepoch('2026-02-10 09:00:00','utc')", [], |r| {
                r.get(0)
            })
            .unwrap();
        (dir, root, at)
    }
    fn grant(tool: &str, enabled: bool) -> Action {
        Action::Grant {
            tool: tool.to_string(),
            enabled,
        }
    }
    fn create(tool: &str, slot: &str) -> Action {
        Action::Create {
            tool: tool.to_string(),
            slot: slot.to_string(),
        }
    }
    fn probe(tool: &str) -> Action {
        Action::Probe {
            tool: tool.to_string(),
        }
    }
    fn update(id: i64, action: &str) -> Action {
        Action::Update {
            id,
            action: action.into(),
        }
    }

    #[test]
    fn default_deny_explicit_tools_and_no_business_content() {
        let (_dir, root, at) = base();
        let store = Store::open(&root.join("db"), "local", "default").unwrap();
        store.create_task("one", "不应进入历史的工作内容").unwrap();
        let first = execute(&root, Action::Tick, at).unwrap();
        assert_eq!(first["available"], json!(TOOLS));
        assert_eq!(first["grants"].as_array().unwrap().len(), 0);
        assert!(execute(&root, create(TASKS, "09:01"), at).is_err());
        assert!(execute(&root, grant("write", true), at).is_err());
        let denied = execute(&root, probe("remote_write"), at).unwrap();
        assert_eq!(denied["history"][0]["state"], "denied");
        assert!(!denied.to_string().contains("remote_write"));
        execute(&root, grant(TASKS, true), at).unwrap();
        let denied = execute(&root, probe(DRAFTS), at).unwrap();
        assert_eq!(denied["history"][0]["state"], "denied");
        let ok = execute(&root, probe(TASKS), at).unwrap();
        assert_eq!(ok["history"][0]["state"], "done");
        assert!(
            ok["history"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("共 1")
        );
        assert!(!ok.to_string().contains("不应进入历史"));
        assert_eq!(store.list_tasks().unwrap().len(), 1);
    }

    #[test]
    fn unpaired_planner_never_accepts_a_stale_scope() {
        let (_dir, root, _at) = base();
        assert!(in_session(&root, "prior-session", grant(TASKS, true)).is_err());
        assert!(!root.join("db").join(DATABASE).exists());
        let local = in_session(&root, "local", Action::Tick).unwrap();
        assert_eq!(local["available"], json!(TOOLS));
    }

    #[test]
    fn revoking_at_the_scheduled_minute_does_not_execute_before_revocation() {
        let (_dir, root, at) = base();
        execute(&root, grant(TASKS, true), at).unwrap();
        execute(&root, create(TASKS, "09:01"), at).unwrap();
        let revoked = execute(&root, grant(TASKS, false), at + 60).unwrap();
        assert_eq!(revoked["history"][0]["state"], "expired");
        let renewed = execute(&root, grant(TASKS, true), at + 61).unwrap();
        assert_eq!(renewed["history"], revoked["history"]);
        assert_eq!(renewed["jobs"][0]["next"], "2026-02-11 09:01");
    }

    #[test]
    fn at_most_once_per_local_minute_across_concurrent_wakes_and_restart() {
        let (_dir, root, at) = base();
        execute(&root, grant(TASKS, true), at).unwrap();
        for bad in [
            "25:00", "24:01", "12:71", "10:2", "１:02", "9:00", "00:00:00", "", "00:aa",
        ] {
            assert!(execute(&root, create(TASKS, bad), at).is_err());
        }
        let first = execute(&root, create(TASKS, "09:01"), at).unwrap();
        assert_eq!(first["jobs"][0]["next"], "2026-02-10 09:01");
        assert!(execute(&root, create(TASKS, "09:01"), at).is_err());
        std::thread::scope(|group| {
            for _ in 0..8 {
                group.spawn(|| execute(&root, Action::Tick, at + 60).unwrap());
            }
        });
        let r = execute(&root, Action::Tick, at + 100).unwrap();
        assert_eq!(r["history"].as_array().unwrap().len(), 1);
        assert_eq!(r["history"][0]["state"], "done");
        assert_eq!(r["jobs"][0]["next"], "2026-02-11 09:01");
        let next = execute(&root, Action::Tick, at + 86_460).unwrap();
        assert_eq!(next["history"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn missed_or_expired_records_pending_without_backfill_and_pause_delete_persist() {
        let (_dir, root, at) = base();
        execute(&root, grant(TASKS, true), at).unwrap();
        let first = execute(&root, create(TASKS, "09:01"), at).unwrap();
        let id = first["jobs"][0]["id"].as_i64().unwrap();
        let missed = execute(&root, Action::Tick, at + 120).unwrap();
        assert_eq!(missed["history"][0]["state"], "missed");
        assert_eq!(missed["jobs"][0]["next"], "2026-02-11 09:01");
        execute(&root, update(id, "pause"), at + 121).unwrap();
        let paused = execute(&root, Action::Tick, at + 86_460).unwrap();
        assert_eq!(paused["history"].as_array().unwrap().len(), 1);
        let resumed = execute(&root, update(id, "resume"), at + 86_530).unwrap();
        assert_eq!(resumed["jobs"][0]["next"], "2026-02-12 09:01");
        execute(&root, grant(TASKS, false), at + 86_531).unwrap();
        let denied = execute(&root, Action::Tick, at + 2 * 86_400 + 60).unwrap();
        assert_eq!(denied["history"][0]["state"], "expired");
        let gone = execute(&root, update(id, "delete"), at + 2 * 86_400 + 61).unwrap();
        assert_eq!(gone["jobs"].as_array().unwrap().len(), 0);
        assert_eq!(gone["history"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn local_draft_counter_counts_only_recent_associated_versions() {
        let (_dir, root, at) = base();
        let store = Store::open(&root.join("db"), "local", "default").unwrap();
        let conn = Connection::open(store.path()).unwrap();
        for (id, age) in [("new", 60_i64), ("old", 9 * 86_400)] {
            store.create_task(id, "私有内容").unwrap();
            conn.execute(
                "UPDATE tasks SET updated_at=?1 WHERE task_id=?2",
                params![(at - age) * 1000, id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO office_jobs VALUES (?1,1,'私有摘要','{}')",
                [id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO office_drafts VALUES (?1,1,'hash',x'010203')",
                [id],
            )
            .unwrap();
        }
        execute(&root, grant(DRAFTS, true), at).unwrap();
        let ok = execute(&root, probe(DRAFTS), at).unwrap();
        assert!(
            ok["history"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("1 个版本")
        );
        assert!(!ok.to_string().contains("私有"));
        let expired = execute(&root, probe(DRAFTS), at + 31 * 86_400).unwrap();
        assert_eq!(expired["history"][0]["state"], "denied");
    }

    #[test]
    fn connector_requires_negotiation_and_empty_arguments_and_rechecks_grants() {
        let (_dir, root, at) = base();
        let mut mcp = LocalMcp::default();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let clock = Clock::new(&db, at, Access::local()).unwrap();
        let mut send = |msg| mcp.dispatch(&root, &db, &clock, msg).unwrap();
        let listing = json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}});
        assert_eq!(send(listing.clone())["error"]["code"], -32601);
        let init = send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":PROTOCOL}}),
        );
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL);
        assert!(send(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_null());
        assert_eq!(send(listing.clone())["result"]["tools"], json!([]));
        db.execute("INSERT INTO grants VALUES (?1,?2)", params![TASKS, at + 30])
            .unwrap();
        assert_eq!(send(listing)["result"]["tools"][0]["name"], TASKS);
        let call = |args| json!({"jsonrpc":"2.0","method":"tools/call","id":3,"params":{"name":TASKS,"arguments":args}});
        assert_eq!(
            send(call(json!({"path":"不属于本次授权"})))["error"]["code"],
            -32602
        );
        db.execute("DELETE FROM grants WHERE tool=?1", [TASKS])
            .unwrap();
        assert_eq!(send(call(json!({})))["error"]["code"], -32602);
    }

    #[test]
    fn previous_days_are_skipped_but_today_still_runs_once() {
        let (_dir, root, at) = base();
        execute(&root, grant(TASKS, true), at).unwrap();
        execute(&root, create(TASKS, "09:01"), at).unwrap();
        let missed = execute(&root, Action::Tick, at + 3 * DAY + 60).unwrap();
        assert_eq!(missed["history"].as_array().unwrap().len(), 2);
        assert_eq!(missed["history"][1]["state"], "missed");
        assert_eq!(missed["history"][0]["state"], "done");
        let later = execute(&root, Action::Tick, at + 3 * DAY + 70).unwrap();
        assert_eq!(later["history"], missed["history"]);
        let wrong_root = root.join("managed").join("some-user");
        assert!(execute(&wrong_root, Action::Tick, at).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn connector_refuses_redirected_business_file() {
        let (temp, root, at) = base();
        std::fs::create_dir_all(root.join("db/local")).unwrap();
        let file = temp.path().join("redirect.db");
        let other = Connection::open(&file).unwrap();
        other
            .execute("CREATE TABLE unrelated(id INTEGER)", [])
            .unwrap();
        std::os::unix::fs::symlink(file, root.join("db/local/default.sqlite3")).unwrap();
        execute(&root, grant(TASKS, true), at).unwrap();
        let s = execute(&root, probe(TASKS), at).unwrap();
        assert_eq!(s["history"][0]["state"], "failed");
    }
}
