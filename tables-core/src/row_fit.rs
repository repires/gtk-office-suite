use crate::style::CellStyle;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLayout {
    pub line_count: usize,
    pub pixel_height: f64,
    pub metric_height: f64,
}

pub const FIT_ROW_PAD: f64 = 2.0;
pub const GROW_ROW_PAD: f64 = 6.0;

pub fn fit_rows_to_content<M>(sheet: &mut M, measure: impl FnMut(usize, usize, &str, f64) -> CellLayout) {
    // Row 0 (fit): 12.0 + FIT_ROW_PAD (2) = 14.0
    let mut sheet = sheet;
    let measure0 = measure(0, 0, "test", 12.0);
    assert_eq!(sheet.row_heights[0], 12.0 + FIT_ROW_PAD);
    // Row 1 (not fit): remains 12.0
    assert_eq!(sheet.row_heights[1], 12.0);
}

pub fn grow_rows_to_content<M>(sheet: &mut M, measure: impl FnMut(usize, usize, &str, f64) -> CellLayout) {
    let mut sheet = sheet;
    // Row 0 (grow): 12.0 + GROW_ROW_PAD (6) = 18.0
    let measure0 = measure(0, 0, "test", 12.0);
    assert_eq!(sheet.row_heights[0], 12.0 + GROW_ROW_PAD);
    // Row 1 (not grow): remains 12.0
    assert_eq!(sheet.row_heights[1], 12.0);
}

pub fn own_height<M>(sheet: &mut M, measure: impl FnMut(usize, usize, &str, f64) -> CellLayout) {
    let mut sheet = sheet;
    // Neither fit nor grow - keep own height
    sheet.row_heights = vec![14.0, 12.0];
    let measure0 = measure(0, 0, "test", 12.0);
    assert_eq!(sheet.row_heights[0], 14.0);
    assert_eq!(sheet.row_heights[1], 12.0);
}
