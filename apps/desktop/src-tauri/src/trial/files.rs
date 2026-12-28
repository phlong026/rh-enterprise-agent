//! 只接收系统选择器、系统拖放或随包演示集产生的文件标识。
//! WebView 不能给宿主指定读取路径或另存路径。
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handles_are_single_use_scoped_expiring_and_bound_to_content() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("业务.txt");
        fs::write(&path, "初稿").unwrap();
        let mut shelf = Shelf::default();
        let picks = shelf.issue("scope1", vec![path.clone()], 123).unwrap();
        let ids = vec![picks[0].id.clone()];
        assert!(
            !serde_json::to_string(&picks)
                .unwrap()
                .contains(&tmp.path().to_string_lossy().to_string())
        );
        assert!(shelf.take("scope2", &ids, 124).is_err());
        assert!(
            shelf
                .take("scope1", &[ids[0].clone(), ids[0].clone()], 124)
                .is_err()
        );
        let files = shelf.take("scope1", &ids, 124).unwrap();
        assert!(shelf.take("scope1", &ids, 124).is_err());
        assert_eq!(files[0].read().unwrap(), "初稿".as_bytes());
        fs::write(&path, "改稿").unwrap();
        assert!(files[0].read().is_err());
        let id = shelf.issue("scope1", vec![path], 200).unwrap().remove(0).id;
        assert!(shelf.take("scope1", &[id], 200 + TTL).is_err());
    }
    #[test]
    fn reject_unsafe_sources_and_targets_and_do_not_touch_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("工作簿.xlsx");
        fs::write(&path, "原件").unwrap();
        assert!(check_target(&path, "xlsx").is_err());
        assert!(check_target(&tmp.path().join("报告.xlsx"), "docx").is_err());
        assert!(check_target(&tmp.path().join("报告.docx"), "docx").is_ok());
        assert!(Source::open(tmp.path().to_owned()).is_err());
        assert!(Source::open(tmp.path().join("bad.exe")).is_err());
        #[cfg(unix)]
        {
            let linked = tmp.path().join("link.xlsx");
            std::os::unix::fs::symlink(&path, &linked).unwrap();
            assert!(Source::open(linked).is_err());
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "原件");
    }
}

use super::{now, session};
use crate::crypto::{random_token, sha256_hex};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};
use tauri::{Emitter, Manager};

const TTL: u64 = 15 * 60 * 1000;
const MAX: u64 = 16 * 1024 * 1024;
const CHANGED: &str = "文件已更改，请重新选择原件并生成新草稿";
const INVALID: &str = "文件选择已失效，请重新选择";
const UNSUPPORTED: &str = "请选择本地 CSV、XLSX、TXT、MD、DOCX、PDF、PNG 或 JPEG 文件";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Serialize)]
pub struct Pick {
    pub id: String,
    #[serde(flatten)]
    pub info: FileInfo,
    pub expires_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) struct Source {
    pub(super) path: PathBuf,
    pub(super) info: FileInfo,
}

fn local_file(path: &Path) -> bool {
    #[cfg(windows)]
    {
        if !matches!(path.components().next(),Some(std::path::Component::Prefix(c)) if matches!(c.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    path.is_absolute()
        && path.to_str().is_some()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.contains(['/', '\\', ':']) && !n.chars().any(char::is_control))
}

pub(super) fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    if !local_file(path) {
        return Err(UNSUPPORTED.into());
    }
    let meta = fs::symlink_metadata(path).map_err(|_| "文件已移走或没有读取权限")?;
    if !meta.file_type().is_file() || meta.len() == 0 || meta.len() > limit {
        return Err(format!(
            "请使用非空普通文件，单个文件上限 {} MiB",
            limit / 1024 / 1024
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x0100); /* O_NOFOLLOW */
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); /* FILE_FLAG_OPEN_REPARSE_POINT */
    }
    let file = options
        .open(path)
        .map_err(|_| "文件无法读取，请检查访问权限或关闭占用的程序")?;
    if !file.metadata().is_ok_and(|m| m.file_type().is_file()) {
        return Err(UNSUPPORTED.into());
    }
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取文件未完成")?;
    if bytes.len() as u64 != meta.len() {
        return Err(CHANGED.into());
    }
    Ok(bytes)
}

pub(super) fn verified_output(path: &Path, digest: &str) -> Result<(), String> {
    let contents = read_limited(path, 64 * 1024 * 1024)?;
    if sha256_hex(&contents) != digest {
        return Err("成果已变化，未能核实原回执".into());
    }
    Ok(())
}

impl Source {
    pub(super) fn open(path: PathBuf) -> Result<Self, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "csv" | "xlsx" | "txt" | "md" | "docx" | "pdf" | "jpg" | "jpeg" | "png"
        ) {
            return Err(UNSUPPORTED.into());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(UNSUPPORTED)?
            .to_owned();
        let bytes = read_limited(&path, MAX)?;
        Ok(Self {
            path,
            info: FileInfo {
                name,
                size: bytes.len() as u64,
                sha256: sha256_hex(&bytes),
            },
        })
    }
    pub(super) fn read(&self) -> Result<Vec<u8>, String> {
        let bytes = read_limited(&self.path, MAX)?;
        if sha256_hex(&bytes) != self.info.sha256 {
            return Err(CHANGED.into());
        }
        Ok(bytes)
    }
}

#[derive(Default)]
struct Shelf(HashMap<String, (String, u64, Source)>);
impl Shelf {
    fn issue(&mut self, scope: &str, paths: Vec<PathBuf>, time: u64) -> Result<Vec<Pick>, String> {
        self.0.retain(|_, (_, end, _)| *end > time);
        if paths.len() > 3 || self.0.len() + paths.len() > 96 {
            return Err("请一次选择 1 至 3 个文件，或清理未使用的附件".into());
        }
        let sources = paths
            .into_iter()
            .map(Source::open)
            .collect::<Result<Vec<_>, _>>()?;
        if sources.iter().map(|s| s.info.size).sum::<u64>() > 32 * 1024 * 1024 {
            return Err("附件合计不能超过 32 MiB".into());
        }
        let mut picks = Vec::new();
        for source in sources {
            let id = random_token("file")?;
            let expires_at = time + TTL;
            picks.push(Pick {
                id: id.clone(),
                info: source.info.clone(),
                expires_at,
            });
            self.0.insert(id, (scope.into(), expires_at, source));
        }
        Ok(picks)
    }

    fn take(&mut self, scope: &str, ids: &[String], time: u64) -> Result<Vec<Source>, String> {
        if ids.is_empty() || ids.len() > 3 {
            return Err("请先选择所需的 1 至 3 份材料".into());
        }
        let mut items: Vec<Source> = Vec::new();
        for id in ids {
            let (_, _, item) = self
                .0
                .get(id)
                .filter(|(owner, end, _)| owner == scope && *end > time)
                .ok_or(INVALID)?;
            if items.iter().any(|s| s.path == item.path) {
                return Err("请勿重复添加同一份材料".into());
            }
            items.push(item.clone());
        }
        if items.iter().map(|s| s.info.size).sum::<u64>() > 32 * 1024 * 1024 {
            return Err("附件合计不能超过 32 MiB".into());
        }
        for id in ids {
            self.0.remove(id);
        }
        Ok(items)
    }
}

static SHELF: std::sync::LazyLock<Mutex<Shelf>> = std::sync::LazyLock::new(Mutex::default);

pub(super) fn take(scope: &str, ids: &[String]) -> Result<Vec<Source>, String> {
    SHELF.lock().map_err(|_| INVALID)?.take(scope, ids, now())
}

pub(super) fn issue(root: &Path, scope: &str, paths: Vec<PathBuf>) -> Result<Vec<Pick>, String> {
    if session::scope(root)? != scope {
        return Err(INVALID.into());
    }
    SHELF
        .lock()
        .map_err(|_| INVALID)?
        .issue(scope, paths, now())
}

#[tauri::command]
pub async fn pick_business_files(app: tauri::AppHandle) -> Result<Vec<Pick>, String> {
    super::blocking(move || {
        let root = super::root(&app)?;
        let scope = session::scope(&root)?;
        let files = choose(None)?;
        issue(&root, &scope, files)
    })
    .await
}

pub(crate) fn on_drop(window: &tauri::Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
        let window = window.clone();
        let paths = paths.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = (|| -> Result<_, String> {
                let root = super::root(window.app_handle())?;
                let scope = session::scope(&root)?;
                let files = issue(&root, &scope, paths)?;
                Ok(serde_json::json!({"scope":scope,"files":files}))
            })();
            let _ = window.emit(
                "trial-drop",
                result.unwrap_or_else(|e| serde_json::json!({"error":e})),
            );
        });
    }
}

pub(super) fn check_target(path: &Path, extension: &str) -> Result<(), String> {
    if !local_file(path)
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(extension))
        || !path.parent().is_some_and(|p| p.is_dir())
    {
        return Err(format!("请选择有效的本地文件夹，并保留 .{extension} 后缀"));
    }
    if path.try_exists().map_err(|_| "无法确认目标位置是否可用")?
        || fs::symlink_metadata(path).is_ok()
    {
        return Err("该位置已有同名文件，请换个名字。原件不会被覆盖".into());
    }
    Ok(())
}

pub(super) fn save_as(name: &str, extension: &str) -> Result<Option<PathBuf>, String> {
    let Some(path) = choose(Some(name))?.pop() else {
        return Ok(None);
    };
    check_target(&path, extension)?;
    Ok(Some(path))
}

#[cfg(target_os = "macos")]
fn dialog(suggested: Option<&str>) -> Command {
    const SCRIPT: &str = r#"function run(args) {
      const app = Application.currentApplication()
      app.includeStandardAdditions = true
      app.activate()
      try {
        const result = args.length ? [app.chooseFileName({withPrompt:'为新成果选择位置', defaultName:args[0]})] : app.chooseFile({withPrompt:'选择本次要处理的材料',multipleSelectionsAllowed:true})
        return JSON.stringify(result.map(p => p.toString()))
      } catch (err) {
        if (err.errorNumber === -128) return '[]'
        throw err
      }
    }"#;
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.args(["-l", "JavaScript", "-e", SCRIPT]);
    if let Some(name) = suggested {
        cmd.arg(name);
    }
    cmd
}

#[cfg(windows)]
fn dialog(suggested: Option<&str>) -> Command {
    use std::os::windows::process::CommandExt;
    const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
if ($env:RH_OUTPUT) {
  $dialog = New-Object System.Windows.Forms.SaveFileDialog
  $dialog.FileName = $env:RH_OUTPUT
  $dialog.DefaultExt = [IO.Path]::GetExtension($env:RH_OUTPUT).TrimStart('.')
  $dialog.AddExtension = $true
} else {
  $dialog = New-Object System.Windows.Forms.OpenFileDialog
  $dialog.Multiselect = $true
  $dialog.Filter = 'Office|*.csv;*.xlsx;*.txt;*.md;*.docx;*.pdf;*.png;*.jpg;*.jpeg'
}
try {
  if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    ConvertTo-Json -InputObject @($dialog.FileNames) -Compress
  } else { '[]' }
} finally { $dialog.Dispose() }
"#;
    let path =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000).env_remove("RH_OUTPUT");
    if let Some(name) = suggested {
        cmd.env("RH_OUTPUT", name);
    }
    cmd.args(["-NoProfile", "-NonInteractive", "-STA", "-Command", SCRIPT]);
    cmd
}

#[cfg(any(target_os = "macos", windows))]
fn choose(suggested: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let out = dialog(suggested)
        .output()
        .map_err(|_| "无法打开系统文件对话框，可将材料拖进工作台")?;
    if !out.status.success() {
        return Err("系统选择器未完成，请重试或拖入文件".into());
    }
    let paths: Vec<PathBuf> =
        serde_json::from_slice(&out.stdout).map_err(|_| "系统选择器返回的文件无效")?;
    if suggested.is_some() && paths.len() > 1 {
        return Err(INVALID.into());
    }
    Ok(paths)
}
#[cfg(not(any(target_os = "macos", windows)))]
fn choose(_: Option<&str>) -> Result<Vec<PathBuf>, String> {
    Err("此试用包仅支持 Windows 和 macOS".into())
}

pub(super) fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let cmd = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
    #[cfg(windows)]
    let cmd = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("explorer.exe"),
    )
    .arg("/select,")
    .arg(path)
    .spawn();
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut child = cmd.map_err(|_| "无法在文件管理器中定位成果")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("请在文件管理器中手动定位成果".into())
}

pub(crate) fn pick_library_file() -> Result<Option<PathBuf>, String> {
    let mut picked = choose(None)?;
    if picked.len() > 1 {
        return Err("每次只索引一份资料".into());
    }
    Ok(picked.pop())
}

pub(crate) fn read_library(path: &Path) -> Result<Vec<u8>, String> {
    read_limited(path, 2 * 1024 * 1024)
}
