//! 只打包用户选定的一棵技能树。仅在内存生成 ZIP，交给原有扫描器、版本检查和安装链路。
use crate::skillpack::{
    MAX_ENTRIES, MAX_PACK_BYTES, MAX_TEMPLATE_BYTES, RESOURCE_MANIFEST, portable_segment,
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Cursor, Read},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

const UNREADABLE: &str = "无法读取技能文件夹，请选择可访问的本机普通文件夹";
const LINK: &str = "技能文件夹禁止链接、重解析点和特殊文件";
const ZIP_ERROR: &str = "无法完成技能打包，请核对文件状态，压缩后不得超过 16 MiB";
const CHANGED: &str = "技能文件夹内容发生变化，请重新选择";
const MAX_DEPTH: usize = 16;

fn check_type(metadata: &fs::Metadata, directory: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(LINK.into());
        }
    }
    if metadata.is_symlink() || metadata.is_dir() != directory || metadata.is_file() == directory {
        return Err(LINK.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !directory && metadata.nlink() != 1 {
            return Err(LINK.into());
        }
    }
    Ok(())
}

fn guarded(path: &Path, directory: bool) -> Result<File, String> {
    let before = path.symlink_metadata().map_err(|_| UNREADABLE)?;
    check_type(&before, directory)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Darwin O_NOFOLLOW_ANY + O_NONBLOCK。禁止路径中间的链接和替换成管道后的等待。
        options.custom_flags(0x20000000 | 0x0004);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // OPEN_REPARSE_POINT，目录加 BACKUP_SEMANTICS。持有祖先句柄时不共享删除/重命名。
        if directory {
            options
                .access_mode(0x80)
                .share_mode(3)
                .custom_flags(0x02200000);
        } else {
            options.share_mode(1).custom_flags(0x00200000);
        }
    }
    let file = options.open(path).map_err(|_| UNREADABLE)?;
    let after = file.metadata().map_err(|_| UNREADABLE)?;
    check_type(&after, directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
            return Err(CHANGED.into());
        }
    }
    #[cfg(windows)]
    if !directory && !super::native::single_link(&file) {
        return Err(LINK.into());
    }
    Ok(file)
}

pub(super) fn ensure_dir(path: &Path) -> Result<File, String> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err("无法创建个人技能目录".into()),
    }
    guard_dir(path)
}

fn guard_dir(path: &Path) -> Result<File, String> {
    guarded(path, true)
}

pub(super) fn guard_root(path: &Path) -> Result<Vec<File>, String> {
    // components 会省略普通路径中的单点，先在原始输入上逐段检查。
    let raw = path.to_str().ok_or(UNREADABLE)?;
    if !path.is_absolute()
        || path.file_name().is_none()
        || raw
            .split(std::path::is_separator)
            .any(|part| matches!(part, "." | ".."))
    {
        return Err(UNREADABLE.into());
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),
        std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(UNREADABLE.into());
    }
    let dirs: Vec<_> = path
        .ancestors()
        .take_while(|p| p.parent().is_some())
        .collect();
    dirs.into_iter().rev().map(guard_dir).collect()
}

#[derive(Default)]
struct Budget {
    entries: usize,
    bytes: u64,
}

fn check_resource(relative: &str, directory: bool) -> Result<(), String> {
    if !directory && matches!(relative, "SKILL.md" | RESOURCE_MANIFEST) {
        return Ok(());
    }
    let section = relative.split('/').next().unwrap_or_default();
    if !matches!(section, "references" | "templates" | "assets") {
        return Err("禁止脚本、其他技能或无关材料，请只选择一个技能的根目录".into());
    }
    if !directory {
        let extension = relative.rsplit('.').next().unwrap_or_default();
        if !relative.contains('/')
            || !matches!(extension.to_ascii_lowercase().as_str(), "txt" | "md")
        {
            return Err("禁止脚本和未知资源，技能资源仅支持 .txt 或 .md".into());
        }
    }
    Ok(())
}

fn visit(
    dir: &Path,
    prefix: &str,
    depth: usize,
    writer: &mut ZipWriter<Cursor<&mut [u8]>>,
    budget: &mut Budget,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("技能资源目录不得超过 16 层".into());
    }
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir(dir).map_err(|_| UNREADABLE)? {
        budget.entries += 1;
        if budget.entries > MAX_ENTRIES {
            return Err("技能文件夹中的文件和目录合计不得超过 500 项".into());
        }
        let entry = entry.map_err(|_| UNREADABLE)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "技能文件名编码无效")?;
        portable_segment(&name)?;
        if name
            .chars()
            .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        {
            return Err("技能资源名称禁止隐藏文字方向".into());
        }
        if entries.insert(name.to_lowercase(), name).is_some() {
            return Err("技能文件夹有重复名称，请同时核对大小写".into());
        }
    }
    let manifest = if depth == 0 {
        Some(
            entries
                .remove("skill.md")
                .filter(|n| n == "SKILL.md")
                .ok_or("技能文件夹根目录缺少 SKILL.md")?,
        )
    } else {
        None
    };
    for name in manifest.into_iter().chain(entries.into_values()) {
        let path = dir.join(&name);
        let relative = format!("{prefix}{name}");
        if relative.len() > 512 {
            return Err("技能资源相对路径过长".into());
        }
        let meta = path.symlink_metadata().map_err(|_| UNREADABLE)?;
        check_type(&meta, meta.is_dir())?;
        if meta.is_dir() {
            check_resource(&relative, true)?;
            let _guard = guard_dir(&path)?;
            visit(&path, &format!("{relative}/"), depth + 1, writer, budget)?;
            continue;
        }
        // Finder/资源管理器附带的索引不进技能包，仍检查类型、链接和条目数。
        if matches!(name.as_str(), ".DS_Store" | "Thumbs.db") {
            guarded(&path, false)?;
            continue;
        }
        check_resource(&relative, false)?;
        let size = meta.len();
        let limit = match relative.as_str() {
            "SKILL.md" => 64 * 1024,
            RESOURCE_MANIFEST => 256 * 1024,
            p if p.starts_with("templates/") || p.starts_with("assets/") => MAX_TEMPLATE_BYTES,
            _ => MAX_PACK_BYTES,
        };
        if size > limit as u64 {
            return Err(format!("技能文件超限，单个文件最多 {} KiB", limit / 1024));
        }
        if size > MAX_PACK_BYTES as u64 - budget.bytes {
            return Err("技能文件总量超过 100 MiB".into());
        }
        budget.bytes += size;
        let file = guarded(&path, false)?;
        let options = SimpleFileOptions::default()
            .last_modified_time(zip::DateTime::default())
            .compression_method(zip::CompressionMethod::Deflated);
        writer
            .start_file(relative, options)
            .map_err(|_| ZIP_ERROR)?;
        if std::io::copy(&mut file.take(size + 1), writer).map_err(|_| ZIP_ERROR)? != size {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}

pub(super) fn snapshot(path: &Path) -> Result<Vec<u8>, String> {
    let _guards = guard_root(path)?;
    let mut bytes = vec![0; super::super::package::MAX_UPLOAD];
    // 有界写入，禁止先生成一个任意大小的压缩包再检查长度。
    let mut writer = ZipWriter::new(Cursor::new(&mut bytes[..]));
    visit(path, "", 0, &mut writer, &mut Budget::default())?;
    let length = writer.finish().map_err(|_| ZIP_ERROR)?.position() as usize;
    bytes.truncate(length);
    Ok(bytes)
}
