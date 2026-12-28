//! XLSX 进度列。区分带百分比格式的比例与未指定单位的普通数值。
use super::{DataRef, MAX_COLS, TableError, Xlsx};
use std::io::Cursor;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Points,
    Ratio,
}

const INVALID: &str = "请填写 0% 至 100% 的整数百分比";
const FORMAT: &str = "无法确认百分比格式，请使用 Excel 百分比格式或明确的百分比文本";
const MIXED: &str = "同列混用了普通小数比例和整数百分比，请统一改为明确的百分比，例如 1% 或 100%";
const AMBIGUOUS: &str = "无法确认普通数值 1 表示 1% 还是 100%，请改为明确的百分比";

fn percent_style(styles: &[calamine::Style], id: usize) -> Result<bool, &'static str> {
    let Some(style) = styles.get(id) else {
        return if id == 0 { Ok(false) } else { Err(FORMAT) };
    };
    let Some(format) = &style.number_format else {
        return Ok(false);
    };
    let code = format.format_code.trim();
    if !code.contains(['%', '％']) {
        return Ok(false);
    }
    // 内置 9、10 及常用自定义格式（如 0.0 %）。带引号、转义或多段格式不能按字面 % 推断。
    let pattern = code.strip_suffix('%').ok_or(FORMAT)?.trim_end();
    if !pattern.contains(['0', '#'])
        || !pattern.bytes().all(|c| matches!(c, b'0' | b'#' | b'.'))
        || pattern.matches('.').count() > 1
    {
        return Err(FORMAT);
    }
    Ok(true)
}

fn percentage(n: f64, styled: bool, unit: &mut Option<Unit>) -> Result<Option<u32>, &'static str> {
    if !(0.0..=100.0).contains(&n) || (styled && n > 1.) {
        return Err(INVALID);
    }
    // 常规数值 1 既可能是 1 个百分点，也可能是整份比例。先看完这一列再判定。
    if !styled && n == 1. {
        return Ok(None);
    }
    let ratio = styled || n < 1.;
    let pct = if ratio { n * 100. } else { n };
    let rounded = pct.round();
    // 只容忍浮点比例换算的舍入尾差，不把超精度百分比悄悄截成整数。
    if (pct - rounded).abs() > 4. * f64::EPSILON * pct || (!ratio && n.fract() != 0.) {
        return Err(INVALID);
    }
    if !styled && n != 0. {
        let current = if ratio { Unit::Ratio } else { Unit::Points };
        if unit.is_some_and(|prior| prior != current) {
            return Err(MIXED);
        }
        *unit = Some(current);
    }
    Ok(Some(rounded as u32))
}

/// 第一遍已拒绝公式并限制行列、单元格和文本。calamine 只在另一种流式接口暴露样式，
/// 因此仅周报的百分比列再读取一次，避免按声明的稀疏区域分配矩阵。
pub(super) fn normalize(
    table: &str,
    wb: &mut Xlsx<Cursor<&[u8]>>,
    name: &str,
    rows: &mut [(u32, Vec<String>)],
) -> Result<(), TableError> {
    let Some(((first, header), data)) = rows.split_first_mut() else {
        return Ok(());
    };
    let field = |col: usize| {
        header
            .get(col)
            .map(|h| h.trim())
            .filter(|h| matches!(*h, "权重" | "本期完成率" | "上期完成率" | "计划完成率"))
    };
    if !(0..header.len()).any(|col| field(col).is_some()) {
        return Ok(());
    }
    let invalid = || TableError::new(table, None, None, "无法核对进度单元格与格式");
    let mut reader = wb.worksheet_cells_reader(name).map_err(|_| invalid())?;
    let mut units = [None; MAX_COLS];
    let mut ones = Vec::new();
    let mut index = 0;
    while let Some((cell, style)) = reader.next_cell_with_style_id().map_err(|_| invalid())? {
        let (r, c) = cell.get_position();
        let row = r.saturating_add(1);
        let col = c as usize;
        if row <= *first {
            continue;
        }
        let Some(label) = field(col) else { continue };
        let value = match cell.get_value() {
            DataRef::Float(n) => *n,
            DataRef::Int(n) => *n as f64,
            _ => continue,
        };
        while data.get(index).is_some_and(|entry| entry.0 < row) {
            index += 1;
        }
        let target = data
            .get_mut(index)
            .filter(|entry| entry.0 == row)
            .and_then(|entry| entry.1.get_mut(col))
            .ok_or_else(invalid)?;
        let problem = |reason| TableError::new(table, Some(row), Some(label), reason);
        let styled = percent_style(reader.styles(), style).map_err(problem)?;
        match percentage(value, styled, &mut units[col]).map_err(problem)? {
            Some(pct) => *target = format!("{pct}%"),
            None => ones.push((index, col)),
        }
    }
    for (index, col) in ones {
        let (row, cells) = &mut data[index];
        cells[col] = match units[col] {
            Some(Unit::Points) => "1%",
            Some(Unit::Ratio) => "100%",
            None => return Err(TableError::new(table, Some(*row), field(col), AMBIGUOUS)),
        }
        .into();
    }
    Ok(())
}
