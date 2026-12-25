//! 암호를 잊었을 때의 복구 키, 저장 칸 모두 비우기, 되었는지 모르는 변경의 팝업. 변경은 `app::hub_account`가 들고, 적은 복구
//! 키는 팝업이 닫힐 때 여기서 지운다.

use tasty_hub_account::{KeyTask, RecoveryKey, Sharing};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubFocus, HubPopupPress, HubRecoverForm, HubRecoverStep, HubStartOverForm, HubStartOverStep,
    HubStartOverView, HubUnsureAsk, HubUnsurePress, HubUnsureSignIn, HubUnsureView, ShareWait,
    hub_popup_closed_by_key, hub_recover, hub_recover_height, hub_start_over,
    hub_start_over_height, hub_unsure, hub_unsure_height,
};

use super::super::settings_share::copy;
use super::passphrase::Passphrase;
use super::question::{Question, Step};
use super::{HubState, browser_pages, page};
use crate::adapters::ui::popup::PopupCx;
use crate::adapters::ui::popup::key_input::keys::BasicKey;
use crate::app::hub_account::{
    HubAccountState, HubAsks, KeyAsk, KeyInput, KeyPopupFate, KeyStep, KeyTold, KeyWork, Listed,
    LoginState, SlotsState, hub_reason,
};

/// 복구 키를 묻는 첫 단계. 맞으면 새 암호를 정하는 `next`로 간다.
pub(super) struct Recover {
    pub(super) form: HubRecoverForm,
    error: Option<HubRecoverStep>,
    next: Passphrase,
}

impl Recover {
    pub(super) fn new(form: HubRecoverForm, next: Passphrase) -> Self {
        Self {
            form,
            error: None,
            next,
        }
    }

    /// 새 암호까지 보낸 뒤에 복구 키로 열리지 않았다.
    pub(super) fn wrong(form: HubRecoverForm, next: Passphrase) -> Self {
        Self {
            error: Some(HubRecoverStep::Wrong),
            ..Self::new(form, next)
        }
    }

    pub(super) fn asked_with(&self) -> HubFocus {
        self.next.asked_with()
    }

    pub(super) fn stands(&self, state: &HubAccountState) -> bool {
        self.next.stands(state, &Step::Ask)
    }

    pub(super) fn moved_in(&self, state: &HubAccountState) -> Option<Listed> {
        self.next.moved_in(state)
    }

    /// 남은 팝업이 지금 보이는 목록을 바탕으로 삼는다.
    pub(super) fn follow(&mut self, state: &HubAccountState) {
        self.next.follow(state, &Step::Ask);
    }

    fn step(&self) -> HubRecoverStep {
        self.error.unwrap_or(HubRecoverStep::Ask)
    }

    pub(super) fn height(&mut self, ui: &mut egui::Ui, th: &Theme, width: f32) -> f32 {
        let step = self.step();
        hub_recover_height(ui, th, copy(), step, &mut self.form, width)
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        focus: bool,
    ) -> Option<HubPopupPress> {
        let step = self.step();
        hub_recover(ui, th, copy(), step, &mut self.form, focus)
    }

    /// 적은 키가 묻는 바탕의 상태를 여는지 본다. 요청하지 않으므로 바로 안다.
    fn check(&mut self) -> bool {
        self.error = match RecoveryKey::parse(self.form.key()) {
            Err(_) => Some(HubRecoverStep::Typo),
            Ok(key) if self.next.opens_with(&key) => None,
            Ok(_) => Some(HubRecoverStep::Wrong),
        };
        self.error.is_none()
    }

    fn into_next(self) -> Passphrase {
        self.next.with_recovery_key(self.form)
    }
}

pub(super) struct StartOver {
    form: HubStartOverForm,
    /// 확인은 이 상태에만 묶인다. 창을 다시 열어 하던 작업을 이어 보이는 동안에는 없다.
    listed: Option<Listed>,
    /// 이 컴퓨터가 아직 칸을 열 수 있어, 비우기 전에 받으라고 한다.
    readable: bool,
    from: HubFocus,
}

impl StartOver {
    pub(super) fn new(listed: Option<Listed>, from: HubFocus) -> Self {
        Self {
            form: HubStartOverForm::default(),
            readable: listed.as_ref().is_some_and(is_readable),
            listed,
            from,
        }
    }

    pub(super) fn asked_with(&self) -> HubFocus {
        self.from
    }

    /// 다시 연 창에는 물은 때의 목록이 없으므로 안내만 지금 목록으로 정한다. 확인의 바탕은 바꾸지 않는다.
    pub(super) fn follow(&mut self, state: &HubAccountState) {
        if self.listed.is_none()
            && let Some(now) = page::listed(state)
        {
            self.readable = is_readable(now);
        }
    }

    /// 확인을 묶은 상태가 아직 지금 상태인지. 칸 하나만 달라져도 다시 물어야 한다. 키 저장소가 막힌 까닭은 페이지가 말한다.
    pub(super) fn stands(&self, state: &HubAccountState, step: &Step) -> bool {
        if !matches!(state.login, LoginState::SignedIn { .. }) {
            return false;
        }
        match (&state.slots, step) {
            (_, Step::Working) | (SlotsState::Loading, _) => true,
            (SlotsState::Loaded(now), _) => self.fate_in(state, now) == KeyPopupFate::Stays,
            // 읽지 못한 까닭을 이 팝업이 말하고 있다.
            (SlotsState::Failed(_), Step::Told(_)) => true,
            _ => false,
        }
    }

    fn fate_in(&self, state: &HubAccountState, now: &Listed) -> KeyPopupFate {
        let told = match &state.keys.step {
            KeyStep::Told { listed, .. } => Some(listed),
            _ => None,
        };
        let work = KeyWork::Task(KeyTask::StartOver);
        told.or(self.listed.as_ref())
            .map_or(KeyPopupFate::Ends, |asked| {
                work.popup_fate(asked, now, state.keys.made_in)
            })
    }

    /// 물은 것이 달라져 닫히면 지금 보이는 목록.
    pub(super) fn moved_in(&self, state: &HubAccountState) -> Option<Listed> {
        let now = page::listed(state)?;
        (self.fate_in(state, now) == KeyPopupFate::Moved).then(|| now.clone())
    }

    fn view(&self, step: &Step, wait: ShareWait) -> HubStartOverView {
        HubStartOverView {
            step: match step {
                Step::Working => HubStartOverStep::Working(wait),
                Step::Told(KeyTold::Failed { reason, .. }) => HubStartOverStep::Failed(*reason),
                _ => HubStartOverStep::Ask,
            },
            readable: self.readable,
        }
    }

    pub(super) fn height(
        &self,
        ui: &mut egui::Ui,
        th: &Theme,
        (step, wait): (&Step, ShareWait),
        width: f32,
    ) -> f32 {
        hub_start_over_height(ui, th, copy(), self.view(step, wait), width)
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        (step, wait): (&Step, ShareWait),
        focus: bool,
    ) -> Option<HubPopupPress> {
        let view = self.view(step, wait);
        hub_start_over(ui, th, copy(), view, &mut self.form, focus)
    }

    /// 확인란을 켜고 누른 것만 보낸다. 앞의 시도가 남긴 바탕이 있으면 그것으로 다시 한다.
    pub(super) fn ask(&mut self, state: &HubAccountState) -> Option<KeyAsk> {
        if let KeyStep::Told { listed, .. } = &state.keys.step {
            self.listed = Some(listed.clone());
        }
        let listed = self.listed.clone().filter(|_| self.form.understood)?;
        Some(KeyAsk {
            listed,
            input: KeyInput::StartOver,
        })
    }
}

fn is_readable(listed: &Listed) -> bool {
    listed.snapshot.sharing() == Some(Sharing::Encrypted)
}

/// 되었는지 모르는 변경을 지금 물을 수 있는지. 로그인을 쓸 수 없는 화면은 스스로 까닭과 할 일을 말한다.
pub(super) fn asks_about_unsure(state: &HubAccountState, asks: &HubAsks) -> bool {
    state.keys.unsure().is_some()
        && !asks.close_key_work
        && !matches!(
            state.login,
            LoginState::Unread | LoginState::SignedOut { .. } | LoginState::Unusable(_)
        )
}

/// 부탁한 것은 App이 가져갈 때까지 이미 하는 중으로 본다.
pub(super) fn unsure_step(state: &HubAccountState, asks: &HubAsks) -> Step {
    let Some(unsure) = state.keys.unsure() else {
        return Step::Ask;
    };
    // 다시 로그인한 뒤에는 토큰을 둔 곳을 읽고 바로 확인한다.
    let checking =
        unsure.checking || asks.confirm_change || matches!(state.login, LoginState::Reading);
    let expired = matches!(state.login, LoginState::Expired { .. })
        || checking && unsure.change.login_ended();
    let ask = if expired {
        HubUnsureAsk::SignIn(if asks.sign_in.is_some() {
            HubUnsureSignIn::Opening
        } else {
            page::unsure_sign_in(&state.sign_in)
        })
    } else {
        HubUnsureAsk::Check(hub_reason(unsure.change.reason()))
    };
    Step::Unsure { ask, checking }
}

fn unsure_view<'a>(
    state: &'a HubAccountState,
    step: &Step,
    wait: ShareWait,
) -> Option<HubUnsureView<'a>> {
    let (unsure, Step::Unsure { ask, checking }) = (state.keys.unsure()?, step) else {
        return None;
    };
    let profile = unsure.change.profile();
    Some(HubUnsureView {
        ask: *ask,
        checking: checking.then_some(wait),
        held: unsure.held,
        name: profile.and_then(|profile| profile.display_name.as_deref()),
        service: profile.and_then(|profile| page::service(profile.login_provider)),
    })
}

pub(super) fn unsure_height(
    ui: &mut egui::Ui,
    th: &Theme,
    state: &HubAccountState,
    (step, wait): (&Step, ShareWait),
    width: f32,
) -> f32 {
    let view = unsure_view(state, step, wait);
    view.map_or(0.0, |view| hub_unsure_height(ui, th, copy(), view, width))
}

impl HubState {
    /// "암호를 잊으셨습니까?", "뒤로", "복구 키도 없습니다"를 눌렀다.
    pub(super) fn go_beside(&mut self) {
        let Some(asking) = self.asking.take() else {
            return;
        };
        let next = match asking.question {
            Question::Passphrase(passphrase) => {
                // 앞의 화면에 남은 실패는 지난 일이다.
                self.asks.close_key_work = true;
                Question::Recover(passphrase.into_recover(&self.state))
            }
            Question::Recover(recover) => {
                let (listed, from) = recover.next.into_basis();
                Question::StartOver(StartOver::new(listed, from))
            }
            other => other,
        };
        self.ask(next);
    }

    /// 복구 키를 적고 "다음"을 눌렀다.
    pub(super) fn try_recovery_key(&mut self) {
        let Some(mut asking) = self.asking.take() else {
            return;
        };
        if let Question::Recover(mut recover) = asking.question {
            if recover.check() {
                return self.ask(Question::Passphrase(recover.into_next()));
            }
            asking.question = Question::Recover(recover);
            // 틀린 키를 바로 고칠 수 있게 칸이 포커스를 다시 받는다.
            asking.focus_again();
        }
        self.asking = Some(asking);
    }

    /// 하던 암호 작업이 확인할 수 없는 변경이 되었으면 그 팝업으로 바꾼다.
    pub(super) fn turn_to_unsure(&mut self) {
        if !asks_about_unsure(&self.state, &self.asks) {
            return;
        }
        let from = match self.asking.as_ref().map(|asking| &asking.question) {
            Some(
                question
                @ (Question::Passphrase(_) | Question::Recover(_) | Question::StartOver(_)),
            ) => question.asked_with(),
            _ => return,
        };
        self.ask(Question::Unsure(from));
    }

    /// 닫아야 하면 참이다.
    pub(super) fn draw_unsure(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        cx: &mut PopupCx<'_>,
        focus: bool,
    ) -> bool {
        let Some(asking) = &mut self.asking else {
            return true;
        };
        let wait = asking.progress(ui, th);
        let Some(view) = unsure_view(&self.state, &asking.step, wait) else {
            return true;
        };
        let out = matches!(
            view.ask,
            HubUnsureAsk::Check(_) | HubUnsureAsk::SignIn(HubUnsureSignIn::Out(_))
        );
        if view.held.is_some() || view.checking.is_some() || !out {
            cx.keys.consume(BasicKey::Escape);
        }
        let Some(press) = hub_unsure(ui, th, copy(), view, focus) else {
            return false;
        };
        match press {
            HubUnsurePress::Close => {
                self.close_unsure();
                return true;
            }
            HubUnsurePress::Again => self.asks.confirm_change = true,
            HubUnsurePress::SignIn => self.asks.sign_in = Some(browser_pages::pages()),
            HubUnsurePress::CancelSignIn => self.asks.cancel_sign_in = true,
            HubUnsurePress::OpenBrowserAgain => self.asks.open_browser_again = true,
            HubUnsurePress::CopyAddress => self.copy_address(),
        }
        self.settle_question();
        ui.ctx().request_repaint();
        self.asking.is_none()
    }

    /// 확인하지 않고 닫았다. 어떻게 됐는지는 페이지가 새로 읽은 목록이나 만료의 안내로 말한다.
    fn close_unsure(&mut self) {
        self.asks.close_key_work = true;
        if let Some(asking) = self.asking.take() {
            let from = asking.question.asked_with();
            self.focus_first(vec![from, self.first_button()]);
        }
    }

    pub(super) fn unsure_escaped(&mut self, ctx: &egui::Context) {
        hub_popup_closed_by_key(ctx);
        self.close_unsure();
    }
}
