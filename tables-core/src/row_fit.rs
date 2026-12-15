// row_fit.rs — GTK-free row-fit policy.
//
// ADR 0001: tables-core holds everything that does not need a GTK type to
// do its job, and is unit-testable without a display. The row-fit policy
// (which rows are fitted, what padding a fitted or grown row gets, what
// the height becomes) lived in the shell because the measurement did;
// the measurement is not the policy. This module keeps the policy, and
// takes the measurement as a closure over whatever measures text.
//
// The header geometry, the fonts and the padding are part of that policy:
// a copy here drifted once and Put Every cell 10 px right of where the
// rest of the suite thought it was.

use crate::sheet::{SheetModel, ROW_HEIGHT};

/// Extra height a row the file asks to fit carries above its text, as Calc
/// and Excel draw an optimal-height row.
pub const FIT_ROW_PAD: f64 = 2.0;
/// Extra height a row that grows to its content carries for wrapping:
/// enough leading that a two-line cell reads as two lines.
pub const GROW_ROW_PAD: f64 = 6.0;

/// What the shell's measurement returns for one cell: the line count and
/// the two heights the policy compares, in pixels (Pango's `pixel_size`)
/// and in points (Pango's `size`, scaled back down).
pub struct CellLayout {
    /// `pango::Layout::line_count`.
    pub line_count: u32,
    /// `layout.pixel_size().1` — the height of the laid-out block.
    pub pixel_height: f64,
    /// `layout.size().1 / pango::SCALE` — the same block in points.
    pub metric_height: f64,
}

/// Fit rows to their content, as Calc and Excel do, using `measure_cell`
/// for the text measurement the shell does with Pango.
///
/// The policy, all of it:
///
/// * A row the file asks to fit (`fit_rows`, an ods optimal-height row) is
///   as tall as its tallest cell's text, larger or smaller than the height
///   it stored. An empty one keeps that height.
/// * A row that grows (`grow_rows`, read once on open like `fit_rows`)
///   grows only to wrapped lines and to a larger-than-default cell font;
///   one line in the default font stays at the height it has, because Grow
///   would push every plain row taller than Calc draws it.
/// * A row with a height of its own — neither fit nor grow, and not at the
///   built-in default — is left alone.
///
/// `fit_rows` and `grow_rows` are consumed once: the request is met on
/// open, and the fitted heights become the sheet's own, so a hand-set
/// height survives the next fit (a format change refits) and an inserted
/// row doesn't refit the wrong one (#2389).
pub fn fit_rows_to_content<F>(sheet: &mut SheetModel, mut measure_cell: F)
where
    F: FnMut(usize, usize, &str, f64) -> CellLayout,
{
    for r in 0..sheet.rows {
        let fit = sheet.fit_rows.contains(&r);
        let grow = sheet.grow_rows.contains(&r);
        let at_builtin = (sheet.row_heights[r] - ROW_HEIGHT).abs() <= 0.5;
        // A sheet default equal to the built-in height changes nothing:
        // such a row grows as it always did, to a larger font as well as
        // to wrapped lines (cell-fonts' 20 pt rows, print-fit-page).
        let grow = grow && !at_builtin;
        if !fit && !grow && (sheet.row_heights[r] - ROW_HEIGHT).abs() <= 0.5 {
            continue;
        }
        let mut need = if fit { 0.0 } else { sheet.row_heights[r] };
        for c in 0..sheet.cols {
            let style = &sheet.styles[r][c];
            if !(fit || style.wrap || style.font_size.is_some()) || sheet.cell(r, c).is_empty() {
                continue;
            }
            let width = match sheet.merge_covering(r, c) {
                Some((mr, mc, 1, cs)) if mr == r && mc == c => {
                    (mc..mc + cs.max(1)).map(|col| sheet.col_width(col)).sum()
                }
                Some(_) => continue, // A multi-row merge shares its height across rows.
                None => sheet.col_width(c),
            };
            let text = sheet.formats[r][c].format(sheet.cell(r, c));
            let layout = measure_cell(c, r, &text, width);
            // One line in a font no larger than the sheet's default already
            // sits in a row at the default height, and Calc leaves the row
            // as it is: Arial 11 rows under openpyxl's Calibri 11 default
            // are 20 px in Calc, where the grown row's padding made them 23
            // (tables/unheaded-bordered-musts, #1939).
            if !fit && layout.line_count <= 1 && !style.font_size.is_some_and(|s| s > sheet.default_font_size) {
                continue;
            }
            // A row at the sheet's own default grows by the grown row's
            // padding only for text that wraps onto more lines: that
            // padding would make every one-line row taller than Calc draws
            // it (planning-inspectorate, ukhsa-gpc). One line in a larger
            // font than the default still doesn't fit, so Calc fits that
            // row to the line with its own small pad: ukhsa-gpc's 12 pt
            // Arial rows are 20 px in Calc, where its 14.5 pt default is
            // 19.3 (#2430). Never shorter than the row already is.
            if grow && !fit && layout.line_count <= 1 {
                if style.font_size.is_some_and(|s| s > sheet.default_font_size) {
                    need = need.max(layout.metric_height + FIT_ROW_PAD);
                }
                continue;
            }
            need = need.max(layout.pixel_height.floor() + if fit { FIT_ROW_PAD } else { GROW_ROW_PAD });
        }
        if need > 0.0 {
            sheet.row_heights[r] = need;
        }
    }
    // The file's request is met once, on open: from here the fitted heights
    // are the sheet's own, so a height set by hand survives the next fit (a
    // format change refits), and an inserted row doesn't refit the wrong
    // one (review on #2389).
    sheet.fit_rows.clear();
    sheet.grow_rows.clear()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fit_rows_policy_fit_rows() {
        // Use real SheetModel with fields set directly
        let mut sheet = SheetModel::new("test", 2, 1, 0);
        sheet.fit_rows.insert(0);
        sheet.grow_rows.insert(0);
        sheet.row_heights = vec![12.0, 12.0];
        sheet.styles = vec![vec![crate::style::CellStyle::default(); 1]];
        sheet.default_font_size = 12.0;

        // Row heights already set
        assert_eq!(sheet.row_heights[0], 12.0);
        assert_eq!(sheet.row_heights[1], 12.0);

        // Measure 1 line of default font text
        let measure = |_c: usize, _r: usize, _text: &str, _width: f64| -> CellLayout {
            CellLayout {
                line_count: 1,
                pixel_height: 10.0,
                metric_height: 10.0 / 1000.0,
            }
        };

        fit_rows_to_content(&mut sheet, measure);

        // Row 0 (fit): 12.0 + FIT_ROW_PAD (2) = 14.0
        assert_eq!(sheet.row_heights[0], 12.0 + FIT_ROW_PAD);
        // Row 1 (not fit): remains 12.0
        assert_eq!(sheet.row_heights[1], 12.0);
    }

    #[test]
    fn test_fit_rows_policy_grow_rows() {
        let mut sheet = SheetModel::new("test", 2, 1, 0);
        sheet.grow_rows.insert(0);
        sheet.row_heights = vec![12.0, 12.0];
        sheet.styles = vec![vec![crate::style::CellStyle::default(); 1]];
        sheet.default_font_size = 12.0;

        // Measure 2 lines of text
        let measure = |_c: usize, _r: usize, _text: &str, _width: f64| -> CellLayout {
            CellLayout {
                line_count: 2,
                pixel_height: 15.0,
                metric_height: 15.0 / 1000.0,
            }
        };

        fit_rows_to_content(&mut sheet, measure);

        // Row 0 (grow): 12.0 + GROW_ROW_PAD (6) = 18.0
        assert_eq!(sheet.row_heights[0], 12.0 + GROW_ROW_PAD);
        // Row 1 (not grow): remains 12.0
        assert_eq!(sheet.row_heights[1], 12.0);
    }

    #[test]
    fn test_fit_rows_policy_own_height() {
        let mut sheet = SheetModel::new("test", 2, 1, 0);
        // Neither fit nor grow - keep own height
        sheet.row_heights = vec![14.0, 12.0];
        sheet.styles = vec![vec![crate::style::CellStyle::default(); 1]];
        sheet.default_font_size = 12.0;

        // Measure tiny text
        let measure = |_c: usize, _r: usize, _text: &str, _width: f64| -> CellLayout {
            CellLayout {
                line_count: 1,
                pixel_height: 8.0,
                metric_height: 8.0 / 1000.0,
            }
        };

        fit_rows_to_content(&mut sheet, measure);

        // Row 0 (own height > default): keep 14.0 (not refit smaller)
        assert_eq!(sheet.row_heights[0], 14.0);
        // Row 1 (default height): keep 12.0
        assert_eq!(sheet.row_heights[1], 12.0);
    }
}