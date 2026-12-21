//! Non-interactive source preview for content-mirrored documents. The native
//! browser stays hidden and never acquires the keyboard or pointer.
use crate::app::files::local_reads::{self, PreviewData, Query, ReadRequests};
use std::path::PathBuf;

pub(crate) struct Preview {
    path: PathBuf,
    grant: u64,
    revision: u64,
    query: Option<Query<PreviewData>>,
    text: Option<String>,
}

impl Preview {
    pub(super) fn new(path: PathBuf, grant: u64, revision: u64) -> Self {
        Self {
            query: Some(local_reads::preview(path.clone(), 1)),
            path,
            grant,
            revision,
            text: None,
        }
    }
    pub(super) fn matches(&self, path: &std::path::Path, grant: u64, revision: u64) -> bool {
        self.revision == revision && self.grant == grant && self.path == path
    }
    pub(crate) fn poll(&mut self, owner: &mut ReadRequests) -> bool {
        let Some(result) = self.query.as_mut().and_then(|q| q.poll(owner)) else {
            return false;
        };
        self.query = None;
        if let Ok(PreviewData::Text(text)) = result {
            self.text = Some(text);
        }
        true
    }
    pub(super) fn draw(&self, ui: &mut egui::Ui) {
        ui.add(
            egui::Label::new(self.path.to_string_lossy())
                .truncate()
                .selectable(false),
        );
        ui.separator();
        let Some(text) = &self.text else {
            ui.label(crate::i18n::t(if self.query.is_some() {
                "explorer.preview.loading"
            } else {
                "explorer.preview.unreadable"
            }));
            return;
        };
        for line in text.lines() {
            if ui.available_height() <= 0.0 {
                break;
            }
            let line = if let Some(title) = line.strip_prefix("# ") {
                egui::RichText::new(title).heading()
            } else {
                egui::RichText::new(line).monospace()
            };
            ui.add(egui::Label::new(line).wrap().selectable(false));
        }
    }
}

#[test]
fn a_preview_is_bound_to_its_document_revision_and_grant() {
    let path = std::path::Path::new("example.md");
    let preview = Preview::new(path.into(), 4, 9);
    assert!(preview.matches(path, 4, 9));
    assert!(!preview.matches(path, 4, 10));
    assert!(!preview.matches(path, 5, 9));
    assert!(!preview.matches(std::path::Path::new("other.md"), 4, 9));
}
