//! 공유 암호의 작업을 묻는 팝업과 새 복구 키를 보이는 팝업. 작업과 새 키는 `app::hub_account`가 들고, 적은 암호는 팝업이 닫힐
//! 때 여기서 지운다.

use tasty_hub_account::{KeyTask, NewKey, NewPassword, Password, Sharing, SlotShape};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubFocus, HubKeyForm, HubKeyPress, HubKeyView, HubPassphraseForm, HubPassphraseKind,
    HubPassphraseStep, HubPassphraseView, HubPopupPress, ShareWait, hub_passphrase,
    hub_passphrase_height, hub_recovery_key, hub_recovery_key_height,
};

use super::super::SettingsUiState;
use super::super::settings_share::copy;
use super::question::{Question, Step};
use super::{Copied, HubState, page};
use crate::adapters::ui::popup::PopupCx;
use crate::adapters::ui::popup::key_input::keys::BasicKey;
use crate::app::hub_account::{
    HubAccountState, HubAsks, KeyAsk, KeyInput, KeyPopupFate, KeyStep, KeyTold, KeyWork, Listed,
    LoginState, SlotsState, keys_moved,
};
use crate::i18n::t;
use crate::view::file_chooser::FileChooserMode;

const KEY_CONSUMER: &str = "settings_hub_recovery_key";
const KEY_FILE: &str = "tasty-hub-recovery-key.txt";

pub(super) struct Passphrase {
    kind: HubPassphraseKind,
    form: HubPassphraseForm,
    /// 묻는 바탕. 할 수 있는 일이 그대로면 새로 읽은 목록으로 바뀐다. 창을 다시 열어 하던 작업을 이어 보이면 목록이 올 때까지
    /// 없다.
    listed: Option<Listed>,
    /// 팝업이 떠 있는 동안 저장 칸의 키가 바뀌었다.
    key_changed: bool,
    /// 연 키를 이 컴퓨터가 기억할 수 있다.
    remembers: bool,
    /// 팝업을 연 버튼.
    from: HubFocus,
    /// 칸이 열리면 이어서 이 칸의 저장 화면을 연다.
    then_save: Option<u8>,
}

impl Passphrase {
    pub(super) fn new(kind: HubPassphraseKind, listed: Listed, from: HubFocus) -> Self {
        Self {
            kind,
            form: HubPassphraseForm::default(),
            listed: Some(listed),
            key_changed: false,
            remembers: true,
            from,
            then_save: None,
        }
    }

    /// 창이 닫힌 사이에도 남은 작업의 팝업. 적었던 암호는 남지 않는다.
    fn resumed(step: &KeyStep) -> Option<Self> {
        let work = match step {
            KeyStep::Working { work, .. } => *work,
            KeyStep::Told { work, .. } if told(step).is_some() => *work,
            _ => return None,
        };
        let kind = kind(work)?;
        Some(Self {
            kind,
            form: HubPassphraseForm::default(),
            listed: None,
            key_changed: false,
            remembers: true,
            from: HubFocus::Passphrase(kind),
            then_save: None,
        })
    }

    pub(super) fn asked_with(&self) -> HubFocus {
        self.from
    }

    fn work(&self) -> KeyWork {
        KeyWork::Task(match self.kind {
            HubPassphraseKind::Enter => return KeyWork::Enter,
            HubPassphraseKind::TurnOn => KeyTask::Enable,
            HubPassphraseKind::Change => KeyTask::Change,
            HubPassphraseKind::NewKey => KeyTask::Renew,
            HubPassphraseKind::TurnOff => KeyTask::Disable,
        })
    }

    pub(super) fn step(&self, state: &HubAccountState, asks: &HubAsks) -> Step {
        if asks.key.is_some() || state.keys.is_working() {
            return Step::Working;
        }
        if asks.close_key_work {
            return Step::Ask;
        }
        told(&state.keys.step).map_or(Step::Ask, |told| Step::Told(told.clone()))
    }

    /// 묻는 바탕과, 앞의 시도가 남긴 바탕 가운데 뒤에 읽은 것.
    fn basis<'a>(&'a self, state: &'a HubAccountState) -> Option<&'a Listed> {
        let told = match &state.keys.step {
            KeyStep::Told { listed, .. } => Some(listed),
            _ => None,
        };
        let known = told.into_iter().chain(&self.listed);
        known.max_by_key(|listed| listed.number)
    }

    /// 지금 보이는 목록에서 이 팝업이 어떻게 되는지.
    fn fate_in(&self, state: &HubAccountState, now: &Listed) -> KeyPopupFate {
        self.basis(state).map_or(KeyPopupFate::Stays, |basis| {
            self.work().popup_fate(basis, now, state.keys.made_in)
        })
    }

    /// 다른 곳에서 암호가 바뀌어 닫히면 지금 보이는 목록.
    pub(super) fn moved_in(&self, state: &HubAccountState) -> Option<Listed> {
        let now = page::listed(state)?;
        (self.fate_in(state, now) == KeyPopupFate::Moved).then(|| now.clone())
    }

    /// 남은 팝업이 지금 보이는 목록을 바탕으로 삼는다. 하는 동안에는 누를 때의 바탕을 그대로 둔다.
    pub(super) fn follow(&mut self, state: &HubAccountState, step: &Step) {
        self.remembers = page::remembers_keys(state);
        self.key_changed |= matches!(step, Step::Told(KeyTold::OtherKey));
        if *step == Step::Working && self.listed.is_some() {
            return;
        }
        if let Some(now) = page::listed(state) {
            let changed = self
                .basis(state)
                .is_some_and(|basis| keys_moved(basis, now));
            self.key_changed |= changed;
            self.listed = Some(now.clone());
        }
    }

    /// 이 팝업이 아직 맞는지. 읽는 중이면 다 읽은 뒤에 정한다.
    pub(super) fn stands(&self, state: &HubAccountState, step: &Step) -> bool {
        if !matches!(state.login, LoginState::SignedIn { .. }) {
            return false;
        }
        match (&state.slots, step) {
            (_, Step::Working) | (SlotsState::Loading, _) => true,
            (SlotsState::Loaded(now), _) => self.fate_in(state, now) == KeyPopupFate::Stays,
            // 읽지 못한 까닭을 이 팝업이 말하고 있다. 키 저장소가 막힌 까닭은 페이지가 말한다.
            (SlotsState::Failed(_), Step::Told(_)) => true,
            _ => false,
        }
    }

    fn view<'a>(&self, step: &'a Step, wait: ShareWait) -> HubPassphraseView<'a> {
        let snapshot = self.listed.as_ref().map(|listed| &listed.snapshot);
        HubPassphraseView {
            kind: self.kind,
            step: match step {
                Step::Working => HubPassphraseStep::Working(wait),
                Step::Told(KeyTold::Wrong) => HubPassphraseStep::Wrong,
                Step::Told(KeyTold::Failed { reason, cleared }) => HubPassphraseStep::Failed {
                    reason: *reason,
                    cleared: *cleared,
                },
                Step::Told(KeyTold::Newer { slots, cleared }) => HubPassphraseStep::Newer {
                    slots,
                    cleared: *cleared,
                },
                Step::Told(KeyTold::OtherKey | KeyTold::ClearFailed { .. })
                | Step::Ask
                | Step::Failed(_) => HubPassphraseStep::Ask,
            },
            changed: self.kind == HubPassphraseKind::Enter
                && (self.key_changed || snapshot.is_some_and(|snapshot| snapshot.has_other_key())),
            remembers: self.remembers,
            older: snapshot
                .and_then(|snapshot| snapshot.slots())
                .is_some_and(|slots| {
                    slots
                        .iter()
                        .any(|slot| matches!(slot.shape, SlotShape::Older))
                }),
        }
    }

    /// 적은 글과 보이는 오류에 따라 달라지므로 그릴 때마다 잰다.
    pub(super) fn height(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        (step, wait): (&Step, ShareWait),
        width: f32,
    ) -> f32 {
        let view = self.view(step, wait);
        hub_passphrase_height(ui, th, copy(), view, &mut self.form, width)
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        (step, wait): (&Step, ShareWait),
        focus: bool,
    ) -> Option<HubPopupPress> {
        let view = self.view(step, wait);
        hub_passphrase(ui, th, copy(), view, &mut self.form, focus)
    }

    /// 확인을 누른 작업.
    pub(super) fn ask(&mut self, state: &HubAccountState) -> Option<KeyAsk> {
        let listed = self.basis(state)?.clone();
        self.listed = Some(listed.clone());
        let current = || Password::new(self.form.current());
        let new = || {
            let (first, second) = self.form.new_passphrase();
            NewPassword::check(first, second).ok()
        };
        let input = match self.kind {
            HubPassphraseKind::Enter => KeyInput::Enter(current()),
            HubPassphraseKind::TurnOn => KeyInput::Enable(new()?),
            HubPassphraseKind::Change => KeyInput::Change {
                current: current(),
                new: new()?,
            },
            HubPassphraseKind::NewKey => KeyInput::Renew(current()),
            HubPassphraseKind::TurnOff => KeyInput::Disable(current()),
        };
        Some(KeyAsk { listed, input })
    }
}

/// 이 작업의 팝업. 복구와 모두 비우기에는 다른 화면이 있다.
fn kind(work: KeyWork) -> Option<HubPassphraseKind> {
    Some(match work {
        KeyWork::Enter => HubPassphraseKind::Enter,
        KeyWork::Task(KeyTask::Enable) => HubPassphraseKind::TurnOn,
        KeyWork::Task(KeyTask::Change) => HubPassphraseKind::Change,
        KeyWork::Task(KeyTask::Renew) => HubPassphraseKind::NewKey,
        KeyWork::Task(KeyTask::Disable) => HubPassphraseKind::TurnOff,
        KeyWork::Task(KeyTask::Recover | KeyTask::StartOver) => return None,
    })
}

/// 암호를 적는 팝업에 남는 까닭. 손상된 칸을 비우다 멈춘 것은 그 질문이 말한다.
fn told(step: &KeyStep) -> Option<&KeyTold> {
    match step {
        KeyStep::Told { told, .. } => {
            (!matches!(told, KeyTold::ClearFailed { .. })).then_some(told)
        }
        _ => None,
    }
}

pub(super) struct KeyPopup {
    key: NewKey,
    form: HubKeyForm,
    /// 닫은 뒤 포커스를 받을 버튼. 없으면 새로고침이 받는다.
    from: HubFocus,
}

impl KeyPopup {
    /// 지금 보일 새 키가 있으면 그 팝업. 확인란은 꺼져 있다. 확정된 변경의 키라 로그인이나 목록이 없어도 맞다.
    fn new(state: &HubAccountState, asks: &HubAsks, from: HubFocus) -> Option<Self> {
        let key = &state.keys.new_key.as_ref()?.key;
        if asks.key_done.as_ref() == Some(key) {
            return None;
        }
        Some(Self {
            form: HubKeyForm::new(&key.recovery_key()?.to_text()),
            key: key.clone(),
            from,
        })
    }

    pub(super) fn asked_with(&self) -> HubFocus {
        self.from
    }

    /// 간직했다고 하거나 그 키를 버릴 때까지 남는다.
    pub(super) fn stands(&self, state: &HubAccountState, asks: &HubAsks) -> bool {
        let shown = state.keys.new_key.as_ref().map(|shown| &shown.key);
        shown == Some(&self.key) && asks.key_done.as_ref() != Some(&self.key)
    }

    /// `saving`은 이 창이 파일의 자리를 고르거나 쓰기를 부탁한 것이다.
    pub(super) fn view(&self, state: &HubAccountState, saving: bool) -> HubKeyView {
        let shown = state.keys.new_key.as_ref();
        let saving = saving || shown.is_some_and(|shown| shown.saving);
        HubKeyView {
            replaced: self.key.replaces_another(),
            save_failed: !saving && shown.is_some_and(|shown| shown.save_failed),
            saving,
        }
    }

    pub(super) fn height(ui: &mut egui::Ui, th: &Theme, view: HubKeyView, width: f32) -> f32 {
        hub_recovery_key_height(ui, th, copy(), view, width)
    }
}

impl HubState {
    /// 이 칸에 저장하려면 먼저 암호로 열어야 하는지.
    fn is_locked(&self) -> bool {
        let sharing = page::listed(&self.state).and_then(|listed| listed.snapshot.sharing());
        sharing == Some(Sharing::Locked)
    }

    /// "여기에 저장…"을 눌렀다. 이 컴퓨터에 키가 없으면 암호 입력부터 연다.
    pub(super) fn press_save(&mut self, n: u8) {
        if !self.is_locked() {
            return self.open_save(n);
        }
        self.ask_passphrase(HubPassphraseKind::Enter, HubFocus::Save(n));
        if let Some(Question::Passphrase(passphrase)) = self.question_mut() {
            passphrase.then_save = Some(n);
        }
    }

    pub(super) fn ask_passphrase(&mut self, kind: HubPassphraseKind, from: HubFocus) {
        if let Some(listed) = page::listed(&self.state).cloned() {
            self.save_after = None;
            self.ask(Question::Passphrase(Passphrase::new(kind, listed, from)));
        }
    }

    /// 맡긴 작업이 끝났다. 새 복구 키가 나왔으면 그 자리에서 보인다.
    pub(super) fn passphrase_ended(&mut self, passphrase: &Passphrase) {
        let from = passphrase.asked_with();
        if let Some(popup) = KeyPopup::new(&self.state, &self.asks, from) {
            return self.ask(Question::NewKey(popup));
        }
        self.save_after = passphrase.then_save;
        self.focus_first(match from {
            HubFocus::Unlock(n) => vec![from, HubFocus::Row(n)],
            from => vec![from],
        });
    }

    /// 암호로 열렸으면 앞서 누른 저장을 잇는다. 그사이 암호가 꺼졌거나 저장할 수 없는 칸이 되었으면 페이지에 머문다.
    pub(super) fn save_after_unlocking(&mut self) {
        if self.asks.changes_the_slots() || self.state.slots == SlotsState::Loading {
            return;
        }
        let Some(n) = self.save_after.take() else {
            return;
        };
        let opened = self.slot(n).is_some_and(|(listed, _)| {
            listed.snapshot.sharing() == Some(Sharing::Encrypted) && can_save(&listed, n)
        });
        if opened {
            self.open_save(n);
        }
    }

    /// 페이지에 하던 일이 없으면, 기다리던 새 복구 키나 창이 닫힌 사이 남은 작업의 팝업을 연다.
    pub(super) fn show_waiting_keys(&mut self, ui: &egui::Ui) {
        if self.asking.is_some() {
            return;
        }
        if self.signed_in()
            && self.asks.key.is_none()
            && !self.asks.close_key_work
            && let Some(passphrase) = Passphrase::resumed(&self.state.keys.step)
        {
            return self.ask(Question::Passphrase(passphrase));
        }
        // 읽는 중이면 더 새 키로 바뀐 것을 알 수 있으므로 기다린다. 기기 이름을 적는 중에도 기다린다. 만료됐거나 읽지 못했으면
        // 그 페이지 위에 보인다.
        let reading = matches!(self.state.login, LoginState::Unread | LoginState::Reading)
            || self.signed_in()
                && matches!(self.state.slots, SlotsState::Unread | SlotsState::Loading);
        if reading || crate::gpu::edit_keys::text_edit_focused(ui.ctx()) {
            return;
        }
        if let Some(popup) = KeyPopup::new(&self.state, &self.asks, HubFocus::Refresh) {
            self.ask(Question::NewKey(popup));
        }
    }

    /// 이 창이 새 키의 파일 자리를 고르고 있거나 쓰기를 부탁했다.
    pub(super) fn is_saving_key(&self) -> bool {
        self.key_file.is_some() || self.asks.save_key.is_some()
    }

    /// "완료"로만 닫힌다. 닫아야 하면 참이다.
    pub(super) fn draw_new_key(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        cx: &mut PopupCx<'_>,
        focus: bool,
    ) -> bool {
        cx.keys.consume(BasicKey::Escape);
        let saving = self.is_saving_key();
        let Some(Question::NewKey(popup)) = self.asking.as_mut().map(|own| &mut own.question)
        else {
            return true;
        };
        let view = popup.view(&self.state, saving);
        let press = hub_recovery_key(ui, th, copy(), view, &mut popup.form, focus);
        let key = popup.key.clone();
        match press {
            None => return false,
            Some(HubKeyPress::Copy) => self.copied = Some(Copied::RecoveryKey(key)),
            Some(HubKeyPress::Save) => self.key_file = Some(KeyFile::Asked(key)),
            Some(HubKeyPress::Done) => {
                self.asks.key_done = Some(key);
                self.settle_question();
            }
        }
        ui.ctx().request_repaint();
        self.asking.is_none()
    }
}

/// 새 복구 키를 둘 파일. 자리를 고르는 화면을 열 때의 키만 거기에 쓴다.
pub(super) enum KeyFile {
    Asked(NewKey),
    Choosing(NewKey),
}

impl SettingsUiState {
    /// 복구 키를 둘 자리를 고르는 화면을 연다.
    pub(super) fn choose_key_file(&mut self) {
        let Some(KeyFile::Asked(key)) = &self.hub.key_file else {
            return;
        };
        self.hub.key_file = Some(KeyFile::Choosing(key.clone()));
        let mode = FileChooserMode::Save {
            default_name: KEY_FILE.to_owned(),
        };
        let filters = vec!["txt".to_owned()];
        self.open_file_chooser(
            KEY_CONSUMER,
            mode,
            filters,
            Some(t("settings.hub.key_save")),
        );
    }

    /// 자리를 골랐거나 그만두었다.
    pub(in crate::view::settings::ui) fn apply_key_file(&mut self) {
        let target = self.file_chooser.take_save_target(KEY_CONSUMER);
        if self.file_chooser.is_pending() {
            return;
        }
        if let Some(KeyFile::Choosing(key)) = self
            .hub
            .key_file
            .take_if(|file| matches!(file, KeyFile::Choosing(_)))
        {
            self.hub.asks.save_key = target.map(|target| (key, target));
        }
    }
}

fn can_save(listed: &Listed, n: u8) -> bool {
    let slots = listed.snapshot.slots();
    let slot = slots.and_then(|slots| slots.get(usize::from(n).wrapping_sub(1)));
    slot.is_some_and(|slot| !matches!(slot.shape, SlotShape::Locked | SlotShape::Older))
}
