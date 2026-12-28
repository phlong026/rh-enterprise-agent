//! 独立本机企业服务。两位合成员工按实际配对、签名目录和岗位工具策略试用。
use super::*;

#[test]
#[ignore = "由 scripts/verify-managed.mjs --scan 启动一次性本机企业实例"]
fn managed_inspection_outage_and_authorization() {
    let (_temp, local, rt) = demo();
    let port = std::env::var("RH_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let admin = std::env::var("RH_TEST_ADMIN").unwrap();
    let command = |route: &str, data: Value| {
        crate::trial::transport::request(
            port,
            &format!("/v1/admin/{route}"),
            Some(&admin),
            Some(&data),
            6,
            || false,
        )
        .unwrap()
    };
    for (subject, role) in [("field", "工程"), ("ledger", "财务")] {
        command(
            "members",
            json!({"tenant_id":"trial","subject":subject,"device_id":subject,"department":"合成验收","role":role}),
        );
    }
    let pair = |subject: &str, role: &str| {
        let mut info = command(
            "pair",
            json!({"tenant_id":"trial","subject":subject,"device_id":subject}),
        );
        info.as_object_mut().unwrap().remove("expires_at");
        info["port"] = json!(port);
        let session = session::pair(&local, serde_json::from_value(info).unwrap()).unwrap();
        assert_eq!(session.role, role);
        session::active_root(local.clone()).unwrap()
    };
    let field = pair("field", "工程");
    let prior = skill_runtime::smoke_enterprise(&field, "s-weekly").unwrap();
    let restored = skill_runtime::inspection_tests::exercise_managed_outage(&field, &prior);
    let mut request = req("weekly");
    request.skill_id = restored.skill_id.clone();
    request.options = weekly_options();
    let valid = create(&field, &rt, request, sample(&rt, "C")).unwrap();
    assert!(valid.can_finalize, "{}", valid.error);
    assert_eq!(valid.preview["metrics"]["actual_pct"], 74);
    session::sign_out().unwrap();

    let ledger = pair("ledger", "财务");
    assert_ne!(ledger, field);
    assert!(skill_runtime::resolve_pinned(&ledger, &restored).is_err());
    assert!(skill_runtime::resolve(&ledger, "builtin-weekly").is_err());
    assert!(skill_runtime::smoke_personal(&ledger).is_err());
    assert!(skill_runtime::smoke_enterprise(&ledger, "s-weekly").is_err());
    let finance = skill_runtime::smoke_enterprise(&ledger, "s-recon").unwrap();
    let mut recon = req("recon");
    recon.skill_id = finance.skill_id;
    let checked = create(&ledger, &rt, recon, sample(&rt, "A")).unwrap();
    assert!(checked.can_finalize, "{}", checked.error);
    assert_eq!(checked.preview["net_difference_cents"], -8000);
    session::sign_out().unwrap();

    // 保留周报技能名称和岗位，仅撤去表头检查工具。
    command(
        "role",
        json!({"role":"工程","config":{
            "allowed_models":[],"allowed_skills":["s-weekly"],"allowed_tools":["validate_office_result"],"offline_minutes":0
        }}),
    );
    assert_eq!(pair("field", "工程"), field);
    let denied = skill_runtime::resolve(&field, "builtin-weekly").unwrap_err();
    assert!(denied.contains("inspect_table_header"), "{denied}");
    assert!(
        skill_runtime::smoke_personal(&field)
            .unwrap_err()
            .contains("inspect_table_header")
    );
    assert!(skill_runtime::smoke_enterprise(&field, "s-weekly").is_err());
    assert!(skill_runtime::resolve_pinned(&field, &restored).is_err());
    assert_eq!(list(&open(&field).unwrap()).unwrap().len(), 1);
    assert!(
        std::fs::read_dir(field.join("artifacts"))
            .unwrap()
            .next()
            .is_none()
    );
    session::sign_out().unwrap();
    println!(
        "SCAN_RECOVERY joined=true service_ready=true isolated=true old_receipt_invalid=true new_receipt=true field_pct=74 ledger_diff=-8000 other_role_denied=true missing_tool_denied=true exports=0"
    );
}
