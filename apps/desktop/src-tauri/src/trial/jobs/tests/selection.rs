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

#[test]
fn ac14b_revise_rechecks_replacement_before_claiming_fresh_files() {
    let (_tmp, root, rt) = demo();
    let old = skill_runtime::smoke_personal(&root).unwrap();
    let mut text = req("weekly");
    text.skill_id.clear();
    let initial = create(&root, &rt, text, vec![]).unwrap();
    assert_eq!(initial.head.status, "awaiting");
    let files = files::issue(&root, "local", rt.sample_files("C").unwrap())
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect::<Vec<_>>();
    let mut data = json!({
        "id":initial.head.id,"generation":initial.head.generation,
        "skill_id":old.skill_id, "files":files, "options":weekly_options(),
        "model_port":null
    });
    let submit = |v: Value| revise_request(&root, &rt, serde_json::from_value(v).unwrap());
    let next =
        skill_runtime::lifecycle::upgrade_weekly(&root, &rt.sample_skill("weekly-v2").unwrap());
    for (pin, digest) in [
        (Value::Null, Value::Null),
        (json!(old.activation_id), json!(old.digest)),
        (json!(next.activation_id), json!(old.digest)),
        (json!(old.activation_id), json!(next.digest)),
    ] {
        data["skill_pin"] = pin;
        data["skill_digest"] = digest;
        assert!(submit(data.clone()).unwrap_err().contains("重新选择"));
        let saved = load(&open(&root).unwrap(), &initial.head.id).unwrap();
        assert_eq!(saved.job.head.generation, initial.head.generation);
        assert!(saved.sources.is_empty() && saved.job.skill.is_none());
    }
    data["skill_pin"] = json!(next.activation_id);
    data["skill_digest"] = json!(next.digest);
    let updated = submit(data).unwrap();
    assert_eq!(updated.head.status, "review");
    assert_eq!(updated.skill.as_ref(), Some(&next));
    assert_eq!(updated.head.files.len(), 3);
    assert!(files::take("local", &files).is_err());
}
