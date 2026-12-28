//! 工作区和权限全部取自原生会话。WebView 只回传当前 scope，无权指定数据目录。
use super::*;
use crate::trial::session::{self, Identity};

pub(super) struct Target {
    pub(super) root: PathBuf,
    pub(super) data: PathBuf,
    pub(super) file: PathBuf,
    identity: Option<Identity>,
}

fn local_path(local: &Path) -> Result<PathBuf, String> {
    crate::paths::assert_isolated(local).map_err(|_| SESSION_CHANGED)?;
    if !clean_path(local)? {
        return Err(DISK.into());
    }
    // macOS /var 可为系统别名，仅规范化应用目录的父级。
    #[cfg(unix)]
    let local = local
        .parent()
        .ok_or(DISK)?
        .canonicalize()
        .map_err(|_| DISK)?
        .join(crate::paths::IDENTIFIER);
    Ok(local.to_path_buf())
}

impl Target {
    pub(super) fn local(local: &Path) -> Result<Self, String> {
        let data = local_path(local)?;
        Ok(Self {
            root: local.to_path_buf(),
            file: data.join("db").join(DATABASE),
            data,
            identity: None,
        })
    }

    pub(super) fn current(local: &Path) -> Result<Self, String> {
        let Some((root, identity)) = session::planner_target()? else {
            return Self::local(local);
        };
        let parent = local.join("managed");
        let name = root.file_name().and_then(|n| n.to_str()).ok_or(DISK)?;
        if root.parent() != Some(&parent)
            || name.len() != 64
            || !name.bytes().all(|c| c.is_ascii_hexdigit())
            || !clean_path(&parent)?
            || !clean_path(&root)?
        {
            return Err(DISK.into());
        }
        let data = local_path(local)?.join("managed").join(name);
        // 同一员工切换设备或转岗后不继承另一设备、岗位的计划和历史。
        let device =
            serde_json::to_vec(&(&identity.device_id, &identity.role)).map_err(|_| DISK)?;
        let file = data.join("db").join(format!(
            "planner-v1-{}.sqlite3",
            crate::crypto::sha256_hex(&device)
        ));
        Ok(Self {
            root,
            data,
            file,
            identity: Some(identity),
        })
    }

    pub(super) fn scope(&self) -> &str {
        self.identity.as_ref().map_or("local", |id| &id.scope)
    }

    pub(super) fn checked<T>(
        &self,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        session::with_current(&self.root, self.scope(), action)
    }

    pub(super) fn policy(&self) -> Result<Access, String> {
        let Some(id) = &self.identity else {
            return Ok(Access::local());
        };
        let dir = self.data.join("db");
        if !clean_path(&dir)? {
            return Err(DISK.into());
        }
        clean_path(&dir.join("local"))?;
        clean_path(&dir.join("local/default.sqlite3"))?;
        // 此调用会联网并检查会话。不得从 checked 的闭包中进入。
        let p = session::managed_skill_policy(&self.root)?.ok_or(SESSION_CHANGED)?;
        let (root, current) = session::planner_target()?.ok_or(SESSION_CHANGED)?;
        if root != self.root
            || current.scope != id.scope
            || current.device_id != id.device_id
            || current.role != id.role
            || p.role != id.role
            || current.tenant_id != id.tenant_id
            || current.subject != id.subject
        {
            return Err(SESSION_CHANGED.into());
        }
        let access = Access {
            available: TOOLS
                .into_iter()
                .filter(|tool| p.allowed_tools.iter().any(|t| t == tool))
                .collect(),
            sequence: p.revocation_seq,
            expires_ms: p.expires_at_ms,
            consent: Some(crate::crypto::sha256_hex(id.scope.as_bytes())),
        };
        access.validate()?;
        Ok(access)
    }

    /// 仅查看计划是否到期，不读统计、回执或业务库，不据此授予权限。
    pub(super) fn due(&self, time: i64) -> Result<bool, String> {
        if !clean_path(&self.data.join("db"))? || !clean_path(&self.file)? {
            return Ok(false);
        }
        let db = Connection::open_with_flags(
            &self.file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| DISK)?;
        db.busy_timeout(Duration::from_millis(120))
            .map_err(|_| DISK)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
            .map_err(|_| DISK)?;
        let scope = self
            .identity
            .as_ref()
            .map(|id| crate::crypto::sha256_hex(id.scope.as_bytes()));
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs j WHERE j.enabled=1
               AND j.next <= strftime('%Y-%m-%d %H:%M',?1,'unixepoch','localtime')
               AND (?2 IS NULL OR EXISTS(SELECT 1 FROM grants g
                  WHERE g.tool=j.tool||':'||?2 AND g.expires>?1)))",
            params![time, scope],
            |r| r.get(0),
        )
        .map_err(|_| DISK.into())
    }
}

#[derive(PartialEq)]
pub(super) struct Access {
    pub(super) available: Vec<&'static str>,
    sequence: u64,
    expires_ms: u64,
    consent: Option<String>,
}

impl Access {
    pub(super) fn local() -> Self {
        Self {
            available: TOOLS.to_vec(),
            sequence: 0,
            expires_ms: u64::MAX,
            consent: None,
        }
    }

    pub(super) fn managed(&self) -> bool {
        self.consent.is_some()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.managed() && wall_ms()? >= self.expires_ms {
            return Err(SESSION_CHANGED.into());
        }
        Ok(())
    }

    pub(super) fn key(&self, tool: &str) -> String {
        match &self.consent {
            Some(scope) => format!("{tool}:{scope}"),
            None => tool.to_owned(),
        }
    }

    pub(super) fn until(&self, now: i64) -> i64 {
        (now + 30 * DAY).min((self.expires_ms / 1000) as i64)
    }

    pub(super) fn authorize(&self, db: &Connection, action: &Action) -> Result<(), String> {
        self.validate()?;
        if !self.managed() {
            return Ok(());
        }
        let tool = match action {
            Action::Tick => return Ok(()),
            Action::Grant { tool, .. } | Action::Probe { tool } | Action::Create { tool, .. } => {
                tool.clone()
            }
            Action::Update { id, .. } => db
                .query_row("SELECT tool FROM jobs WHERE id=?1", [id], |r| r.get(0))
                .map_err(|_| FORBIDDEN)?,
        };
        if !self.available.contains(&tool.as_str()) {
            return Err(FORBIDDEN.into());
        }
        Ok(())
    }
}
