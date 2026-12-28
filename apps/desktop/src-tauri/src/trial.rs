//! 已安装客户端的本机工作区和受管会话共用入口。
use crate::{paths, skill_runtime::ManagedSkillPolicy};
use std::path::{Path, PathBuf};
use tauri::Manager;
pub(crate) mod files;
pub(crate) mod jobs;
mod model;
mod runtime;
pub(crate) mod search;
pub(crate) mod session;
mod transport;
pub(crate) mod ui_check;

#[tauri::command]
pub async fn sample_skill_package(
    app: tauri::AppHandle,
    kind: String,
) -> Result<serde_json::Value, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    blocking(move || {
        let base = local_root(&app)?;
        if session::scope(&base)? != "local" {
            return Err("企业工作区不可导入个人示例".into());
        }
        let bytes = runtime::Runtime::from_app(&app)?.sample_skill(&kind)?;
        let filename = match kind.as_str() {
            "weekly-v2" => "weekly-v2.zip",
            "needs-adaptation" => "needs-adaptation.zip",
            _ => "SKILL.md",
        };
        session::with_current(&base, "local", || {
            Ok(serde_json::json!({"filename":filename,"payload":STANDARD.encode(bytes)}))
        })
    })
    .await
}

pub use session::{fetch_skill_packages, managed_skill_policy};

pub fn root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    session::active_root(local_root(app)?)
}

fn paired_root(local: &Path, tenant: &str, subject: &str, key: &str) -> Result<PathBuf, String> {
    let scope = serde_json::to_vec(&(tenant, subject, key)).map_err(|e| e.to_string())?;
    let root = local
        .join("managed")
        .join(crate::crypto::sha256_hex(&scope));
    for dir in paths::SUBDIRS {
        std::fs::create_dir_all(root.join(dir)).map_err(|e| e.to_string())?;
    }
    Ok(root)
}

fn is_managed(root: &Path) -> bool {
    root.parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "managed")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "本机处理进程意外停止，请重新打开任务核对".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_and_paired_workspaces_are_distinct() {
        let base = tempfile::tempdir().unwrap();
        let local = paths::ensure_data_layout(base.path()).unwrap();
        let first = paired_root(&local, "firm", "alice", "key1").unwrap();
        assert_ne!(first, paired_root(&local, "firm", "alice", "key2").unwrap());
        assert_ne!(first, paired_root(&local, "firm", "bob", "key1").unwrap());
        assert!(first.starts_with(&local));
        assert_eq!(paired_root(&local, "firm", "alice", "key1").unwrap(), first);
        assert!(managed_skill_policy(&first).is_err());
        assert!(managed_skill_policy(&local).unwrap().is_none());
        assert!(fetch_skill_packages(&local).is_err());
    }

    #[test]
    fn ui_probe_is_isolated_and_rejects_empty_or_headless_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let local = paths::ensure_data_layout(dir.path()).unwrap();
        assert!(!ui_check::requested(Some("--trial-clean-session")));
        assert!(!ui_check::requested(None));
        assert!(ui_check::requested(Some("--trial-ui-smoke")));
        assert!(ui_check::proof(&local).is_err());
        jobs::smoke_business(&local, &runtime::Runtime::development().unwrap(), None).unwrap();
        assert!(ui_check::proof(&local).is_err());
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;
    #[test]
    fn install_checks_only_use_created_temp_directory_and_explicit_model_opt_in() {
        assert_eq!(smoke_mode("--trial-smoke"), Some(None));
        assert_eq!(smoke_mode("--trial-smoke-model"), Some(Some(18638)));
        assert_eq!(smoke_mode("other"), None);
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("独立验收目录");
        assert!(smoke_at(&dir, &runtime::Runtime::development().unwrap(), None).is_ok());
        assert!(dir.join("report.json").is_file());
        assert!(smoke_at(&dir, &runtime::Runtime::development().unwrap(), None).is_err());
    }
}

fn smoke_mode(arg: &str) -> Option<Option<u16>> {
    match arg {
        "--trial-smoke" => Some(None),
        "--trial-smoke-model" => Some(Some(18638)),
        _ => None,
    }
}

fn smoke_at(dest: &Path, rt: &runtime::Runtime, port: Option<u16>) -> Result<(), String> {
    std::fs::create_dir(dest).map_err(|_| "无法新建独立验收目录")?;
    let root = paths::ensure_data_layout(dest).map_err(|e| e.to_string())?;
    let report = jobs::smoke_business(&root, rt, port)?;
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    crate::publish::write_new_verified(&dest.join("report.json"), &bytes)
}

pub(crate) fn installer_check() -> Option<Result<(), String>> {
    let arg = std::env::args().nth(1)?;
    let interruption = arg == "--trial-interruption";
    if arg.starts_with("--trial-interruption") && (!interruption || std::env::args_os().len() != 2) {
        return Some(Err("中断验收仅接受固定开关".into()));
    }
    let restart = arg.starts_with("--trial-recheck");
    let managed = jobs::installed::requested(&arg);
    let skills = arg == "--trial-skill-check" || arg.starts_with("--trial-skill-recheck=");
    let port = if restart || managed || skills || interruption {
        None
    } else {
        smoke_mode(&arg)?
    };
    let check = || {
        let exe = std::env::current_exe().map_err(|_| "无法定位应用")?;
        let dir = exe.parent().ok_or("无法定位应用目录")?;
        #[cfg(target_os = "macos")]
        let resources = dir.parent().ok_or("无法定位应用资源")?.join("Resources");
        #[cfg(not(target_os = "macos"))]
        let resources = dir.to_path_buf();
        let rt = runtime::Runtime::bundled(&resources)?;
        if interruption {
            return runtime::interruption::run(&rt);
        }
        if skills {
            return crate::skill_runtime::lifecycle::run(&arg, |kind| rt.sample_skill(kind));
        }
        if managed {
            return jobs::installed::run_check(&arg, &rt);
        }
        if restart {
            let prior = jobs::restart::pid(&arg)?;
            let digest =
                std::env::var("RH_TRIAL_REPORT_SHA256").map_err(|_| "缺少初次验收报告摘要")?;
            return jobs::restart::verify(&std::env::temp_dir(), prior, &digest, &rt);
        }
        let dest = std::env::temp_dir().join(format!("Ronghe-Trial-Check-{}", std::process::id()));
        smoke_at(&dest, &rt, port)?;
        println!("{}", dest.join("report.json").display());
        Ok(())
    };
    Some(check())
}

pub(crate) fn local_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    static TEMP: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    let base = if ui_check::enabled()
        || std::env::args().nth(1).as_deref() == Some("--trial-clean-session")
    {
        TEMP.get_or_init(|| {
            let dest = if ui_check::enabled() {
                std::env::temp_dir().join(format!("Ronghe-UI-Check-{}", std::process::id()))
            } else {
                std::env::temp_dir().join(crate::crypto::random_token("Ronghe-Session")?)
            };
            std::fs::create_dir(&dest).map_err(|_| "无法创建临时体验目录")?;
            Ok(dest)
        })
        .clone()?
    } else {
        app.path().app_data_dir().map_err(|e| e.to_string())?
    };
    let root = paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    paths::assert_isolated(&root)?;
    Ok(root)
}
