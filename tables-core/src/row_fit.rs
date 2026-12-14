use crate::sheet::{SheetModel, ROW_HEIGHT};
use crate::style::CellStyle;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLayout {
    pub line_count: usize,
    pub pixel_height: f64,
    pub metric_height: f64,
}

pub const FIT_ROW_PAD: f64 = 2.0;
pub const GROW_ROW_PAD: f64 = 6.0;

/// Core row-fit policy: given a `SheetModel` and a measurement function that returns
/// `CellLayout` for a cell at `(row, col)` with `text` at `width`, compute the fitted
/// row heights and update the sheet. This is GTK-free; the shell provides Pango-based
/// measurement.
pub fn fit_rows_to_content<M>(sheet: &mut M, mut measure: impl FnMut(usize, usize, &str, f64) -> CellLayout)
where
    M: AsMut<SheetModel> + AsRef<SheetModel>,
{
    let sheet_mut = sheet.as_mut();
    let rows = sheet_mut.rows;
    let cols = sheet_mut.cols;

    for r in 0..rows {
        let fit = sheet_mut.fit_rows.contains(&r);
        let grow = sheet_mut.grow_rows.contains(&r);
        let at_builtin = (sheet_mut.row_heights[r] - ROW_HEIGHT).abs() <= 0.5;
        let own_height = !grow && !at_builtin;
        let grow = grow && !at_builtin;

        if !fit && own_height {
            continue;
        }

        let mut need = if fit { 0.0 } else { sheet_mut.row_heights[r] };

        for c in 0..cols {
            let style = &sheet_mut.styles[r][c];
            if !(fit || style.wrap || style.font_size.is_some()) || sheet_mut.cell(r, c).is_empty() {
                continue;
            }

            let width = match sheet_mut.merge_covering(r, c) {
                Some((mr, mc, 1, cs)) if mr == r && mc == c => {
                    (mc..mc + cs.max(1)).map(|col| sheet_mut.col_width(col)).sum()
                }
                Some(_) => continue, // A multi-row merge shares its height across rows.
                None => sheet_mut.col_width(c),
            };

            let text = sheet_mut.formats[r][c].format(sheet_mut.cell(r, c));
            let layout = measure(r, c, &text, width);

            if !fit && layout.line_count <= 1 && !style.font_size.is_some_and(|s| s > sheet_mut.default_font_size) {
                continue;
            }

            if grow && !fit && layout.line_count <= 1 {
                if style.font_size.is_some_and(|s| s > sheet_mut.default_font_size) {
                    let line = layout.metric_height;
                    need = need.max(line + FIT_ROW_PAD);
                }
                continue;
            }

            need = need.max(layout.pixel_height + if fit { FIT_ROW_PAD } else { GROW_ROW_PAD });
        }

        if need > 0.0 {
            sheet_mut.row_heights[r] = need;
        }
    }

    // The file's request is met once, on open: from here the fitted heights
    // are the sheet's own, so a height set by hand survives the next fit (a
    // format change refits), and an inserted row doesn't refit the wrong
    // one (review on #2389).
    sheet_mut.fit_rows.clear();
    sheet_mut.grow_rows.clear();
}
