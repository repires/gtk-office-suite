use crate::model::Document;
use std::path::PathBuf;
use suite_context_mcp::{ContextSource, DocumentContext};

/// Adapter exposing a Letters `Document` as an MCP context source.
///
/// The `LettersContextSource` wraps a `Document` and implements the `ContextSource` trait
/// from `suite-context-mcp`, allowing MCP clients to query the current document state
/// via `office_get_context`.
pub struct LettersContextSource {
    /// The document to expose.
    document: Option<Document>,
    /// The current revision number.
    revision: u64,
    /// Optional path to the document file.
    path: Option<PathBuf>,
    /// Whether the document has unsaved changes.
    dirty: bool,
    /// Current text selection, if any.
    selection: Option<String>,
}

impl LettersContextSource {
    /// Create a new empty context source.
    pub fn new() -> Self {
        Self {
            document: None,
            revision: 0,
            path: None,
            dirty: false,
            selection: None,
        }
    }

    /// Update the context source from a document snapshot.
    pub fn update(&mut self, doc: Document, revision: u64, path: Option<PathBuf>, dirty: bool) {
        self.document = Some(doc);
        self.revision = revision;
        self.path = path;
        self.dirty = dirty;
    }

    /// Update the text selection.
    pub fn set_selection(&mut self, selection: Option<String>) {
        self.selection = selection;
    }

    /// Clear the document (e.g., on close).
    pub fn clear(&mut self) {
        self.document = None;
        self.revision = 0;
        self.path = None;
        self.dirty = false;
        self.selection = None;
    }

    /// Build a `DocumentContext` from the current state.
    fn build_context(&self) -> Option<DocumentContext> {
        let doc = self.document.as_ref()?;
        let title = document_title(doc);
        let text = doc.to_plain_text();
        let tables = extract_tables(doc);

        Some(DocumentContext {
            path: self.path.clone(),
            title,
            mime: "application/vnd.oasis.opendocument.text".to_string(),
            revision: self.revision,
            dirty: self.dirty,
            selection: self.selection.clone(),
            text,
            tables,
        })
    }
}

impl Default for LettersContextSource {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextSource for LettersContextSource {
    fn current(&self) -> Option<DocumentContext> {
        self.build_context()
    }
}

/// Extract the document title (first heading or first non-empty paragraph).
fn document_title(doc: &Document) -> String {
    doc.paragraphs
        .iter()
        .find(|p| p.style.heading.is_some() && !p.text().trim().is_empty())
        .or_else(|| doc.paragraphs.iter().find(|p| !p.text().trim().is_empty()))
        .map(|p| p.text().trim().to_string())
        .unwrap_or_default()
}

/// Extract table snapshots from the document.
fn extract_tables(doc: &Document) -> Vec<suite_context_mcp::TableSnapshot> {
    use crate::model::TableCell;

    let mut tables = Vec::new();
    let mut current_table: Option<(u32, Vec<Vec<String>>)> = None;

    for p in &doc.paragraphs {
        if let Some(cell) = p.style.table_cell {
            if current_table.is_none() || current_table.as_ref().unwrap().0 != cell.table {
                if let Some((_, rows)) = current_table.take() {
                    if !rows.is_empty() {
                        tables.push(suite_context_mcp::TableSnapshot {
                            rows: row_count,
                            cols: col_count,
                            data: rows.into_iter().flatten().collect(),
                        });
                    }
                }
                current_table = Some((cell.table, Vec::new()));
            }

            let table = current_table.as_mut().unwrap();
            let row_idx = cell.row as usize;

            while table.1.len() <= row_idx {
                table.1.push(Vec::new());
            }

            let col_idx = cell.col as usize;
            let row = &mut table.1[row_idx];

            while row.len() <= col_idx {
                row.push(String::new());
            }

            row[col_idx] = p.text().to_string();
        } else if current_table.is_some() {
            if let Some((_, rows)) = current_table.take() {
                if !rows.is_empty() {
                    tables.push(suite_context_mcp::TableSnapshot {
                        rows: row_count,
                        cols: col_count,
                        data: rows.into_iter().flatten().collect(),
                    });
                }
            }
        }
    }

    if let Some((_, rows)) = current_table {
        if !rows.is_empty() {
            tables.push(suite_context_mcp::TableSnapshot {
                rows: row_count,
                cols: col_count,
                data: rows.into_iter().flatten().collect(),
            });
        }
    }

    tables
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Alignment, Document, ParaStyle, Paragraph, Run, RunStyle};

    fn make_doc_with_text(text: &str) -> Document {
        let mut doc = Document::default();
        let para = Paragraph {
            text: text.to_string().into(),
            style: ParaStyle::default(),
            runs: vec![Run {
                text: text.to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.push(para);
        doc
    }

    fn make_doc_with_heading() -> Document {
        let mut doc = Document::default();
        let mut style = ParaStyle::default();
        style.heading = Some(1);
        let para = Paragraph {
            text: "My Title".to_string().into(),
            style,
            runs: vec![Run {
                text: "My Title".to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.push(para);

        let body = Paragraph {
            text: "Body text".to_string().into(),
            style: ParaStyle::default(),
            runs: vec![Run {
                text: "Body text".to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.push(body);
        doc
    }

    #[test]
    fn empty_source_returns_none() {
        let source = LettersContextSource::new();
        assert!(source.current().is_none());
    }

    #[test]
    fn document_title_from_first_heading() {
        let doc = make_doc_with_heading();
        let mut source = LettersContextSource::new();
        source.update(doc, 42, Some(PathBuf::from("/test/doc.odt")), true);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.title, "My Title");
        assert_eq!(ctx.revision, 42);
        assert!(ctx.dirty);
    }

    #[test]
    fn document_title_from_first_paragraph() {
        let doc = make_doc_with_text("First paragraph content");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.title, "First paragraph content");
        assert_eq!(ctx.revision, 1);
        assert!(!ctx.dirty);
    }

    #[test]
    fn plain_text_joins_paragraphs() {
        let mut doc = make_doc_with_text("Para 1");
        let p2 = Paragraph {
            text: "Para 2".to_string().into(),
            style: ParaStyle::default(),
            runs: vec![Run {
                text: "Para 2".to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.push(p2);

        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.text, "Para 1\nPara 2");
    }

    #[test]
    fn selection_captured_in_context() {
        let doc = make_doc_with_text("Hello world");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        source.set_selection(Some("world".to_string()));
        let ctx = source.current().unwrap();
        assert_eq!(ctx.selection, Some("world".to_string()));
    }

    #[test]
    fn selection_cleared() {
        let doc = make_doc_with_text("Hello world");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        source.set_selection(Some("world".to_string()));
        source.set_selection(None);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.selection, None);
    }

    #[test]
    fn clear_removes_document() {
        let doc = make_doc_with_text("Test");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        assert!(source.current().is_some());
        source.clear();
        assert!(source.current().is_none());
    }

    #[test]
    fn mime_type_is_odt() {
        let doc = make_doc_with_text("Test");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.mime, "application/vnd.oasis.opendocument.text");
    }

    #[test]
    fn revision_maps_from_live_model() {
        let doc = make_doc_with_text("Test");
        let mut source = LettersContextSource::new();
        source.update(doc, 123, None, false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.revision, 123);
    }

    #[test]
    fn dirty_tracks_from_tracking_field() {
        let doc = make_doc_with_text("Test");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, true);
        let ctx = source.current().unwrap();
        assert!(ctx.dirty);

        let mut source2 = LettersContextSource::new();
        source2.update(doc, 1, None, false);
        let ctx2 = source2.current().unwrap();
        assert!(!ctx2.dirty);
    }

    #[test]
    fn path_mapped_correctly() {
        let doc = make_doc_with_text("Test");
        let path = PathBuf::from("/home/user/doc.odt");
        let mut source = LettersContextSource::new();
        source.update(doc, 1, Some(path.clone()), false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.path, Some(path));
    }

    #[test]
    fn table_extraction_single_table() {
        use crate::model::TableCell;

        let mut doc = Document::default();
        let p1 = Paragraph {
            text: "A1".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 0,
                    col: 0,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "A1".to_string(),
                style: RunStyle::default(),
            }],
        };
        let p2 = Paragraph {
            text: "B1".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 0,
                    col: 1,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "B1".to_string(),
                style: RunStyle::default(),
            }],
        };
        let p3 = Paragraph {
            text: "A2".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 1,
                    col: 0,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "A2".to_string(),
                style: RunStyle::default(),
            }],
        };
        let p4 = Paragraph {
            text: "B2".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 1,
                    col: 1,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "B2".to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.extend([p1, p2, p3, p4]);

        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        let ctx = source.current().unwrap();

        assert_eq!(ctx.tables.len(), 1);
        assert_eq!(ctx.tables[0].rows, 2);
        assert_eq!(ctx.tables[0].cols, 2);
        assert_eq!(ctx.tables[0].data, vec!["A1", "B1", "A2", "B2"]);
    }

    #[test]
    fn table_extraction_multiple_tables() {
        use crate::model::TableCell;

        let mut doc = Document::default();
        let p1 = Paragraph {
            text: "T1A".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 0,
                    col: 0,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "T1A".to_string(),
                style: RunStyle::default(),
            }],
        };
        let p2 = Paragraph {
            text: "T1B".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 0,
                    row: 0,
                    col: 1,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "T1B".to_string(),
                style: RunStyle::default(),
            }],
        };
        let p3 = Paragraph {
            text: "T2A".to_string().into(),
            style: ParaStyle {
                table_cell: Some(TableCell {
                    table: 1,
                    row: 0,
                    col: 0,
                }),
                ..Default::default()
            },
            runs: vec![Run {
                text: "T2A".to_string(),
                style: RunStyle::default(),
            }],
        };
        doc.paragraphs.extend([p1, p2, p3]);

        let mut source = LettersContextSource::new();
        source.update(doc, 1, None, false);
        let ctx = source.current().unwrap();

        assert_eq!(ctx.tables.len(), 2);
        assert_eq!(ctx.tables[0].rows, 1);
        assert_eq!(ctx.tables[0].cols, 2);
        assert_eq!(ctx.tables[0].data, vec!["T1A", "T1B"]);
        assert_eq!(ctx.tables[1].rows, 1);
        assert_eq!(ctx.tables[1].cols, 1);
        assert_eq!(ctx.tables[1].data, vec!["T2A"]);
    }

    #[test]
    fn empty_document_yields_empty_title_and_no_tables() {
        let doc = Document::default();
        let mut source = LettersContextSource::new();
        source.update(doc, 7, None, false);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.title, "");
        assert!(ctx.text.is_empty());
        assert!(ctx.tables.is_empty());
        assert_eq!(ctx.selection, None);
    }
}
