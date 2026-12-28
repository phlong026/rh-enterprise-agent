//! 只读声明到类型化本机步骤。工作流没有调用 WebView、网络、脚本或模型的接口。
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "tool", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkflowStep {
    RequireColumns {
        source: usize,
        columns: Vec<String>,
    },
    RequirePhotos {
        count: usize,
    },
    SetSlide {
        page: usize,
        title: String,
        note: String,
    },
    CheckVariance {
        limit_cents: i64,
    },
    CheckProgress {
        lag_pp: u32,
    },
    CheckOwners,
    AddChecklist {
        text: String,
    },
}

pub(super) fn single_line(text: &str, max: usize) -> bool {
    text == text.trim()
        && text.chars().count() <= max
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        && super::package::safe_text(text).is_ok()
}

impl WorkflowStep {
    fn validate(&self, kind: &str) -> Result<String, String> {
        let invalid = || "工具与当前技能不匹配，或参数超出允许范围".to_owned();
        Ok(match self {
            Self::RequireColumns { source, columns } => {
                let tables = match kind {
                    "weekly" => 1,
                    "recon" => 2,
                    _ => 0,
                };
                let mut seen = std::collections::HashSet::new();
                if !(1..=tables).contains(source)
                    || !(1..=24).contains(&columns.len())
                    || !columns.iter().all(|s| {
                        !s.is_empty() && single_line(s, 64) && seen.insert(s.to_lowercase())
                    })
                {
                    return Err(
                        "要求列名的步骤只能检查已选表格，列名应为 1 至 24 个不重复的单行名称"
                            .into(),
                    );
                }
                format!("columns:{source}")
            }
            Self::RequirePhotos { count } if kind == "weekly" && (1..=2).contains(count) => {
                "photos".into()
            }
            Self::SetSlide { page, title, note }
                if kind == "weekly"
                    && (1..=6).contains(page)
                    && (!title.is_empty() || !note.is_empty())
                    && single_line(title, 24)
                    && single_line(note, 64) =>
            {
                format!("slide:{page}")
            }
            Self::CheckVariance { limit_cents }
                if kind == "recon" && (0..=9_007_199_254_740_991).contains(limit_cents) =>
            {
                "variance".into()
            }
            Self::CheckProgress { lag_pp } if kind == "weekly" && (1..=100).contains(lag_pp) => {
                "progress".into()
            }
            Self::CheckOwners if kind == "minutes" => "owners".into(),
            Self::AddChecklist { text } if !text.is_empty() && single_line(text, 160) => {
                format!("checklist:{text}")
            }
            _ => return Err(invalid()),
        })
    }
}

fn parse_steps(text: &str, kind: &str) -> Result<Vec<WorkflowStep>, String> {
    let steps: Vec<WorkflowStep> = serde_json::from_str(text).map_err(|error| {
        format!(
            "禁止未批准的工具或参数，或 JSON 格式错误，请检查工作流第 {} 行第 {} 列",
            error.line(),
            error.column()
        )
    })?;
    // serde 内部标签的无参变体可能忽略额外字段。对照完整对象，任何被忽略的参数都拒绝。
    let supplied: serde_json::Value = serde_json::from_str(text).map_err(|_| "工作流 JSON 无效")?;
    if serde_json::to_value(&steps).map_err(|_| "工作流参数无法核实")? != supplied {
        return Err("禁止工作流工具接收未声明的参数".into());
    }
    validate_steps(&steps, kind)?;
    Ok(steps)
}

pub(super) fn validate_steps(steps: &[WorkflowStep], kind: &str) -> Result<(), String> {
    if !(1..=8).contains(&steps.len()) {
        return Err("每个工作流需要 1 到 8 个步骤".into());
    }
    let mut targets = std::collections::HashSet::new();
    for (i, step) in steps.iter().enumerate() {
        let target = step
            .validate(kind)
            .map_err(|reason| format!("工作流第 {} 步无效，{reason}", i + 1))?;
        if !targets.insert(target) {
            return Err(format!("工作流第 {} 步重复指定同一工具和目标", i + 1));
        }
    }
    Ok(())
}

/// 声明头已由 package::frontmatter 校验。普通说明不解释执行，整个正文最多有一个专用代码块。
pub(super) fn parse(manifest: &str, kind: &str) -> Result<Vec<WorkflowStep>, String> {
    let body = manifest
        .lines()
        .skip(1)
        .skip_while(|line| line.trim() != "---")
        .skip(1);
    let mut json = String::new();
    let mut open = false;
    let mut closed = false;
    for line in body {
        match line.trim() {
            "```ronghe-workflow" if !open && !closed => open = true,
            "```" if open => {
                open = false;
                closed = true;
            }
            value if value.starts_with("```") || value.starts_with("~~~") => {
                return Err("禁止未知、嵌套或重复代码块，仅支持一个 ronghe-workflow".into());
            }
            _ if open => {
                json.push_str(line);
                json.push('\n');
            }
            _ => {}
        }
    }
    if open {
        return Err("工作流代码块未闭合，请检查文件是否完整".into());
    }
    if closed {
        parse_steps(&json, kind)
    } else {
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Catalog, activate, disable, inspect, install, resolve, workflow};
    use super::WorkflowStep;
    use std::{fs, path::Path};

    fn markdown(kind: &str, version: &str, body: &str) -> String {
        format!(
            "---\nid: example-{kind}\nname: 工地资料\nversion: {version}\nkind: {kind}\nlicense: 自用\n---\n正文只供本机说明。\n{body}\n"
        )
    }

    fn fenced(steps: &str) -> String {
        format!("```ronghe-workflow\n{steps}\n```")
    }

    fn add(root: &Path, kind: &str, version: &str, steps: &str) -> super::super::ResolvedSkill {
        let text = markdown(kind, version, &fenced(steps));
        let review = inspect(root, "SKILL.md", text.as_bytes()).unwrap();
        let skill = &review.item.skill;
        install(root, "SKILL.md", text.as_bytes(), &skill.digest).unwrap();
        assert!(workflow(root, skill).is_err());
        activate(root, &skill.skill_id, &skill.digest, false).unwrap();
        resolve(root, &skill.skill_id).unwrap()
    }

    #[test]
    fn previews_typed_steps_binds_them_to_an_activation_and_ignores_ordinary_prose() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let sample = include_bytes!("../../../../../samples/trial-skills/weekly-v1/SKILL.md");
        let review = inspect(root, "SKILL.md", sample).unwrap().item;
        assert!(matches!(
            &review.workflow[..],
            [
                WorkflowStep::RequireColumns { source: 1, .. },
                WorkflowStep::RequirePhotos { count: 2 },
                WorkflowStep::CheckProgress { lag_pp: 3 },
                WorkflowStep::SetSlide { page: 5, .. },
                WorkflowStep::AddChecklist { .. }
            ]
        ));
        assert_eq!(
            serde_json::to_value(&review).unwrap()["workflow"][1]["tool"],
            "require_photos"
        );
        let id = &review.skill.skill_id;
        let digest = &review.skill.digest;
        install(root, "SKILL.md", sample, digest).unwrap();
        activate(root, id, digest, false).unwrap();
        let bound = resolve(root, id).unwrap();
        assert_eq!(workflow(root, &bound).unwrap(), review.workflow);
        let mut altered = bound.clone();
        altered.note.push('X');
        assert!(workflow(root, &altered).is_err());
        let old = resolve(root, "builtin-weekly").unwrap();
        assert!(workflow(root, &old).unwrap().is_empty());
        let plain = markdown("weekly", "2.0.0", "请检查是否缺少照片。");
        assert!(
            inspect(root, "SKILL.md", plain.as_bytes())
                .unwrap()
                .item
                .workflow
                .is_empty()
        );
    }

    #[test]
    fn bundled_office_skills_declare_valid_workflows_for_each_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../samples/trial-skills");
        let review = |file: &str| {
            let path = samples.join(file);
            let name = path.file_name().unwrap().to_str().unwrap();
            let bytes = fs::read(&path).unwrap();
            inspect(tmp.path(), name, &bytes).unwrap().item.workflow
        };
        assert!(matches!(
            &review("recon/SKILL.md")[..],
            [
                WorkflowStep::RequireColumns { source: 1, .. },
                WorkflowStep::RequireColumns { source: 2, .. },
                WorkflowStep::CheckVariance { limit_cents: 5000 },
                WorkflowStep::AddChecklist { .. }
            ]
        ));
        assert!(matches!(
            &review("minutes/SKILL.md")[..],
            [WorkflowStep::CheckOwners, WorkflowStep::AddChecklist { .. }]
        ));
        let v2 = review("weekly-v2.zip");
        assert!(v2.contains(&WorkflowStep::CheckProgress { lag_pp: 5 }));
        assert_ne!(review("weekly-v1/SKILL.md"), v2);
        let raw = fs::read_to_string(samples.join("weekly-v2/SKILL.md")).unwrap();
        assert_eq!(super::parse(&raw, "weekly").unwrap(), v2);
    }

    #[test]
    fn rejects_cover_fields_that_cannot_be_rendered_as_slide_text() {
        let tmp = tempfile::tempdir().unwrap();
        for (key, len) in [("title", 24), ("note", 64)] {
            for (value, should_pass) in [
                ("进".repeat(len), true),
                ("进".repeat(len + 1), false),
                ("项\t目".to_owned(), false),
            ] {
                let text = markdown("weekly", "1.0.0", "说明")
                    .replace("license:", &format!("{key}: {value}\nlicense:"));
                assert_eq!(
                    inspect(tmp.path(), "SKILL.md", text.as_bytes()).is_ok(),
                    should_pass,
                    "{key} {value:?}"
                );
            }
        }
    }

    #[test]
    fn each_allowed_action_validates_its_own_input_and_denies_extras() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let recon = add(
            root,
            "recon",
            "1.0.0",
            r#"[{"tool":"require_columns","source":1,"columns":["单据号"]},{"tool":"require_columns","source":2,"columns":["金额"]},{"tool":"check_variance","limit_cents":0}]"#,
        );
        assert_eq!(workflow(root, &recon).unwrap().len(), 3);
        let minutes = add(
            root,
            "minutes",
            "1.0.0",
            r#"[{"tool":"check_owners"},{"tool":"add_checklist","text":"核对分工"}]"#,
        );
        assert_eq!(
            workflow(root, &minutes).unwrap()[0],
            WorkflowStep::CheckOwners
        );
        for (kind, steps) in [
            ("minutes", r#"[{"tool":"check_owners","url":"invalid"}]"#),
            (
                "minutes",
                r#"[{"tool":"check_owners","tool":"check_owners"}]"#,
            ),
            (
                "minutes",
                r#"[{"tool":"check_owners"},{"tool":"check_owners"}]"#,
            ),
            ("minutes", r#"[{"tool":"run_script","script":"build.sh"}]"#),
            (
                "minutes",
                r#"[{"tool":"add_checklist","text":"\u0068ttps\u003a\u002f\u002fexample.invalid"}]"#,
            ),
            (
                "minutes",
                r#"[{"tool":"add_checklist","text":"test\nnew"}]"#,
            ),
            ("minutes", r#"[{"tool":"add_checklist","text":""}]"#),
            (
                "weekly",
                r#"[{"tool":"set_slide","page":0,"title":"说明","note":""}]"#,
            ),
            (
                "weekly",
                r#"[{"tool":"set_slide","page":1,"title":"","note":""}]"#,
            ),
            (
                "weekly",
                r#"[{"tool":"set_slide","page":1,"title":"说明","note":""},{"tool":"set_slide","page":1,"title":"冲突","note":""}]"#,
            ),
            (
                "weekly",
                r#"[{"tool":"require_columns","source":2,"columns":["金额"]}]"#,
            ),
            ("weekly", r#"[{"tool":"require_photos","count":3}]"#),
            ("weekly", r#"[{"tool":"check_progress","lag_pp":101}]"#),
            ("weekly", r#"[{"tool":"check_variance","limit_cents":0}]"#),
            ("recon", r#"[{"tool":"check_variance","limit_cents":-1}]"#),
            (
                "recon",
                r#"[{"tool":"check_variance","limit_cents":9007199254740992}]"#,
            ),
            (
                "recon",
                r#"[{"tool":"require_columns","source":1,"columns":["金额","金额"]}]"#,
            ),
            (
                "recon",
                r#"[{"tool":"require_columns","source":0,"columns":["金额"]}]"#,
            ),
            (
                "recon",
                r#"[{"tool":"require_columns","source":1,"columns":[]}]"#,
            ),
            ("recon", r#"[{"tool":"check_owners"}]"#),
            ("recon", r#"[{"tool":"require_photos","count":1}]"#),
            (
                "minutes",
                r#"[{"tool":"require_columns","source":1,"columns":["姓名"]}]"#,
            ),
        ] {
            let raw = markdown(kind, "1.0.0", &fenced(steps));
            assert!(
                inspect(root, "SKILL.md", raw.as_bytes()).is_err(),
                "accepted {steps}"
            );
        }
    }

    #[test]
    fn never_accepts_partially_parsed_truncated_duplicated_or_empty_workflows() {
        let tmp = tempfile::tempdir().unwrap();
        let valid = r#"[{"tool":"require_photos","count":2}]"#;
        let repeated = (1..=9)
            .map(|n| format!(r#"{{"tool":"add_checklist","text":"事项 {n}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        for body in [
            fenced("[]"),
            fenced("{}"),
            fenced("[{"),
            fenced(&format!("[{repeated}]")),
            format!("```ronghe-workflow\n{valid}"),
            format!("```ronghe-workflow stray\n{valid}\n```"),
            format!("{}\n{}", fenced(valid), fenced(valid)),
            format!("```javascript\n{valid}\n```"),
            fenced(r#"[{"tool":"require_photos","count":2,"extra":"x"}]"#),
        ] {
            let md = markdown("weekly", "1.0.0", &body);
            assert!(
                inspect(tmp.path(), "SKILL.md", md.as_bytes()).is_err(),
                "accepted {body}"
            );
        }
    }

    #[test]
    fn old_task_keeps_its_steps_until_revoke_and_metadata_edits_are_never_executed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let v1 = add(
            root,
            "weekly",
            "1.0.0",
            r#"[{"tool":"check_progress","lag_pp":3}]"#,
        );
        let v2 = add(
            root,
            "weekly",
            "2.0.0",
            r#"[{"tool":"check_progress","lag_pp":6}]"#,
        );
        assert_eq!(
            workflow(root, &v1).unwrap(),
            [WorkflowStep::CheckProgress { lag_pp: 3 }]
        );
        assert_eq!(
            workflow(root, &v2).unwrap(),
            [WorkflowStep::CheckProgress { lag_pp: 6 }]
        );
        let mut db = Catalog::open(root).unwrap();
        let i = db.locate(&v1.skill_id, &v1.digest).unwrap();
        db.items[i].workflow = vec![WorkflowStep::CheckProgress { lag_pp: 100 }];
        db.save().unwrap();
        drop(db);
        assert!(workflow(root, &v1).is_err());
        disable(root, &v2.skill_id, &v2.digest).unwrap();
        assert!(workflow(root, &v2).is_err());
        let m = add(root, "minutes", "1.0.0", r#"[{"tool":"check_owners"}]"#);
        let path = root.join("skills/personal").join(&m.skill_id).join(format!(
            "{}.md",
            crate::skillpack::digest_hex(&m.digest).unwrap()
        ));
        fs::write(path, markdown("minutes", "1.0.0", "只剩正文")).unwrap();
        assert!(workflow(root, &m).is_err());
    }
}
