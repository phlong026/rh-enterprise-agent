mod admin;
mod batch;
mod budget;
mod commands;
mod crypto;
mod deck_publish;
mod distribution;
mod deck_review;
mod deploy;
mod egress;
mod gateway;
mod grant;
mod index;
mod isolated;
mod inference;
mod migration;
mod memory;
mod minutes;
mod netcheck;
mod offline_install;
mod ooxml;
mod org;
mod paths;
mod policy;
mod preview;
mod publish;
mod progress;
mod recon;
mod recovery;
mod retrieval;
mod routing;
mod skill_guard;
mod skill_match;
mod skillpack;
mod settings;
mod signoff;
mod sheet_review;
mod sidecar;
mod scheduler;
mod skills;
mod source_isolation;
mod store;
mod table;
mod task_state;
mod upgrade;
mod weekly;

use serde::Serialize;
use tauri::Manager;

/// 工作区信息：前端设置与自检展示使用（R10 的数据来源之一）。
#[derive(Serialize)]
pub struct WorkspaceInfo {
    pub identifier: &'static str,
    pub data_root: String,
    pub subdirs: Vec<&'static str>,
}

/// 返回本产品数据根与目录布局；目录在首次调用时创建。
#[tauri::command]
fn workspace_info(app: tauri::AppHandle) -> Result<WorkspaceInfo, String> {
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
    paths::assert_isolated(&root)?;
    Ok(WorkspaceInfo {
        identifier: paths::IDENTIFIER,
        data_root: root.display().to_string(),
        subdirs: paths::SUBDIRS.to_vec(),
    })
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
    tauri::Builder::default()
        .setup(|app| {
            // 冷启动即建立独立数据根；隔离自检失败则拒绝启动（AC01B）。
            let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
            let root = paths::ensure_data_layout(&base).map_err(|e| e.to_string())?;
            paths::assert_isolated(&root)?;
            eprintln!("[workspace] 数据根: {}", root.display());
            Ok(())
        })
        .manage(commands::AppState {
            index: std::sync::Mutex::new(index::SearchIndex::new()),
            preview_cache: std::sync::Mutex::new(preview::PreviewCache::default()),
            artifacts: std::sync::Mutex::new(preview::ArtifactRegistry::default()),
        })
        .invoke_handler(tauri::generate_handler![
            workspace_info,
            commands::list_samples,
            commands::submit_task,
            commands::list_projects,
            commands::search_local,
            commands::today_board,
            commands::advance_task,
            commands::skill_center,
            commands::search_skills,
            commands::set_skill_enabled,
            commands::request_skill_activation,
            commands::confirm_skill_receipt,
            commands::preview_page,
            commands::finalize_preview,
            commands::replace_sample_file,
            commands::usage_settings,
            commands::switch_identity_mode,
            commands::set_gateway_url,
            commands::sign_out,
            commands::import_skill_pack,
            commands::sidecar_probe,
            commands::list_real_samples,
            commands::parse_real_sample,
            commands::reconcile_real_sample,
            commands::import_skill_zip,
            commands::match_skills_local,
            commands::export_office_artifact,
            commands::check_skill_immutable_dir,
            commands::verify_skill_guard,
            commands::upsert_project_doc,
            commands::revoke_project_doc,
            commands::search_project_docs,
            commands::save_memory,
            commands::delete_memory,
            commands::list_memories
        ])
        .run(tauri::generate_context!())
        .expect("荣赫企业 Agent 启动失败");
}
