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
    let mut tables = Vec::new();
    let mut current_table: Option<(u32, Vec<Vec<String>>)> = None;

    for p in &doc.paragraphs {
        if let Some(cell) = p.style.table_cell {
            if current_table.as_ref().map(|(id, _)| *id) != Some(cell.table) {
                if let Some((_, rows)) = current_table.take() {
                    if !rows.is_empty() {
                        tables.push(suite_context_mcp::TableSnapshot {
                            name: String::new(),
                            rows,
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
        } else if let Some((_, rows)) = current_table.take() {
            if !rows.is_empty() {
                tables.push(suite_context_mcp::TableSnapshot {
                    name: String::new(),
                    rows,
                });
            }
        }
    }

    if let Some((_, rows)) = current_table {
        if !rows.is_empty() {
            tables.push(suite_context_mcp::TableSnapshot {
                name: String::new(),
                rows,
            });
        }
    }

    tables
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, ParaStyle, Paragraph, Run, RunStyle};

    fn para(text: &str) -> Paragraph {
        Paragraph {
            style: ParaStyle::default(),
            runs: vec![Run {
                text: text.to_string(),
                style: RunStyle::default(),
            }],
        }
    }

    fn cell_para(text: &str, table: u32, row: u32, col: u32) -> Paragraph {
        Paragraph {
            style: ParaStyle {
                table_cell: Some(crate::model::TableCell { table, row, col }),
                ..Default::default()
            },
            runs: vec![Run {
                text: text.to_string(),
                style: RunStyle::default(),
            }],
        }
    }

    fn doc_of(paras: Vec<Paragraph>) -> Document {
        let mut doc = Document::default();
        doc.paragraphs = paras;
        doc
    }

    fn source_for(doc: Document, revision: u64, dirty: bool) -> LettersContextSource {
        let mut source = LettersContextSource::new();
        source.update(doc, revision, None, dirty);
        source
    }

    #[test]
    fn empty_source_returns_none() {
        assert!(LettersContextSource::new().current().is_none());
    }

    #[test]
    fn document_title_from_first_heading() {
        let mut heading = para("My Title");
        heading.style.heading = Some(1);
        let doc = doc_of(vec![heading, para("Body text")]);
        let mut source = LettersContextSource::new();
        source.update(doc, 42, Some(PathBuf::from("/test/doc.odt")), true);
        let ctx = source.current().unwrap();
        assert_eq!(ctx.title, "My Title");
        assert_eq!(ctx.revision, 42);
        assert_eq!(ctx.path, Some(PathBuf::from("/test/doc.odt")));
        assert!(ctx.dirty);
    }

    #[test]
    fn document_title_from_first_paragraph() {
        let ctx = source_for(doc_of(vec![para("First paragraph content")]), 1, false)
            .current()
            .unwrap();
        assert_eq!(ctx.title, "First paragraph content");
        assert_eq!(ctx.revision, 1);
        assert!(!ctx.dirty);
    }

    #[test]
    fn plain_text_joins_paragraphs() {
        let ctx = source_for(doc_of(vec![para("Para 1"), para("Para 2")]), 1, false)
            .current()
            .unwrap();
        assert_eq!(ctx.text, "Para 1\nPara 2");
    }

    #[test]
    fn selection_captured_in_context() {
        let mut source = source_for(doc_of(vec![para("Hello world")]), 1, false);
        source.set_selection(Some("world".to_string()));
        assert_eq!(source.current().unwrap().selection, Some("world".to_string()));
        source.set_selection(None);
        assert_eq!(source.current().unwrap().selection, None);
    }

    #[test]
    fn clear_removes_document() {
        let mut source = source_for(doc_of(vec![para("Test")]), 1, false);
        assert!(source.current().is_some());
        source.clear();
        assert!(source.current().is_none());
    }

    #[test]
    fn mime_type_is_odt() {
        let ctx = source_for(doc_of(vec![para("Test")]), 1, false).current().unwrap();
        assert_eq!(ctx.mime, "application/vnd.oasis.opendocument.text");
    }

    #[test]
    fn revision_maps_from_live_model() {
        let ctx = source_for(doc_of(vec![para("Test")]), 123, false).current().unwrap();
        assert_eq!(ctx.revision, 123);
    }

    #[test]
    fn dirty_tracks_from_tracking_field() {
        assert!(source_for(doc_of(vec![para("Test")]), 1, true).current().unwrap().dirty);
        assert!(!source_for(doc_of(vec![para("Test")]), 1, false).current().unwrap().dirty);
    }

    #[test]
    fn path_mapped_correctly() {
        let path = PathBuf::from("/home/user/doc.odt");
        let mut source = LettersContextSource::new();
        source.update(doc_of(vec![para("Test")]), 1, Some(path.clone()), false);
        assert_eq!(source.current().unwrap().path, Some(path));
    }

    #[test]
    fn table_extraction_single_table() {
        let doc = doc_of(vec![
            cell_para("A1", 0, 0, 0),
            cell_para("B1", 0, 0, 1),
            cell_para("A2", 0, 1, 0),
            cell_para("B2", 0, 1, 1),
        ]);
        let ctx = source_for(doc, 1, false).current().unwrap();
        assert_eq!(ctx.tables.len(), 1);
        assert_eq!(
            ctx.tables[0].rows,
            vec![
                vec!["A1".to_string(), "B1".to_string()],
                vec!["A2".to_string(), "B2".to_string()],
            ]
        );
    }

    #[test]
    fn table_extraction_multiple_tables() {
        let doc = doc_of(vec![
            cell_para("T1A", 0, 0, 0),
            cell_para("T1B", 0, 0, 1),
            cell_para("T2A", 1, 0, 0),
        ]);
        let ctx = source_for(doc, 1, false).current().unwrap();
        assert_eq!(ctx.tables.len(), 2);
        assert_eq!(ctx.tables[0].rows, vec![vec!["T1A".to_string(), "T1B".to_string()]]);
        assert_eq!(ctx.tables[1].rows, vec![vec!["T2A".to_string()]]);
    }

    #[test]
    fn empty_document_yields_empty_title_and_no_tables() {
        let ctx = source_for(Document::default(), 7, false).current().unwrap();
        assert_eq!(ctx.title, "");
        assert!(ctx.text.is_empty());
        assert!(ctx.tables.is_empty());
        assert_eq!(ctx.selection, None);
        assert_eq!(ctx.revision, 7);
    }
}
