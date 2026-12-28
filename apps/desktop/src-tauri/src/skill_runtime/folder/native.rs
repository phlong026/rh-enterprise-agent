//! 只调用固定系统组件。选择器不接收 WebView 输入，不拼接用户脚本或命令行。
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", windows))]
use std::process::{Command, Stdio};

const INVALID: &str = "系统未返回有效的本机技能文件夹";
const LIMIT: usize = 64 * 1024;

pub(super) fn selection(bytes: &[u8]) -> Result<Option<PathBuf>, String> {
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    let mut paths: Vec<PathBuf> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if paths.len() > 1
        || paths
            .first()
            .is_some_and(|p| !p.is_absolute() || p.file_name().is_none())
    {
        return Err(INVALID.into());
    }
    Ok(paths.pop())
}

#[cfg(target_os = "macos")]
fn dialog() -> Command {
    const SCRIPT: &str = r#"function run() {
        const app = Application.currentApplication()
        app.includeStandardAdditions = true
        app.activate()
        try {
            const folder = app.chooseFolder({withPrompt:'选择根目录包含 SKILL.md 的一个技能文件夹'})
            return JSON.stringify([folder.toString()])
        } catch (err) {
            if (err.errorNumber === -128) return '[]'
            throw err
        }
    }"#;
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.args(["-l", "JavaScript", "-e", SCRIPT]);
    cmd
}

#[cfg(windows)]
fn windows_path() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
}

#[cfg(windows)]
fn dialog() -> Command {
    use std::os::windows::process::CommandExt;
    const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
$picker = New-Object System.Windows.Forms.FolderBrowserDialog
try {
    $picker.Description = '选择根目录包含 SKILL.md 的一个技能文件夹'
    $picker.ShowNewFolderButton = $false
    if ($picker.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        ConvertTo-Json -InputObject @($picker.SelectedPath) -Compress
    } else { '[]' }
} finally { $picker.Dispose() }
"#;
    let mut cmd =
        Command::new(windows_path().join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"));
    cmd.creation_flags(0x08000000).args([
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-Command",
        SCRIPT,
    ]);
    cmd
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn choose() -> Result<Option<PathBuf>, String> {
    use std::{
        io::Read,
        thread,
        time::{Duration, Instant},
    };
    const FAILED: &str = "无法选择技能文件夹，可改用 ZIP 导入";
    let mut child = dialog()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let output = child.stdout.take().ok_or(FAILED)?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        output
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let bytes = reader.join().map_err(|_| FAILED)?.map_err(|_| FAILED)?;
                return selection(&bytes);
            }
            Ok(Some(_)) => return Err(FAILED.into()),
            Ok(None) if started.elapsed() < Duration::from_secs(300) => {
                thread::sleep(Duration::from_millis(100));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("技能文件夹选择未在 5 分钟内完成，请重试".into());
            }
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn open(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut finder = Command::new("/usr/bin/open");
        finder.args(["-a", "/System/Library/CoreServices/Finder.app"]);
        finder
    };
    #[cfg(windows)]
    let mut command = Command::new(windows_path().join("explorer.exe"));
    let mut child = command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法打开个人技能目录")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn choose() -> Result<Option<PathBuf>, String> {
    Err("文件夹导入仅支持 macOS 和 Windows，请使用 ZIP".into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn open(_: &Path) -> Result<(), String> {
    Err("打开技能目录仅支持 macOS 和 Windows".into())
}

// Windows 稳定版 Rust 的 MetadataExt 尚无可用的 number_of_links。
// 按 Windows SDK fileapi.h 的 BY_HANDLE_FILE_INFORMATION 布局读取已打开的同一句柄。
#[cfg(windows)]
pub(super) fn single_link(file: &std::fs::File) -> bool {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct FileInfo {
        attributes: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size: [u32; 2],
        links: u32,
        index: [u32; 2],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: RawHandle, info: *mut FileInfo) -> i32;
    }
    let mut info = FileInfo::default();
    // SAFETY: file 在调用期间仍持有有效句柄。info 是可独占写入的 52 字节 C 结构。
    let success = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    success != 0 && info.links == 1
}
