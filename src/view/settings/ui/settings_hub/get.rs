//! 저장 칸에서 받아 이 컴퓨터에 가져온다. 받은 문서로 미리보기를 만들고, 고른 섹션을 파일에서 가져올 때와 같은 작업에
//! 맡긴다. 화면을 떠나거나 로그아웃하면 아직 가져오지 않은 문서는 바로 버린다.

use serde_json::Value;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{HubFocus, HubResultKind, ShareImportAction, SharePage, ShareWait};

use super::super::settings_share::outcome::slot_import_result;
use super::super::settings_share::result::{self, slot_cause};
use super::super::settings_share::{ImportEnd, ImportPane, ShareNext, Waiting, import_end};
use super::super::{GeneralSubTab, SettingsUiState};
use super::HubState;
use crate::app::hub_account::{Listed, SlotDocument};
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::app::settings::settings_share::{ImportFrom, ShareRequest, ShareResult};
use crate::i18n::t_fmt;

pub(super) enum Get {
    /// 받은 문서의 미리보기를 만든다.
    Listing { ticket: u64, document: SlotDocument },
    Open {
        document: SlotDocument,
        pane: Box<ImportPane>,
    },
}

impl HubState {
    /// 가져오기 화면이 열려 있으면 그리고 참을 준다.
    pub(super) fn draw_get(&mut self, ui: &mut egui::Ui, th: &Theme) -> bool {
        let Some(Get::Open { document, pane }) = &mut self.get else {
            return false;
        };
        let n = document.origin.slot.n;
        let title = t_fmt("settings.hub.get_screen", &n.to_string());
        match pane.draw(ui, th, SharePage::Hub, &title, self.session) {
            Some(ShareImportAction::Back) => {
                self.close_get();
                ui.ctx().request_repaint();
            }
            Some(ShareImportAction::Import) => self.press = Some(ShareNext::ImportSlot),
            // 받은 문서는 바뀌지 않으므로 이 화면에는 다시 고르거나 읽는 버튼이 없다.
            Some(ShareImportAction::ChooseAnother | ShareImportAction::ReadAgain) | None => {}
        }
        true
    }

    /// 가져오기 화면을 닫고 저장 칸으로 돌아간다.
    fn close_get(&mut self) {
        if let Some(Get::Open { document, .. }) = self.get.take() {
            self.focus_on(HubFocus::Get(document.origin.slot.n));
        }
    }

    /// 적용을 맡기지 않은 문서와 미리보기를 버린다. 맡긴 가져오기만 끝까지 기다린다.
    pub(super) fn drop_received(&mut self) {
        self.get.take_if(|get| match get {
            Get::Listing { .. } => true,
            Get::Open { pane, .. } => !pane.is_importing(),
        });
    }

    /// 가져오기 화면이 열려 있는지.
    pub(in crate::view::settings::ui) fn has_preview(&self) -> bool {
        matches!(self.get, Some(Get::Open { .. }))
    }

    /// 받는 칸. 미리보기를 만드는 동안에도 같은 표시가 이어진다.
    pub(super) fn getting(&mut self, ui: &egui::Ui, th: &Theme) -> Option<(u8, ShareWait)> {
        let listing = match &self.get {
            Some(Get::Listing { document, .. }) => Some(document.origin.slot.n),
            _ => None,
        };
        let n = self.state.getting.or(listing);
        if self.getting.as_ref().map(|(n, _)| *n) != n {
            self.getting = n.map(|n| (n, Waiting::default()));
        }
        self.getting
            .as_mut()
            .map(|(n, since)| (*n, since.shown_late(ui, th)))
    }

    /// 이 화면에서 누른 것. 저장하지 않은 편집을 정리한 뒤에 이어 간다.
    pub(in crate::view::settings::ui) fn take_press(&mut self) -> Option<ShareNext> {
        self.press.take()
    }

    pub(in crate::view::settings::ui) fn proceed_get(&mut self, listed: Listed, n: u8) {
        if matches!(&self.get, Some(Get::Open { .. })) {
            return;
        }
        self.get = None;
        self.asks.get = Some((listed, n));
    }

    /// 화면에서 고른 섹션을 가져오는 부탁.
    fn start_import(&mut self, ticket: u64) -> Option<ShareRequest> {
        let Some(Get::Open { document, pane }) = &mut self.get else {
            return None;
        };
        if !pane.can_start() {
            return None;
        }
        let (sections, preview) = pane.start(ticket);
        self.asks.importing = true;
        Some(ShareRequest::Import {
            ticket,
            from: ImportFrom::Slot(document.clone()),
            sections,
            preview,
        })
    }

    /// 미리보기를 만들었다. 만들지 못했으면 화면을 열지 않고 저장 칸 위의 알림으로 남긴다.
    fn listed(&mut self, document: SlotDocument, result: Result<Value, Failure>) {
        let name = document.origin.slot.name.clone().unwrap_or_else(|| {
            let n = document.origin.slot.n.to_string();
            t_fmt("settings.hub.slot", &n)
        });
        match result::read(name, result) {
            Ok(preview) => {
                self.session += 1;
                let pane = Box::new(ImportPane::new(preview));
                self.get = Some(Get::Open { document, pane });
            }
            Err(error) => {
                let kind = HubResultKind::ImportFailed(slot_cause(error));
                self.asks.imported.push((document.origin, kind));
            }
        }
    }
}

impl SettingsUiState {
    /// 칸의 문서를 받았다. 그사이 페이지를 떠났으면 버린다.
    pub(in crate::view::settings) fn accept_hub_document(&mut self, document: SlotDocument) {
        if !self.shows_hub_page() || self.hub.save.is_some() {
            return;
        }
        let ticket = self.share.ticket();
        self.share.request(ShareRequest::Read {
            ticket,
            from: ImportFrom::Slot(document.clone()),
        });
        self.hub.get = Some(Get::Listing { ticket, document });
    }

    /// 다른 페이지로 갔으면 아직 가져오기를 맡기지 않은 문서를 버린다.
    pub(in crate::view::settings::ui) fn leave_hub_page(&mut self) {
        if self.shows_hub_page() {
            return;
        }
        self.hub.drop_received();
        self.hub.focus = None;
        self.hub.save_after = None;
        self.hub.left = true;
        self.hub.to_top = false;
        self.hub.asks.leave_get |= self.hub.state.getting.is_some();
    }

    pub(in crate::view::settings::ui) fn proceed_slot_import(&mut self) {
        let ticket = self.share.ticket();
        if let Some(request) = self.hub.start_import(ticket) {
            self.share.request(request);
        }
    }

    /// 이 번호가 칸에서 가져오는 일이면 결과를 받고 참을 준다.
    pub(in crate::view::settings::ui) fn accept_slot_share(
        &mut self,
        ticket: u64,
        result: &mut Option<ShareResult>,
    ) -> bool {
        let mine = match &self.hub.get {
            Some(Get::Listing { ticket: asked, .. }) => *asked == ticket,
            Some(Get::Open { pane, .. }) => pane.waits_for(ticket),
            None => false,
        };
        if !mine {
            return false;
        }
        let Some(ShareResult::Imported(result)) = result.take() else {
            return true;
        };
        match self.hub.get.take() {
            Some(Get::Listing { document, .. }) => self.hub.listed(document, result),
            open => {
                self.hub.get = open;
                self.slot_imported(import_end(result));
            }
        }
        true
    }

    fn slot_imported(&mut self, end: ImportEnd) {
        let visible = self.shows_hub_page();
        let Some(Get::Open { document, pane }) = &mut self.hub.get else {
            return;
        };
        // 받은 칸을 버린 뒤에는 이 칸의 화면에서 다시 하게 두지 않고 페이지의 알림으로 남긴다.
        let here = visible && document.origin.dropped == self.hub.state.dropped;
        let kept = slot_import_result(&end);
        let end = match end {
            ImportEnd::Changed(error) if here => return pane.renew(error),
            ImportEnd::Failed(cause) if here => return pane.fail(cause),
            end => end,
        };
        let origin = document.origin.clone();
        self.hub.close_get();
        match end {
            ImportEnd::Unsure => {
                self.share.unsure(!visible);
                // 끝났는지 모른다는 알림은 가져오기 / 내보내기에만 있다.
                if visible {
                    self.general_sub_tab = GeneralSubTab::ImportExport;
                    self.l2_filter.clear();
                }
            }
            // 알릴 것이 있는 성공은 이 페이지가 보일 때만 성공 토스트도 띄운다.
            ImportEnd::Imported(toast, _) if visible || kept.is_none() => self.share.tell(toast),
            _ => {}
        }
        if let Some(kind) = kept {
            self.hub.asks.imported.push((origin, kind));
        }
    }
}
