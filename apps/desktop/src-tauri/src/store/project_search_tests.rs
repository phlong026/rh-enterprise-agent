use super::{Store, StoreError};

#[test]
fn scoped_query_never_decodes_a_different_projects_body() {
    let root = tempfile::tempdir().unwrap();
    let db = Store::open(root.path(), "trial", "member").unwrap();
    db.upsert_project_doc("first", "甲", "工期", "日期\n计划周五", "v1")
        .unwrap();
    db.upsert_project_doc("other", "乙", "工期", "计划周六", "v1")
        .unwrap();
    // 合成一个不能按字符串读取的正文。若先取出所有项目再过滤，甲项目也会报错。
    db.conn
        .execute(
            "UPDATE project_docs SET content = X'FF' WHERE doc_id = 'other'",
            [],
        )
        .unwrap();
    assert!(matches!(
        db.search_project_docs("计划", Some("乙")),
        Err(StoreError::Sqlite(rusqlite::Error::InvalidColumnType(
            3,
            ..
        )))
    ));
    let hits = db.search_project_docs("计划", Some("甲")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].citation, "first#L2");
    assert_eq!(hits[0].snippet, "计划周五");
}

#[test]
fn empty_scope_keeps_all_authorized_projects_and_names_match_exactly() {
    let root = tempfile::tempdir().unwrap();
    let db = Store::open(root.path(), "trial", "member").unwrap();
    for (id, project) in [("a", "甲%_"), ("b", "甲1"), ("c", ""), ("d", "甲%_")] {
        db.upsert_project_doc(id, project, "进度", "已验收", "v1")
            .unwrap();
    }
    db.conn
        .execute(
            "UPDATE project_docs SET authorized = 0 WHERE doc_id = 'd'",
            [],
        )
        .unwrap();
    let ids = |project| {
        let mut found: Vec<_> = db
            .search_project_docs("验收", project)
            .unwrap()
            .into_iter()
            .map(|hit| hit.doc_id)
            .collect();
        found.sort();
        found
    };
    assert_eq!(ids(Some("甲%_")), ["a"]);
    assert_eq!(ids(Some("甲1")), ["b"]);
    assert!(ids(Some(" ")).is_empty());
    assert_eq!(ids(None), ["a", "b", "c"]);
    assert_eq!(ids(Some("")), ids(None));
}
