//! General › Tasty Hub. 로그인하고, 저장 칸을 보고, 기기 이름을 정한다.
//!
//! 그림과 문구 배치는 `tasty_ui_widgets`의 `hub_*`가 맡고, 로그인과 Hub의 일은 `app::hub_account`가 맡는다. 여기에는 화면의
//! 상태와 둘 사이의 연결만 둔다. 이 페이지에서 누른 것은 창의 Save와 관계없이 바로 한다.

mod browser_pages;
mod get;
mod page;
mod passphrase;
mod question;
mod recovery;
mod save;

use tasty_hub_account::{NewKey, RecordsProblem, parse_device_name};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubAction, HubDeviceCheck, HubDeviceView, HubFocus, HubNoticeId, HubPageView, HubResultKind,
    HubSlot, ShareWait, hub_page, hub_page_left,
};
use zeroize::Zeroizing;

use super::settings_share::{ShareNext, Toast, Waiting, copy};
use super::{GeneralSubTab, SettingsTab, SettingsUiState};
use crate::app::files::os_open::PrivateUri;
use crate::app::hub_account::{
    ForgetStep, HubAccountState, HubAsks, HubEvent, Listed, LoginState, SignInState, SlotsState,
};
use crate::clipboard::copy::CopyToast;
use get::Get;
use passphrase::KeyFile;
use question::{Asking, Question};
use recovery::StartOver;
use save::Save;

pub(crate) use question::{QUESTION_POPUP_ID, question_popup_def};

/// 사용자가 복사하려는 것.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::view::settings) enum Copied {
    /// 로그인 주소.
    Address(PrivateUri),
    RecoveryKey(NewKey),
}

impl Copied {
    /// 클립보드에 쓸 글과 그 토스트.
    pub(in crate::view::settings) fn text(&self) -> (Zeroizing<String>, CopyToast) {
        match self {
            Self::Address(address) => (
                Zeroizing::new(address.expose().to_owned()),
                CopyToast::HubSignInAddress,
            ),
            Self::RecoveryKey(key) => (
                key.recovery_key()
                    .map(|key| Zeroizing::new(key.to_text().to_string()))
                    .unwrap_or_default(),
                CopyToast::HubRecoveryKey,
            ),
        }
    }
}

/// 이 페이지의 상태. 설정 창이 열려 있는 동안 남는다.
#[derive(Default)]
pub(crate) struct HubState {
    asks: HubAsks,
    state: HubAccountState,
    /// 이 창에서 페이지를 연 적이 있다.
    opened: bool,
    /// 읽은 목록을 화면의 행으로 바꾼 것과 그 읽기의 번호.
    rows: Option<(u64, Vec<HubSlot>)>,
    /// 기기 이름 칸에 적은 글.
    device: String,
    reading: Waiting,
    /// 비우는 칸과 기다린 시간.
    clearing: Vec<(u8, Waiting)>,
    /// 저장하는 칸과 기다린 시간.
    saving: Vec<(u8, Waiting)>,
    /// 받는 칸과 기다린 시간.
    getting: Option<(u8, Waiting)>,
    get: Option<Get>,
    save: Option<Save>,
    /// 가져오기 화면을 연 횟수.
    session: u64,
    /// 저장하지 않은 편집을 정리한 뒤 이을 일.
    press: Option<ShareNext>,
    asking: Option<Asking>,
    focus: Option<FocusAsked>,
    /// 이 페이지가 아닌 화면을 그렸다.
    left: bool,
    copied: Option<Copied>,
    /// 새 복구 키를 둘 파일.
    key_file: Option<KeyFile>,
    /// 암호로 열리면 이어서 저장 화면을 열 칸.
    save_after: Option<u8>,
    /// 페이지를 맨 위로 올린다.
    to_top: bool,
}

/// 누른 버튼이 사라진 뒤에 포커스를 줄 버튼. 페이지가 드러나고 목록을 다 읽을 때까지 기다린다.
struct FocusAsked {
    /// 앞의 것이 없거나 꺼져 있으면 다음 것이다.
    buttons: Vec<HubFocus>,
    /// 기다리기 시작할 때 포커스가 있던 곳.
    from: Option<Option<egui::Id>>,
}

impl FocusAsked {
    /// 포커스를 줄 행의 칸을 비우거나 저장하는 중이다. 그동안 그 행에는 버튼이 없다.
    fn is_busy(&self, state: &HubAccountState) -> bool {
        self.buttons.iter().any(|button| match button {
            HubFocus::Row(n) => state.clearing.contains(n) || state.saving.contains(n),
            _ => false,
        })
    }

    /// 기다리는 사이 사용자가 포커스를 다른 곳으로 옮겼는지.
    fn is_late(&mut self, now: Option<egui::Id>) -> bool {
        let from = *self.from.get_or_insert(now);
        now.is_some() && now != from
    }
}

impl HubState {
    pub(in crate::view::settings) fn take_asks(&mut self) -> HubAsks {
        self.asks.save_screen = self.save_screen();
        std::mem::take(&mut self.asks)
    }

    pub(in crate::view::settings) fn take_copied(&mut self) -> Option<Copied> {
        self.copied.take()
    }

    /// App의 상태를 옮긴다. 바뀌었으면 참이다.
    pub(in crate::view::settings) fn accept(&mut self, state: &HubAccountState) -> bool {
        if self.state == *state {
            return false;
        }
        let was = std::mem::replace(&mut self.state, state.clone());
        let was_unsaved = was.names_unsaved;
        if self.state.dropped != was.dropped {
            self.drop_received();
        }
        // 앞 로그인의 칸에 저장하려던 것이다.
        if self.state.session != was.session {
            let shown = self.covers_the_slots_to_save();
            self.save = None;
            self.save_after = None;
            // 적던 암호와 복구 키, 앞 상태에 묶인 확인을 버린다. 되었는지 모르는 변경은 이어서 묻는다.
            self.turn_to_unsure();
            let typing = |asking: &mut Asking| {
                matches!(
                    asking.question,
                    Question::Passphrase(_) | Question::Recover(_) | Question::StartOver(_)
                )
            };
            if let Some(asking) = self.asking.take_if(typing) {
                self.focus_on(asking.question.asked_with());
            }
            // App은 화면을 닫으라는 말보다 상태를 먼저 준다. 누른 버튼은 화면과 함께 사라졌다.
            if shown {
                self.focus_on(self.first_button());
            }
        }
        // 적다 만 이름은 남긴다.
        if self.device == *was.device_name {
            self.device = self.state.device_name.to_string();
        }
        if !matches!(self.state.login, LoginState::Unread | LoginState::Reading) {
            self.reading = Waiting::default();
        }
        keep_waits(&mut self.clearing, &self.state.clearing);
        keep_waits(&mut self.saving, &self.state.saving);
        self.to_top |= self.state.names_unsaved != was_unsaved;
        self.settle_question();
        true
    }

    /// 화면을 그린다. `covered`는 팝업이나 파일 선택 창이 이 화면을 덮고 있는지다.
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, th: &Theme, covered: bool) {
        if !std::mem::replace(&mut self.opened, true) {
            self.asks.open = true;
        }
        if std::mem::take(&mut self.left) {
            hub_page_left(ui.ctx());
        }
        let to_top = std::mem::take(&mut self.to_top) && !covered;
        self.make_rows();
        if !covered {
            self.save_after_unlocking();
        }
        if self.draw_get(ui, th) || self.draw_save(ui, th, covered) {
            return;
        }
        self.ask_about_kept_items();
        if !covered {
            self.show_waiting_keys(ui);
        }
        // 방금 연 팝업도 이 화면을 덮는다.
        let covered = covered || self.asking.is_some();
        let getting = self.getting(ui, th);
        let wait = match self.state.login {
            LoginState::Unread | LoginState::Reading => self.reading.shown_late(ui, th),
            _ => ShareWait { shown: false },
        };
        let shown = |waits: &mut Vec<(u8, Waiting)>| -> Vec<_> {
            let waits = waits.iter_mut();
            waits
                .map(|(n, since)| (*n, since.shown_late(ui, th)))
                .collect()
        };
        let clearing = shown(&mut self.clearing);
        let saving = shown(&mut self.saving);
        let rows = page::Rows {
            slots: self.rows.as_ref().map_or(&[][..], |(_, rows)| rows),
            clearing: &clearing,
            saving: &saving,
            getting,
        };
        let store = page::store_failure(&self.state);
        // 다시 읽으면서 남은 항목도 지워 본다. 그 결과가 오기 전의 알림은 지난 것일 수 있다.
        let items_left = page::items_left(&self.state).filter(|_| !self.asks.open);
        let sign_out_failure =
            page::sign_out_failure(&self.state).filter(|_| self.asking.is_none());
        // 덮인 화면과 아직 읽는 목록에는 포커스를 받을 버튼이 없다. 드러나거나 다 읽은 뒤에 준다. 닫은 알림이 사라지면 그
        // 아래 버튼의 ID가 바뀌므로 그 뒤에 준다.
        let waits = covered
            || self.asks.closes_a_notice()
            || matches!(self.state.login, LoginState::Unread | LoginState::Reading)
            || self.asks.changes_the_slots()
            || self.signed_in()
                && (matches!(self.state.slots, SlotsState::Unread | SlotsState::Loading)
                    || self
                        .focus
                        .as_ref()
                        .is_some_and(|asked| asked.is_busy(&self.state)));
        let focused = ui.memory(|memory| memory.focused());
        self.focus.take_if(|asked| asked.is_late(focused));
        let focus = self.focus.take_if(|_| !waits).map(|asked| asked.buttons);
        let check = |typed: &str| device_check(typed, &self.state.device_name);
        let results = page::results(&self.state);
        let view = HubPageView {
            body: page::body(&self.state, wait, rows, store.as_deref()),
            link_left: self.state.notices.link_left,
            items_left: items_left
                .as_ref()
                .map(|(items, words)| (*items, words.as_str())),
            record_unsaved: page::record_unsaved(&self.state),
            sign_out_failed: sign_out_failure.as_deref(),
            results: &results,
            device: HubDeviceView {
                saved: &self.state.device_name,
                check: &check,
            },
            focus: focus.as_deref().unwrap_or_default(),
            to_top,
        };
        let drawn = hub_page(ui, th, copy(), &view, &mut self.device);
        // 포커스가 없는 창이나 다른 것이 덮은 화면에 그려진 알림은 본 것이 아니다.
        if !covered && ui.input(|input| input.focused) {
            self.saw(&drawn.shown);
            if let Some(listed) = page::listed(&self.state) {
                let rows = drawn.rows.iter().map(|n| (listed.number, *n));
                self.asks.saw_rows.extend(rows);
            }
        }
        if let Some(action) = drawn.action {
            self.act(action);
            // 알림이 있던 자리에 다음 내용이 올라온다.
            ui.ctx().request_repaint();
        }
    }

    fn saw(&mut self, shown: &[HubNoticeId]) {
        let saw = &mut self.asks.saw;
        for id in shown {
            match id {
                HubNoticeId::LinkLeft => saw.link_left = true,
                HubNoticeId::ItemsLeft => saw.items_left = true,
                HubNoticeId::SignOutFailed => saw.sign_out = true,
                // 항목을 지우지 못한 까닭은 이 알림이 아니라 팝업에 있다.
                HubNoticeId::Record => {
                    saw.forget |= matches!(self.state.forget, ForgetStep::FileKept(_));
                }
                HubNoticeId::Conflict => saw.conflict = true,
                HubNoticeId::Result(id) => {
                    saw.results.insert(*id);
                }
            }
        }
    }

    fn act(&mut self, action: HubAction) {
        match action {
            HubAction::CloseLinkLeft => self.asks.close_link_notice = true,
            HubAction::CloseItemsLeft => self.asks.close_items_notice = true,
            HubAction::CloseRecordUnsaved => self.asks.close_record_notice = true,
            HubAction::CloseSignOutFailed => self.asks.close_sign_out_failure = true,
            HubAction::ReadAgain if self.signed_in() => self.asks.refresh = true,
            HubAction::ReadAgain => self.asks.open = true,
            HubAction::DeleteRecord => self.ask(Question::DeleteRecord),
            HubAction::SignIn => self.asks.sign_in = Some(browser_pages::pages()),
            HubAction::CancelSignIn => self.asks.cancel_sign_in = true,
            HubAction::OpenBrowserAgain => self.asks.open_browser_again = true,
            HubAction::CopyAddress => self.copy_address(),
            HubAction::SignOut => {
                // 앞의 실패는 새로 묻는 팝업에 보이지 않는다.
                self.asks.close_sign_out_failure = true;
                self.ask(Question::SignOut);
            }
            HubAction::SignOutAgain => {
                self.asks.sign_out = true;
                self.ask(Question::SignOut);
            }
            HubAction::Refresh => self.asks.refresh = true,
            HubAction::SetDevice => self.asks.device_name = Some(self.device.clone().into()),
            HubAction::CloseResult(id) => {
                self.asks.close_result = Some(id);
                self.focus_on(self.asked_with(id));
            }
            HubAction::Forget(from) => {
                if let Some(listed) = page::listed(&self.state).cloned() {
                    self.ask(Question::Forget(listed, from));
                }
            }
            HubAction::Clear(n) => {
                if let Some((listed, slot)) = self.slot(n) {
                    self.ask(Question::Clear(listed, slot));
                }
            }
            HubAction::Save(n) => self.press_save(n),
            HubAction::Passphrase(kind, from) => self.ask_passphrase(kind, from),
            HubAction::StartOver => {
                if let Some(listed) = page::listed(&self.state).cloned() {
                    let start_over = StartOver::new(Some(listed), HubFocus::StartOver);
                    self.ask(Question::StartOver(start_over));
                }
            }
            HubAction::CloseKeyGone => {
                self.asks.close_key_gone = page::listed(&self.state).cloned();
            }
            HubAction::Get(n) => {
                if let Some((listed, slot)) = self.slot(n) {
                    self.press = Some(ShareNext::Get(listed, slot.n));
                }
            }
        }
        if matches!(
            action,
            HubAction::CloseLinkLeft
                | HubAction::CloseItemsLeft
                | HubAction::CloseRecordUnsaved
                | HubAction::CloseSignOutFailed
                | HubAction::CloseKeyGone
        ) {
            self.focus_on(self.first_button());
        }
    }

    /// 기다리는 로그인의 주소를 복사한다.
    fn copy_address(&mut self) {
        if let SignInState::Waiting { address, .. } = &self.state.sign_in {
            self.copied = Some(Copied::Address(address.clone()));
        }
    }

    fn signed_in(&self) -> bool {
        matches!(self.state.login, LoginState::SignedIn { .. })
    }

    fn focus_on(&mut self, button: HubFocus) {
        self.focus_first(vec![button]);
    }

    fn focus_first(&mut self, buttons: Vec<HubFocus>) {
        self.focus = Some(FocusAsked {
            buttons,
            from: None,
        });
    }

    fn first_button(&self) -> HubFocus {
        if self.signed_in() {
            HubFocus::Refresh
        } else {
            HubFocus::SignIn
        }
    }

    /// 보이는 목록과 그 `n`번 칸.
    fn slot(&self, n: u8) -> Option<(Listed, HubSlot)> {
        let listed = page::listed(&self.state)?.clone();
        let (_, rows) = self.rows.as_ref()?;
        Some((listed, rows.iter().find(|slot| slot.n == n)?.clone()))
    }

    /// 이 결과의 일을 시작한 버튼.
    fn asked_with(&self, id: u64) -> HubFocus {
        let result = self.state.results.iter().find(|result| result.id == id);
        match result.and_then(|result| Some((result.slot.as_ref()?.n, &result.kind))) {
            Some((n, HubResultKind::ClearUnsure(_) | HubResultKind::ClearNotSent { .. }))
                if self.signed_in() =>
            {
                HubFocus::Clear(n)
            }
            Some((
                n,
                HubResultKind::Saved { .. }
                | HubResultKind::NotSaved(_)
                | HubResultKind::SaveUnsure(_)
                | HubResultKind::SaveMoved(_)
                | HubResultKind::TooLarge(_),
            )) if self.signed_in() => HubFocus::Save(n),
            Some((n, _)) if self.signed_in() => HubFocus::Get(n),
            _ => self.first_button(),
        }
    }

    fn ask(&mut self, question: Question) {
        self.asking = Some(Asking::new(question));
    }

    /// 창이 닫힌 사이 기록을 지우지 못했으면 그 팝업부터 보인다. 이 까닭은 페이지에 보일 자리가 없다.
    fn ask_about_kept_items(&mut self) {
        let kept = matches!(self.state.forget, ForgetStep::ItemsKept(_))
            && matches!(
                self.state.login,
                LoginState::Unusable(RecordsProblem::Damaged)
            )
            && !self.asks.close_forget_failure;
        if kept && self.asking.is_none() {
            self.ask(Question::DeleteRecord);
        }
    }

    fn make_rows(&mut self) {
        let listed = page::listed(&self.state);
        let number = listed.map(|listed| listed.number);
        if self.rows.as_ref().map(|(number, _)| *number) != number {
            self.rows = listed.map(|listed| (listed.number, page::rows(&listed.snapshot)));
        }
    }
}

/// 하는 칸이 `now`로 바뀌었다. 이어지는 칸은 기다린 시간을 잇는다.
fn keep_waits(waits: &mut Vec<(u8, Waiting)>, now: &[u8]) {
    let mut was = std::mem::take(waits);
    for n in now {
        let at = was.iter().position(|(slot, _)| slot == n);
        waits.push(at.map_or((*n, Waiting::default()), |at| was.swap_remove(at)));
    }
}

/// 적은 이름을 정해 둔 이름과 견준다. 양 끝의 공백은 없는 것으로 본다.
fn device_check(typed: &str, saved: &str) -> HubDeviceCheck {
    use tasty_hub_account::DeviceNameProblem::{BadCharacters, TooLong};
    match parse_device_name(typed) {
        Ok(name) if name.as_ref().map_or("", |name| name.as_str()) == saved => HubDeviceCheck::Same,
        Ok(_) => HubDeviceCheck::Ready,
        Err(TooLong) => HubDeviceCheck::TooLong,
        Err(BadCharacters) => HubDeviceCheck::BadCharacters,
    }
}

impl SettingsUiState {
    /// Tasty Hub 페이지가 보이는지.
    pub(super) fn shows_hub_page(&self) -> bool {
        self.setup.is_none()
            && self.active_tab == SettingsTab::General
            && self.general_sub_tab == GeneralSubTab::TastyHub
    }

    /// 끝난 일 가운데 이 창이 토스트로 알릴 것.
    pub(in crate::view::settings) fn hub_toasts(&self, events: &[HubEvent]) -> Vec<Toast> {
        // 가져오기 화면이나 저장 화면이 저장 칸을 덮은 동안에는 다른 페이지에 있는 것과 같다.
        let covered = self.hub.has_preview() || self.hub.covers_the_slots_to_save();
        let here = self.shows_hub_page() && !covered;
        events
            .iter()
            .filter_map(|event| event.toast(here))
            .collect()
    }
}

// 쓰는 App 시험이 X11 창을 열어 Linux에서만 컴파일된다.
#[cfg(all(test, target_os = "linux"))]
impl HubState {
    pub(crate) fn asks_for_test(&mut self) -> &mut HubAsks {
        &mut self.asks
    }

    pub(crate) fn opened_a_slot_for_test(&self) -> bool {
        matches!(self.get, Some(Get::Open { .. }))
    }

    pub(crate) fn state_for_test(&self) -> &HubAccountState {
        &self.state
    }
}

#[cfg(test)]
mod tests;
