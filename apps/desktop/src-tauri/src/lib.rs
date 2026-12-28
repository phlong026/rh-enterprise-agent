mod admin;
mod batch;
mod budget;
mod commands;
mod crypto;
mod deck_publish;
mod deck_review;
mod deploy;
mod distribution;
mod egress;
mod gateway;
mod grant;
mod index;
mod inference;
mod isolated;
mod library;
mod memory;
mod migration;
mod minutes;
mod netcheck;
mod office;
mod offline_install;
mod ooxml;
mod org;
mod paths;
mod planner;
mod policy;
mod preview;
mod progress;
mod publish;
mod recon;
mod recovery;
mod retrieval;
mod routing;
mod scheduler;
mod settings;
mod sheet_review;
mod sidecar;
mod signoff;
mod skill_guard;
mod skill_match;
mod skill_runtime;
mod skillpack;
mod skills;
mod source_isolation;
mod store;
mod table;
mod task_state;
mod trial;
mod upgrade;
mod weekly;

use serde::Serialize;

/// 工作区信息：前端设置与自检展示使用（R10 的数据来源之一）。
#[derive(Serialize)]
pub struct WorkspaceInfo {
    pub identifier: &'static str,
    pub data_root: String,
    pub subdirs: Vec<&'static str>,
}

/// 返回本产品数据根与目录布局；目录在首次调用时创建。
#[tauri::command]
async fn workspace_info(app: tauri::AppHandle) -> Result<WorkspaceInfo, String> {
    trial::blocking(move || {
        let root = trial::root(&app)?;
        Ok(WorkspaceInfo {
            identifier: paths::IDENTIFIER,
            data_root: root.display().to_string(),
            subdirs: paths::SUBDIRS.to_vec(),
        })
    })
    .await
}

/// 供 QA 示例程序与交叉校验脚本调用的导出入口（复用 commands::export_office_artifact_in）。
pub fn export_sample_for_qa(
    samples_dir: &std::path::Path,
    db_root: &std::path::Path,
    artifacts_dir: &std::path::Path,
    kind: &str,
) -> Result<commands::ExportedArtifact, String> {
    commands::export_office_artifact_in(samples_dir, db_root, artifacts_dir, kind)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Some(check) = trial::installer_check() {
        if let Err(reason) = check {
            eprintln!("安装自检失败，{reason}");
            std::process::exit(2);
        }
        return;
    }
    let mut context = tauri::generate_context!();
    if trial::ui_check::enabled() {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
            window.incognito = true;
            // 隐藏的 WKWebView 默认可完全挂起，只有自检窗口需要持续执行。
            window.background_throttling =
                Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
        }
    }
    tauri::Builder::default()
        .on_window_event(trial::files::on_drop)
        .setup(|app| {
            // 冷启动即建立独立数据根；隔离自检失败则拒绝启动（AC01B）。
            trial::local_root(app.handle())?;
            trial::jobs::observe_changes(app.handle());
            skill_runtime::start_inspection();
            planner::start(app.handle().clone())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            workspace_info,
            trial::files::pick_business_files,
            trial::sample_skill_package,
            trial::ui_check::trial_ui_check,
            trial::search::list_trial_projects,
            trial::search::create_trial_project,
            trial::search::search_trial_jobs,
            library::list_project_library,
            library::index_library_file,
            library::remove_library_source,
            library::save_project_memory,
            library::remove_project_memory,
            skill_runtime::list_trial_skills,
            skill_runtime::body::read_trial_skill_body,
            skill_runtime::trial_skill_scan_health,
            skill_runtime::inspect_trial_skill,
            skill_runtime::inspect_trial_skill_folder,
            skill_runtime::install_trial_skill_folder,
            skill_runtime::open_trial_skill_root,
            skill_runtime::install_trial_skill,
            skill_runtime::activate_trial_skill,
            skill_runtime::disable_trial_skill,
            skill_runtime::pin_trial_skill,
            skill_runtime::sync_enterprise_skills,
            trial::session::pair_workspace,
            trial::session::register_isolated_device,
            trial::session::open_isolated_workspace,
            trial::session::current_identity,
            trial::session::enter_offline_workspace,
            trial::session::import_revocation,
            trial::session::logout_workspace,
            skill_runtime::match_trial_skills,
            trial::jobs::sample_attachments,
            trial::jobs::trial_history,
            trial::jobs::trial_job,
            trial::jobs::trial_photos,
            trial::jobs::trial_create,
            trial::jobs::trial_revise,
            trial::jobs::trial_model,
            trial::jobs::trial_action,
            trial::jobs::trial_prepare,
            trial::jobs::trial_confirm,
            planner::schedule_state,
            planner::schedule_create,
            planner::schedule_update,
            planner::schedule_grant,
            planner::schedule_probe
        ])
        .run(context)
        .expect("荣赫企业 Agent 启动失败");
}
