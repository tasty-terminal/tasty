//! 저장하지 않은 편집이 있을 때의 질문. 창의 Save를 부탁하고 끝나면 눌렀던 일을 잇는다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ShareUnsaved, ShareUnsavedPhase, hub_page_left, hub_popup_closed_by_key, share_unsaved,
    share_unsaved_height,
};

use super::{SettingsUiState, ShareNext, ShareState, Waiting, copy, outcome, t};
use crate::adapters::ui::popup::{
    PopupChrome, PopupContentMargin, PopupCx, PopupDecl, PopupDef, PopupDragHandle, PopupId,
    PopupOutsideClick, PopupShell, popup_size,
};

/// 저장하지 않은 편집을 묻는 팝업 id.
pub(crate) const UNSAVED_POPUP_ID: PopupId = "settings_share_unsaved";

/// 저장하지 않은 편집을 묻는 팝업. 크기는 열 때 문구에 맞춰 다시 정한다.
pub(crate) fn unsaved_popup_def() -> PopupDef {
    PopupDef {
        id: UNSAVED_POPUP_ID,
        keymap: None,
        decl: PopupDecl {
            outside_click: PopupOutsideClick::Ignore,
            shell: PopupShell::Panel,
            chrome: PopupChrome::Headless,
            drag_handle: PopupDragHandle::None,
            content_margin: PopupContentMargin::None,
            ..crate::adapters::ui::popup::defs::host_decl(popup_size(egui::vec2(440.0, 160.0)))
        },
        title_key: "settings.share.unsaved_title",
        title_fn: None,
        sizer: None,
        drag_region: None,
        draw_fn: crate::adapters::ui::popup::drawn_by_view,
        fullscreen_stage: None,
        on_open: None,
        on_close: None,
        #[cfg(debug_assertions)]
        debug_payload: None,
    }
}

/// 질문의 답. 취소는 아무 일도 하지 않으므로 남기지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ShareAnswer {
    Discard(ShareNext),
    /// 질문은 저장이 끝날 때까지 남는다.
    Save,
}

/// 저장하지 않은 편집을 묻는 질문.
pub(super) struct Asking {
    pub(super) next: ShareNext,
    pub(super) phase: AskPhase,
    /// 저장 버튼에 처음 포커스를 주었다.
    pub(super) focused: bool,
    /// 스크롤하지 않고 모두 보이는 높이. 내용이 바뀌면 다시 잰다.
    pub(super) natural: Option<f32>,
    /// 팝업을 맞춘 창 높이와 크기. 창 크기가 바뀌면 다시 맞춘다.
    pub(super) fitted: Option<(f32, egui::Vec2)>,
}

pub(super) enum AskPhase {
    Ask,
    /// 부탁한 저장이 끝나기를 기다린다.
    Saving(Waiting),
    /// 저장하지 못했다. 일부만 저장했으면 남은 편집의 이름이 있다.
    Failed {
        left: Vec<String>,
        /// 시스템이 준 문구.
        words: Option<String>,
    },
}

/// 저장하지 못한 편집이 창에 남았다.
#[derive(Debug, Default)]
pub(crate) struct SaveFailure {
    /// 이번 저장에서 일부만 저장했으면 남은 편집. 하나도 저장하지 못했으면 비어 있다.
    pub(crate) left: Vec<EditPart>,
    /// 시스템이 준 문구.
    pub(crate) words: Option<String>,
}

/// 따로 저장되는 편집의 조각. 순서는 설정 탭의 순서다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditPart {
    /// 워크스페이스 카테고리 끄기.
    Categories,
    PluginShortcuts,
    Extensions,
    Detectors,
    Handlers,
    Hooks,
}

impl EditPart {
    fn name(self) -> String {
        match self {
            Self::Categories => return outcome::categories_name(),
            Self::PluginShortcuts => t("settings.share.part_plugin_shortcuts"),
            Self::Extensions => t("settings.file_handler.sub.extension_mapping"),
            Self::Detectors => t("settings.file_handler.sub.detectors"),
            Self::Handlers => t("settings.file_handler.sub.handlers"),
            Self::Hooks => t("settings.file_handler.sub.hook_handlers"),
        }
        .to_owned()
    }
}

impl Asking {
    pub(super) fn new(next: ShareNext) -> Self {
        Self {
            next,
            phase: AskPhase::Ask,
            focused: false,
            natural: None,
            fitted: None,
        }
    }

    fn enter(&mut self, phase: AskPhase) {
        self.phase = phase;
        self.focused = false;
        self.natural = None;
    }

    fn is_saving(&self) -> bool {
        matches!(self.phase, AskPhase::Saving(_))
    }

    /// 지금 그릴 내용.
    fn shown(&mut self, ui: &egui::Ui, th: &Theme) -> ShareUnsavedPhase<'_> {
        match &mut self.phase {
            AskPhase::Ask => ShareUnsavedPhase::Ask,
            AskPhase::Saving(since) => ShareUnsavedPhase::Saving(since.shown_late(ui, th)),
            AskPhase::Failed { left, words } => ShareUnsavedPhase::Failed {
                left,
                words: words.as_deref(),
            },
        }
    }
}

impl SettingsUiState {
    /// 질문의 답. 고른 테마를 제거하는 동안의 저장은 푸터의 Save처럼 끝나기를 기다린다.
    pub(super) fn take_share_answer(&mut self) -> Option<ShareAnswer> {
        let waits = self.removes_picked_theme();
        self.share
            .answer
            .take_if(|answer| !(waits && matches!(answer, ShareAnswer::Save)))
    }

    /// 물을 것이 있으면 팝업을 열고, 내용이나 창 크기가 바뀌면 크기를 다시 맞춘다.
    pub(in crate::view::settings::ui) fn open_share_question(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
    ) {
        let Some(asking) = &mut self.share.asking else {
            return;
        };
        let width = th.info_modal_width().value();
        let natural = match asking.natural {
            Some(height) => height,
            None => {
                let before = asking.next.before();
                let phase = asking.shown(ui, th);
                let height = share_unsaved_height(ui, th, copy(), before, phase, width).ceil();
                *asking.natural.insert(height)
            }
        };
        // Hub 질문과 같은 계산이다. 제목 표시줄 아래에서 위아래 여백을 남기고, 넘치는 내용은 팝업 안에서 스크롤한다.
        let window = ui.ctx().viewport_rect().height() - th.titlebar_height.value();
        let height = natural.min((window - 2.0 * th.spacing_lg.value()).max(0.0));
        let size = egui::vec2(width, height);
        if let Some(popup) = self.popups.get_mut(UNSAVED_POPUP_ID)
            && asking.fitted != Some((window, size))
        {
            asking.fitted = Some((window, size));
            popup.set_needed_size(size);
            popup.request_center = true;
        }
        if self.popups.is_open(UNSAVED_POPUP_ID) {
            return;
        }
        // intent-exempt: 설정 창 내부 PopupManager 의 sub-popup open(충돌 팝업과 같은 경로).
        self.popups.open_centered_focused(
            UNSAVED_POPUP_ID,
            tasty_model::popup_kind::PopupScope::Window,
        );
    }
}

impl ShareState {
    /// 질문 팝업의 내용. 팝업을 닫아야 하면 참이다.
    pub(in crate::view::settings::ui) fn draw_question(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        cx: &mut PopupCx<'_>,
    ) -> bool {
        use crate::adapters::ui::popup::key_input::keys::BasicKey;
        let Some(asking) = &mut self.asking else {
            return true;
        };
        let focus = !std::mem::replace(&mut asking.focused, true);
        let before = asking.next.before();
        let mut answer = share_unsaved(ui, th, copy(), before, asking.shown(ui, th), focus);
        if asking.is_saving() {
            // 저장이 끝나야 질문이 끝난다.
            cx.keys.consume(BasicKey::Escape);
            return false;
        }
        // 포커스를 받은 버튼은 Enter를 스스로 처리한다. 빈 곳을 눌러 포커스가 없을 때만 저장으로 읽는다.
        if answer.is_none()
            && !focus
            && ui.memory(|memory| memory.focused().is_none())
            && cx.keys.consume(BasicKey::Confirm)
        {
            answer = Some(ShareUnsaved::Save);
        }
        match answer {
            None => return false,
            Some(ShareUnsaved::Save) => {
                asking.enter(AskPhase::Saving(Waiting::default()));
                self.answer = Some(ShareAnswer::Save);
                ui.ctx().request_repaint();
                return false;
            }
            Some(ShareUnsaved::Discard) => {
                let next = self.asking.take().map(|asking| asking.next);
                self.answer = next.map(ShareAnswer::Discard);
            }
            Some(ShareUnsaved::Cancel) => {
                let by_key = !ui.input(|input| input.pointer.any_released());
                self.cancel_question(ui.ctx(), by_key);
            }
        }
        true
    }

    /// 답하지 않고 닫힌 질문은 취소다.
    pub(in crate::view::settings::ui) fn question_closed(&mut self, ctx: &egui::Context) {
        self.cancel_question(ctx, true);
    }

    fn cancel_question(&mut self, ctx: &egui::Context, by_key: bool) {
        let asked = self.asking.take_if(|asking| !asking.is_saving());
        // 저장 화면은 질문을 키로 닫았을 때만 포커스를 저장 버튼으로 되돌린다.
        if asked.is_some_and(|asked| matches!(asked.next, ShareNext::SaveSlot(_))) {
            if by_key {
                hub_popup_closed_by_key(ctx);
            } else {
                hub_page_left(ctx);
            }
        }
    }

    /// 가져오려던 저장 칸의 미리보기를 버렸으면 물을 까닭도 없다. 이미 맡긴 저장은 끝까지 한다.
    pub(super) fn withdraw_slot_import(&mut self) {
        self.asking
            .take_if(|asking| asking.next == ShareNext::ImportSlot && !asking.is_saving());
    }

    /// 저장하려던 화면이 사라졌다. 앱에 맡긴 저장은 끝까지 기다린다.
    pub(super) fn withdraw_slot_save(&mut self, is_open: impl Fn(u64) -> bool) {
        self.asking.take_if(|asking| match &asking.next {
            ShareNext::SaveSlot(ask) => !is_open(ask.screen) && !asking.is_saving(),
            _ => false,
        });
    }

    /// 부탁한 저장이 끝났다. 저장했으면 눌렀던 일을 이어 가고, 못 했으면 질문이 그 이유를 보인다.
    pub(in crate::view::settings) fn saved(&mut self, saved: Result<(), SaveFailure>) {
        let Some(asking) = &mut self.asking else {
            return;
        };
        match saved {
            Ok(()) => self.press = self.asking.take().map(|asking| asking.next),
            Err(SaveFailure { left, words }) => asking.enter(AskPhase::Failed {
                left: left.into_iter().map(EditPart::name).collect(),
                words,
            }),
        }
    }

    /// 저장을 거둔 창이 스스로 이유를 보인다. 질문은 닫는다.
    pub(in crate::view::settings) fn drop_question(&mut self) {
        self.asking = None;
    }
}
