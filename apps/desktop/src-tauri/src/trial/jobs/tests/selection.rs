use super::*;

#[test]
fn ac14b_selection_compares_both_the_activation_and_original_digest_before_drafting() {
    let (_dir, root, rt) = demo();
    let skill = skill_runtime::smoke_import(&root, &rt.sample_skill("minutes").unwrap()).unwrap();
    let mut request = serde_json::to_value(req("minutes")).unwrap();
    request["skill_id"] = json!(skill.skill_id);
    request["skill_pin"] = json!(skill.activation_id);
    request["skill_digest"] = json!(skill.digest);
    let send = |value| {
        let input: NewJob = serde_json::from_value(value).unwrap();
        create(&root, &rt, input, sample(&rt, "D"))
    };
    for field in ["skill_pin", "skill_digest"] {
        let mut changed = request.clone();
        changed[field] = json!("prior");
        assert!(send(changed).unwrap_err().contains("重新选择"));
        let mut partial = request.clone();
        partial.as_object_mut().unwrap().remove(field);
        assert!(send(partial).unwrap_err().contains("重新选择"));
    }
    assert!(list(&open(&root).unwrap()).unwrap().is_empty());
    let job = send(request.clone()).unwrap();
    assert_eq!(job.head.status, "review");
    assert_eq!(job.skill, Some(skill));
    assert_eq!(
        send(request.clone()).unwrap().head.generation,
        job.head.generation
    );
    request["skill_pin"] = json!("other");
    assert!(send(request).is_err());
    assert_eq!(list(&open(&root).unwrap()).unwrap().len(), 1);
}

#[test]
fn ac14a_new_receipt_requires_fresh_choice_but_reuses_unconsumed_selection() {
    let (_dir, root, rt) = demo();
    let skill = skill_runtime::resolve(&root, "builtin-recon").unwrap();
    let mut input = req("recon");
    input.files = files::issue(&root, "local", rt.sample_files("A").unwrap())
        .unwrap()
        .into_iter()
        .map(|file| file.id)
        .collect();
    let send = |request| create_new(&root, &rt, request, None);
    assert!(send(input.clone()).unwrap_err().contains("重新选择"));
    input.skill_pin = Some("old-receipt".into());
    input.skill_digest = Some(skill.digest.clone());
    assert!(send(input.clone()).unwrap_err().contains("重新选择"));
    assert!(list(&open(&root).unwrap()).unwrap().is_empty());
    input.skill_pin = Some(skill.activation_id);
    let job = send(input.clone()).unwrap();
    assert_eq!(job.preview["net_difference_cents"], -8000);
    assert_eq!(send(input.clone()).unwrap().sha256, job.sha256);
    assert!(files::take("local", &input.files).is_err());
}
