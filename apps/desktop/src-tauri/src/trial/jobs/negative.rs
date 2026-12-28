//! 安装自检的异常样例只输出状态、来源行号和列名。
use super::*;
use rusqlite::Connection;

pub(super) const CASES: [&str; 6] = ["B", "E1", "E2", "E3", "E4", "E5"];
const MISMATCH: &str = "异常样例的任务、来源行或阻断原因不符";

/// 生成和只读重启共用同一判据。仅读取随包固定样例，不打开任务库里提供的路径。
pub(super) fn collect(db: &Connection, rt: &Runtime) -> Result<Vec<Value>, String> {
    let mut stmt = db
        .prepare(
            "SELECT t.task_id,t.title,t.status,j.data,
            (SELECT COUNT(*) FROM recovery_intents i WHERE i.task_id=t.task_id),
            (SELECT COUNT(*) FROM office_drafts d WHERE d.task_id=t.task_id)
         FROM tasks t JOIN office_jobs j USING(task_id)
         WHERE t.tenant='local' AND t.subject='default' AND t.title LIKE '异常样例 %'
         ORDER BY t.title",
        )
        .map_err(|_| DB)?;
    let mut rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, u32>(4)?,
                row.get::<_, u32>(5)?,
            ))
        })
        .map_err(|_| DB)?;
    let mut evidence = Vec::with_capacity(CASES.len());
    for case in CASES {
        let (id, title, status, data, intents, drafts) =
            rows.next().ok_or(MISMATCH)?.map_err(|_| DB)?;
        let record: Record = serde_json::from_str(&data).map_err(|_| MISMATCH)?;
        let job = record.job;
        if !id.starts_with("check-")
            || id != job.head.id
            || title != format!("异常样例 {case}")
            || title != job.head.title
            || status != job.head.status
            || intents != 0
            || job.can_finalize
            || job.receipt.is_some()
            || job.inference.is_some()
            || job.planning.is_some()
            || job
                .skill
                .as_ref()
                .is_none_or(|s| s.skill_id != "builtin-recon")
            || job.head.files.len() != 2
            || record.sources.len() != 2
        {
            return Err(format!("异常样例 {case} 任务状态、来源或发布记录不符"));
        }
        for ((file, source), path) in job
            .head
            .files
            .iter()
            .zip(&record.sources)
            .zip(rt.sample_files(case)?)
        {
            let original = Source::open(path)?.info;
            if [file, &source.info].iter().any(|f| {
                f.name != original.name || f.size != original.size || f.sha256 != original.sha256
            }) {
                return Err(format!("异常样例 {case} 原件不符"));
            }
        }
        let mut row = json!({"case":case, "status":status, "can_finalize":job.can_finalize,
                             "publish_intents":intents});
        if case == "B" {
            review(&job, drafts, &mut row)?;
        } else {
            rejection(case, &job, drafts, &mut row)?;
        }
        evidence.push(row);
    }
    if rows.next().is_some() {
        return Err(MISMATCH.into());
    }
    Ok(evidence)
}

fn review(job: &Job, drafts: u32, evidence: &mut Value) -> Result<(), String> {
    let preview = &job.preview;
    let groups = preview["groups"].as_array().ok_or(MISMATCH)?;
    let group = groups.get(1).ok_or(MISMATCH)?;
    if job.head.status != "review"
        || job.head.revision != 1
        || drafts != 1
        || !job.error.is_empty()
        || job.extension != "xlsx"
        || preview["needs_review"] != true
        || preview.get("net_difference_cents") != Some(&Value::Null)
        || groups.len() != 4
        || groups
            .iter()
            .filter(|g| g["status"] == "needs_review")
            .count()
            != 1
        || group["status"] != "needs_review"
        || group["doc_no"] != "002"
        || group.get("diff_cents") != Some(&Value::Null)
        || group.get("flow_cents") != Some(&Value::Null)
        || group["flow_rows"] != json!([3, 5])
        || group["ledger_rows"] != json!([3])
        || preview["review_rows"]
            != json!([
                {"group_index":1,"side":"流水","row":3,"amount_cents":20000},
                {"group_index":1,"side":"流水","row":5,"amount_cents":20000},
                {"group_index":1,"side":"台账","row":3,"amount_cents":18000},
            ])
    {
        return Err("异常样例 B 的净差、重复单号或待复核明细不符".into());
    }
    evidence["needs_review"] = preview["needs_review"].clone();
    evidence["net_difference_cents"] = preview["net_difference_cents"].clone();
    evidence["group_status"] = group["status"].clone();
    evidence["flow_rows"] = group["flow_rows"].clone();
    evidence["ledger_rows"] = group["ledger_rows"].clone();
    Ok(())
}

fn rejection(case: &str, job: &Job, drafts: u32, evidence: &mut Value) -> Result<(), String> {
    let (column, row, reason) = match case {
        "E1" => ("金额", 1, "缺少表头列: 金额"),
        "E2" => ("币种", 3, "同批多币种: CNY 与 USD"),
        "E3" => ("单据号", 2, "空单据号"),
        "E4" => ("金额", 2, "金额超过两位小数"),
        "E5" => ("日期", 2, "无效日期: 2026-02-30"),
        _ => return Err(MISMATCH.into()),
    };
    let expected = crate::table::TableError {
        table: job.head.files[0].name.clone(),
        column: Some(column.into()),
        row: Some(row),
        reason: reason.into(),
    };
    let batch = job.batch.as_ref().ok_or(MISMATCH)?;
    if job.head.status != "failed"
        || job.head.revision != 0
        || drafts != 0
        || !job.preview.is_null()
        || !job.sha256.is_empty()
        || !job.extension.is_empty()
        || !batch.completed.is_empty()
        || batch.rejected != expected.to_string()
        || !job.error.contains(&batch.rejected)
    {
        return Err(format!("异常样例 {case} 未按指定列和行号阻断"));
    }
    evidence["column"] = json!(column);
    evidence["row"] = json!(row);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trial::smoke_at;
    use std::fs;

    fn demo() -> (tempfile::TempDir, PathBuf, Runtime, Value) {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("Ronghe-Trial-Check-912");
        let rt = Runtime::development().unwrap();
        smoke_at(&dest, &rt, None).unwrap();
        let report = serde_json::from_slice(&fs::read(dest.join("report.json")).unwrap()).unwrap();
        (dir, dest, rt, report)
    }

    #[test]
    fn ac30a_negative_report_preserves_review_rows_and_specific_table_failures() {
        let (_dir, _dest, _rt, report) = demo();
        let mut expected = vec![json!({"case":"B","status":"review","can_finalize":false,
            "publish_intents":0, "needs_review":true, "net_difference_cents":null,
            "group_status":"needs_review","flow_rows":[3,5],"ledger_rows":[3]})];
        for (case, column, row) in [
            ("E1", "金额", 1),
            ("E2", "币种", 3),
            ("E3", "单据号", 2),
            ("E4", "金额", 2),
            ("E5", "日期", 2),
        ] {
            expected.push(json!({"case":case,"status":"failed","can_finalize":false,
                "publish_intents":0,"column":column,"row":row}));
        }
        assert_eq!(report["negative_cases"], expected.len());
        assert_eq!(report["negative_evidence"], Value::Array(expected));
    }

    #[test]
    fn each_negative_task_refuses_export_and_even_one_pending_intent_invalidates_the_audit() {
        let (_dir, dest, rt, report) = demo();
        let root = crate::paths::data_root(&dest);
        let store = open(&root).unwrap();
        for case in CASES {
            let id: String = store
                .conn
                .query_row(
                    "SELECT task_id FROM tasks WHERE title=?1",
                    [format!("异常样例 {case}")],
                    |r| r.get(0),
                )
                .unwrap();
            let job = load(&store, &id).unwrap().job;
            let target = dest.join(format!("{case}.xlsx"));
            assert!(prepare(&root, &id, job.head.generation, &job.sha256, target.clone()).is_err());
            assert!(!target.exists());
            assert!(store.list_intents(Some(&id)).unwrap().is_empty());
            let tx = store.conn.unchecked_transaction().unwrap();
            store
                .record_intent(
                    "synthetic-pending",
                    &id,
                    "publish",
                    "fixture",
                    "fixture.xlsx",
                )
                .unwrap();
            assert!(collect(&store.conn, &rt).is_err(), "{case}");
            tx.rollback().unwrap();
        }
        assert_eq!(
            report["negative_evidence"],
            Value::Array(collect(&store.conn, &rt).unwrap())
        );
    }

    #[test]
    fn recheck_rejects_a_count_only_or_substituted_negative_report_even_with_matching_digest() {
        let (dir, dest, rt, report) = demo();
        for replacement in [None, Some(json!([{"case":"B","status":"review"}]))] {
            let mut fake = report.clone();
            fake.as_object_mut().unwrap().remove("negative_evidence");
            if let Some(value) = replacement {
                fake["negative_evidence"] = value;
            }
            let bytes = serde_json::to_vec(&fake).unwrap();
            fs::write(dest.join("report.json"), &bytes).unwrap();
            assert!(restart::verify(dir.path(), 912, &sha256_hex(&bytes), &rt).is_err());
        }
    }

    #[test]
    fn recheck_reads_the_saved_negative_tasks_instead_of_trusting_the_report() {
        let (dir, dest, rt, _) = demo();
        let digest = sha256_hex(&fs::read(dest.join("report.json")).unwrap());
        let db = crate::paths::data_root(&dest).join("db/local/default.sqlite3");
        for (case, pointer, wrong) in [
            ("B", "/job/preview/net_difference_cents", json!(0)),
            ("B", "/job/preview/groups/1/status", json!("matched")),
            ("B", "/job/preview/groups/1/flow_rows", json!([3])),
            ("B", "/job/preview/review_rows/2/row", json!(4)),
            ("B", "/job/can_finalize", json!(true)),
            ("E1", "/job/error", json!("普通错误")),
            (
                "E2",
                "/job/batch/rejected",
                json!("表 E2_混合币种.csv 第 2 行 [币种]: 同批多币种"),
            ),
            ("E3", "/job/head/status", json!("review")),
            ("E4", "/job/preview", json!({"net_difference_cents": 0})),
            ("E5", "/job/head/files/0/name", json!("OTHER.csv")),
        ] {
            let conn = rusqlite::Connection::open(&db).unwrap();
            let (id, data): (String, String) = conn
                .query_row(
                    "SELECT task_id,data FROM office_jobs JOIN tasks USING(task_id) WHERE title=?1",
                    [format!("异常样例 {case}")],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            let mut changed: Value = serde_json::from_str(&data).unwrap();
            *changed.pointer_mut(pointer).unwrap() = wrong;
            conn.execute(
                "UPDATE office_jobs SET data=?1 WHERE task_id=?2",
                params![changed.to_string(), id],
            )
            .unwrap();
            drop(conn);
            assert!(
                restart::verify(dir.path(), 912, &digest, &rt).is_err(),
                "{case} {pointer}"
            );
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE office_jobs SET data=?1 WHERE task_id=?2",
                params![data, id],
            )
            .unwrap();
        }
        restart::verify(dir.path(), 912, &digest, &rt).unwrap();
    }
}
