//! 使用第二个合成账号和真实签名策略，覆盖项目同名、分权和撤权。
use super::*;
use crate::library::{MemoryInput, Workspace};
use std::fs;

#[test]
#[ignore = "由 scripts/verify-managed-library.mjs 启动隔离的企业试用实例"]
fn managed_library_and_preference_roundtrip() {
    let (_temp, local, rt) = demo();
    let port = std::env::var("RH_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let admin = std::env::var("RH_TEST_ADMIN").unwrap();
    let post = |endpoint: &str, body: Value| {
        crate::trial::transport::request(
            port,
            &format!("/v1/admin/{endpoint}"),
            Some(&admin),
            Some(&body),
            6,
            || false,
        )
        .unwrap()
    };
    for subject in ["team-a", "team-b"] {
        post(
            "members",
            json!({"tenant_id":"trial","subject":subject,"device_id":subject,
            "role":"工程","department":"合成验收"}),
        );
    }
    let configure = |extra: &[&str]| {
        let mut tools = vec!["inspect_table_header", "validate_office_result"];
        tools.extend_from_slice(extra);
        post(
            "role",
            json!({"role":"工程","config":{"allowed_tools":tools,"allowed_models":[],
            "allowed_skills":["s-minutes","s-weekly"],"offline_minutes":0}}),
        );
    };
    let pair = |subject: &str| {
        let mut info = post(
            "pair",
            json!({"tenant_id":"trial","subject":subject,"device_id":subject}),
        );
        info.as_object_mut().unwrap().remove("expires_at");
        info["port"] = json!(port);
        let identity = session::pair(&local, serde_json::from_value(info).unwrap()).unwrap();
        (session::active_root(local.clone()).unwrap(), identity.scope)
    };
    let memory = |scope: &str, key: &str, value: &str| -> MemoryInput {
        serde_json::from_value(json!({"scope":scope,"key":key,"value":value,"days":7})).unwrap()
    };
    let format = memory("project", "format", "docx");
    let note = memory("personal", "note", "RH_PRIVATE_NOTE");
    let path = local.join("合成资料.txt");
    fs::write(&path, "单独使用\nRH_PRIVATE_SOURCE").unwrap();
    let project = "同名项目";

    let (root, old) = pair("team-a");
    let denied = Workspace::bind(&root, &old, project).unwrap();
    assert!(denied.save(&format).is_err());
    assert!(denied.index(&path).is_err());
    let nothing = json!(denied.list("", None).unwrap());
    assert_eq!(
        nothing["access"],
        json!({"library":false,"memory":false,"formats":[]})
    );
    session::sign_out().unwrap();

    let both = ["project_library", "project_memory"];
    configure(&both);
    let (a, first) = pair("team-a");
    assert_eq!(root, a);
    assert!(Workspace::bind(&a, &old, project).is_err());
    let full = Workspace::bind(&a, &first, project).unwrap();
    full.index(&path).unwrap();
    full.save(&note).unwrap();
    assert!(full.save(&memory("project", "format", "xlsx")).is_err());
    let saved = json!(full.save(&format).unwrap());
    let pref = saved["memories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == "format")
        .unwrap();
    let revision = pref["revision"].as_str().unwrap();
    let id = pref["memory_id"].as_str().unwrap();
    assert!(
        full.list("", Some(revision)).is_err(),
        "企业技能未同步前不可回退到内置版本"
    );
    let actual = skill_runtime::smoke_enterprise(&a, "s-minutes").unwrap();
    let from_pref = json!(full.list("", Some(revision)).unwrap());
    assert_eq!(from_pref["applied_skill"], "s-minutes");
    let mut request = req("minutes");
    request.skill_id = from_pref["applied_skill"].as_str().unwrap().into();
    request.skill_pin = Some(actual.activation_id.clone());
    request.skill_digest = Some(actual.digest.clone());
    request.preference = Some(FormatChoice {
        project: project.into(),
        revision: revision.into(),
    });
    request.options.project = project.into();
    let mut later = request.clone();
    later.id = random_token("task").unwrap();
    let job = create(&a, &rt, request, sample(&rt, "D")).unwrap();
    assert!(job.can_finalize, "{}", job.error);
    assert_eq!(
        job.skill.as_ref().unwrap().activation_id,
        actual.activation_id
    );
    assert_eq!(job.preview["actions"].as_array().unwrap().len(), 2);
    assert!(job.receipt.is_none() && !json!(job).to_string().contains("RH_PRIVATE"));
    let other = Workspace::bind(&a, &first, "另一个项目").unwrap();
    let separate = json!(other.list("RH_PRIVATE_SOURCE", Some(revision)).unwrap());
    assert!(separate["applied_skill"].is_null() && separate["hits"] == json!([]));
    assert_eq!(separate["memories"].as_array().unwrap().len(), 1);

    session::sign_out().unwrap();
    // 资料和偏好尚未删除。个人区以及有同等岗位权限的另一人都不能读取。
    let personal = Workspace::bind(&local, "local", project).unwrap();
    let separate = json!(personal.list("RH_PRIVATE_SOURCE", Some(revision)).unwrap());
    assert_eq!(separate["memories"], json!([]));
    assert_eq!(separate["sources"], json!([]));
    assert_eq!(separate["hits"], json!([]));
    assert!(separate["applied_skill"].is_null());
    let (b, peer) = pair("team-b");
    assert_ne!(a, b);
    assert!(Workspace::bind(&b, &first, project).is_err());
    let second = Workspace::bind(&b, &peer, project).unwrap();
    let empty = json!(second.list("RH_PRIVATE_SOURCE", Some(revision)).unwrap());
    assert_eq!(empty["access"]["library"], true);
    assert_eq!(empty["access"]["memory"], true);
    assert!(empty["hits"] == json!([]) && empty["applied_skill"].is_null());
    assert!(empty["memories"] == json!([]) && empty["sources"] == json!([]));
    assert!(second.forget(id, revision).is_err());
    second
        .save(&memory("personal", "note", "另一位员工"))
        .unwrap();
    session::sign_out().unwrap();

    let (a1, scope1) = pair("team-a");
    assert_eq!(a1, a);
    assert!(full.forget(id, revision).is_err());
    let current = Workspace::bind(&a1, &scope1, project).unwrap();
    let resumed = json!(current.list("RH_PRIVATE_SOURCE", None).unwrap());
    assert_eq!(resumed["hits"].as_array().unwrap().len(), 1);
    assert!(resumed["memories"].to_string().contains("RH_PRIVATE_NOTE"));
    assert!(!resumed["memories"].to_string().contains("另一位员工"));
    configure(&["project_memory"]);
    assert!(current.list("RH_PRIVATE_SOURCE", None).is_err());
    assert!(current.index(&path).is_err());
    assert!(current.forget(id, revision).is_err());
    session::sign_out().unwrap();

    let (a2, scope2) = pair("team-a");
    assert_eq!(a, a2);
    let memory_only = Workspace::bind(&a2, &scope2, project).unwrap();
    assert!(full.save(&memory("project", "note", "expired")).is_err());
    assert!(memory_only.index(&path).is_err());
    assert!(memory_only.list("RH_PRIVATE_SOURCE", None).is_err());
    // 暂时移开原件，证明只读偏好不会越权读取或清除该项目的索引。
    let backup = local.join("暂移.txt");
    fs::rename(&path, &backup).unwrap();
    let values = json!(memory_only.list("", None).unwrap());
    assert_eq!(values["memories"].as_array().unwrap().len(), 2);
    assert_eq!(values["sources"], json!([]));
    fs::rename(&backup, &path).unwrap();
    session::sign_out().unwrap();

    configure(&["project_library"]);
    let (a3, scope3) = pair("team-a");
    let docs = Workspace::bind(&a3, &scope3, project).unwrap();
    let found = json!(docs.list("RH_PRIVATE_SOURCE", None).unwrap());
    assert_eq!(found["hits"].as_array().unwrap().len(), 1);
    assert!(
        found["hits"][0]["citation"]
            .as_str()
            .unwrap()
            .ends_with("#L2")
    );
    assert_eq!(found["memories"], json!([]));
    assert!(docs.list("", Some(revision)).is_err() && docs.forget(id, revision).is_err());
    assert!(docs.save(&format).is_err());
    assert!(create(&a3, &rt, later.clone(), sample(&rt, "D")).is_err());
    session::sign_out().unwrap();

    configure(&both);
    let (a4, scope4) = pair("team-a");
    let restored = Workspace::bind(&a4, &scope4, project).unwrap();
    restored.forget(id, revision).unwrap();
    assert!(json!(restored.list("", Some(revision)).unwrap())["applied_skill"].is_null());
    assert!(create(&a4, &rt, later, sample(&rt, "D")).is_err());
    let hit = &found["hits"][0];
    let cleaned = json!(
        restored
            .remove(
                hit["doc_id"].as_str().unwrap(),
                hit["version"].as_str().unwrap()
            )
            .unwrap()
    );
    assert!(
        cleaned["sources"] == json!([])
            && fs::read_to_string(&path)
                .unwrap()
                .contains("RH_PRIVATE_SOURCE")
    );
    session::sign_out().unwrap();
    assert!(Workspace::bind(&local, &scope4, project).is_err());
    let personal = Workspace::bind(&local, "local", project).unwrap();
    let local_only = json!(personal.list("", None).unwrap());
    assert_eq!(local_only["memories"], json!([]));
    assert_eq!(local_only["sources"], json!([]));
    println!(
        "LIBRARY_ROUNDTRIP workspaces=3 identity_isolated=true scoped_grants=4 stale_writes=0 source_unchanged=true skill=s-minutes actions=2 exports=0"
    );
}
