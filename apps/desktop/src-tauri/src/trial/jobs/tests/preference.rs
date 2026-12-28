//! AC38B 用新建任务的真实入口核对偏好。校验失败不能消耗文件凭据。
use super::*;
use crate::library::{MemoryInput, Workspace};

fn remember(workspace: &Workspace, scope: &str, value: &str, expected: Option<&str>) -> Value {
    let input: MemoryInput = serde_json::from_value(json!({
        "scope":scope,"key":"format","value":value,"days":7,"expected":expected
    }))
    .unwrap();
    let snapshot = json!(workspace.save(&input).unwrap());
    snapshot["memories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["effective"] == true)
        .unwrap()
        .clone()
}

fn draft(root: &Path, rt: &Runtime, project: &str, revision: &str) -> Value {
    let skill = skill_runtime::resolve(root, "builtin-minutes").unwrap();
    let mut request = json!(req("minutes"));
    request["skill_pin"] = json!(skill.activation_id);
    request["skill_digest"] = json!(skill.digest);
    request["options"]["project"] = json!(project);
    request["preference"] = json!({"project":project,"revision":revision});
    request["files"] = json!(
        files::issue(root, "local", rt.sample_files("D").unwrap())
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
    );
    request
}

fn send(root: &Path, rt: &Runtime, request: Value) -> Result<Job, String> {
    let req: NewJob = serde_json::from_value(request).unwrap();
    create_new(root, rt, req, None)
}

#[test]
fn ac38b_deleted_choice_rejected_without_consuming_selection_and_manual_use_still_works() {
    let (_dir, root, rt) = demo();
    let w = Workspace::bind(&root, "local", "甲").unwrap();
    let pref = remember(&w, "project", "docx", None);
    let revision = pref["revision"].as_str().unwrap();
    let mut request = draft(&root, &rt, "甲", revision);
    w.forget(pref["memory_id"].as_str().unwrap(), revision)
        .unwrap();
    assert!(
        send(&root, &rt, request.clone())
            .unwrap_err()
            .contains("偏好")
    );
    assert!(list(&open(&root).unwrap()).unwrap().is_empty());
    request.as_object_mut().unwrap().remove("preference");
    let actual = send(&root, &rt, request).unwrap();
    assert_eq!(actual.head.status, "review");
    assert_eq!(actual.preview["actions"].as_array().unwrap().len(), 2);
}

#[test]
fn ac38b_project_mismatch_override_and_changed_revision_must_be_reconfirmed() {
    let (_dir, root, rt) = demo();
    let w = Workspace::bind(&root, "local", "甲").unwrap();
    let personal = remember(&w, "personal", "docx", None);
    let rev = personal["revision"].as_str().unwrap();
    let mut request = draft(&root, &rt, "甲", rev);
    let mut other = request.clone();
    other["options"]["project"] = json!("乙");
    assert!(send(&root, &rt, other).is_err());
    let preferred = remember(&w, "project", "pptx", None);
    assert!(send(&root, &rt, request.clone()).is_err());
    request["preference"]["revision"] = preferred["revision"].clone();
    assert!(send(&root, &rt, request.clone()).is_err());
    let correct = remember(&w, "project", "docx", preferred["revision"].as_str());
    assert!(send(&root, &rt, request.clone()).is_err());
    assert!(list(&open(&root).unwrap()).unwrap().is_empty());
    request["preference"]["revision"] = correct["revision"].clone();
    let created = send(&root, &rt, request.clone()).unwrap();
    assert_eq!(created.head.project, "甲");
    assert_eq!(created.head.status, "review");
    w.forget(
        correct["memory_id"].as_str().unwrap(),
        correct["revision"].as_str().unwrap(),
    )
    .unwrap();
    let replay = send(&root, &rt, request.clone()).unwrap();
    assert_eq!(replay.head.generation, created.head.generation);
    request.as_object_mut().unwrap().remove("preference");
    assert!(send(&root, &rt, request).is_err());
    assert_eq!(list(&open(&root).unwrap()).unwrap().len(), 1);
}
