use super::*;
use crate::crypto::generate_ed25519_keypair;

#[test]
fn registration_is_bound_to_key_device_and_one_time_challenge() {
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path();
    let (_, key) = generate_ed25519_keypair();
    let (_, different) = generate_ed25519_keypair();
    let make = |subject: &str, key: &str| register(local, "qa", subject, "device", key);
    for bad in ["", "../x", "中", "hello world", &"x".repeat(101)] {
        assert!(make(bad, &key).is_err());
    }
    assert!(make("staff", "not a key").is_err());
    assert!(make("staff", &"0".repeat(64)).is_err());
    let first = make("staff", &key).unwrap();
    assert!(canonical_hex(&first.challenge, 64));
    let fields = serde_json::to_value(&first).unwrap();
    assert_eq!(fields.as_object().unwrap().len(), 4);
    assert!(!fields.to_string().contains(&key));
    let root = workspace(local, "qa", "staff", "device", &key).unwrap();
    assert_ne!(root, paired_root(local, "qa", "staff", &key).unwrap());
    assert_ne!(
        root,
        workspace(local, "qa", "staff", "second", &key).unwrap()
    );
    assert_ne!(
        root,
        workspace(local, "qa", "staff", "device", &different).unwrap()
    );
    assert_ne!(
        root,
        workspace(local, "qa", "staff2", "device", &key).unwrap()
    );
    let next = make("staff", &key).unwrap();
    assert_ne!(first.challenge, next.challenge);
    let stored = read_binding(&open_store(&root).unwrap()).unwrap();
    assert_eq!(stored.challenge, next.challenge);
    let guard = claim(&root).unwrap();
    assert!(make("staff", &key).is_err());
    drop(guard);
    make("staff", &key).unwrap();
}

#[test]
fn device_rejects_rollback_and_previously_bound_different_media() {
    let mut binding = Binding {
        challenge: "a".repeat(64),
        registered_at: 50_000,
        latest_wall: 60_000,
        accepted: Some("a".repeat(64)),
    };
    assert!(
        binding
            .check("wrong", 55_000, 61_000, &"a".repeat(64))
            .is_err()
    );
    assert!(
        binding
            .check(&"a".repeat(64), 55_000, 61_000, &"b".repeat(64))
            .is_err()
    );
    assert!(
        binding
            .check(&"a".repeat(64), 55_000, 57_999, &"a".repeat(64))
            .is_err()
    );
    assert!(
        binding
            .check(&"a".repeat(64), 49_999, 61_000, &"a".repeat(64))
            .is_err()
    );
    binding
        .check(&"a".repeat(64), 55_000, 61_000, &"a".repeat(64))
        .unwrap();
    binding.accepted = None;
    binding
        .check(&"a".repeat(64), 55_000, 61_000, &"b".repeat(64))
        .unwrap();
}

#[test]
#[ignore = "单进程单会话，使用 scripts/verify-isolated.mjs 生成的企业签名介质"]
fn isolated_issuer_roundtrip() {
    use crate::skill_runtime as skills;
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path();
    let dir = PathBuf::from(std::env::var_os("RH_TEST_ISOLATED").unwrap());
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let text = read("kit.json");
    let data: Value = serde_json::from_str(&text).unwrap();
    let key = read("public-key.txt");
    let key = key.trim();
    let open = |content: &str| enter(local, key, content);
    assert!(open(&text).is_err());
    let (_, wrong_key) = generate_ed25519_keypair();
    register(local, "qa", "staff", "demo-desk", key).unwrap();
    assert!(open(&text).is_err());
    // 合成签发先在独立进程完成。还原对应登记时刻，其余调用与桌面端共用。
    record(
        local,
        "qa",
        "staff",
        "demo-desk",
        key,
        data["challenge"].as_str().unwrap().into(),
        data["grant"]["issued_at"].as_u64().unwrap(),
    )
    .unwrap();
    assert!(enter(local, &wrong_key, &text).is_err());
    for pointer in [
        "/edition",
        "/mode",
        "/challenge",
        "/signature",
        "/grant/device_id",
        "/grant/subject",
        "/grant/tenant_id",
        "/grant/policy/role",
        "/grant/policy/allowed_skills/0",
        "/grant/policy/signature",
        "/grant/signature",
        "/revocation/signature",
        "/packages/0/entry/signature",
        "/packages/1/pack_signature",
        "/packages/1/package_base64",
        "/packages/0/pack_digest",
    ] {
        let mut altered = data.clone();
        *altered.pointer_mut(pointer).unwrap() = json!("changed");
        assert!(open(&altered.to_string()).is_err(), "{pointer}");
        assert!(current_identity().unwrap().is_none());
    }
    for pointer in [
        "/grant/issued_at",
        "/grant/policy/valid_until",
        "/revocation/revocation_seq",
        "/revocation/expires_at",
    ] {
        let mut altered = data.clone();
        *altered.pointer_mut(pointer).unwrap() = json!(0);
        assert!(open(&altered.to_string()).is_err());
    }
    let mut altered = data.clone();
    altered["packages"].as_array_mut().unwrap().reverse();
    assert!(open(&altered.to_string()).is_err());
    assert!(open(&format!("{text}{}", " ".repeat(96 * 1024))).is_err());
    let first = open(&text).unwrap();
    assert!(first.offline && first.isolated.as_ref().unwrap().len() == 2);
    let root = active_root(local.to_owned()).unwrap();
    assert!(register(local, "qa", "staff", "demo-desk", key).is_err());
    assert!(open(&text).is_err());
    assert!(choose_model(&root).is_err());
    assert!(check_tool(&root, "plan_office").is_err());
    assert!(check_tool(&root, "project_memory").is_err());
    assert!(fetch_skill_packages(&root).is_err());
    assert!(skills::resolve(&root, "builtin-weekly").is_err());
    assert!(skills::resolve(&root, "s-weekly").is_err());
    assert!(skills::smoke_personal(&root).is_err());
    let skill = skills::smoke_authorized(&root, "s-weekly").unwrap();
    assert_eq!(skill.digest, first.isolated.unwrap()["s-weekly"]);
    assert!(require_task(&root, "s-weekly", Some(18638)).is_err());
    assert!(require_task(&root, "s-recon", None).is_err());
    require_task(&root, "s-weekly", None).unwrap();
    sign_out().unwrap();
    let again = open(&text).unwrap();
    assert_ne!(again.scope, first.scope);
    assert_eq!(skills::resolve(&root, "s-weekly").unwrap(), skill);
    let media = read("revocation.json");
    assert!(apply(&first.scope, &media).is_err());
    assert!(apply(&again.scope, &media).is_ok());
    assert!(open(&text).is_err());
    assert!(current_identity().unwrap().is_none());
    assert!(skills::resolve(&root, "s-weekly").is_err());
    println!("ISOLATED verified=2 activated=1 restart=true revoked=true replay_rejected=true");
}
