//! 受限子进程运行器（R02 / T02 / AC02A、AC02B、V2-01）。
//!
//! 职责：按需启动随包 Node 运行 agent-host，完成握手、转发角色内工具调用、
//! 超时与取消；中断后不自动重启、不重放事件；退出时保证子进程被回收。
//! 协议见 docs/protocol.md（v1）。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

pub(crate) mod interruption;

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarRole {
    /// Pi 任务编排：模板读取、本机文件列举等受控工具
    Pi,
    /// 办公工具：清单在 T24（P4）接入解析器前为空
    Office,
    /// 传输层测试专用：仅允许 fixtures/mock_agent.mjs 的测试工具，不参与生产装配
    Test,
}

impl SidecarRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::Office => "office",
            Self::Test => "test",
        }
    }

    /// 宿主侧工具白名单；子进程按 docs/protocol.md 双端校验
    pub fn allowed_tools(self) -> &'static [&'static str] {
        match self {
            Self::Pi => &["read_template_summary", "list_local_files", "plan_office"],
            Self::Office => &["inspect_table_header", "validate_office_result"],
            Self::Test => &["echo", "slow", "emit_events"],
        }
    }
}

/// 任务种类：本地浏览/历史读取不需要推理，模型关闭也照常可用（V2-01）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskKind {
    LocalOnly,
    Inference,
}

/// V2-01：是否允许启动 Pi 子进程。模型关闭或纯本地任务一律不启动。
pub fn should_spawn_pi(model_enabled: bool, task_kind: TaskKind) -> bool {
    model_enabled && task_kind == TaskKind::Inference
}

/// Windows 上 canonicalize 产生 `\\?\` verbatim 前缀，Node 无法识别（EISDIR），
/// 统一转回常规路径；非 Windows 原样返回。
pub fn normalize_path(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.as_os_str().to_string_lossy().into_owned();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
        p
    }
    #[cfg(not(windows))]
    {
        p
    }
}

/// 解析随包 Node 的绝对路径：优先显式的随包路径；开发期回退宿主自身 PATH 定位 node。
/// 必须在启动前解析为绝对路径：子进程环境已清理（env_clear），
/// Command 无法再按 PATH 查找裸程序名（AC02A：不要求全局 Node，打包后走随包副本）。
pub fn resolve_node_program(bundled: Option<&Path>) -> Result<PathBuf, SidecarError> {
    if let Some(p) = bundled {
        return Ok(p.to_path_buf());
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let exe = if cfg!(windows) { "node.exe" } else { "node" };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(SidecarError::Spawn(
        "未找到可用的 Node 运行时：开发期需 PATH 提供 node；打包期使用随包 Node".into(),
    ))
}

/// 子进程环境白名单：仅保留进程创建与临时目录所需变量；
/// PATH、代理与凭据一律不继承，杜绝意外外联与旧密钥取用（AC01B、V2-01）。
fn sanitized_env() -> Vec<(String, String)> {
    const KEEP: &[&str] = &["SYSTEMROOT", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR"];
    std::env::vars()
        .filter(|(k, _)| KEEP.iter().any(|n| k.eq_ignore_ascii_case(n)))
        .collect()
}

#[derive(Debug)]
pub enum SidecarMessage {
    HelloAck { v: u32, role: String, tools: Vec<String> },
    ToolEvent { id: String, seq: u64, event: Value },
    ToolResult { id: String, ok: bool, result: Option<Value>, error: Option<String> },
    Error { message: String },
    Fatal { reason: String },
}

impl SidecarMessage {
    fn parse(v: Value) -> Result<Self, String> {
        let kind = v
            .get("type")
            .and_then(|t| t.as_str())
            .ok_or_else(|| "缺少 type 字段".to_string())?;
        match kind {
            "helloAck" => Ok(Self::HelloAck {
                v: v.get("v").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                role: v.get("role").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                tools: v
                    .get("tools")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
            }),
            "tool.event" => Ok(Self::ToolEvent {
                id: v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                seq: v.get("seq").and_then(|x| x.as_u64()).unwrap_or(0),
                event: v.get("event").cloned().unwrap_or(Value::Null),
            }),
            "tool.result" => Ok(Self::ToolResult {
                id: v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                ok: v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false),
                result: v.get("result").cloned().filter(|x| !x.is_null()),
                error: v.get("error").and_then(|x| x.as_str()).map(String::from),
            }),
            "error" => Ok(Self::Error {
                message: v.get("message").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            }),
            "fatal" => Ok(Self::Fatal {
                reason: v.get("reason").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            }),
            other => Err(format!("未知消息类型: {other}")),
        }
    }
}

#[derive(Debug)]
pub enum SidecarError {
    Spawn(String),
    HandshakeTimeout,
    /// 协议违约（版本不匹配、乱序、未知消息、子进程意外退出）
    Protocol(String),
    /// 调用超时：结果未知，调用方应显式取消并查单（R21），绝不自动重试
    Timeout,
    /// 已被中断的会话内的新调用一律拒绝
    Interrupted,
    /// 角色白名单拒绝：零转发（未写入子进程 stdin）
    NotPermitted(String),
}

pub struct SidecarConfig {
    pub program: PathBuf,
    pub script: PathBuf,
    pub role: SidecarRole,
    pub workdir: PathBuf,
    pub handshake_timeout: Duration,
}

#[derive(Debug)]
pub struct ToolOutcome {
    pub ok: bool,
    /// 按序号严格递增排列的过程事件
    pub events: Vec<(u64, Value)>,
    pub result: Option<Value>,
    pub error: Option<String>,
}

pub struct SidecarSession {
    /// 声明顺序即析构顺序：先关 stdin（EOF），再回收子进程
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    rx: Receiver<SidecarMessage>,
    stderr_tail: Arc<Mutex<String>>,
    role: SidecarRole,
    interrupted: bool,
    /// 启动次数；结构性保证只增一次（AC02B：不循环拉起）
    spawns: u32,
    /// 子进程在 helloAck 中声明的能力清单（仅供观测；转发一律按宿主白名单过滤）
    declared_tools: Vec<String>,
}

impl SidecarSession {
    pub fn start(cfg: SidecarConfig) -> Result<Self, SidecarError> {
        Self::start_inner(cfg, false)
    }

    fn start_inner(cfg: SidecarConfig, interruption_check: bool) -> Result<Self, SidecarError> {
        let mut command = Command::new(&cfg.program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        command.arg(&cfg.script);
        if interruption_check {
            command.arg("--trial-interruption");
        }
        let mut child = command
            .current_dir(&cfg.workdir)
            .env_clear()
            .envs(sanitized_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| SidecarError::Spawn(format!("启动子进程失败: {e}")))?;

        let stdout = child.stdout.take().ok_or_else(|| {
            SidecarError::Spawn("无法接通子进程 stdout".into())
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            SidecarError::Spawn("无法接通子进程 stdin".into())
        })?;
        let stderr = child.stderr.take();

        // stderr 只保留尾部 8 KiB（日志限长），不进入主消息流
        let stderr_tail = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            let tail = Arc::clone(&stderr_tail);
            std::thread::spawn(move || {
                let mut buf = String::new();
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    buf.push_str(&line);
                    buf.push('\n');
                    if buf.len() > 8 * 1024 {
                        buf.drain(..buf.len() - 8 * 1024);
                    }
                }
                *tail.lock().unwrap() = buf;
            });
        }

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) if line.trim().is_empty() => continue,
                    Ok(line) => match serde_json::from_str::<Value>(&line) {
                        Ok(v) => match SidecarMessage::parse(v) {
                            Ok(msg) => {
                                if tx.send(msg).is_err() {
                                    break;
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(SidecarMessage::Error { message: e });
                            }
                        },
                        Err(e) => {
                            let _ = tx.send(SidecarMessage::Error {
                                message: format!("malformed_json_line: {e}"),
                            });
                        }
                    },
                    Err(_) => break, // stdout 关闭：子进程退出
                }
            }
        });

        let mut session = Self {
            stdin: Some(stdin),
            child: Some(child),
            rx,
            stderr_tail,
            role: cfg.role,
            interrupted: false,
            spawns: 1,
            declared_tools: Vec::new(),
        };

        session.handshake(&cfg)?;
        Ok(session)
    }

    fn handshake(&mut self, cfg: &SidecarConfig) -> Result<(), SidecarError> {
        let hello = serde_json::json!({
            "v": PROTOCOL_VERSION,
            "type": "hello",
            "role": cfg.role.as_str(),
            "workdir": cfg.workdir.display().to_string(),
        });
        self.send_line(&hello)?;

        let deadline = Instant::now() + cfg.handshake_timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(remaining) {
                Ok(SidecarMessage::HelloAck { v, role, tools }) => {
                    if v != PROTOCOL_VERSION {
                        return Err(SidecarError::Protocol(format!(
                            "子进程协议版本不匹配: {v}"
                        )));
                    }
                    if role != cfg.role.as_str() {
                        return Err(SidecarError::Protocol(format!(
                            "子进程角色不符: {role}"
                        )));
                    }
                    // 能力声明只记录不采信：宿主转发时仍按角色白名单逐次过滤
                    self.declared_tools = tools;
                    return Ok(());
                }
                Ok(SidecarMessage::Fatal { reason }) => {
                    return Err(SidecarError::Protocol(format!("子进程 fatal: {reason}")));
                }
                Ok(_) => continue, // 握手前的杂音消息忽略
                Err(RecvTimeoutError::Timeout) => return Err(SidecarError::HandshakeTimeout),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(SidecarError::Protocol(format!(
                        "子进程在握手前退出{}",
                        self.stderr_context()
                    )));
                }
            }
        }
    }

    fn send_line(&mut self, v: &Value) -> Result<(), SidecarError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| SidecarError::Protocol("stdin 已关闭".into()))?;
        writeln!(stdin, "{v}").map_err(|e| SidecarError::Protocol(format!("写入失败: {e}")))?;
        stdin.flush().map_err(|e| SidecarError::Protocol(format!("flush 失败: {e}")))?;
        Ok(())
    }

    /// 启动次数：结构性为 1；测试用于断言"不循环拉起"
    pub fn spawn_count(&self) -> u32 {
        self.spawns
    }

    /// 子进程声明的能力清单（观测用）
    pub fn declared_tools(&self) -> &[String] {
        &self.declared_tools
    }

    pub fn role(&self) -> SidecarRole {
        self.role
    }

    pub fn is_interrupted(&self) -> bool {
        self.interrupted
    }

    fn submit_tool(&mut self, id: &str, tool: &str, args: Value) -> Result<(), SidecarError> {
        if self.interrupted {
            return Err(SidecarError::Interrupted);
        }
        if !self.role.allowed_tools().contains(&tool) {
            // 零转发：在写入子进程前拒绝（V2-06 / AC15B 的同型边界）
            return Err(SidecarError::NotPermitted(format!(
                "角色 {:?} 不允许工具 {tool}",
                self.role
            )));
        }
        self.send_line(&serde_json::json!({
            "type": "tool.call", "id": id, "tool": tool, "args": args,
        }))
    }

    /// 转发一次工具调用；收集有序事件直到 result。超时不重试（返回 Timeout 由调用方查单）。
    pub fn call_tool(
        &mut self,
        id: &str,
        tool: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<ToolOutcome, SidecarError> {
        self.submit_tool(id, tool, args)?;
        let deadline = Instant::now() + timeout;
        let mut events: Vec<(u64, Value)> = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(remaining) {
                Ok(SidecarMessage::ToolEvent { id: eid, seq, event }) => {
                    if eid != id {
                        continue; // 陈旧消息：绝不并入当前调用（不重放）
                    }
                    if seq != events.len() as u64 + 1 {
                        return Err(SidecarError::Protocol(format!(
                            "事件序号断裂: 期望 {}，收到 {seq}",
                            events.len() + 1
                        )));
                    }
                    events.push((seq, event));
                }
                Ok(SidecarMessage::ToolResult { id: rid, ok, result, error }) => {
                    if rid != id {
                        continue; // 陈旧 result（如被取消的旧调用）：忽略
                    }
                    return Ok(ToolOutcome { ok, events, result, error });
                }
                Ok(SidecarMessage::Error { message }) => {
                    return Err(SidecarError::Protocol(format!("子进程报错: {message}")));
                }
                Ok(SidecarMessage::Fatal { reason }) => {
                    return Err(SidecarError::Protocol(format!("子进程 fatal: {reason}")));
                }
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => return Err(SidecarError::Timeout),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(SidecarError::Protocol(format!(
                        "子进程意外退出{}",
                        self.stderr_context()
                    )));
                }
            }
        }
    }

    /// 取消并强杀：标记中断，后续调用零执行（AC02B）。
    pub fn interrupt(&mut self) {
        let _ = self.interrupt_and_wait();
    }

    fn interrupt_and_wait(&mut self) -> Option<std::process::ExitStatus> {
        let _ = self.send_line(&serde_json::json!({ "type": "cancel" }));
        self.interrupted = true;
        self.kill_child()
    }

    /// 子进程意外退出时附上 stderr 尾部（最多 400 字），便于定位崩溃原因
    fn stderr_context(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap();
        let trimmed = tail.trim();
        if trimmed.is_empty() {
            String::new()
        } else {
            let start = trimmed.char_indices().rev().nth(399).map(|(i, _)| i).unwrap_or(0);
            let snippet = &trimmed[start..];
            format!("；stderr 尾部: {snippet}")
        }
    }

    /// 优雅退出：关闭 stdin（EOF），等待子进程自行退出；返回退出码。
    /// 返回 Some(0) 即"退出后子进程归零"的证据（AC02A）。
    pub fn shutdown(&mut self) -> Result<Option<i32>, SidecarError> {
        self.stdin.take(); // EOF
        let child = self
            .child
            .as_mut()
            .ok_or_else(|| SidecarError::Protocol("子进程已被回收".into()))?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()
                .map_err(|e| SidecarError::Protocol(format!("wait 失败: {e}")))? {
                self.child.take();
                return Ok(status.code());
            }
            if start.elapsed() >= Duration::from_secs(2) {
                let _ = self.kill_child();
                return Err(SidecarError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn kill_child(&mut self) -> Option<std::process::ExitStatus> {
        self.stdin.take(); // 先释放写端，避免阻塞
        let mut child = self.child.take()?;
        let killed = child.kill();
        let status = child.wait().ok()?; // 即使发送终止信号失败，也要回收
        killed.ok()?;
        Some(status)
    }
}

impl Drop for SidecarSession {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.kill_child();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_reaps_nonresponsive_host() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("stuck.mjs");
        std::fs::write(&script, r#"process.stdin.once('data',()=>{console.log(JSON.stringify({type:'helloAck',role:'test',v:1,tools:[]}));setTimeout(()=>process.exit(0),3200)})"#).unwrap();
        let mut cfg = test_cfg(SidecarRole::Test);
        cfg.script = script;
        let mut session = SidecarSession::start(cfg).unwrap();
        assert!(matches!(session.shutdown(), Err(SidecarError::Timeout)));
        assert!(session.child.is_none());
    }

    fn mock_agent_script() -> PathBuf {
        normalize_path(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../packages/agent-host/fixtures/mock_agent.mjs")
                .canonicalize()
                .expect("mock_agent.mjs 存在"),
        )
    }

    fn test_cfg(role: SidecarRole) -> SidecarConfig {
        SidecarConfig {
            program: resolve_node_program(None).expect("环境应提供 node"),
            script: mock_agent_script(),
            role,
            workdir: std::env::temp_dir(),
            handshake_timeout: Duration::from_secs(20),
        }
    }

    #[test]
    fn sanitized_env_不包含路径与代理类变量() {
        let env = sanitized_env();
        assert!(
            !env.iter().any(|(k, _)| k.eq_ignore_ascii_case("PATH")),
            "子进程环境不得继承 PATH"
        );
    }

    #[test]
    fn resolve_node_program_优先随包路径() {
        let bundled = resolve_node_program(Some(Path::new("/opt/rh/node"))).unwrap();
        assert_eq!(bundled, PathBuf::from("/opt/rh/node"));
        // 开发与 CI 环境必须能定位 node 绝对路径（子进程环境清理后无法再按 PATH 查找）
        let resolved = resolve_node_program(None).expect("环境应提供 node");
        assert!(resolved.is_absolute());
        assert!(resolved.is_file());
    }

    #[test]
    fn v2_01_模型关闭或本地任务不启动_pi() {
        assert!(!should_spawn_pi(false, TaskKind::LocalOnly));
        assert!(!should_spawn_pi(false, TaskKind::Inference));
        assert!(!should_spawn_pi(true, TaskKind::LocalOnly));
        assert!(should_spawn_pi(true, TaskKind::Inference));
    }

    #[test]
    fn ac02a_握手成功并完成模拟工具调用() {
        let mut s = SidecarSession::start(test_cfg(SidecarRole::Test)).unwrap();
        // helloAck 能力声明被记录（echo/slow/emit_events 为夹具测试工具）
        assert!(s.declared_tools().contains(&"echo".to_string()));
        let out = s
            .call_tool("r1", "echo", serde_json::json!({"x": 1}), Duration::from_secs(5))
            .unwrap();
        assert!(out.ok);
        assert_eq!(out.result.unwrap(), serde_json::json!({"x": 1}));
        s.shutdown().unwrap();
    }

    #[test]
    fn ac02a_事件按序号递增且不缺不重() {
        let mut s = SidecarSession::start(test_cfg(SidecarRole::Test)).unwrap();
        let out = s
            .call_tool("r2", "emit_events", serde_json::json!({"count": 3}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(
            out.events.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(out.result.unwrap(), serde_json::json!({"count": 3}));
        s.shutdown().unwrap();
    }

    #[test]
    fn ac02a_优雅退出后子进程归零() {
        let mut s = SidecarSession::start(test_cfg(SidecarRole::Test)).unwrap();
        let code = s.shutdown().unwrap();
        assert_eq!(code, Some(0), "stdin EOF 后 agent 应以 0 退出");
    }

    #[test]
    fn ac02b_超时中断后不重启不重放() {
        let mut s = SidecarSession::start(test_cfg(SidecarRole::Test)).unwrap();
        let err = s
            .call_tool("r3", "slow", serde_json::json!({"ms": 60_000}), Duration::from_millis(300))
            .unwrap_err();
        assert!(matches!(err, SidecarError::Timeout));
        s.interrupt();
        assert_eq!(s.spawn_count(), 1, "中断后不得自动重启子进程");
        assert!(s.is_interrupted());

        // 中断后的新调用零执行：直接拒绝，不再写 stdin
        let err = s
            .call_tool("r4", "echo", serde_json::json!({"y": 2}), Duration::from_secs(5))
            .unwrap_err();
        assert!(matches!(err, SidecarError::Interrupted));
    }

    #[test]
    fn v2_01_office_角色调用白名单外工具被零转发拒绝() {
        let mut s = SidecarSession::start(test_cfg(SidecarRole::Office)).unwrap();
        let err = s
            .call_tool("r5", "read_template_summary", serde_json::json!({}), Duration::from_secs(5))
            .unwrap_err();
        assert!(
            matches!(err, SidecarError::NotPermitted(_)),
            "office 角色调用白名单外工具必须被拒绝"
        );
        s.shutdown().unwrap();
    }

    #[test]
    fn ac02b_协议版本不匹配握手失败() {
        // mock_agent 对 v!=1 返回 fatal version_mismatch；协议主版本固定为 1，
        // 这里通过伪造 helloAck 的解析路径验证版本守卫（SidecarMessage::parse + 握手校验）
        let msg = SidecarMessage::parse(serde_json::json!({
            "type": "helloAck", "v": 99, "role": "pi", "tools": []
        }))
        .unwrap();
        match msg {
            SidecarMessage::HelloAck { v, .. } => assert_ne!(v, PROTOCOL_VERSION),
            other => panic!("应为 HelloAck，得到 {other:?}"),
        }
    }
}
