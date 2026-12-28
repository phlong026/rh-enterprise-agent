//! 独立进程内使用一次性企业实例。管理员调用留在测试端，离线员工不得请求服务。
use super::*;

#[test]
#[ignore = "由 scripts/verify-managed.mjs --offline 使用临时企业服务和回环请求计数"]
fn managed_signed_offline_revocation() {
    use crate::trial::transport;
    use tauri::async_runtime::block_on;
    let (_temp, local, rt) = demo();
    let port = std::env::var("RH_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let admin = std::env::var("RH_TEST_ADMIN").unwrap();
    let command = |route: &str, data: Value| {
        transport::request(
            port,
            &format!("/v1/admin/{route}"),
            Some(&admin),
            Some(&data),
            6,
            || false,
        )
        .unwrap()
    };
    command(
        "members",
        json!({"tenant_id":"trial","subject":"qa","device_id":"offlinepc","department":"项目部","role":"工程"}),
    );
    let mut pairing = command(
        "pair",
        json!({"tenant_id":"trial","subject":"qa","device_id":"offlinepc"}),
    );
    pairing.as_object_mut().unwrap().remove("expires_at");
    pairing["port"] = json!(port);
    let online = session::pair(&local, serde_json::from_value(pairing).unwrap()).unwrap();
    let root = session::active_root(local.clone()).unwrap();
    let skill = skill_runtime::smoke_enterprise(&root, "s-weekly").unwrap();
    let make = || {
        let mut request = req("weekly");
        request.skill_id = skill.skill_id.clone();
        request.options = weekly_options();
        let mut job = create(&root, &rt, request, sample(&rt, "C")).unwrap();
        assert!(job.can_finalize, "{}", job.error);
        if workflow::pending(&job) {
            job = workflow::acknowledge(&root, &job.head.id, job.head.generation).unwrap();
        }
        job
    };
    let ticket = |job: &Job, name: &str| {
        prepare(
            &root,
            &job.head.id,
            job.head.generation,
            &job.sha256,
            root.join("artifacts").join(name),
        )
        .unwrap()
    };
    let first = make();
    let old = ticket(&first, "切换前.pptx");
    let identity = block_on(session::enter_offline_workspace(online.scope.clone())).unwrap();
    assert!(identity.offline);
    assert_ne!(online.scope, identity.scope);
    assert!(confirm(&root, &old.id).is_err());
    assert!(!root.join("artifacts/切换前.pptx").exists());
    assert!(session::choose_model(&root).is_err());
    assert!(session::query(&root, "trial-only").is_err());
    assert!(session::fetch_skill_packages(&root).is_err());
    let saved = make();
    let approved = ticket(&saved, "离线核对.pptx");
    let completed = confirm(&root, &approved.id).unwrap();
    assert_eq!(completed.head.status, "done");
    assert_eq!(completed.preview["metrics"]["actual_pct"], 74);
    assert_eq!(
        check_publication(&root, &saved.head.id).unwrap().sha256,
        saved.sha256
    );
    let pending = make();
    let revoked = ticket(&pending, "撤权后.pptx");
    let seq = command(
        "revoke",
        json!({"tenant_id":"trial","device_id":"offlinepc"}),
    )["revocation_seq"]
        .as_u64()
        .unwrap();
    let media = command("revocation-media", json!({}));
    let mut altered = media.clone();
    altered["revocation_seq"] = json!(seq + 1);
    assert!(
        block_on(session::import_revocation(
            identity.scope.clone(),
            altered.to_string()
        ))
        .is_err()
    );
    assert_eq!(session::scope(&root).unwrap(), identity.scope);
    assert_eq!(
        block_on(session::import_revocation(
            identity.scope,
            media.to_string()
        ))
        .unwrap(),
        seq
    );
    assert!(session::current_identity().unwrap().is_none());
    assert!(confirm(&root, &revoked.id).is_err());
    assert!(skill_runtime::resolve(&root, &skill.skill_id).is_err());
    assert!(!root.join("artifacts/撤权后.pptx").exists());
    assert_eq!(
        std::fs::read_dir(root.join("artifacts")).unwrap().count(),
        1
    );
    assert_eq!(session::active_root(local.clone()).unwrap(), local);
    assert_eq!(
        open(&root).unwrap().get_meta("trusted_sequence").unwrap(),
        Some(seq.to_string())
    );
    println!(
        "OFFLINE_RECEIPT signed=true switched_grant_expired=true valid_exports=1 progress=74 media_seq={seq} revoked_before_export=true"
    );
}
