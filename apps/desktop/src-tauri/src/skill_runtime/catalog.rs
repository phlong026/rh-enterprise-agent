//! 每个主体有独立目录和 SQLite 元数据。文件名只取 Rust 生成的标识和摘要。
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use super::{ManagedSkillPolicy, ResolvedSkill, TrialSkill, inspection, managed, package, receipt};
use crate::{skillpack, store::Store};
use rusqlite::{Connection, OpenFlags, OptionalExtension};

const KEY: &str = "trial.skills.v1";

fn reject_link(path: &Path) -> Result<Option<fs::Metadata>, String> {
    let metadata = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法检查技能目录".into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("技能目录中禁止 Windows 重解析点".into());
        }
    }
    if metadata.is_symlink() {
        return Err("技能目录中禁止符号链接".into());
    }
    Ok(Some(metadata))
}

fn ensure_dir(path: &Path) -> Result<(), String> {
    if reject_link(path)?.is_none() {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err("无法创建技能目录".into()),
        }
    }
    if !reject_link(path)?.is_some_and(|m| m.is_dir()) {
        return Err("技能目录不可用".into());
    }
    Ok(())
}

fn path_for(root: &Path, item: &TrialSkill, create: bool) -> Result<PathBuf, String> {
    let id = &item.skill.skill_id;
    if !(item.source == "personal" && id.starts_with("personal-")
        || item.source == "enterprise" && id.starts_with("s-"))
    {
        return Err("技能来源和标识不一致".into());
    }
    let root = root.join("skills");
    let dir = crate::source_isolation::source_install_dir(&root, &item.source, id)?;
    for path in [&root, &root.join(&item.source), &dir] {
        if create {
            ensure_dir(path)?;
        } else if !reject_link(path)?.is_some_and(|m| m.is_dir()) {
            return Err("已安装的技能目录缺失或不可读".into());
        }
    }
    let hex = skillpack::digest_hex(&item.skill.digest)?;
    let file = dir.join(format!("{hex}.{}", if item.is_zip { "zip" } else { "md" }));
    if reject_link(&file)?.is_some_and(|m| !m.is_file()) {
        return Err("技能文件已不是常规文件".into());
    }
    Ok(file)
}

pub(super) fn persist(root: &Path, item: &TrialSkill, bytes: &[u8]) -> Result<(), String> {
    let file = path_for(root, item, true)?;
    if !file.try_exists().map_err(|_| "无法检查安装目录")? {
        crate::publish::write_new_verified(&file, bytes)?;
    }
    Ok(())
}

pub(super) fn builtin(kind: &str) -> Result<TrialSkill, String> {
    let (name, description) = match kind {
        "weekly" => ("项目周报", "整理工程进度与风险，生成周报"),
        "recon" => ("财务对账", "比对流水与收款记录，标出差异"),
        "minutes" => ("会议纪要", "提取会议结论、责任人与待办"),
        _ => return Err("未知的内置办公动作".into()),
    };
    let descriptor = format!("ronghe-office-1|{kind}|{name}|{description}");
    let digest = crate::publish::content_digest(descriptor.as_bytes());
    let skill = ResolvedSkill {
        skill_id: format!("builtin-{kind}"),
        version: "1.0.0".into(),
        name: name.into(),
        kind: kind.into(),
        title: String::new(),
        note: String::new(),
        project: String::new(),
        activation_id: format!("compiled-{kind}-v1"),
        digest,
    };
    Ok(TrialSkill {
        workflow: Vec::new(),
        receipt: Some(receipt(&skill)),
        skill,
        source: "builtin".into(),
        state: "active".into(),
        description: description.into(),
        license: "随应用内置".into(),
        files: vec![],
        resource_rights: vec![],
        master: String::new(),
        mandatory: false,
        pinned: false,
        reason: String::new(),
        is_zip: false,
        pending: None,
        proof: None,
    })
}

pub(super) fn read(root: &Path, item: &TrialSkill) -> Result<Vec<u8>, String> {
    let path = path_for(root, item, false)?;
    let file = fs::File::open(path).map_err(|_| "已安装的技能文件缺失或不可读")?;
    let mut bytes = Vec::new();
    file.take(package::MAX_UPLOAD as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取技能文件")?;
    if bytes.len() > package::MAX_UPLOAD {
        return Err("已安装技能超过大小限制".into());
    }
    Ok(bytes)
}

/// 每次启用、调用和在途核验都从原始包重新解析。已存元数据不充当包内声明。
pub(super) fn verify(
    root: &Path,
    item: &TrialSkill,
    policy: Option<&ManagedSkillPolicy>,
    stage: &'static str,
) -> Result<(), String> {
    let data = if item.source == "builtin" {
        None
    } else {
        let bytes = read(root, item)?;
        managed::check(item, &bytes, policy)?;
        Some(bytes)
    };
    let mut checked = inspection::installed(item, data, policy, stage)?;
    checked.skill.activation_id = item.skill.activation_id.clone();
    if checked.skill != item.skill
        || checked.workflow != item.workflow
        || checked.files != item.files
        || checked.master != item.master
        || checked.resource_rights != item.resource_rights
        || checked.license != item.license
        || checked.description != item.description
    {
        return Err("技能或资源内容发生变化，请重新核对原包".into());
    }
    Ok(())
}

// 预检只读现存目录。不能触发常规打开时的建库、迁移或中断恢复。
pub(super) struct Preview {
    lock: Option<fs::File>,
    pub items: Vec<TrialSkill>,
    pub policy: Option<ManagedSkillPolicy>,
}

impl Preview {
    pub fn open(root: &Path) -> Result<Self, String> {
        let skills = root.join("skills");
        if reject_link(&skills)?.is_some_and(|m| !m.is_dir()) {
            return Err("技能目录不可用".into());
        }
        let path = skills.join(".catalog.lock");
        let lock = match reject_link(&path)? {
            Some(meta) if meta.is_file() => {
                let file = fs::File::open(path).map_err(|_| "无法打开技能目录锁")?;
                file.lock_shared().map_err(|_| "无法锁定技能目录")?;
                Some(file)
            }
            Some(_) => return Err("技能目录锁不可用".into()),
            None => None,
        };
        let policy = crate::trial::managed_skill_policy(root)?;
        let items = read_items(root)?;
        Ok(Self {
            lock,
            policy,
            items,
        })
    }

    pub fn existing(&self, item: &TrialSkill) -> Result<Option<&TrialSkill>, String> {
        let found = same_version(&self.items, self.policy.as_ref(), item)?;
        if found.is_some_and(|row| {
            row.source != item.source || !managed::allowed(row, self.policy.as_ref())
        }) {
            return Err("未找到获准版本，请刷新技能列表".into());
        }
        Ok(found)
    }

    pub fn locked(&self) -> bool {
        self.lock.is_some()
    }
}

fn read_items(root: &Path) -> Result<Vec<TrialSkill>, String> {
    const READ: &str = "无法只读核对技能目录，请刷新目录后重试";
    // macOS 临时工作区可位于 /var 的系统别名下。仅规范化应用提供的工作区根目录。
    if !root.try_exists().map_err(|_| READ)? {
        return Ok(Vec::new());
    }
    #[cfg(target_os = "macos")]
    let root = root.canonicalize().map_err(|_| READ)?;
    let folder = root.join("db");
    let file = crate::store::db_path(&folder, "local", "default").map_err(|_| READ)?;
    for path in [&folder, &folder.join("local")] {
        match reject_link(path)? {
            None => return Ok(Vec::new()),
            Some(meta) if !meta.is_dir() => return Err(READ.into()),
            _ => {}
        }
    }
    match reject_link(&file)? {
        None => return Ok(Vec::new()),
        Some(meta) if !meta.is_file() => return Err(READ.into()),
        _ => {}
    }
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| READ)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(|_| READ)?;
    let get = |key: &str| {
        db.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .map_err(|_| READ)
    };
    if get("schema_version")?.and_then(|s| s.parse::<u32>().ok())
        != Some(crate::store::SCHEMA_VERSION)
    {
        return Err(READ.into());
    }
    match get(KEY)? {
        None => Ok(Vec::new()),
        Some(raw) => {
            serde_json::from_str(&raw).map_err(|_| "技能目录损坏，请联系管理员恢复本机备份".into())
        }
    }
}

pub(super) struct Catalog {
    _lock: fs::File,
    db: Store,
    pub items: Vec<TrialSkill>,
    pub policy: Option<ManagedSkillPolicy>,
}

impl Catalog {
    pub fn open(root: &Path) -> Result<Self, String> {
        Self::open_with(root, || crate::trial::managed_skill_policy(root))
    }

    pub(super) fn open_with(
        root: &Path,
        get_policy: impl FnOnce() -> Result<Option<ManagedSkillPolicy>, String>,
    ) -> Result<Self, String> {
        let skills = root.join("skills");
        ensure_dir(&skills)?;
        let path = skills.join(".catalog.lock");
        if reject_link(&path)?.is_some_and(|m| !m.is_file()) {
            return Err("技能目录锁不可用".into());
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| "无法打开技能目录锁")?;
        // 所有入口均在后台线程运行。异常退出时 OS 会释放锁，下一次打开可恢复未完成的切换。
        file.lock().map_err(|_| "无法锁定技能目录")?;
        let policy = get_policy()?;
        let db = Store::open(&root.join("db"), "local", "default").map_err(|e| e.to_string())?;
        let items = match db.get_meta(KEY).map_err(|e| e.to_string())? {
            Some(raw) => {
                serde_json::from_str(&raw).map_err(|_| "技能目录损坏，请联系管理员恢复本机备份")?
            }
            None => package::KINDS
                .into_iter()
                .map(builtin)
                .collect::<Result<Vec<_>, _>>()?,
        };
        let mut result = Self {
            _lock: file,
            db,
            items,
            policy,
        };
        let mut interrupted = false;
        for row in &mut result.items {
            managed::apply_policy(row, result.policy.as_ref());
            if row.pending.take().is_some() {
                row.reason = "上次生效中断，已保留原版本，请重试".into();
                interrupted = true;
            }
        }
        if interrupted {
            result.save()?;
        }
        Ok(result)
    }

    pub fn save(&self) -> Result<(), String> {
        let raw = serde_json::to_string(&self.items).map_err(|e| e.to_string())?;
        self.db.set_meta(KEY, &raw).map_err(|e| e.to_string())
    }

    /// 隔离记录不能随重新生效而消失。仅写入本主体最近 64 条摘要和结果，不存正文或路径。
    pub fn audit(&self, stage: &str, digest: &str, result: &str) -> Result<(), String> {
        const KEY: &str = "trial.skills.inspection.v1";
        let mut events: Vec<serde_json::Value> =
            match self.db.get_meta(KEY).map_err(|_| "扫描记录不可读")? {
                Some(raw) => serde_json::from_str(&raw).map_err(|_| "扫描记录无法核验")?,
                None => Vec::new(),
            };
        let digest = if skillpack::digest_hex(digest).is_ok() {
            digest
        } else {
            ""
        };
        let tools = self
            .items
            .iter()
            .find(|row| row.skill.digest == digest)
            .map(inspection::tools)
            .unwrap_or_default();
        events.push(serde_json::json!({
            "at":super::now_ms(),"stage":stage,"digest":digest,"result":result,"tools":tools,
            "policy":inspection::policy_digest(),"sequence":self.policy.as_ref().map(|p|p.revocation_seq)
        }));
        events.drain(..events.len().saturating_sub(64));
        self.db
            .set_meta(
                KEY,
                &serde_json::to_string(&events).map_err(|_| "扫描记录无法编码")?,
            )
            .map_err(|_| "扫描记录写入失败".to_owned())
    }

    pub fn visible(&self) -> Vec<TrialSkill> {
        let mut rows: Vec<_> = self
            .items
            .iter()
            .filter(|s| managed::allowed(s, self.policy.as_ref()))
            .cloned()
            .collect();
        for row in &mut rows {
            managed::present(row, self.policy.as_ref());
            row.proof = None; // 签名与清单岗位保留在宿主，界面仅展示本岗位可见项。
        }
        let rank = |item: &TrialSkill| {
            package::KINDS
                .iter()
                .position(|kind| *kind == item.skill.kind)
                .unwrap_or(usize::MAX)
        };
        rows.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| rank(a).cmp(&rank(b)))
                .then_with(|| a.skill.skill_id.cmp(&b.skill.skill_id))
                .then_with(|| crate::upgrade::version_cmp(&b.skill.version, &a.skill.version))
        });
        rows
    }

    pub fn locate(&self, id: &str, digest: &str) -> Result<usize, String> {
        self.items
            .iter()
            .position(|row| {
                row.skill.skill_id == id
                    && row.skill.digest == digest
                    && managed::allowed(row, self.policy.as_ref())
            })
            .ok_or_else(|| "未找到获准版本，请刷新技能列表".into())
    }

    pub fn check_version(&self, item: &TrialSkill) -> Result<bool, String> {
        Ok(same_version(&self.items, self.policy.as_ref(), item)?.is_some())
    }
}

fn same_version<'a>(
    items: &'a [TrialSkill],
    policy: Option<&ManagedSkillPolicy>,
    item: &TrialSkill,
) -> Result<Option<&'a TrialSkill>, String> {
    if !managed::allowed(item, policy) {
        return Err("当前身份未获准使用这个办公动作".into());
    }
    for other in items
        .iter()
        .filter(|row| row.skill.skill_id == item.skill.skill_id)
    {
        if other.skill.kind != item.skill.kind {
            return Err("同一技能不能更换办公动作，请使用新 id".into());
        }
        if other.skill.version == item.skill.version {
            if other.skill.digest != item.skill.digest {
                return Err("同一版本内容已变更，请升级版本号再导入".into());
            }
            return Ok(Some(other));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_catalog_follows_the_planned_office_order_until_pinned() {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = Catalog::open(tmp.path()).unwrap();
        let ordered = |db: &Catalog| {
            db.visible()
                .into_iter()
                .map(|s| s.skill.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(&db), ["weekly", "recon", "minutes"]);
        db.items
            .iter_mut()
            .find(|row| row.skill.kind == "minutes")
            .unwrap()
            .pinned = true;
        assert_eq!(ordered(&db), ["minutes", "weekly", "recon"]);
    }
}
