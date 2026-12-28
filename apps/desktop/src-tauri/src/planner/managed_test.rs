//! 挂在 trial::session 下，仅在显式启动一次性企业服务时运行。
use super::*;
use crate::planner::{Action, in_session, wake};
use rusqlite::Connection;

fn grant(tool: &str, enabled: bool) -> Action {
    Action::Grant {
        tool: tool.into(),
        enabled,
    }
}

fn probe(tool: &str) -> Action {
    Action::Probe { tool: tool.into() }
}

fn create(tool: &str) -> Action {
    Action::Create {
        tool: tool.into(),
        slot: "15:45".into(),
    }
}

fn schedule_db(root: &Path) -> Connection {
    let path = std::fs::read_dir(root.join("db"))
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().starts_with("planner-"))
        .unwrap()
        .path();
    Connection::open(path).unwrap()
}

#[test]
#[ignore = "须由 scripts/verify-managed-schedule.mjs 提供本机隔离服务"]
fn managed_schedule_two_accounts_and_revocation() {
    const TASKS: &str = "task_status";
    const DRAFTS: &str = "recent_drafts";
    let dir = tempfile::tempdir().unwrap();
    let local = crate::paths::ensure_data_layout(dir.path()).unwrap();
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
    let set_role = |role: &str, tools: &[&str]| {
        command(
            "role",
            json!({"role":role,"config":{"allowed_models":[],"allowed_skills":[],
          "allowed_tools":tools,"offline_minutes":15}}),
        );
    };
    let connect = |user: &str| {
        let mut info = command(
            "pair",
            json!({"tenant_id":"trial","subject":user,"device_id":user}),
        );
        info.as_object_mut().unwrap().remove("expires_at");
        info["port"] = json!(port);
        let identity = pair(&local, serde_json::from_value(info).unwrap()).unwrap();
        let (root, target) = planner_target().unwrap().unwrap();
        assert_eq!(target.scope, identity.scope);
        (root, identity.scope)
    };
    let run = |scope: &str, action| in_session(&local, scope, action);
    for (subject, role) in [("field", "工程"), ("finance", "财务")] {
        command(
            "members",
            json!({"tenant_id":"trial","subject":subject,"device_id":subject,"department":"合成验收","role":role}),
        );
    }
    run("local", grant(TASKS, true)).unwrap();
    let (field, first) = connect("field");
    let initial = run(&first, Action::Tick).unwrap();
    assert_eq!(initial["available"], json!([]));
    assert_eq!(initial["grants"], json!([]));
    assert!(run("local", probe(TASKS)).is_err());
    assert!(run(&first, grant(TASKS, true)).is_err());
    assert!(!wake(&local, None).unwrap());
    sign_out().unwrap();
    set_role("工程", &[TASKS]);
    set_role("财务", &[DRAFTS]);
    let (same, field_scope) = connect("field");
    assert_eq!(field, same);
    assert!(run(&first, Action::Tick).is_err());
    let store = Store::open(&field.join("db"), "local", "default").unwrap();
    store
        .create_task("one", "不应出现在回执或调用中的内容")
        .unwrap();
    let available = run(&field_scope, Action::Tick).unwrap();
    assert_eq!(available["available"], json!([TASKS]));
    assert_eq!(available["grants"], json!([]));
    assert!(run(&field_scope, grant(DRAFTS, true)).is_err());
    assert!(run(&field_scope, probe(DRAFTS)).is_err());
    assert!(run(&field_scope, create(TASKS)).is_err());
    run(&field_scope, grant(TASKS, true)).unwrap();
    let checked = run(&field_scope, probe(TASKS)).unwrap();
    assert!(
        checked["history"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("共 1 项")
    );
    assert!(!checked.to_string().contains("不应出现"));
    run(&field_scope, create(TASKS)).unwrap();
    let instant = (now() / 1000) as i64;
    assert!(!wake(&local, Some(instant - 120)).unwrap());
    let db = schedule_db(&field);
    let due = || {
        db.execute(
            "UPDATE jobs SET next=strftime('%Y-%m-%d %H:%M',?1,'unixepoch','localtime'),
            slot=strftime('%H:%M',?1,'unixepoch','localtime')",
            [instant],
        )
        .unwrap();
    };
    due();
    assert!(wake(&local, Some(instant)).unwrap());
    assert!(!wake(&local, Some(instant)).unwrap());
    let fired = run(&field_scope, Action::Tick).unwrap();
    assert_eq!(fired["history"].as_array().unwrap().len(), 2);
    assert_eq!(fired["history"][0]["source"], "timer");
    assert_eq!(fired["history"][0]["state"], "done");
    let id = fired["jobs"][0]["id"].as_i64().unwrap();
    let change = |verb: &str| Action::Update {
        id,
        action: verb.into(),
    };
    run(&field_scope, change("pause")).unwrap();
    run(&field_scope, change("resume")).unwrap();
    run(&field_scope, grant(TASKS, false)).unwrap();
    assert_eq!(
        run(&field_scope, probe(TASKS)).unwrap()["history"][0]["state"],
        "denied"
    );
    run(&field_scope, grant(TASKS, true)).unwrap();
    due();
    // 撤掉一个工具且保留另一个工具，验证按工具过滤历史、授权、待运行计划和更新操作。
    set_role("工程", &[DRAFTS]);
    assert!(wake(&local, Some(instant)).is_err());
    assert!(run(&field_scope, Action::Tick).is_err());
    assert!(run(&field_scope, probe(TASKS)).is_err());
    assert!(run(&field_scope, change("delete")).is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM history", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    sign_out().unwrap();
    let (_, revoked) = connect("field");
    let blocked = run(&revoked, Action::Tick).unwrap();
    assert_eq!(blocked["available"], json!([DRAFTS]));
    assert_eq!(blocked["grants"], json!([]));
    assert_eq!(blocked["history"], json!([]));
    assert_eq!(blocked["jobs"], json!([]));
    assert!(run(&revoked, change("delete")).is_err());
    assert!(run(&revoked, grant(TASKS, true)).is_err());
    sign_out().unwrap();

    let (finance, other) = connect("finance");
    assert_ne!(finance, field);
    assert!(run(&field_scope, Action::Tick).is_err());
    let clean = run(&other, Action::Tick).unwrap();
    assert_eq!(clean["available"], json!([DRAFTS]));
    for key in ["grants", "jobs", "history"] {
        assert_eq!(clean[key], json!([]));
    }
    assert!(run(&other, probe(TASKS)).is_err());
    assert!(run(&other, change("delete")).is_err());
    run(&other, grant(DRAFTS, true)).unwrap();
    let store = Store::open(&finance.join("db"), "local", "default").unwrap();
    store.create_task("second", "另一员工的机密内容").unwrap();
    let db = Connection::open(store.path()).unwrap();
    db.execute(
        "INSERT INTO office_jobs VALUES ('second',1,'私有摘要','{}')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO office_drafts VALUES ('second',1,'hash',x'010203')",
        [],
    )
    .unwrap();
    let summary = run(&other, probe(DRAFTS)).unwrap();
    assert!(
        summary["history"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("1 个版本")
    );
    assert!(!summary.to_string().contains("私有摘要"));
    // 在统计已完成、调度事务提交前撤销设备。失败后既不回传也不留下这次统计。
    let interrupted = crate::planner::interrupt_before_commit(&local, probe(DRAFTS), || {
        assert_eq!(planner_target().unwrap().unwrap().1.scope, other);
        command("revoke", json!({"tenant_id":"trial","device_id":"finance"}));
    });
    assert!(interrupted.is_err());
    assert_eq!(
        schedule_db(&finance)
            .query_row("SELECT COUNT(*) FROM history", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(run(&other, probe(DRAFTS)).is_err());
    sign_out().unwrap();
    set_role("工程", &[TASKS]);
    let (_, again) = connect("field");
    assert_ne!(again, field_scope);
    let reconnected = run(&again, Action::Tick).unwrap();
    assert_eq!(reconnected["grants"], json!([]));
    assert_eq!(reconnected["jobs"].as_array().unwrap().len(), 1);
    assert!(run(&again, create(TASKS)).is_err());
    run(&again, grant(TASKS, true)).unwrap();
    let offline = tauri::async_runtime::block_on(enter_offline_workspace(again.clone())).unwrap();
    assert!(run(&again, Action::Tick).is_err());
    assert!(run(&offline.scope, probe(TASKS)).is_err());
    assert!(wake(&local, None).is_err());
    sign_out().unwrap();
    let local_state = run("local", Action::Tick).unwrap();
    assert_eq!(local_state["history"], json!([]));
    assert_eq!(local_state["grants"].as_array().unwrap().len(), 1);
    println!(
        "SCHEDULE_TRIAL accounts=2 explicit_grants=true timer=1 tool_revoked=true device_revoked=true rollback=true stale_scope_denied=true offline_denied=true local_isolated=true"
    );
}
