use super::TestCell::{self, Blank, Formula, Number, Text, Typed};
use super::{build_xlsx, xlsx_rows};
use crate::office::{self, OfficeOptions};

const FIELDS: [&str; 4] = ["权重", "本期完成率", "上期完成率", "计划完成率"];

fn progress(column: &str, cells: &[TestCell]) -> Vec<u8> {
    let mut rows = vec![vec![], vec![Text(column.into())]];
    rows.extend(cells.iter().cloned().map(|cell| vec![cell]));
    build_xlsx(&rows)
}

fn metrics(name: &str, data: Vec<u8>) -> serde_json::Value {
    let files = [
        (name.into(), data),
        (
            "门窗.png".into(),
            include_bytes!("../../../../../../samples/现场照片-1.png").to_vec(),
        ),
        (
            "墙面.png".into(),
            include_bytes!("../../../../../../samples/现场照片-2.png").to_vec(),
        ),
    ];
    let options = OfficeOptions {
        project: "西苑".into(),
        period: "第二周".into(),
        next_week: "复核进场计划".into(),
        ..Default::default()
    };
    let draft = office::build("weekly", &files, &options).unwrap();
    assert!(draft.can_finalize);
    draft.preview["metrics"].clone()
}

#[test]
fn general_one_and_eighty_mean_the_same_as_csv_points_in_a_publishable_report() {
    let header = ["分项", "权重", "本期完成率", "上期完成率", "计划完成率"];
    let data = build_xlsx(&[
        header.map(|name| Text(name.into())).to_vec(),
        vec![
            Text("门窗".into()),
            Number(50.),
            Number(1.),
            Typed(r#"s="2""#, "1"),
            Typed(r#"s="4""#, "0.58"),
        ],
        vec![Text("墙面".into()), Number(50.), Number(80.)],
    ]);
    let report = metrics("数据.xlsx", data);
    let csv = "分项,权重,本期完成率,上期完成率,计划完成率\n门窗,50,1,100%,58%\n墙面,50,80,,";
    assert_eq!(report, metrics("数据.csv", csv.as_bytes().to_vec()));
    assert_eq!(report["actual_pct"], 40.5);
    assert_eq!(report["vs_previous_pp"], -59.5);
    assert_eq!(report["vs_planned_pp"], -17.5);
}

#[test]
fn styled_percentages_do_not_decide_the_unit_of_plain_values() {
    for column in FIELDS {
        for (other, unit) in [(80., 1), (0.8, 100)] {
            let data = progress(
                column,
                &[
                    Number(1.),
                    Typed(r#"s="2""#, "1"),
                    Typed(r#"s="3""#, "0.01"),
                    Typed(r#"s="4""#, "0.58"),
                    Number(other),
                    Text("1%".into()),
                ],
            );
            let rows = xlsx_rows("进度", &data).unwrap();
            let pcts: Vec<_> = rows[1..]
                .iter()
                .map(|(_, cells)| crate::weekly::percent(&cells[0]).unwrap())
                .collect();
            assert_eq!(pcts, [unit, 100, 1, 58, 80, 1], "{column}");
        }
        let zeros = progress(column, &[Number(0.), Number(0.)]);
        assert_eq!(
            crate::weekly::percent(&xlsx_rows("进度", &zeros).unwrap()[1].1[0]).unwrap(),
            0
        );
    }
}

#[test]
fn out_of_range_or_non_integral_percentages_are_rejected_at_the_original_coordinate() {
    for column in FIELDS {
        for invalid in [
            Typed(r#"s="2""#, "2"),
            Typed(r#"s="3""#, "-0.1"),
            Typed(r#"s="4""#, "2"),
            Typed(r#"s="3""#, "0.505"),
            Typed(r#"s="2""#, "0.999999999"),
            Typed(r#"s="2""#, "1e-30"),
            Typed(r#"s="2""#, "1.000001"),
            Number(100.5),
        ] {
            let problem = xlsx_rows("进度", &progress(column, &[invalid])).unwrap_err();
            assert_eq!(problem.row, Some(3));
            assert_eq!(problem.column.as_deref(), Some(column));
            assert!(problem.reason.contains("百分"), "{problem}");
        }
    }
}

#[test]
fn ambiguous_or_mixed_general_units_require_explicit_input() {
    for column in FIELDS {
        for (values, row) in [
            (vec![Number(1.), Number(0.)], 3),
            (vec![Number(0.), Number(1.), Typed(r#"s="3""#, "0.85")], 4),
            (vec![Number(0.50), Number(80.)], 4),
            (vec![Number(80.), Number(0.50)], 4),
        ] {
            let problem = xlsx_rows("进度", &progress(column, &values)).unwrap_err();
            assert_eq!(problem.row, Some(row));
            assert_eq!(problem.column.as_deref(), Some(column));
            assert!(
                problem.reason.contains("1%") && problem.reason.contains("100%"),
                "{problem}"
            );
        }
    }
}

#[test]
fn formulas_and_percent_literals_cannot_masquerade_as_a_verified_ratio() {
    let field = "权重";
    let bad = progress(field, &[Formula("1+1".into(), 2.)]);
    let err = xlsx_rows("进度", &bad).unwrap_err();
    assert_eq!(err.row, Some(3));
    assert!(err.reason.contains("公式"));
    let literal = progress(field, &[Typed(r#"s="5""#, "1"), Number(80.)]);
    let err = xlsx_rows("进度", &literal).unwrap_err();
    assert!(err.reason.contains("格式"), "{err}");
}

#[test]
fn sparse_rows_and_each_column_have_their_own_units() {
    let data = build_xlsx(&[
        vec![],
        vec![
            Text("权重".into()),
            Blank,
            Text("本期完成率".into()),
            Text("备注".into()),
        ],
        vec![Number(1.), Blank, Number(1.), Number(1.)],
        vec![],
        vec![Number(99.), Blank, Number(0.45), Number(0.3)],
    ]);
    let rows = xlsx_rows("进度", &data).unwrap();
    assert_eq!(rows[1].1, ["1%", "", "100%", "1"]);
    assert_eq!(rows[2].0, 5);
    assert_eq!(rows[2].1, ["99%", "", "45%", "0.3"]);
}

#[test]
fn repeated_project_percentages_accept_equivalent_numbers_and_text_but_not_conflicts() {
    let workbook = |key: &str, first: TestCell, second: &str| {
        build_xlsx(&[
            ["分项", "权重", "本期完成率", key]
                .map(|s| Text(s.into()))
                .to_vec(),
            vec![Text("门窗".into()), Number(50.), Number(60.), first],
            vec![
                Text("墙面".into()),
                Number(50.),
                Number(60.),
                Text(second.into()),
            ],
        ])
    };
    let read = |key: &str, first: TestCell, second: &str| {
        let data = workbook(key, first, second);
        let rows = xlsx_rows("进度", &data).unwrap();
        crate::weekly::progress_sheet("进度", &rows)
    };
    for key in ["上期完成率", "计划完成率"] {
        for same in ["80", "80%", "80％"] {
            let sheet = read(key, Number(80.), same).unwrap();
            assert_eq!(crate::weekly::percent(&sheet.labels[key]).unwrap(), 80);
        }
        let diff = read(key, Number(80.), "81").err().expect("前后行不一致");
        assert!(diff.contains(&format!("第 3 行「{key}」")), "{diff}");
        assert!(read(key, Text("未知".into()), "待填").is_err());
        assert!(read(key, Text("未知".into()), "80").is_err());
    }
    for key in ["项目", "周期", "下周安排"] {
        assert!(read(key, Text("80".into()), "80%").is_err());
    }
}

#[test]
fn styled_cells_keep_the_table_limits() {
    use crate::table::{MAX_CELLS, MAX_COLS, MAX_FIELD};
    let data = progress("计划完成率", &[Text("0".repeat(MAX_FIELD + 1))]);
    assert!(
        xlsx_rows("进度", &data)
            .unwrap_err()
            .reason
            .contains("过长")
    );
    let last = |width, cell| {
        let mut row = vec![Blank; width - 1];
        row.push(cell);
        row
    };
    let sparse = last(MAX_COLS, Typed(r#"s="3""#, "0.99"));
    let mut rows = vec![last(MAX_COLS, Text("本期完成率".into()))];
    rows.resize(MAX_CELLS / MAX_COLS, sparse.clone());
    let parsed = xlsx_rows("进度", &build_xlsx(&rows)).unwrap();
    assert_eq!(parsed.last().unwrap().1.last().unwrap(), "99%");
    rows.push(sparse);
    assert!(
        xlsx_rows("进度", &build_xlsx(&rows))
            .unwrap_err()
            .reason
            .contains("25 万")
    );
    let too_wide = last(MAX_COLS + 1, Typed(r#"s="2""#, "1"));
    assert!(
        xlsx_rows("进度", &build_xlsx(&[too_wide]))
            .unwrap_err()
            .reason
            .contains("128 列")
    );
}
