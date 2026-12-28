//! 定时任务及连接器（R39 / T39 / AC39A、AC39B）。
//!
//! 仅对白名单只读动作自动执行；同一时段重复唤醒只执行一次，并显示下次运行与来源；
//! 关机错过不补发、授权过期不执行、远端请求写入不写回：统统列出待处理；
//! MCP 连接器按工具最小授权（默认无工具）。

use serde::Serialize;

use crate::task_state::stable_digest64;

/// 白名单只读动作（仅这些可自动执行）。
pub const READ_ONLY_ALLOWLIST: [&str; 3] = ["list_local_files", "summarize_due", "read_only_probe"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduledTask {
    pub task_id: String,
    pub subject: String,
    /// 仅白名单只读动作
    pub action: String,
    /// 调度时段（如 "09:00"）
    pub slot: String,
    /// 来源（用户手动 / 管理台配置）
    pub source: String,
    /// 授权有效期（毫秒）；过期不执行
    pub authorization_expires_at: u64,
}

/// 一次唤醒的执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WakeResult {
    pub task_id: String,
    pub executed: bool,
    pub reason: String,
    pub source: String,
    /// 下次运行时间（毫秒时间戳；未执行为 None）
    pub next_run: Option<u64>,
}

#[derive(Debug, Default)]
pub struct Scheduler {
    tasks: Vec<ScheduledTask>,
    /// (task_id, slot) 已执行集合（去重）
    fired: Vec<(String, String)>,
    /// 待处理列表（关机错过、授权过期、远端写入请求）
    pub pending_manual: Vec<String>,
    /// 实际执行次数
    pub executed_count: u32,
}

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册定时任务：动作必须在白名单内（只读）。
    pub fn register(&mut self, task: ScheduledTask) -> Result<(), String> {
        if !READ_ONLY_ALLOWLIST.contains(&task.action.as_str()) {
            return Err(format!(
                "仅白名单只读动作可自动执行，拒绝动作: {}",
                task.action
            ));
        }
        if self.tasks.iter().any(|t| t.task_id == task.task_id) {
            return Err(format!("定时任务已存在: {}", task.task_id));
        }
        self.tasks.push(task);
        Ok(())
    }

    /// 同一时段唤醒：去重只执行一次；授权过期不执行并列待处理。
    /// 结果包含下次运行时间与来源。
    pub fn wake(&mut self, slot: &str, now: u64) -> Vec<WakeResult> {
        let mut results = Vec::new();
        let candidates: Vec<ScheduledTask> = self
            .tasks
            .iter()
            .filter(|t| t.slot == slot)
            .cloned()
            .collect();

        for task in candidates {
            // 去重：同一任务同一时段只执行一次
            if self
                .fired
                .iter()
                .any(|(id, s)| id == &task.task_id && s == slot)
            {
                results.push(WakeResult {
                    task_id: task.task_id,
                    executed: false,
                    reason: "同一时段已执行（去重）".into(),
                    source: task.source,
                    next_run: None,
                });
                continue;
            }
            // 授权过期：不执行，列待处理
            if now > task.authorization_expires_at {
                let msg = format!("{}@{}: 授权已过期，不执行，列待处理", task.task_id, slot);
                if !self.pending_manual.contains(&msg) {
                    self.pending_manual.push(msg.clone());
                }
                results.push(WakeResult {
                    task_id: task.task_id,
                    executed: false,
                    reason: "授权已过期，不执行，列待处理".into(),
                    source: task.source,
                    next_run: None,
                });
                continue;
            }
            // 执行（只读）
            self.fired.push((task.task_id.clone(), slot.to_string()));
            self.executed_count += 1;
            let next = now + 24 * 60 * 60 * 1000; // 次日同一时段
            results.push(WakeResult {
                task_id: task.task_id,
                executed: true,
                reason: "已执行（只读动作）".into(),
                source: task.source,
                next_run: Some(next),
            });
        }
        results
    }

    /// 关机错过：不补发，列入待处理（提示用户）。
    pub fn on_missed(&mut self, slot: &str) -> Vec<String> {
        let mut added = Vec::new();
        for task in self.tasks.iter().filter(|t| t.slot == slot) {
            let msg = format!("{}@{}: 关机错过，未补发，待处理", task.task_id, slot);
            if !self.pending_manual.contains(&msg) {
                self.pending_manual.push(msg.clone());
                added.push(msg);
            }
        }
        added
    }

    /// 远端请求写入：一律不写回，列入待处理。
    pub fn remote_write_request(&mut self, task_id: &str, action: &str) -> Result<(), String> {
        let msg = format!("{}: 远端请求写入被拒绝（{action}），列待处理", task_id);
        if !self.pending_manual.contains(&msg) {
            self.pending_manual.push(msg);
        }
        Err(format!("拒绝远端写入请求：仅白名单只读动作可自动执行（{action}）"))
    }
}

// ---- MCP 连接器（按工具最小授权）----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Connector {
    pub id: String,
    /// 该连接器被显式授权的工具清单（默认空 = 无任何工具）
    pub allowed_tools: Vec<String>,
}

impl Connector {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            allowed_tools: Vec::new(),
        }
    }

    pub fn grant_tool(&mut self, tool: &str) {
        if !self.allowed_tools.iter().any(|t| t == tool) {
            self.allowed_tools.push(tool.to_string());
        }
    }
}

/// 调用连接器工具：仅显式授权的工具可用（最小授权）。
pub fn call_connector(connector: &Connector, tool: &str) -> Result<String, String> {
    if !connector.allowed_tools.iter().any(|t| t == tool) {
        return Err(format!(
            "连接器 {} 未授权工具 {tool}（最小授权拒绝）",
            connector.id
        ));
    }
    Ok(format!("connector={} tool={tool} ok", connector.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, action: &str, slot: &str) -> ScheduledTask {
        let digest = stable_digest64(format!("{id}|{action}|{slot}").as_bytes());
        ScheduledTask {
            task_id: id.to_string(),
            subject: "alice".into(),
            action: action.to_string(),
            slot: slot.to_string(),
            source: "用户手动配置".into(),
            authorization_expires_at: 1_000_000,
        }
    }

    #[test]
    fn ac39a_同一时段重复唤醒只执行一次_显示下次运行和来源() {
        let mut s = Scheduler::new();
        // 非白名单写入动作被拒绝
        assert!(s.register(task("t-bad", "write_file", "09:00")).is_err());
        // 白名单只读动作可注册
        s.register(task("t-1", "summarize_due", "09:00")).unwrap();

        // 第一次唤醒：执行一次，显示下次运行与来源
        let r1 = s.wake("09:00", 1_000);
        assert_eq!(r1.len(), 1);
        assert!(r1[0].executed);
        assert!(r1[0].next_run.is_some(), "显示下次运行");
        assert_eq!(r1[0].source, "用户手动配置", "显示来源");
        assert_eq!(s.executed_count, 1);

        // 同一时段重复唤醒：去重，不再执行
        let r2 = s.wake("09:00", 2_000);
        assert!(!r2[0].executed);
        assert!(r2[0].reason.contains("去重"), "实际: {}", r2[0].reason);
        assert_eq!(s.executed_count, 1, "同一时段只执行一次");
    }

    #[test]
    fn ac39b_关机错过_授权过期_远端写入均不补发不写回并列待处理() {
        let mut s = Scheduler::new();
        let mut old_auth = task("t-old", "list_local_files", "08:00");
        old_auth.authorization_expires_at = 500; // 授权已过期
        s.register(task("t-ok", "read_only_probe", "10:00")).unwrap();
        s.register(old_auth).unwrap();

        // 关机错过 08:00 时段 → 不补发，列待处理
        let missed = s.on_missed("08:00");
        assert_eq!(missed.len(), 1);
        assert!(missed[0].contains("关机错过") && missed[0].contains("未补发"));
        assert_eq!(s.executed_count, 0, "不补发");

        // 授权过期时唤醒 → 不执行，列待处理
        let r = s.wake("08:00", 1_000);
        assert!(!r[0].executed);
        assert!(r[0].reason.contains("授权已过期"));
        assert_eq!(s.executed_count, 0);
        assert!(s.pending_manual.iter().any(|m| m.contains("授权已过期")));

        // 远端请求写入 → 拒绝、不写回、列待处理
        let err = s.remote_write_request("t-ok", "write_file").unwrap_err();
        assert!(err.contains("拒绝远端写入"), "实际: {err}");
        assert!(s.pending_manual.iter().any(|m| m.contains("远端请求写入被拒绝")));
        assert_eq!(s.executed_count, 0, "远端写入不执行");

        // 正常授权内唤醒：只读动作执行一次
        let ok = s.wake("10:00", 1_000);
        assert!(ok[0].executed);
        assert_eq!(s.executed_count, 1);
    }

    #[test]
    fn mcp连接器按工具最小授权() {
        let mut conn = Connector::new("mcp-notes");
        // 默认无工具：拒绝
        assert!(call_connector(&conn, "read_note").is_err());
        // 显式授权单个工具后可用
        conn.grant_tool("read_note");
        assert!(call_connector(&conn, "read_note").is_ok());
        // 其他工具仍未授权：拒绝
        let err = call_connector(&conn, "write_note").unwrap_err();
        assert!(err.contains("未授权工具"), "实际: {err}");
    }
}
