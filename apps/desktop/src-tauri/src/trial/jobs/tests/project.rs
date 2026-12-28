//! 真实个人包的项目范围要贯穿候选、复核与另存，不能仅依赖界面过滤。
use super::*;

fn project_skill(root: &Path) -> ResolvedSkill {
    skill_runtime::smoke_import(root,b"---\nid: exact-weekly\nname: scoped\nkind: weekly\nversion: 1.0.0\nproject: north\nlicense: test-only\n---\nweekly\n").unwrap()
}

#[test]
fn project_gate_applies_to_manual_selection_revision_and_original_ticket() {
    let (_tmp, root, rt) = demo();
    let s = project_skill(&root);
    let mut request = req("weekly");
    request.options = weekly_options();
    request.skill_id = s.skill_id.clone();
    let j = create(&root, &rt, request, sample(&rt, "C")).unwrap();
    assert_eq!(j.head.status, "failed");
    assert!(j.error.contains("项目"));
    assert!(j.sha256.is_empty() && j.inference.is_none());
    let mut opts = weekly_options();
    opts.project = "north".into();
    let j = revise(
        &root,
        &rt,
        &j.head.id,
        j.head.generation,
        &s.skill_id,
        opts,
        None,
        None,
    )
    .unwrap();
    assert!(j.can_finalize, "{}", j.error);
    let dest = root.join("artifacts/仅本项目.pptx");
    let t = prepare(
        &root,
        &j.head.id,
        j.head.generation,
        &j.sha256,
        dest.clone(),
    )
    .unwrap();
    let j = revise(
        &root,
        &rt,
        &j.head.id,
        j.head.generation,
        &s.skill_id,
        weekly_options(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(j.head.status, "failed");
    assert!(!j.can_finalize);
    assert!(confirm(&root, &t.id).is_err());
    assert!(!dest.exists());
}

#[test]
fn automatic_name_conflict_stops_before_contacting_model() {
    let (_tmp, root, rt) = demo();
    let s = skill_runtime::smoke_personal(&root).unwrap();
    let mut r = req("weekly");
    r.skill_id.clear();
    r.options = weekly_options();
    r.model_port = Some(1);
    let j = create(&root, &rt, r, sample(&rt, "C")).unwrap();
    assert_eq!(j.head.status, "failed");
    assert!(j.error.contains("同名"), "{}", j.error);
    assert!(j.sha256.is_empty() && j.inference.is_none());
    let j = revise(
        &root,
        &rt,
        &j.head.id,
        j.head.generation,
        &s.skill_id,
        weekly_options(),
        None,
        None,
    )
    .unwrap();
    assert!(j.can_finalize);
}

#[test]
fn matching_filters_project_before_scoring() {
    let (_tmp, root, _rt) = demo();
    let skill = project_skill(&root);
    for (project, expected) in [
        ("north", true),
        ("north side", false),
        ("", false),
        ("south", false),
    ] {
        let result = skill_runtime::matching(&root, "scoped", project).unwrap();
        assert_eq!(
            result
                .candidates
                .iter()
                .any(|c| c.skill_id == skill.skill_id),
            expected
        );
        assert!(result.local_only);
        if expected {
            assert_eq!(result.candidates[0].skill_id, skill.skill_id);
        }
    }
}
