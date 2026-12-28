//! 只有独立命令行模式启用隐身 WebView 验收。使用新建的临时工作区。
//! 页面只报告固定阶段编号，最终结论由宿主从实际任务、文件和回执重新计算。
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
mod overlap;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlap_is_an_independent_exact_invocation() {
        assert!(requested(Some("--trial-ui-overlap")));
        assert!(!model_mode(Some("--trial-ui-overlap")));
        assert!(!requested(Some("--trial-ui-overlap=18638")));
        assert!(!requested(Some("--trial-ui-overlap=/tmp/other")));
    }
    #[test]
    fn real_ui_model_requires_exact_opt_in_and_two_recorded_calls() {
        assert!(requested(Some("--trial-ui-model")));
        assert!(!requested(Some("--trial-ui-model=9090")));
        assert!(!model_mode(Some("--trial-ui-smoke")));
        assert!(!model_mode(Some("--trial-smoke-model")));
        assert!(model_mode(Some("--trial-ui-model")));
        let job = jobs::Job::default();
        assert!(model_evidence(&job, "recon", true).is_err());
        assert_eq!(model_evidence(&job, "recon", false).unwrap(), Value::Null);
    }
    #[test]
    fn failed_check_records_only_public_categories_and_step_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = paths::ensure_data_layout(tmp.path()).unwrap();
        let d = failure(&root, 105);
        assert_eq!(d["stopped_at"], 105);
        assert_eq!(d["jobs"], json!([]));
        assert_eq!(
            error_category("本机工具启动失败，请检查安装包"),
            "host_start"
        );
        assert_eq!(error_category("/tmp/private 18228222"), "other");
        assert!(!d.to_string().contains(tmp.path().to_str().unwrap()));
    }
}

pub(super) fn requested(arg: Option<&str>) -> bool {
    arg == Some("--trial-ui-smoke") || model_mode(arg) || overlap::requested(arg)
}

fn model_mode(arg: Option<&str>) -> bool {
    arg == Some("--trial-ui-model")
}

pub(crate) fn enabled() -> bool {
    requested(std::env::args().nth(1).as_deref())
}

fn error_category(message: &str) -> &'static str {
    if message.is_empty() {
        return "none";
    }
    for (prefix, code) in [
        ("本机工具启动", "host_start"),
        ("本机工具未正常响应", "host_response"),
        ("本机工具未正常结束", "host_exit"),
        ("本机工具校验", "host_check"),
        ("随包办公运行时", "runtime"),
        ("任务库", "database"),
        ("文件", "file"),
        ("技能", "skill"),
        ("已停止", "cancelled"),
        ("当前", "eligibility"),
    ] {
        if message.starts_with(prefix) {
            return code;
        }
    }
    "other"
}

fn failure(root: &Path, phase: u16) -> Value {
    let diagnose =
        || -> Result<Vec<Value>, String> {
            let store = jobs::open(root)?;
            jobs::list(&store)?.iter().take(3).map(|head|{
            let j=jobs::load(&store,&head.id)?.job;
            let status=match head.status.as_str(){
                "awaiting"|"preparing"|"review"|"failed"|"done"|"publishing"=>head.status.as_str(),
                _=>"other",
            };
            Ok(json!({"state":status,"completed":j.batch.as_ref().map(|b|b.completed.len()),
                "preview":!j.preview.is_null(),"reason":error_category(&j.error)}))
        }).collect()
        };
    json!({"verified":false,"stopped_at":phase,"jobs":diagnose().ok()})
}

fn model_evidence(job: &jobs::Job, kind: &str, required: bool) -> Result<Value, String> {
    let missing = "模型规划、复核或批准字段与本次任务不符";
    if !required && job.inference.is_none() && job.planning.is_none() {
        return Ok(Value::Null);
    }
    let plan = job.planning.as_ref().ok_or(missing)?;
    let review = job.inference.as_ref().ok_or(missing)?;
    if !required
        || plan.kind != kind
        || review.status != "settled"
        || review.route != "local"
        || review.output.trim().is_empty()
        || review.revision != job.head.revision
        || review.cost_cents != Some(0)
        || review.model != "default_model"
        || review.fields != model::summary(kind, &job.preview)?
        || Some(&review.fields) != job.approved_fields.as_ref()
    {
        return Err(missing.into());
    }
    Ok(
        json!({"planning":plan,"review":{"route":"local","fields":review.fields,"tokens":review.tokens,
         "request_id":review.request_id,"status":review.status}}),
    )
}

pub(super) fn proof(root: &Path) -> Result<Value, String> {
    let with_model = model_mode(std::env::args().nth(1).as_deref());
    let store = jobs::open(root)?;
    let rows = jobs::list(&store)?;
    let bad = "界面验收未产生三种完整成果";
    if rows.len() != 3 {
        return Err(bad.into());
    }
    let mut kinds = BTreeSet::new();
    let mut results = Vec::new();
    for row in rows {
        if row.status != "done" || row.revision != 1 {
            return Err(bad.into());
        }
        let job = jobs::check_publication(root, &row.id)?;
        let skill = job.skill.as_ref().ok_or(bad)?;
        let model = model_evidence(&job, &skill.kind, with_model)?;
        let batch = job.batch.ok_or(bad)?;
        let receipt = job.receipt.ok_or(bad)?;
        let expected = match skill.kind.as_str() {
            "recon" if job.preview["net_difference_cents"] == -8000 => 7,
            "weekly"
                if job.preview["metrics"]["actual_pct"] == 74
                    && job.preview["pages"][4]["title"] == "现场复核" =>
            {
                8
            }
            "minutes"
                if job.preview["actions"]
                    .as_array()
                    .is_some_and(|v| v.len() == 2) =>
            {
                5
            }
            _ => return Err(bad.into()),
        };
        if !skill.skill_id.starts_with("personal-")
            || !batch.confirmed
            || batch.completed.len() != expected
            || batch.checklist.len() != 2
            || !kinds.insert(skill.kind.clone())
            || receipt.receipt_id.is_empty()
            || Path::new(&receipt.target).parent() != Some(root.join("artifacts").as_path())
        {
            return Err(bad.into());
        }
        results.push(json!({"kind":skill.kind,"format":job.extension,"workflow_steps":expected,"model":model,
            "checklist":2,"receipt":receipt.receipt_id,"sha256":job.sha256,"version":skill.version}));
    }
    Ok(
        json!({"verified":true,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "source":"packaged_webview","model_calls":results.iter().filter(|v|!v["model"].is_null()).count()*2,"artifacts":results}),
    )
}

#[tauri::command]
pub async fn trial_ui_check(app: tauri::AppHandle, phase: u16) -> Result<bool, String> {
    if !enabled() {
        return Ok(false);
    }
    if phase == 0 {
        return Ok(true);
    }
    if phase == 5 {
        return Ok(model_mode(std::env::args().nth(1).as_deref()));
    }
    let paired = overlap::requested(std::env::args().nth(1).as_deref());
    if phase == 7 {
        return Ok(paired);
    }
    if paired && (1450..=1452).contains(&phase) {
        return blocking(move || {
            let root = local_root(&app)?;
            overlap::checkpoint(&root, &runtime::Runtime::from_app(&app)?, phase)?;
            Ok(true)
        })
        .await;
    }
    if (1100..=1410).contains(&phase) {
        eprintln!("UI check step {}", phase - 1000);
        return Ok(true);
    }
    let exit_handle = app.clone();
    let result = blocking(move || {
        let root = local_root(&app)?;
        let report = if paired && phase == 1 {
            overlap::proof(&root, &runtime::Runtime::from_app(&app)?)?
        } else if phase == 1 {
            proof(&root)?
        } else {
            failure(&root, phase)
        };
        let bytes = serde_json::to_vec_pretty(&report).map_err(|_| "界面验收报告未生成")?;
        let dest = root.parent().ok_or("验收目录无效")?.join("ui-report.json");
        crate::publish::write_new_verified(&dest, &bytes)?;
        println!("{}", dest.display());
        Ok(phase == 1)
    })
    .await;
    if result.is_err() {
        eprintln!("UI receipt verification failed at step {phase}");
    }
    exit_handle.exit(if result == Ok(true) { 0 } else { 3 });
    result
}
