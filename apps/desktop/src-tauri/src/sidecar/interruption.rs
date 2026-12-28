//! 只对本次启动、已读到输入且尚未交付结果的办公子进程执行中断。
use super::*;
use serde_json::json;

const BAD: &str = "办公子进程中断证据不完整";
const ID: &str = "ac02b";
const TOOL: &str = "inspect_table_header";

fn forced(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(9)
    }
    #[cfg(windows)]
    {
        // std::process::Child::kill 在 Windows 以退出码 1 终止；样例超时自行退出码为 3。
        status.code() == Some(1)
    }
}

pub(crate) fn verify(cfg: SidecarConfig, bytes: usize) -> Result<u32, String> {
    if cfg.role != SidecarRole::Office {
        return Err(BAD.into());
    }
    let mut session = SidecarSession::start_inner(cfg, true).map_err(|_| BAD)?;
    if !session.declared_tools().iter().any(|tool| tool == TOOL) {
        return Err(BAD.into());
    }
    let args = json!({"path":"A_流水.csv"});
    session
        .submit_tool(ID, TOOL, args.clone())
        .map_err(|_| BAD)?;
    match session.rx.recv_timeout(Duration::from_secs(8)) {
        Ok(SidecarMessage::ToolEvent { id, seq: 1, event })
            if id == ID && event == json!({"state":"started","tool":TOOL,"bytes":bytes}) => {}
        _ => return Err(BAD.into()),
    }
    let child = session.child.as_mut().ok_or(BAD)?;
    if child.try_wait().map_err(|_| BAD)?.is_some() {
        return Err(BAD.into());
    }
    let pid = child.id();
    let status = session.interrupt_and_wait().ok_or(BAD)?;
    // 管道应关闭且没有第二条事件或终态。相同及新的请求都必须在写入前被拒。
    if !forced(status)
        || !session.is_interrupted()
        || !matches!(
            session.rx.recv_timeout(Duration::from_secs(2)),
            Err(RecvTimeoutError::Disconnected)
        )
    {
        return Err(BAD.into());
    }
    for id in [ID, "ac02b-next"] {
        if !matches!(
            session.call_tool(id, TOOL, args.clone(), Duration::from_secs(1)),
            Err(SidecarError::Interrupted)
        ) {
            return Err(BAD.into());
        }
    }
    if session.spawn_count() != 1 || session.child.is_some() || session.stdin.is_some() {
        return Err(BAD.into());
    }
    Ok(pid)
}
