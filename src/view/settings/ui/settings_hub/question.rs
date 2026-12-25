//! 되돌릴 수 없는 일을 하기 전에 묻는 팝업. 한 번에 하나이고, 맡긴 일이 끝나거나 바탕이 달라지면 닫힌다.

use tasty_hub_account::{Mode, RecordsProblem};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubFocus, HubForget, HubPopup, HubPopupPress, HubPopupStep, HubReason, HubSlot, HubUnsureAsk,
    ShareWait, hub_popup, hub_popup_closed_by_key, hub_popup_height,
};

use super::super::SettingsUiState;
use super::super::settings_share::{Waiting, copy};
use super::passphrase::{KeyPopup, Passphrase, key_step};
use super::recovery::{Recover, StartOver, asks_about_unsure, unsure_height, unsure_step};
use super::save::SaveQuestion;
use super::{HubState, page};
use crate::adapters::ui::popup::key_input::keys::BasicKey;
use crate::adapters::ui::popup::{
    PopupChrome, PopupContentMargin, PopupCx, PopupDecl, PopupDef, PopupDragHandle, PopupId,
    PopupOutsideClick, PopupShell, popup_size,
};
use crate::app::hub_account::{
    DamagedSlot, ForgetStep, HubAccountState, HubAsks, KeyStep, KeyTold, Listed, LoginState,
    SignOutStep,
};

pub(crate) const QUESTION_POPUP_ID: PopupId = "settings_hub_question";

/// 크기는 열 때 문구에 맞춰 다시 정한다.
pub(crate) fn question_popup_def() -> PopupDef {
    PopupDef {
        id: QUESTION_POPUP_ID,
        keymap: None,
        decl: PopupDecl {
            outside_click: PopupOutsideClick::Ignore,
            shell: PopupShell::Panel,
            chrome: PopupChrome::Headless,
            drag_handle: PopupDragHandle::None,
            content_margin: PopupContentMargin::None,
            ..crate::adapters::ui::popup::defs::host_decl(popup_size(egui::vec2(440.0, 160.0)))
        },
        title_key: "settings.hub.l2",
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

pub(super) enum Question {
    SignOut,
    /// 손상된 기록을 지운다.
    DeleteRecord,
    /// 이 목록의 칸을 비운다.
    Clear(Listed, HubSlot),
    /// 이 계정의 기록을 이 컴퓨터에서 지우고 Hub의 지금 상태를 받아들인다. 칸의 행에서 물었으면 그 번호가 있다.
    Forget(Listed, Option<u8>),
    /// 이 번호의 저장 화면이 이 칸에 보내기 전에 묻는다.
    Save(u64, u8, SaveQuestion),
    /// 공유 암호의 작업.
    Passphrase(Passphrase),
    /// 새 복구 키를 보인다. 묻는 것이 아니라 간직했다고 할 때까지 있는 화면이다.
    NewKey(KeyPopup),
    /// 암호를 잊어 복구 키를 묻는다.
    Recover(Recover),
    /// 저장 칸을 모두 비운다.
    StartOver(StartOver),
    /// 암호의 변경이 되었는지 모른다. 이 버튼으로 시작한 작업이다.
    Unsure(HubFocus),
}

/// 맡긴 일이 어디까지 왔는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    Ask,
    Working,
    /// 하지 못한 까닭. 시스템이 준 문구다.
    Failed(String),
    /// 암호의 작업이 바뀌지 않은 까닭.
    Told(KeyTold),
    /// 이 칸들을 비울지 묻는다. 비우다 멈춘 까닭이 함께 있을 수 있다.
    Damaged(Vec<DamagedSlot>, Option<HubReason>),
    /// 되었는지 확인하려면 할 일과, 확인하는 중인지.
    Unsure {
        ask: HubUnsureAsk,
        checking: bool,
    },
}

pub(super) struct Asking {
    pub(super) question: Question,
    since: Waiting,
    /// 지금 단계의 첫 버튼에 포커스를 주었다.
    focused: bool,
    /// 지금 내용이 모두 보이는 높이.
    natural: Option<f32>,
    /// 팝업을 마지막으로 맞춘 창의 높이와 팝업의 크기.
    fitted: Option<(f32, egui::Vec2)>,
    /// 마지막으로 본 단계.
    pub(super) step: Step,
}

impl Asking {
    pub(super) fn new(question: Question) -> Self {
        Self {
            question,
            since: Waiting::default(),
            focused: false,
            natural: None,
            fitted: None,
            step: Step::Ask,
        }
    }

    /// 지금 단계의 첫 자리에 포커스를 다시 준다.
    pub(super) fn focus_again(&mut self) {
        self.focused = false;
    }

    fn enter(&mut self, step: Step) {
        if self.step != step {
            if let Question::Passphrase(passphrase) = &mut self.question {
                passphrase.enter(&step);
            }
            self.step = step;
            self.since = Waiting::default();
            self.focused = false;
            self.natural = None;
        }
    }

    /// 하는 중이라는 말을 보일지.
    pub(super) fn progress(&mut self, ui: &egui::Ui, th: &Theme) -> ShareWait {
        match self.step {
            Step::Working | Step::Unsure { checking: true, .. } => self.since.shown_late(ui, th),
            _ => ShareWait { shown: false },
        }
    }

    /// 스크롤하지 않고 모두 보이는 높이.
    fn height(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        width: f32,
        (state, saving_key): (&HubAccountState, bool),
    ) -> f32 {
        let wait = self.progress(ui, th);
        let height = match &mut self.question {
            Question::Passphrase(passphrase) => {
                passphrase.height(ui, th, (&self.step, wait), width)
            }
            Question::NewKey(popup) => {
                KeyPopup::height(ui, th, popup.view(state, saving_key), width)
            }
            Question::Recover(recover) => recover.height(ui, th, width),
            Question::StartOver(start_over) => start_over.height(ui, th, (&self.step, wait), width),
            Question::Unsure(_) => unsure_height(ui, th, state, (&self.step, wait), width),
            _ => match (self.natural, self.popup(wait)) {
                (Some(height), _) => height,
                (None, Some(popup)) => hub_popup_height(ui, th, copy(), popup, width),
                (None, None) => 0.0,
            },
        };
        let height = height.ceil();
        self.natural = Some(height);
        height
    }

    fn draw(&mut self, ui: &mut egui::Ui, th: &Theme, focus: bool) -> Option<HubPopupPress> {
        let wait = self.progress(ui, th);
        match &mut self.question {
            Question::Passphrase(passphrase) => passphrase.draw(ui, th, (&self.step, wait), focus),
            Question::Recover(recover) => recover.draw(ui, th, focus),
            Question::StartOver(start_over) => start_over.draw(ui, th, (&self.step, wait), focus),
            _ => hub_popup(ui, th, copy(), self.popup(wait)?, focus),
        }
    }

    /// 제목과 말, 버튼 둘로 된 팝업. 칸이 있는 팝업은 스스로 그린다.
    fn popup(&self, wait: ShareWait) -> Option<HubPopup<'_>> {
        let step = match &self.step {
            Step::Ask | Step::Told(_) | Step::Damaged(..) | Step::Unsure { .. } => {
                HubPopupStep::Ask
            }
            Step::Working => HubPopupStep::Working(wait),
            Step::Failed(words) => HubPopupStep::Failed(words),
        };
        Some(match &self.question {
            Question::Clear(_, slot) => HubPopup::Clear(slot),
            Question::Forget(listed, _) => {
                HubPopup::Forget(match listed.snapshot.reported_mode() {
                    Some(Mode::Encrypted) => HubForget::Encrypted,
                    Some(Mode::Plain) => HubForget::Plain,
                    None => HubForget::Nothing,
                })
            }
            Question::SignOut => HubPopup::SignOut(step),
            Question::DeleteRecord => HubPopup::DeleteRecord(step),
            Question::Save(_, _, SaveQuestion::Loss(rows)) => HubPopup::Loss(rows),
            Question::Save(_, _, SaveQuestion::Replace(slot)) => HubPopup::Replace(slot),
            Question::Passphrase(_)
            | Question::NewKey(_)
            | Question::Recover(_)
            | Question::StartOver(_)
            | Question::Unsure(_) => return None,
        })
    }
}

impl Question {
    /// 부탁한 것은 App이 가져갈 때까지 이미 하는 중으로 본다.
    fn step(&self, state: &HubAccountState, asks: &HubAsks) -> Step {
        match self {
            Self::SignOut if asks.sign_out || state.sign_out == SignOutStep::Working => {
                Step::Working
            }
            Self::SignOut if asks.close_sign_out_failure => Step::Ask,
            Self::SignOut => page::sign_out_failure(state).map_or(Step::Ask, Step::Failed),
            Self::DeleteRecord if asks.forget_records || state.forget == ForgetStep::Working => {
                Step::Working
            }
            Self::DeleteRecord => match &state.forget {
                ForgetStep::ItemsKept(error) => Step::Failed(error.to_string()),
                _ => Step::Ask,
            },
            Self::Passphrase(_) | Self::StartOver(_) => key_step(state, asks),
            Self::Unsure(_) => unsure_step(state, asks),
            Self::Clear(..)
            | Self::Forget(..)
            | Self::Save(..)
            | Self::NewKey(_)
            | Self::Recover(_) => Step::Ask,
        }
    }

    /// 이 질문을 연 버튼.
    pub(super) fn asked_with(&self) -> HubFocus {
        match self {
            Self::SignOut => HubFocus::SignOut,
            Self::DeleteRecord => HubFocus::DeleteRecord,
            Self::Clear(_, slot) => HubFocus::Clear(slot.n),
            Self::Forget(_, from) => HubFocus::Forget(*from),
            Self::Save(_, n, _) => HubFocus::Save(*n),
            Self::Passphrase(passphrase) => passphrase.asked_with(),
            Self::NewKey(popup) => popup.asked_with(),
            Self::Recover(recover) => recover.asked_with(),
            Self::StartOver(start_over) => start_over.asked_with(),
            Self::Unsure(from) => *from,
        }
    }

    /// 확인한 일이 끝난 뒤 포커스를 받을 버튼을 앞의 것부터.
    fn focus_after(&self) -> Vec<HubFocus> {
        let row = match self {
            Self::Clear(_, slot) => Some(slot.n),
            Self::Forget(_, from) => *from,
            Self::SignOut
            | Self::DeleteRecord
            | Self::Save(..)
            | Self::Passphrase(_)
            | Self::NewKey(_)
            | Self::Recover(_)
            | Self::StartOver(_)
            | Self::Unsure(_) => None,
        };
        let mut buttons = vec![self.asked_with()];
        buttons.extend(row.map(HubFocus::Row));
        buttons.push(HubFocus::Again);
        buttons
    }

    /// 물을 까닭이 아직 있는지. `save`는 열려 있는 저장 화면이다.
    fn stands(
        &self,
        state: &HubAccountState,
        asks: &HubAsks,
        step: &Step,
        save: Option<u64>,
    ) -> bool {
        match self {
            Self::SignOut => matches!(state.login, LoginState::SignedIn { .. }),
            Self::DeleteRecord => {
                matches!(state.login, LoginState::Unusable(RecordsProblem::Damaged))
            }
            // 확인한 것과 다른 목록이 보이면 다시 물어야 한다.
            Self::Clear(listed, _) | Self::Forget(listed, _) => page::listed(state) == Some(listed),
            // 답한 뒤에 App이 지금 목록과 견주므로 목록이 새로 와도 그대로 묻는다.
            Self::Save(screen, ..) => save == Some(*screen),
            Self::Passphrase(passphrase) => passphrase.stands(state, step),
            Self::NewKey(popup) => popup.stands(state, asks),
            Self::Recover(recover) => recover.stands(state),
            Self::StartOver(start_over) => start_over.stands(state, step),
            Self::Unsure(_) => asks_about_unsure(state, asks),
        }
    }
}

impl HubState {
    /// 상태가 바뀐 뒤 질문을 맞춘다. 맡긴 일이 끝났으면 닫는다.
    pub(super) fn settle_question(&mut self) {
        self.turn_to_unsure();
        let Some(asking) = &mut self.asking else {
            return;
        };
        let save = self.save.as_ref().map(|save| save.number);
        let step = asking.question.step(&self.state, &self.asks);
        // 하던 일이 다시 묻는 단계로 돌아가는 일은 없다. 성공했거나, 파일만 남아 페이지의 알림이 까닭을 말한다.
        let ended = asking.step == Step::Working && step == Step::Ask;
        let stands = asking.question.stands(&self.state, &self.asks, &step, save);
        if stands && !ended {
            match &mut asking.question {
                Question::Passphrase(passphrase) => passphrase.follow(&self.state, &step),
                Question::Recover(recover) => recover.follow(&self.state),
                Question::StartOver(start_over) => start_over.follow(&self.state),
                _ => {}
            }
            asking.enter(step);
            return self.ask_for_the_right_key();
        }
        let Some(Asking { question, .. }) = self.asking.take() else {
            return;
        };
        let button = question.asked_with();
        match question {
            // 목록을 읽지 못한 페이지에서는 "다시 시도"가 먼저다.
            Question::NewKey(_) => self.focus_first(vec![HubFocus::Again, button]),
            Question::Passphrase(passphrase) if ended => self.passphrase_ended(&passphrase),
            Question::StartOver(_) if ended => {
                self.show_made_key(button);
            }
            Question::Unsure(_) if ended || self.is_settled() => {
                self.show_made_key(button);
            }
            question => {
                self.focus_on(button);
                self.asks.keys_moved = match &question {
                    Question::Passphrase(passphrase) => passphrase.moved_in(&self.state),
                    Question::Recover(recover) => recover.moved_in(&self.state),
                    Question::StartOver(start_over) => start_over.moved_in(&self.state),
                    _ => None,
                };
                if matches!(question, Question::Passphrase(_) | Question::StartOver(_)) {
                    self.asks.close_key_work = true;
                }
            }
        }
    }

    /// 확인하던 변경이 정해졌다.
    fn is_settled(&self) -> bool {
        self.state.keys.step == KeyStep::Idle
    }

    /// 새 암호까지 보냈는데 복구 키로 열리지 않았으면 그 키를 적은 화면으로 돌아간다.
    fn ask_for_the_right_key(&mut self) {
        let wrong = |asking: &mut Asking| {
            asking.step == Step::Told(KeyTold::Wrong)
                && matches!(&asking.question, Question::Passphrase(own) if own.is_recovering())
        };
        if let Some(Asking {
            question: Question::Passphrase(passphrase),
            ..
        }) = self.asking.take_if(wrong)
        {
            self.asks.close_key_work = true;
            self.ask(Question::Recover(passphrase.into_wrong_key(&self.state)));
        }
    }

    pub(super) fn question_mut(&mut self) -> Option<&mut Question> {
        self.asking.as_mut().map(|asking| &mut asking.question)
    }

    pub(in crate::view::settings::ui) fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// 팝업의 내용. 팝업을 닫아야 하면 참이다.
    pub(in crate::view::settings::ui) fn draw_question(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        cx: &mut PopupCx<'_>,
    ) -> bool {
        self.settle_question();
        let Some(asking) = &mut self.asking else {
            return true;
        };
        // 여는 패스에는 팝업이 아직 키를 받지 않아 글 칸이 받은 포커스를 잃는다. 키를 받는 첫 패스까지 기다린다.
        let focus = cx.focused && !asking.focused;
        asking.focused |= focus;
        if matches!(asking.question, Question::NewKey(_)) {
            return self.draw_new_key(ui, th, cx, focus);
        }
        if matches!(asking.question, Question::Unsure(_)) {
            return self.draw_unsure(ui, th, cx, focus);
        }
        let press = asking.draw(ui, th, focus);
        match &asking.step {
            // 끝나야 닫는다.
            Step::Working => {
                cx.keys.consume(BasicKey::Escape);
                return false;
            }
            Step::Failed(_) if ui.input(|input| input.focused) => match asking.question {
                Question::SignOut => self.asks.saw.sign_out = true,
                Question::DeleteRecord => self.asks.saw.forget = true,
                _ => {}
            },
            Step::Told(_) if ui.input(|input| input.focused) => self.asks.saw.key_told = true,
            _ => {}
        }
        match press {
            None => false,
            Some(HubPopupPress::Side) => {
                self.go_beside();
                ui.ctx().request_repaint();
                false
            }
            Some(HubPopupPress::Cancel) => {
                self.question_closed();
                true
            }
            Some(HubPopupPress::Confirm) => {
                let focus = asking.question.focus_after();
                match &mut asking.question {
                    Question::Passphrase(_) if matches!(asking.step, Step::Damaged(..)) => {
                        self.asks.clean_slots = true;
                    }
                    Question::Passphrase(passphrase) if passphrase.needs_recovery_key() => {
                        self.go_beside();
                    }
                    Question::Passphrase(passphrase) => {
                        self.asks.key = passphrase.ask(&self.state);
                    }
                    Question::Recover(_) => self.try_recovery_key(),
                    Question::StartOver(start_over) => {
                        self.asks.key = start_over.ask(&self.state);
                    }
                    Question::NewKey(_) | Question::Unsure(_) => {}
                    Question::SignOut => self.asks.sign_out = true,
                    Question::DeleteRecord => self.asks.forget_records = true,
                    // 페이지가 그 칸이나 목록 자리에 하는 중임을 보인다.
                    Question::Clear(listed, slot) => {
                        self.asks.clear = Some((listed.clone(), slot.n));
                        self.asking = None;
                        self.focus_first(focus);
                    }
                    Question::Save(screen, ..) => {
                        let screen = *screen;
                        self.asking = None;
                        self.answer_save(screen, true);
                    }
                    Question::Forget(listed, _) => {
                        self.asks.forget_account = Some(listed.clone());
                        self.asking = None;
                        self.focus_first(focus);
                    }
                }
                self.settle_question();
                ui.ctx().request_repaint();
                self.asking.is_none()
            }
        }
    }

    /// 팝업이 닫혔다. 아직 묻고 있었으면 버튼이 아니라 Esc로 닫은 것이다.
    pub(in crate::view::settings::ui) fn question_escaped(&mut self, ctx: &egui::Context) {
        match &self.asking {
            Some(asking) if matches!(asking.question, Question::Unsure(_)) => {
                self.unsure_escaped(ctx);
            }
            Some(_) => {
                hub_popup_closed_by_key(ctx);
                self.question_closed();
            }
            None => {}
        }
    }

    /// 취소했거나 답하지 않고 닫혔다. 보이던 실패도 지난 일이 된다.
    fn question_closed(&mut self) {
        let Some(asking) = self.asking.take_if(|asking| asking.step != Step::Working) else {
            return;
        };
        match (&asking.step, &asking.question) {
            (Step::Failed(_), Question::SignOut) => self.asks.close_sign_out_failure = true,
            (Step::Failed(_), Question::DeleteRecord) => self.asks.close_forget_failure = true,
            (Step::Told(_) | Step::Damaged(..), _) => self.asks.close_key_work = true,
            _ => {}
        }
        // 저장 화면은 스스로 포커스를 정한다.
        if let Question::Save(screen, ..) = asking.question {
            return self.answer_save(screen, false);
        }
        self.focus_on(asking.question.asked_with());
    }
}

impl SettingsUiState {
    /// 물을 것이 있으면 팝업을 열고, 내용이 바뀌면 크기를 다시 맞춘다.
    pub(in crate::view::settings::ui) fn open_hub_question(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
    ) {
        self.hub.settle_question();
        self.choose_key_file();
        let saving_key = self.hub.is_saving_key();
        let Some(asking) = &mut self.hub.asking else {
            // intent-exempt: 설정 창 내부 sub-popup close.
            self.popups.close(QUESTION_POPUP_ID);
            return;
        };
        let width = th.info_modal_width().value();
        let natural = asking.height(ui, th, width, (&self.hub.state, saving_key));
        // 팝업은 제목 표시줄 아래에 놓인다. 거기서 위아래 여백을 남기고, 넘치는 내용은 팝업 안에서 스크롤한다.
        let window = ui.ctx().viewport_rect().height() - th.titlebar_height.value();
        let height = natural.min((window - 2.0 * th.spacing_lg.value()).max(0.0));
        let size = egui::vec2(width, height);
        if let Some(popup) = self.popups.get_mut(QUESTION_POPUP_ID)
            && asking.fitted != Some((window, size))
        {
            asking.fitted = Some((window, size));
            popup.set_needed_size(size);
            popup.request_center = true;
        }
        if self.popups.is_open(QUESTION_POPUP_ID) {
            return;
        }
        // intent-exempt: 설정 창 내부 PopupManager 의 sub-popup open(충돌 팝업과 같은 경로).
        self.popups.open_centered_focused(
            QUESTION_POPUP_ID,
            tasty_model::popup_kind::PopupScope::Window,
        );
    }
}
