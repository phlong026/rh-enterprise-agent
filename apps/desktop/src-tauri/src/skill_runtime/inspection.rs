//! 独立只读扫描线程。仅传递已选的包字节和当前授权快照，线程不接收路径、命令或回调。
use super::{ManagedSkillPolicy, TrialSkill, catalog, now_ms, package};
use crate::skill_guard::{ExecutionPolicy, GuardAuditLog, SkillCapabilities, verify_capabilities};
use serde::Serialize;
use std::{
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::Duration,
};

const ENGINE: &str = "ronghe-readonly-1";
const TOOLS: [&str; 2] = ["inspect_table_header", "validate_office_result"];
const ROOTS: [&str; 3] = ["templates", "assets", "references"];
pub(super) const UNAVAILABLE: &str = "本机风险扫描不可用，技能仅可隔离待审。请重启客户端恢复扫描后重新核验，仍需有效授权和生效回执。";
pub(super) const BEFORE: &str = "pre_distribute";
pub(super) const RUNTIME: &str = "runtime";

pub(super) fn policy_digest() -> String {
    let rules = format!(
        "{ENGINE}|{}|{}|{}",
        TOOLS.join(","),
        ROOTS.join(","),
        package::BLOCKED_TEXT.join(",")
    );
    crate::publish::content_digest(rules.as_bytes())
}

#[derive(Debug, Serialize)]
pub struct Health {
    pub ready: bool,
    engine: &'static str,
    policy_digest: String,
    checked_at: u64,
    reason: &'static str,
}

enum Content {
    Builtin(String),
    Package {
        source: String,
        filename: String,
        bytes: Vec<u8>,
    },
}

struct Scan {
    content: Content,
    policy: Option<ManagedSkillPolicy>,
    sequence: Option<u64>,
    stage: &'static str,
}

impl Scan {
    fn inspect(self) -> Result<TrialSkill, String> {
        let row = match self.content {
            Content::Builtin(kind) => catalog::builtin(&kind)?,
            Content::Package {
                source,
                filename,
                bytes,
            } => package::parse(&source, &filename, &bytes)?,
        };
        // 包解析拒绝脚本、活动内容和联网引用。能力由通过解析的真实办公动作和资源生成。
        let caps = capabilities(
            &row,
            self.sequence
                .unwrap_or_else(|| self.policy.as_ref().map_or(0, |p| p.revocation_seq)),
        );
        authorize(&caps, self.policy.as_ref(), self.stage)?;
        if self.policy.as_ref().is_some_and(|policy| {
            !policy
                .allowed_skills
                .contains(&format!("s-{}", row.skill.kind))
        }) {
            return Err("当前岗位未授权该办公动作".into());
        }
        Ok(row)
    }
}

pub(super) fn tools(row: &TrialSkill) -> Vec<String> {
    let mut tools = vec!["validate_office_result".into()];
    if matches!(row.skill.kind.as_str(), "weekly" | "recon") {
        tools.push("inspect_table_header".into());
    }
    tools
}

fn capabilities(row: &TrialSkill, sequence: u64) -> SkillCapabilities {
    let roots = row
        .files
        .iter()
        .filter(|(path, _)| !matches!(path.as_str(), "SKILL.md" | "resources.json"))
        .map(|(path, _)| path.clone())
        .collect();
    SkillCapabilities {
        skill_id: row.skill.skill_id.clone(),
        tools: tools(row),
        scripts: vec![],
        network_resources: vec![],
        resource_roots: roots,
        revocation_seq: sequence,
    }
}

fn authorize(
    caps: &SkillCapabilities,
    policy: Option<&ManagedSkillPolicy>,
    stage: &str,
) -> Result<(), String> {
    let approved_tools = TOOLS
        .into_iter()
        .filter(|tool| policy.is_none_or(|p| p.allowed_tools.iter().any(|allowed| allowed == tool)))
        .map(str::to_owned)
        .collect();
    let current = ExecutionPolicy {
        approved_tools,
        allowed_roots: ROOTS.into_iter().map(str::to_owned).collect(),
        revocation_seq: policy.map_or(0, |p| p.revocation_seq),
        lease_expires_at: policy.map_or(u64::MAX, |p| p.expires_at_ms),
        now_ms: now_ms(),
    };
    verify_capabilities(caps, &current, stage, &mut GuardAuditLog::default())
}

fn self_check() -> bool {
    let Ok(good) = catalog::builtin("weekly") else {
        return false;
    };
    let mut caps = capabilities(&good, 0);
    if authorize(&caps, None, BEFORE).is_err() {
        return false;
    }
    caps.tools.push("unapproved".into());
    authorize(&caps, None, RUNTIME).is_err()
        && package::safe_text("<img src='//blocked.invalid/a'>").is_err()
}

enum Request {
    Scan(Scan, SyncSender<Result<TrialSkill, String>>),
    Probe(SyncSender<bool>),
    #[cfg(test)]
    Stop,
}
struct Service {
    queue: SyncSender<Request>,
    #[cfg(test)]
    thread: Option<thread::JoinHandle<()>>,
}

impl Service {
    fn start() -> Result<Self, ()> {
        let (queue, rx) = sync_channel(4);
        let handle = thread::Builder::new()
            .name("rh-skill-inspection".into())
            .spawn(move || {
                if !self_check() {
                    return;
                }
                while let Ok(request) = rx.recv() {
                    match request {
                        Request::Scan(scan, reply) => {
                            let _ = reply.send(scan.inspect());
                        }
                        Request::Probe(reply) => {
                            let _ = reply.send(self_check());
                        }
                        #[cfg(test)]
                        Request::Stop => break,
                    }
                }
            })
            .map_err(|_| ())?;
        #[cfg(not(test))]
        drop(handle);
        Ok(Self {
            queue,
            #[cfg(test)]
            thread: Some(handle),
        })
    }
}

#[cfg(not(test))]
fn sender() -> Result<SyncSender<Request>, ()> {
    static SERVICE: std::sync::LazyLock<Result<Service, ()>> =
        std::sync::LazyLock::new(Service::start);
    SERVICE.as_ref().map(|s| s.queue.clone()).map_err(|_| ())
}

// 每个并行测试有独立的真实工作线程，停机不影响其他用例。发布构建没有停止入口。
#[cfg(test)]
thread_local! {static SERVICE: std::cell::RefCell<Service>=std::cell::RefCell::new(Service::start().unwrap());}

#[cfg(test)]
fn sender() -> Result<SyncSender<Request>, ()> {
    SERVICE.with(|s| Ok(s.borrow().queue.clone()))
}
#[cfg(test)]
pub(super) fn stop() {
    SERVICE.with(|slot| {
        let mut svc = slot.borrow_mut();
        svc.queue.send(Request::Stop).unwrap();
        svc.thread.take().unwrap().join().unwrap();
    });
}
#[cfg(test)]
pub(super) fn restart() {
    SERVICE.with(|slot| {
        assert!(slot.borrow().thread.is_none());
        slot.replace(Service::start().unwrap());
    });
}

pub(super) fn start() {
    let _ = sender();
}
pub(super) fn health() -> Health {
    let (tx, rx) = sync_channel(1);
    let ready = sender()
        .and_then(|s| s.try_send(Request::Probe(tx)).map_err(|_| ()))
        .is_ok()
        && rx.recv_timeout(Duration::from_secs(3)) == Ok(true);
    Health {
        ready,
        engine: ENGINE,
        policy_digest: policy_digest(),
        checked_at: now_ms(),
        reason: if ready { "" } else { UNAVAILABLE },
    }
}

fn submit(
    content: Content,
    policy: Option<&ManagedSkillPolicy>,
    sequence: Option<u64>,
    stage: &'static str,
) -> Result<TrialSkill, String> {
    let (tx, rx) = sync_channel(1);
    let scan = Scan {
        content,
        policy: policy.cloned(),
        sequence,
        stage,
    };
    sender()
        .map_err(|_| UNAVAILABLE)?
        .try_send(Request::Scan(scan, tx))
        .map_err(|_| UNAVAILABLE)?;
    rx.recv_timeout(Duration::from_secs(30))
        .map_err(|_| UNAVAILABLE)?
}

pub(super) fn candidate(
    source: &str,
    filename: &str,
    bytes: &[u8],
    policy: Option<&ManagedSkillPolicy>,
) -> Result<TrialSkill, String> {
    let content = Content::Package {
        source: source.into(),
        filename: filename.into(),
        bytes: bytes.into(),
    };
    match submit(content, policy, None, BEFORE) {
        Err(reason) if source == "personal" && reason == UNAVAILABLE => {
            // 停机只能静态读取隔离清单，仍拒绝未知脚本、篡改或无许可的包。不能签发回执。
            let mut row = package::parse(source, filename, bytes)?;
            row.state = "quarantined".into();
            row.reason = reason;
            Ok(row)
        }
        result => result,
    }
}

pub(super) fn installed(
    row: &TrialSkill,
    bytes: Option<Vec<u8>>,
    policy: Option<&ManagedSkillPolicy>,
    stage: &'static str,
) -> Result<TrialSkill, String> {
    let content = match bytes {
        Some(bytes) => Content::Package {
            source: row.source.clone(),
            filename: if row.is_zip { "skill.zip" } else { "SKILL.md" }.into(),
            bytes,
        },
        None if row.source == "builtin" => Content::Builtin(row.skill.kind.clone()),
        None => return Err("已安装的技能文件缺失".into()),
    };
    let bound = if stage == RUNTIME {
        row.receipt.as_ref().and_then(|r| r.revocation_seq)
    } else {
        None
    };
    submit(
        content,
        policy,
        bound.or_else(|| row.proof.as_ref().map(|p| p.sequence)),
        stage,
    )
}
