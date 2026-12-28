//! 只在显式指定的安装联验参数下运行，只处理固定合成身份和应用内置原件。
use super::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_model_check_requires_one_settled_review_matching_its_ledger() {
        assert_eq!(
            stage("--trial-managed-model-check").unwrap(),
            Step::ManagedModel
        );
        assert!(stage("--trial-managed-model-check=18638").is_err());
        let i = Inference {
            request_id: format!("review-{}", "a".repeat(64)),
            route: "enterprise".into(),
            model: "intranet-qwen".into(),
            status: "settled".into(),
            fields: json!({"actual_pct":74,"plan_pct":79}),
            output: "核对本期进度，落后计划 5 个百分点。".into(),
            error: String::new(),
            tokens: Some(127),
            cost_cents: Some(100),
            revision: 1,
        };
        let record = json!({"model":"intranet-qwen","request_id":i.request_id,"usage":{"total_tokens":127},
            "status":"settled","cost_cents":100,"price_version":"trial-flat-v1"});
        let proof = check_review(&i, &record).unwrap();
        assert_eq!(proof["trial_units"], 100);
        assert_eq!(proof["actual_pct"], 74);
        assert!(!proof.to_string().contains(&i.request_id));
        assert!(!proof.to_string().contains(&i.output));
        for key in [
            "status",
            "request_id",
            "cost_cents",
            "price_version",
            "model",
            "usage",
        ] {
            let mut wrong = record.clone();
            wrong[key] = Value::Null;
            assert!(check_review(&i, &wrong).is_err(), "{key}");
        }
        for field in ["status", "output", "tokens", "fields", "route"] {
            let mut bad = serde_json::to_value(&i).unwrap();
            bad[field] = match field {
                "tokens" => json!(0),
                "fields" => json!({"actual_pct":75,"plan_pct":79}),
                _ => json!(""),
            };
            assert!(check_review(&serde_json::from_value(bad).unwrap(), &record).is_err());
        }
    }

    #[test]
    fn only_known_steps_and_numeric_registration_pids() {
        assert!(!requested("--trial-smoke"));
        assert!(requested("--trial-managed-check"));
        assert!(requested("--trial-isolated-open=17"));
        assert_eq!(
            stage("--trial-isolated-revoke=31").unwrap(),
            Step::Revoke(31)
        );
        assert_eq!(stage("--trial-isolated-open=123").unwrap(), Step::Open(123));
        assert_eq!(stage("--trial-isolated-register").unwrap(), Step::Register);
        for flag in [
            "--trial-isolated-open=0",
            "--trial-isolated-open=+3",
            "--trial-isolated-open=001",
            "--trial-isolated-open=../../etc",
            "--trial-isolated-revoke=4294967296",
            "--trial-managed-check=7",
            "--trial-isolated-open=４",
            "--trial-isolated-revoke",
        ] {
            assert!(stage(flag).is_err(), "{flag}");
        }
    }

    #[test]
    fn test_pair_is_confined_to_synthetic_identity_and_an_ephemeral_service() {
        let input = json!({"tenant_id":"trial-qa","subject":"member-qa","device_id":"desk-01",
          "pairing_code":format!("pair-{}","1".repeat(64)),"public_key_hex":"2".repeat(64),"port":32121});
        assert!(read_pair(&input.to_string()).is_ok());
        for field in ["subject", "device_id", "tenant_id"] {
            let mut changed = input.clone();
            changed[field] = json!("other");
            assert!(read_pair(&changed.to_string()).is_err());
        }
        let mut changed = input;
        changed["port"] = json!(80);
        assert!(read_pair(&changed.to_string()).is_err());
    }

    #[test]
    fn handoff_only_accepts_a_small_regular_file_and_never_replaces_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        put(dir.path(), "report.json", &json!({"ok":true})).unwrap();
        assert!(put(dir.path(), "report.json", &json!({"ok":false})).is_err());
        assert_eq!(read(&path, 100).unwrap(), r#"{"ok":true}"#);
        assert!(read(&path, 3).is_err());
        assert!(read(dir.path(), 100).is_err());
        #[cfg(unix)]
        {
            let alias = dir.path().join("alias.json");
            std::os::unix::fs::symlink(path, &alias).unwrap();
            assert!(read(&alias, 100).is_err());
        }
    }
}

use std::{
    fs,
    time::{Duration, Instant},
};

const BAD: &str = "企业安装联验未通过，请核对本次合成输入和签发时间";
const RECON: &str = "qa-isolated-recon";
const FIRM: &str = "trial-qa";
const EMPLOYEE: &str = "offline-qa";
const DEVICE: &str = "desk-02";

#[derive(Debug, PartialEq)]
enum Step {
    Managed,
    ManagedModel,
    Register,
    Open(u32),
    Revoke(u32),
}

pub(in crate::trial) fn requested(arg: &str) -> bool {
    arg.starts_with("--trial-managed-") || arg.starts_with("--trial-isolated-")
}

fn stage(arg: &str) -> Result<Step, String> {
    let number = |suffix: &str| restart::pid(&format!("--trial-recheck={suffix}"));
    match arg {
        "--trial-managed-check" => Ok(Step::Managed),
        "--trial-managed-model-check" => Ok(Step::ManagedModel),
        "--trial-isolated-register" => Ok(Step::Register),
        _ if arg.starts_with("--trial-isolated-open=") => Ok(Step::Open(number(
            arg.strip_prefix("--trial-isolated-open=").ok_or(BAD)?,
        )?)),
        _ if arg.starts_with("--trial-isolated-revoke=") => Ok(Step::Revoke(number(
            arg.strip_prefix("--trial-isolated-revoke=").ok_or(BAD)?,
        )?)),
        _ => Err(BAD.into()),
    }
}

fn read(path: &Path, limit: u64) -> Result<String, String> {
    String::from_utf8(files::read_limited(path, limit)?).map_err(|_| BAD.into())
}

fn put(folder: &Path, name: &str, value: &impl Serialize) -> Result<(), String> {
    crate::publish::write_new_verified(
        &folder.join(name),
        &serde_json::to_vec(value).map_err(|_| BAD)?,
    )
}

fn read_pair(text: &str) -> Result<session::Pairing, String> {
    if text.len() > 2048 {
        return Err(BAD.into());
    }
    let v: Value = serde_json::from_str(text).map_err(|_| BAD)?;
    if v["tenant_id"] != FIRM
        || v["subject"] != "member-qa"
        || v["device_id"] != "desk-01"
        || v["port"]
            .as_u64()
            .is_none_or(|p| !(1024..=65535).contains(&p))
        || !v["pairing_code"]
            .as_str()
            .is_some_and(|s| s.starts_with("pair-") && s.len() == 69)
    {
        return Err(BAD.into());
    }
    serde_json::from_value(v).map_err(|_| BAD.into())
}

fn draft(root: &Path, rt: &Runtime, skill: &ResolvedSkill, id: &str) -> Result<Job, String> {
    let (sample, options) = match skill.kind.as_str() {
        "weekly" => (
            "C",
            OfficeOptions {
                project: "云栖庭院".into(),
                period: "2026 年第 52 周".into(),
                previous_pct: Some(60),
                planned_pct: Some(79),
                next_week: "完成庭院铺装并核对工程量".into(),
                ..Default::default()
            },
        ),
        "recon" => ("A", OfficeOptions::default()),
        _ => return Err(BAD.into()),
    };
    let sources = rt
        .sample_files(sample)?
        .into_iter()
        .map(Source::open)
        .collect::<Result<Vec<_>, _>>()?;
    let req = NewJob {
        id: id.into(),
        title: "企业安装联验".into(),
        skill_id: skill.skill_id.clone(),
        skill_pin: Some(skill.activation_id.clone()),
        skill_digest: Some(skill.digest.clone()),
        preference: None,
        files: vec![],
        options,
        model_port: None,
    };
    let mut job = create(root, rt, req, sources)?;
    if !job.can_finalize
        || job.skill.as_ref() != Some(skill)
        || job.planning.is_some()
        || job.inference.is_some()
        || (sample == "A" && job.preview["net_difference_cents"] != -8000)
        || (sample == "C"
            && (job.preview["metrics"]["actual_pct"] != 74
                || job.preview["metrics"]["vs_planned_pp"] != -5))
    {
        return Err(BAD.into());
    }
    if workflow::pending(&job) {
        job = workflow::acknowledge(root, id, job.head.generation)?;
    }
    Ok(job)
}

fn publish(root: &Path, folder: &Path, job: &Job, name: &str) -> Result<Job, String> {
    let ticket = prepare(
        root,
        &job.head.id,
        job.head.generation,
        &job.sha256,
        folder.join(name),
    )?;
    let saved = confirm(root, &ticket.id)?;
    if saved.head.status != "done" || saved.sha256 != job.sha256 {
        return Err(BAD.into());
    }
    check_publication(root, &job.head.id)
}

fn check_review(i: &Inference, record: &Value) -> Result<Value, String> {
    if i.status != "settled"
        || i.route != "enterprise"
        || i.model != "intranet-qwen"
        || !i.error.is_empty()
        || i.output.trim().is_empty()
        || i.cost_cents != Some(100)
        || i.tokens.unwrap_or(0) == 0
        || i.fields != json!({"actual_pct":74,"plan_pct":79})
        || record["request_id"] != i.request_id
        || record["price_version"] != "trial-flat-v1"
        || record["cost_cents"] != 100
        || record["usage"]["total_tokens"].as_u64() != i.tokens
        || record["model"] != i.model
        || record["status"] != i.status
    {
        return Err(BAD.into());
    }
    Ok(
        json!({"status":i.status, "route":i.route,"model":i.model,"tokens":i.tokens,
        "trial_units":i.cost_cents,"actual_pct":i.fields["actual_pct"],"plan_pct":i.fields["plan_pct"],
        "request_fingerprint":&sha256_hex(i.request_id.as_bytes())[..16]}),
    )
}

fn summary(job: &Job, online: bool, model: Option<Value>) -> Result<Value, String> {
    let skill = job.skill.as_ref().ok_or(BAD)?;
    let p = job.receipt.as_ref().ok_or(BAD)?;
    if p.sha256 != job.sha256
        || p.skill_digest != skill.digest
        || job.head.status != "done"
        || job.inference.is_some() != model.is_some()
    {
        return Err(BAD.into());
    }
    let mut result = json!({"verified":true,"flow":if online{"online"}else{"isolated"},
        "skill_id":skill.skill_id,"version":skill.version,"sha256":job.sha256,"receipt":p.receipt_id,
        "cross_role_blocked":true,"model_requests":0});
    result[if online {
        "revoked_blocked"
    } else {
        "model_blocked"
    }] = json!(true);
    if let Some(detail) = model {
        let stored = job.inference.as_ref().ok_or(BAD)?;
        if !online
            || detail["request_fingerprint"] != sha256_hex(stored.request_id.as_bytes())[..16]
            || detail["tokens"] != json!(stored.tokens)
        {
            return Err(BAD.into());
        }
        result["model_requests"] = json!(1);
        result["model_review"] = detail;
    }
    Ok(result)
}

fn online(folder: &Path, local: PathBuf, rt: &Runtime, use_model: bool) -> Result<(), String> {
    eprintln!("RH_QA_STAGE=pair");
    let pair = read_pair(&std::env::var("RH_TRIAL_PAIR").map_err(|_| BAD)?)?;
    let identity = session::pair(&local, pair)?;
    let root = session::active_root(local.clone())?;
    eprintln!("RH_QA_STAGE=sync");
    let skill = skill_runtime::smoke_enterprise(&root, "s-weekly")?;
    if identity.role != "工程"
        || identity.offline
        || skill_runtime::resolve(&root, "builtin-recon").is_ok()
        || skill_runtime::resolve(&root, "s-recon").is_ok()
    {
        return Err(BAD.into());
    }
    eprintln!("RH_QA_STAGE=weekly");
    let mut first = draft(&root, rt, &skill, "qa-online-approved")?;
    let review = if use_model {
        let initial = first.sha256.clone();
        first = review_model(&root, &first.head.id, first.head.generation, &initial, None)?;
        let reviewed = first.inference.as_ref().ok_or(BAD)?;
        let ledger = session::query(&root, &reviewed.request_id)?;
        let mut proof = check_review(reviewed, &ledger)?;
        if first.sha256 != initial
            || reviewed.revision != first.head.revision
            || review_model(&root, &first.head.id, first.head.generation, &initial, None).is_ok()
        {
            return Err(BAD.into());
        }
        proof["duplicate_blocked"] = json!(true);
        Some(proof)
    } else {
        None
    };
    eprintln!("RH_QA_STAGE=publish");
    let proof = publish(&root, folder, &first, "weekly.pptx")?;
    eprintln!("RH_QA_STAGE=second");
    let pending = draft(&root, rt, &skill, "qa-online-blocked")?;
    let blocked = folder.join("blocked.pptx");
    let ticket = prepare(
        &root,
        &pending.head.id,
        pending.head.generation,
        &pending.sha256,
        blocked.clone(),
    )?;
    put(folder, "ready.json", &json!({"ready":true}))?;
    eprintln!("RH_QA_STAGE=ready");
    let start = Instant::now();
    let signal = folder.join("revoked.json");
    while !signal.try_exists().map_err(|_| BAD)? {
        if start.elapsed() >= Duration::from_secs(35) {
            return Err(BAD.into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let signal: Value = serde_json::from_str(&read(&signal, 128)?).map_err(|_| BAD)?;
    if signal != json!({"revoked":true})
        || confirm(&root, &ticket.id).is_ok()
        || blocked.try_exists().map_err(|_| BAD)?
        || session::active_root(local).is_ok()
    {
        return Err(BAD.into());
    }
    put(folder, "report.json", &summary(&proof, true, review)?)
}

fn isolated(
    folder: &Path,
    local: PathBuf,
    rt: &Runtime,
    key: &str,
    revoke: bool,
) -> Result<(), String> {
    let registration: Value =
        serde_json::from_str(&read(&folder.join("registration.json"), 4096)?).map_err(|_| BAD)?;
    if registration["tenant_id"] != FIRM
        || registration["subject"] != EMPLOYEE
        || registration["device_id"] != DEVICE
    {
        return Err(BAD.into());
    }
    let data = read(&folder.join("kit.json"), 96 * 1024)?;
    let identity = session::kit::enter(&local, key, &data)?;
    if !identity.offline
        || identity.role != "财务"
        || identity.subject != EMPLOYEE
        || identity.device_id != DEVICE
        || identity.tenant_id != FIRM
        || identity
            .isolated
            .as_ref()
            .is_none_or(|p| p.len() != 1 || !p.contains_key("s-recon"))
    {
        return Err(BAD.into());
    }
    let root = session::active_root(local.clone())?;
    if !revoke {
        let skill = skill_runtime::smoke_authorized(&root, "s-recon")?;
        if skill_runtime::resolve(&root, "builtin-recon").is_ok()
            || skill_runtime::resolve(&root, "s-weekly").is_ok()
        {
            return Err(BAD.into());
        }
        let job = draft(&root, rt, &skill, RECON)?;
        for port in [None, Some(18638)] {
            if review_model(&root, RECON, job.head.generation, &job.sha256, port).is_ok() {
                return Err(BAD.into());
            }
        }
        let result = publish(&root, folder, &job, "recon.xlsx")?;
        return put(folder, "report.json", &summary(&result, false, None)?);
    }
    let report: Value =
        serde_json::from_str(&read(&folder.join("report.json"), 4096)?).map_err(|_| BAD)?;
    let prior = load(&open(&root)?, RECON)?.job;
    if prior.head.status != "done"
        || prior
            .receipt
            .as_ref()
            .is_none_or(|p| Path::new(&p.target) != folder.join("recon.xlsx"))
        || summary(&check_publication(&root, RECON)?, false, None)? != report
    {
        return Err(BAD.into());
    }
    let skill = skill_runtime::resolve_pinned(&root, prior.skill.as_ref().ok_or(BAD)?)?;
    let pending = draft(&root, rt, &skill, "qa-isolated-blocked")?;
    let blocked = folder.join("blocked.xlsx");
    let ticket = prepare(
        &root,
        &pending.head.id,
        pending.head.generation,
        &pending.sha256,
        blocked.clone(),
    )?;
    let revoke = read(&folder.join("revocation.json"), 2048)?;
    session::apply_media(&identity.scope, &revoke)?;
    if confirm(&root, &ticket.id).is_ok()
        || blocked.try_exists().map_err(|_| BAD)?
        || session::kit::enter(&local, key, &data).is_ok()
        || session::current_identity()?.is_some()
    {
        return Err(BAD.into());
    }
    files::verified_output(&folder.join("recon.xlsx"), &prior.sha256)?;
    put(
        folder,
        "recheck.json",
        &json!({"verified":true,"unchanged":true,"revoked_blocked":true,"replay_blocked":true}),
    )
}

pub(in crate::trial) fn run_check(arg: &str, rt: &Runtime) -> Result<(), String> {
    let step = stage(arg)?;
    let pid = std::process::id();
    let (prefix, number, new) = match step {
        Step::Managed | Step::ManagedModel => ("Managed", pid, true),
        Step::Register => ("Isolated", pid, true),
        Step::Open(n) | Step::Revoke(n) => ("Isolated", n, false),
    };
    let folder = std::env::temp_dir().join(format!("Ronghe-{prefix}-Check-{number}"));
    let local = if new {
        fs::create_dir(&folder).map_err(|_| BAD)?;
        crate::paths::ensure_data_layout(&folder).map_err(|_| BAD)?
    } else {
        restart::ordinary(&folder, true)?;
        let root = crate::paths::data_root(&folder);
        restart::ordinary(&root, true)?;
        restart::ordinary(&root.join("managed"), true)?;
        root
    };
    if step == Step::Managed || step == Step::ManagedModel {
        return online(&folder, local, rt, step == Step::ManagedModel);
    }
    let key = std::env::var("RH_TRIAL_PUBLIC_KEY").map_err(|_| BAD)?;
    if step == Step::Register {
        let info = session::kit::register(&local, FIRM, EMPLOYEE, DEVICE, &key)?;
        return put(&folder, "registration.json", &info);
    }
    isolated(&folder, local, rt, &key, matches!(step, Step::Revoke(_)))
}
