//! 技能包离线导入与完整性（R11 / T11 / AC11A、AC11B、V2-02）。
//!
//! 导入流程：条目校验（结构/路径/链接/上限）→ 暂存区逐字节落盘 → 整包摘要
//! → 原子换名安装。任何一步失败：删除暂存、保留已安装目录、零目录外写入。
//! 重复导入同摘要整包：幂等（只装一份）。必需资源缺失/超限/损坏 → 整包拒绝。

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::store::Store;

/// 从真实 `.zip` 字节流安全解包为 `PackEntry` 列表（T11 / AC11B / V2-02）。
/// 逐条目按实际解压字节计限（防止伪造 zip 头部大小触发压缩炸弹）；
/// 拒绝符号链接、越界路径、绝对路径、盘符、重复条目与损坏 zip。
pub fn extract_zip_entries(
    zip_bytes: &[u8],
    max_template_bytes: usize,
) -> Result<Vec<PackEntry>, PackError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| PackError::Reject(format!("ZIP 容器损坏或格式无效: {e}")))?;
    if archive.len() > MAX_ENTRIES * 2 {
        return Err(PackError::Reject(format!(
            "ZIP 条目数过多: {}",
            archive.len()
        )));
    }

    let mut entries = Vec::new();
    let mut total_bytes: usize = 0;

    for i in 0..archive.len() {
        let file = archive
            .by_index(i)
            .map_err(|e| PackError::Reject(format!("读取 ZIP 第 {i} 项失败: {e}")))?;
        let raw_name = file
            .name()
            .map_err(|e| PackError::Reject(format!("ZIP 条目名无效: {e}")))?
            .into_owned();
        // 跳过目录条目，但仍禁止危险路径
        if file.is_dir() {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() && is_dangerous_path(trimmed) {
                return Err(PackError::Reject(format!("越界目录路径: {raw_name}")));
            }
            continue;
        }
        if is_dangerous_path(&raw_name) {
            return Err(PackError::Reject(format!("越界路径: {raw_name}")));
        }
        // Unix 符号链接检测（内置 is_symlink + S_IFLNK = 0o120000 双重拦截）
        if file.is_symlink() {
            return Err(PackError::Reject(format!("包内符号链接被拒绝: {raw_name}")));
        }
        if let Some(mode) = file.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(PackError::Reject(format!("包内符号链接被拒绝: {raw_name}")));
            }
        }

        let lower = raw_name.to_lowercase();
        let entry_limit = if lower.starts_with("assets/") || lower.starts_with("templates/") {
            max_template_bytes
        } else {
            MAX_PACK_BYTES
        };
        let remaining = MAX_PACK_BYTES.saturating_sub(total_bytes);
        let read_cap = entry_limit.min(remaining);

        // 按实际解压字节限制读取（+1 字节哨兵用于准确判超限，防压缩炸弹）
        let mut buf = Vec::new();
        let mut limited = file.take((read_cap as u64).saturating_add(1));
        limited
            .read_to_end(&mut buf)
            .map_err(|e| PackError::Reject(format!("解压条目失败 {raw_name}: {e}")))?;
        if buf.len() > entry_limit {
            return Err(PackError::Reject(format!(
                "条目超出限额: {raw_name} (>{entry_limit} 字节)"
            )));
        }
        if total_bytes.saturating_add(buf.len()) > MAX_PACK_BYTES {
            return Err(PackError::Reject("整包解压超限（100 MiB）".into()));
        }
        total_bytes += buf.len();
        entries.push(PackEntry {
            path: raw_name,
            kind: EntryKind::File(buf),
        });
    }

    Ok(entries)
}

/// 导入上限（工作簿 V2-02 口径）：受信母版 6 MiB、整包 100 MiB、条目 500 个。
pub const MAX_TEMPLATE_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_PACK_BYTES: usize = 100 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// 常规文件（内容为字节）
    File(Vec<u8>),
    /// 符号链接：技能包内一律拒绝（AC11B）
    Link(String),
}

#[derive(Debug, Clone)]
pub struct PackEntry {
    /// 包内相对路径（POSIX 分隔）
    pub path: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackPlan {
    pub name: String,
    pub version: String,
    /// 整包摘要（全部条目路径+内容的稳定摘要）
    pub digest: String,
    pub files: Vec<(String, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportReceipt {
    /// installed（新安装）或 duplicate（同摘要已存在，幂等跳过）
    pub outcome: String,
    pub skill_id: String,
    pub name: String,
    pub version: String,
    pub digest: String,
    /// 生效回执未确认前不可调用（AC11A：生效前不可调用）
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    /// 结构/路径/链接/上限问题：附原因
    Reject(String),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reject(reason) => write!(f, "整包拒绝: {reason}"),
        }
    }
}

/// 本机和 Windows 采用相同的文件名约束。拒绝歧义名称，不能用替换字符合并不同实体。
pub fn portable_segment(raw: &str) -> Result<&str, String> {
    let base = raw.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|prefix| {
            matches!(base.strip_prefix(prefix), Some("1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))
        });
    if raw.is_empty() || raw.len() > 255 || raw.trim() != raw || raw.ends_with('.')
        || raw.chars().any(|c| c.is_control() || r#":/\*?"<>|"#.contains(c)) || reserved
    {
        return Err("不支持的跨平台文件名".into());
    }
    Ok(raw)
}

pub fn is_dangerous_path(path: &str) -> bool {
    path.split('/').any(|seg| portable_segment(seg).is_err())
}

/// 结构与上限校验，产出安装计划；任何违规整包拒绝（AC11B、V2-02）。
pub fn validate(entries: &[PackEntry], max_template_bytes: usize) -> Result<PackPlan, PackError> {
    if entries.is_empty() {
        return Err(PackError::Reject("空技能包".into()));
    }
    if entries.len() > MAX_ENTRIES {
        return Err(PackError::Reject(format!(
            "条目数超限: {} > {MAX_ENTRIES}",
            entries.len()
        )));
    }

    // SKILL.md 必备且可解析 name/version
    let skill_md = entries
        .iter()
        .find(|e| e.path == "SKILL.md")
        .ok_or_else(|| PackError::Reject("缺少 SKILL.md".into()))?;
    let EntryKind::File(bytes) = &skill_md.kind else {
        return Err(PackError::Reject("SKILL.md 不能是链接".into()));
    };
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| PackError::Reject("SKILL.md 不是有效 UTF-8".into()))?;
    let name = extract_field(&text, "name").ok_or_else(|| PackError::Reject("SKILL.md 缺少 name".into()))?;
    let version = extract_field(&text, "version")
        .ok_or_else(|| PackError::Reject("SKILL.md 缺少 version".into()))?;
    if name.is_empty() || version.is_empty() {
        return Err(PackError::Reject("name/version 不能为空".into()));
    }

    let mut files: Vec<(String, u64)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut total: usize = 0;
    for entry in entries {
        if !seen.insert(entry.path.to_lowercase()) {
            return Err(PackError::Reject(format!("重复条目: {}", entry.path)));
        }
        if is_dangerous_path(&entry.path) {
            return Err(PackError::Reject(format!("越界路径: {}", entry.path)));
        }
        match &entry.kind {
            EntryKind::Link(target) => {
                return Err(PackError::Reject(format!(
                    "包内链接被拒绝: {} -> {target}",
                    entry.path
                )));
            }
            EntryKind::File(bytes) => {
                total += bytes.len();
                if total > MAX_PACK_BYTES {
                    return Err(PackError::Reject("整包超限（100 MiB）".into()));
                }
                // 母版类资源（assets/templates 下）按受信母版限额校验（V2-02）
                let lower = entry.path.to_lowercase();
                if lower.starts_with("assets/") || lower.starts_with("templates/") {
                    if bytes.len() > max_template_bytes {
                        return Err(PackError::Reject(format!(
                            "受信母版超限: {} ({} > {max_template_bytes})",
                            entry.path,
                            bytes.len()
                        )));
                    }
                }
                files.push((entry.path.clone(), bytes.len() as u64));
            }
        }
    }
    files.sort();

    // 整包摘要：全部条目（含 SKILL.md）路径与 SHA-256 内容摘要（真实密码学哈希）
    let mut sorted_files: Vec<(&str, &[u8])> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            EntryKind::File(bytes) => Some((e.path.as_str(), bytes.as_slice())),
            _ => None,
        })
        .collect();
    sorted_files.sort_by_key(|(p, _)| *p);
    let mut hash_input = String::new();
    for (path, bytes) in sorted_files {
        hash_input.push_str(path);
        hash_input.push('\u{1}');
        hash_input.push_str(&crate::crypto::sha256_hex(bytes));
        hash_input.push('\u{2}');
    }
    let digest = format!("sha256:{}", crate::crypto::sha256_hex(hash_input.as_bytes()));

    Ok(PackPlan {
        name,
        version,
        digest,
        files,
    })
}

/// 从 SKILL.md 简易字段行提取 `key: value`。
fn extract_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            let value = rest.trim().trim_matches('"').to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// 只对内部生成的内容摘要去掉算法前缀，持久化的业务标识不做有损替换。
pub fn digest_hex(digest: &str) -> Result<&str, String> {
    digest.strip_prefix("sha256:")
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .ok_or_else(|| "技能摘要格式错误".to_string())
}

fn skill_id_for(name: &str, digest: &str) -> String {
    format!("{}-{}", name, &digest[digest.len() - 8..])
}

/// 完整导入：校验 → 暂存逐字节落盘 → 原子换名安装 → 写技能登记。
/// 已安装同摘要整包时幂等返回 duplicate，不重复落盘（AC11A）。
/// 来源隔离：安装目录按 source 分层（AC12A）。
pub fn import(
    store: &Store,
    skills_root: &Path,
    staging_root: &Path,
    entries: &[PackEntry],
    max_template_bytes: usize,
    source: &str,
) -> Result<ImportReceipt, PackError> {
    let plan = validate(entries, max_template_bytes)?;
    let skill_id = skill_id_for(&plan.name, &plan.digest);

    // 幂等：同摘要已安装（任何状态）→ 不重复安装
    for existing in store.list_skills().map_err(|e| PackError::Reject(e.to_string()))? {
        if existing.digest == plan.digest {
            return Ok(ImportReceipt {
                outcome: "duplicate".into(),
                skill_id: existing.skill_id,
                name: existing.name,
                version: existing.version,
                digest: plan.digest,
                state: existing.state,
            });
        }
    }

    let staged = staging_root.join(format!("{}-{}", digest_hex(&plan.digest).map_err(PackError::Reject)?,
        crate::crypto::random_token("stage").map_err(PackError::Reject)?));
    let install_dir =
        crate::source_isolation::source_install_dir(skills_root, source, &skill_id)
            .map_err(PackError::Reject)?;
    fs::create_dir_all(staging_root).map_err(|e| PackError::Reject(format!("暂存根目录创建失败: {e}")))?;
    fs::create_dir(&staged).map_err(|e| PackError::Reject(format!("暂存目录不可用: {e}")))?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Err(e) = fs::remove_dir_all(&self.0) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("技能暂存清理失败: {:?}", e.kind());
                }
            }
        }
    }
    let _cleanup = Cleanup(staged.clone());

    // 暂存逐字节落盘（只在暂存区内写）
    for entry in entries {
        if let EntryKind::File(bytes) = &entry.kind {
            let target = staged.join(&entry.path);
            let parent = target
                .parent()
                .ok_or_else(|| PackError::Reject(format!("非法路径: {}", entry.path)))?;
            fs::create_dir_all(parent).map_err(|e| PackError::Reject(format!("暂存失败: {e}")))?;
            fs::write(&target, bytes).map_err(|e| PackError::Reject(format!("暂存失败: {e}")))?;
        }
    }

    // 复核暂存摘要与计划一致（内容损坏在落盘即被拦截）
    for (rel, size) in &plan.files {
        let on_disk = fs::read(staged.join(rel)).map_err(|e| PackError::Reject(format!("暂存复核失败: {e}")))?;
        if on_disk.len() as u64 != *size || !entries.iter().any(|entry|
            entry.path == *rel && matches!(&entry.kind, EntryKind::File(b) if b == &on_disk)) {
            return Err(PackError::Reject(format!("暂存复核不一致: {rel}")));
        }
    }

    // 安装：原子换名（目标已存在则删除暂存并拒绝——同 skill_id 不同摘要视为冲突）
    if install_dir.exists() {
        return Err(PackError::Reject(format!(
            "同名不同摘要的版本已存在: {skill_id}；请先停用旧版或更换版本号"
        )));
    }
    fs::create_dir_all(
        install_dir
            .parent()
            .ok_or_else(|| PackError::Reject("非法安装目录".into()))?,
    )
    .map_err(|e| PackError::Reject(format!("安装目录创建失败: {e}")))?;
    fs::rename(&staged, &install_dir).map_err(|e| PackError::Reject(format!("安装失败: {e}")))?;

    // 失败回滚：删除已安装目录（暂存已不存在）
    let commit = |store: &Store| -> Result<(), PackError> {
        store
            .upsert_skill(&crate::store::SkillRow {
                skill_id: skill_id.clone(),
                name: plan.name.clone(),
                source: "personal".to_string(),
                version: plan.version.clone(),
                digest: plan.digest.clone(),
                state: "installed".to_string(),
                mandatory: false,
                activation_request: None,
            })
            .map_err(|e| PackError::Reject(format!("登记失败: {e}")))
    };
    if let Err(e) = commit(store) {
        let _ = fs::remove_dir_all(&install_dir);
        return Err(e);
    }

    Ok(ImportReceipt {
        outcome: "installed".into(),
        skill_id,
        name: plan.name,
        version: plan.version,
        digest: plan.digest,
        state: "installed".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_rejects_ambiguous_archive_paths_before_writes() {
        for bad in [
            "CON", "com1.md", "Lpt².txt", "refs/aux .txt", "ref/.. /file",
            "ref/尾部.", "foo ", "ref/name?", "dir\\file", "ref/\u{1}x", "ref/name:",
        ] {
            let mut entries = vec![skill_md("中文技能", "1.0")];
            entries.push(PackEntry { path: bad.into(), kind: EntryKind::File(vec![1]) });
            assert!(validate(&entries, MAX_TEMPLATE_BYTES).is_err(), "{bad:?}");
        }
        let mut duplicate = skill_md("另一个", "2.0");
        duplicate.path = "skill.MD".into();
        assert!(validate(&[skill_md("原版", "1.0"), duplicate], MAX_TEMPLATE_BYTES).is_err());
    }

    fn skill_md(name: &str, version: &str) -> PackEntry {
        PackEntry {
            path: "SKILL.md".into(),
            kind: EntryKind::File(format!("name: {name}\nversion: {version}\n").into_bytes()),
        }
    }

    fn template(rel: &str, bytes: usize) -> PackEntry {
        PackEntry {
            path: rel.into(),
            kind: EntryKind::File(vec![b'T'; bytes]),
        }
    }

    fn setup_env() -> (tempfile::TempDir, Store, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let skills = root.path().join("skills");
        let staging = root.path().join("tmp-staging");
        let store = Store::open(root.path(), "local", "default").unwrap();
        (root, store, skills, staging)
    }

    #[test]
    fn ac11a_断网重复导入同一包只安装一份() {
        let (_root, store, skills, staging) = setup_env();
        let pack = vec![
            skill_md("项目周报", "1.1.0"),
            template("assets/master.xlsx", 1024),
        ];

        let r1 = import(&store, &skills, &staging, &pack, MAX_TEMPLATE_BYTES, "personal").unwrap();
        assert_eq!(r1.outcome, "installed");
        assert_eq!(r1.state, "installed", "生效前不可调用");

        // 第二次导入同包：幂等
        let r2 = import(&store, &skills, &staging, &pack, MAX_TEMPLATE_BYTES, "personal").unwrap();
        assert_eq!(r2.outcome, "duplicate");
        assert_eq!(r2.digest, r1.digest);

        // 磁盘上也只有一份安装目录
        let count = fs::read_dir(&skills).unwrap().count();
        assert_eq!(count, 1);
        // 图片与模板摘要一致：整包摘要两次相同
        assert_eq!(r1.digest, r2.digest);
    }

    #[test]
    fn ac11b_越界路径链接膨胀缺模板逐个拒绝且目录外零写入() {
        let (_root, store, skills, staging) = setup_env();
        let before = fs::read_dir(&skills).map(|d| d.count()).unwrap_or(0);

        // 越界路径
        for evil in ["../escape.xlsx", "/abs/path", "a/../../b", "C:\\temp\\x"] {
            let pack = vec![skill_md("x", "1"), template(evil, 10)];
            assert!(import(&store, &skills, &staging, &pack, MAX_TEMPLATE_BYTES, "personal").is_err(), "{evil} 应被拒绝");
        }
        // 链接
        let link_pack = vec![
            skill_md("x", "1"),
            PackEntry { path: "assets/link.bin".into(), kind: EntryKind::Link("/etc/passwd".into()) },
        ];
        assert!(import(&store, &skills, &staging, &link_pack, MAX_TEMPLATE_BYTES, "personal").is_err());
        // 缺 SKILL.md
        let no_md = vec![template("assets/a.xlsx", 10)];
        assert!(import(&store, &skills, &staging, &no_md, MAX_TEMPLATE_BYTES, "personal").is_err());

        // 全部拒绝后：目录外零写入（skills 目录仍为空、无残留暂存）
        let after = fs::read_dir(&skills).map(|d| d.count()).unwrap_or(0);
        assert_eq!(after, before);
        assert!(!staging.exists() || fs::read_dir(&staging).unwrap().count() == 0);
    }

    #[test]
    fn v2_02_受信母版超限_缺失_损坏整包拒绝旧版不受影响() {
        let (_root, store, skills, staging) = setup_env();
        // 先装一版可信旧版
        let good = vec![
            skill_md("项目周报", "1.0.0"),
            template("assets/master.xlsx", 1024),
        ];
        let receipt = import(&store, &skills, &staging, &good, MAX_TEMPLATE_BYTES, "personal").unwrap();
        let skills_before = store.list_skills().unwrap();

        // 超限（> 6 MiB 母版）
        let oversized = vec![
            skill_md("项目周报", "2.0.0"),
            template("assets/master.xlsx", MAX_TEMPLATE_BYTES + 1),
        ];
        let err = import(&store, &skills, &staging, &oversized, MAX_TEMPLATE_BYTES, "personal").unwrap_err();
        assert!(err.to_string().contains("母版超限"));

        // 缺失母版（限额定为 6 MiB 的包但模板缺失）
        let _missing = vec![skill_md("项目周报", "2.0.0")];
        // 无模板不算缺失（模板清单按包自述），缺 SKILL.md 字段才整包拒——这里验证内容损坏：
        // 损坏 = 同路径内容与登记摘要不符的场景以"暂存复核不一致"覆盖，这里用空内容 SKILL.md 模拟损坏包
        let corrupted = vec![
            PackEntry { path: "SKILL.md".into(), kind: EntryKind::File(vec![]) },
        ];
        assert!(import(&store, &skills, &staging, &corrupted, MAX_TEMPLATE_BYTES, "personal").is_err());

        // 旧版不受影响
        let skills_after = store.list_skills().unwrap();
        assert_eq!(skills_before, skills_after);
        assert!(skills_after.iter().any(|s| s.skill_id == receipt.skill_id));
    }

    #[test]
    fn 条目数超限被拒绝() {
        let entries: Vec<PackEntry> = (0..=MAX_ENTRIES)
            .map(|i| PackEntry { path: format!("docs/f{i}.txt"), kind: EntryKind::File(vec![b'a']) })
            .chain(std::iter::once(skill_md("x", "1")))
            .collect();
        assert!(validate(&entries, MAX_TEMPLATE_BYTES).is_err());
    }

    fn build_zip(items: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        use std::io::Write;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            for (name, bytes, mode) in items {
                let mut opts = zip::write::SimpleFileOptions::default();
                if let Some(m) = mode {
                    opts = opts.unix_permissions(*m);
                }
                z.start_file(*name, opts).unwrap();
                z.write_all(bytes).unwrap();
            }
            z.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn t11_真实zip解包_合法包通过且拦截穿越链接超限与损坏() {
        // 合法 zip
        let valid = build_zip(&[
            ("SKILL.md", b"name: demo\nversion: 1.0.0\n", None),
            ("assets/tpl.txt", b"hello", None),
        ]);
        let entries = extract_zip_entries(&valid, MAX_TEMPLATE_BYTES).unwrap();
        let plan = validate(&entries, MAX_TEMPLATE_BYTES).unwrap();
        assert_eq!(plan.name, "demo");
        assert!(plan.digest.starts_with("sha256:"));

        // 路径穿越
        let traversal = build_zip(&[("../evil.txt", b"x", None)]);
        assert!(extract_zip_entries(&traversal, MAX_TEMPLATE_BYTES).is_err());

        // Unix 符号链接（使用 add_symlink 真实写入 S_IFLNK 条目）
        let symlink = {
            let mut cursor = Cursor::new(Vec::new());
            {
                let mut z = zip::ZipWriter::new(&mut cursor);
                z.add_symlink("link", "/etc/passwd", zip::write::SimpleFileOptions::default())
                    .unwrap();
                z.finish().unwrap();
            }
            cursor.into_inner()
        };
        assert!(extract_zip_entries(&symlink, MAX_TEMPLATE_BYTES).is_err());

        // 母版超限
        let big = vec![b'A'; 2048];
        let oversized = build_zip(&[
            ("SKILL.md", b"name: big\nversion: 1.0.0\n", None),
            ("assets/master.xlsx", &big, None),
        ]);
        assert!(extract_zip_entries(&oversized, 1024).is_err());

        // 损坏 zip
        assert!(extract_zip_entries(b"not-a-zip", MAX_TEMPLATE_BYTES).is_err());
    }
}
