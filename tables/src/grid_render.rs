use crate::sheet::SheetModel;
use crate::style::CellStyle;
use tables_core::row_fit::{fit_rows_to_content, CellLayout, FIT_ROW_PAD, GROW_ROW_PAD};

pub fn fit_rows_to_content(sheet: &mut SheetModel, measure: impl FnMut(usize, usize, &str, f64) -> CellLayout) {
    tables_core::row_fit::fit_rows_to_content(sheet, measure)
}
