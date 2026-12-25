//! 무엇이 바뀌는지 보이고 가져올 섹션을 고르는 화면. 파일에서 가져올 때와 저장 칸에서 가져올 때 함께 쓴다.

use std::collections::BTreeSet;

use serde_json::Value;
use tasty_settings_share::current_platform;
use tasty_settings_share::doc::SectionKind;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ShareImportAction, ShareImportCause, ShareImportKind, ShareImportPhase, ShareImportRow,
    ShareImportView, SharePage, share_import,
};

use super::result::Preview;
use super::{Waiting, copy, kinds};
use crate::app::plugins::plugin_file_lifecycle::Failure;

#[derive(Debug)]
enum ImportPhase {
    Choose,
    Importing {
        ticket: u64,
        since: Waiting,
    },
    Failed(ShareImportCause),
    /// 달라진 섹션의 id.
    Updated(Vec<String>),
}

/// 미리보기 하나와 고른 섹션.
#[derive(Debug)]
pub(in crate::view::settings::ui) struct ImportPane {
    preview: Preview,
    pub(in crate::view::settings::ui) picked: BTreeSet<String>,
    phase: ImportPhase,
    reveal: bool,
}

impl ImportPane {
    /// 가져올 수 있는 섹션을 모두 고른 채로 연다.
    pub(in crate::view::settings::ui) fn new(preview: Preview) -> Self {
        Self {
            picked: ready(&preview.rows).collect(),
            preview,
            phase: ImportPhase::Choose,
            reveal: false,
        }
    }

    /// `page`는 이 화면을 연 페이지, `session`은 화면을 새로 열 때마다 다른 값이다.
    pub(in crate::view::settings::ui) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        page: SharePage,
        title: &str,
        session: u64,
    ) -> Option<ShareImportAction> {
        let phase = match &mut self.phase {
            ImportPhase::Choose => ShareImportPhase::Choose,
            ImportPhase::Importing { since, .. } => {
                ShareImportPhase::Importing(since.shown_late(ui, th))
            }
            ImportPhase::Failed(cause) => ShareImportPhase::Failed(cause),
            ImportPhase::Updated(sections) => ShareImportPhase::Updated(sections),
        };
        let view = ShareImportView {
            page,
            title,
            source: &self.preview.name,
            here: current_platform().as_str(),
            rows: &self.preview.rows,
            phase,
            session,
            reveal: std::mem::take(&mut self.reveal),
        };
        share_import(ui, th, copy(), view, &mut self.picked)
    }

    pub(in crate::view::settings::ui) fn is_importing(&self) -> bool {
        matches!(self.phase, ImportPhase::Importing { .. })
    }

    /// 이 번호로 부탁한 가져오기를 기다리는지.
    pub(in crate::view::settings::ui) fn waits_for(&self, asked: u64) -> bool {
        matches!(self.phase, ImportPhase::Importing { ticket, .. } if ticket == asked)
    }

    /// 지금 가져오기를 시작할 수 있는지.
    pub(in crate::view::settings::ui) fn can_start(&self) -> bool {
        !self.is_importing() && !self.picked.is_empty()
    }

    /// `ticket`으로 부탁할 섹션과, 보이고 있는 미리보기의 결과.
    pub(in crate::view::settings::ui) fn start(
        &mut self,
        ticket: u64,
    ) -> (Vec<SectionKind>, Value) {
        self.phase = ImportPhase::Importing {
            ticket,
            since: Waiting::default(),
        };
        (kinds(&self.picked), self.preview.report.clone())
    }

    pub(in crate::view::settings::ui) fn fail(&mut self, cause: ShareImportCause) {
        self.phase = ImportPhase::Failed(cause);
        self.reveal = true;
    }

    /// 달라진 미리보기로 바꾼다. 고른 섹션 가운데 아직 가져올 수 있는 것만 고른 채로 둔다.
    pub(in crate::view::settings::ui) fn renew(&mut self, error: Failure) {
        let changed = error.details["changed_sections"].as_array();
        let changed = changed
            .into_iter()
            .flatten()
            .filter_map(|id| Some(id.as_str()?.to_owned()))
            .collect();
        self.preview = Preview::named(std::mem::take(&mut self.preview.name), error.details);
        let ready: BTreeSet<String> = ready(&self.preview.rows).collect();
        self.picked.retain(|id| ready.contains(id));
        // 가져올 것이 하나도 없으면 화면이 그렇다고 말한다.
        self.phase = if ready.is_empty() {
            ImportPhase::Choose
        } else {
            ImportPhase::Updated(changed)
        };
        self.reveal = true;
    }
}

fn ready(rows: &[ShareImportRow]) -> impl Iterator<Item = String> {
    rows.iter()
        .filter(|row| matches!(row.kind, ShareImportKind::Ready(_)))
        .map(|row| row.id.clone())
}
