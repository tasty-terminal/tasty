//! 요청 worker에서 도는 작업 하나.
//!
//! 요청은 모두 여기를 지난다. 보내기 직전과 답을 받은 뒤에 로그인이 그대로인지 보고, 사용자가 누르지 않았는데 앱이 스스로
//! 더 보내는 요청을 종류마다 한 번으로 묶는다. Hub가 기다리라고 했으면 더 보내지 않는다. 답에 담긴 상태도 모두 여기서 견주고,
//! 달라진 것을 안 뒤에는 앞의 상태로 만든 쓰기를 여기서 막는다.

use std::time::Duration;

use tasty_account_hub::{
    AccountProfile, NextStep, Session, SessionError, SettingsOverview, SlotId,
};

use crate::account::Login;
use crate::describe;
use crate::local::{KeyWork, Local};
use crate::request::{Reason, RequestError};
use crate::shown::{Basis, Outdated, Own, Scope, Shows};

/// 작업을 시작한 뒤에 로그아웃했거나 로그인이 바뀌었다. 결과를 버린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Late;

/// 끝까지 하지 못해 버린 결과.
pub(crate) trait Dropped {
    fn dropped() -> Self;
}

/// 쓰기 하나의 결과.
#[derive(Debug)]
pub struct Finished<E> {
    pub end: E,
    /// 이어서 저장 칸을 다시 읽을지. 쓰기가 끝나면 앞의 [`Snapshot`](crate::Snapshot)을 버리고 다시 읽는다. 바뀐 것이 없음이
    /// 확실하면(보내지 않음, 처음부터 429나 연결 실패, 409와 412가 아닌 거절) 거짓이고 앞의 것을 그대로 쓴다. 로그인이
    /// 끝났거나, Hub가 기다리라고 했거나, 이 작업이 이미 다시 읽다가 실패했어도 거짓이고 사용자가 새로고침할 때 읽는다.
    ///
    /// 그래서 거짓이라고 앞의 상태가 아직 맞다는 뜻은 아니다. 이어 갈 일이 남은 결과([`ChangeEnd::DamagedSlots`],
    /// [`ChangeEnd::Unconfirmed`])도 거짓이다. 앱이 이어 가지 않고 그것을 버리면 저장 칸을 다시 읽어야 한다.
    ///
    /// [`ChangeEnd::DamagedSlots`]: crate::ChangeEnd::DamagedSlots
    /// [`ChangeEnd::Unconfirmed`]: crate::ChangeEnd::Unconfirmed
    pub read_again: bool,
}

impl<E: Dropped> Dropped for Finished<E> {
    fn dropped() -> Self {
        Self {
            end: E::dropped(),
            read_again: false,
        }
    }
}

/// 쓰기의 답. 앞의 상태로 만든 것이라 보내지 않았으면 [`Outdated`]다.
pub(crate) type Written<T> = Result<Result<T, SessionError>, Outdated>;

pub(crate) struct Work<'a> {
    login: &'a Login,
    pub(crate) work: KeyWork,
    /// 앱이 스스로 보내는 요청은 작업 하나에서 종류마다 한 번이다. 아래 셋은 이미 보낸 종류다.
    refreshed: bool,
    confirmed: bool,
    reread: bool,
    /// 사용자가 본 상태가 달라졌을 수 있다.
    changed: bool,
    /// 뒤따르는 요청을 앱이 스스로 보내면 안 된다.
    held: bool,
    login_ended: bool,
    /// 이 작업이 보낸 비우기.
    clearing: Option<(SlotId, u64)>,
}

impl<'a> Work<'a> {
    pub(crate) fn new(login: &'a Login, work: KeyWork) -> Self {
        Self {
            login,
            work,
            refreshed: false,
            confirmed: false,
            reread: false,
            changed: false,
            held: false,
            login_ended: false,
            clearing: None,
        }
    }

    pub(crate) fn check(&self) -> Result<(), Late> {
        let now = self.local().key_work(self.login.mark());
        if now == self.work && !self.local().is_replaced(self.login.mark()) {
            Ok(())
        } else {
            Err(Late)
        }
    }

    pub(crate) fn profile(&self) -> Option<AccountProfile> {
        self.login.profile()
    }

    pub(crate) fn local(&self) -> &'a Local {
        self.login.local()
    }

    /// 요청하다가 로그인이 만료됐다.
    pub(crate) fn login_ended(&self) -> bool {
        self.login_ended
    }

    /// 앱이 스스로 요청을 더 보내도 되는지.
    pub(crate) fn may_follow(&self) -> bool {
        !self.held && !self.login_ended
    }

    pub(crate) fn finish<E>(&self, end: E) -> Finished<E> {
        Finished {
            end,
            read_again: self.may_follow() && self.changed,
        }
    }

    /// 쓰기의 결과를 읽어서 확인해도 되는지.
    pub(crate) fn may_confirm(&self) -> bool {
        self.may_follow() && !self.confirmed
    }

    /// 쓰기의 결과를 확인하는 읽기를 시작한다.
    pub(crate) fn note_confirming(&mut self) {
        self.confirmed = true;
    }

    /// 읽은 것이 어긋나 처음부터 다시 읽는다. 이미 한 번 했으면 거짓이다.
    pub(crate) fn take_reread(&mut self) -> bool {
        !std::mem::replace(&mut self.reread, true)
    }

    /// 사용자가 본 상태가 달라졌음을 쓰기 말고 다른 길로 알았다.
    pub(crate) fn note_changed(&mut self) {
        self.changed = true;
    }

    /// 이 작업이 다시 읽다가 실패했다. 부른 쪽도 이어서 읽지 않는다.
    pub(crate) fn hold(&mut self) {
        self.held = true;
    }

    /// 읽지 못한 까닭으로 보일 것. Hub가 기다리라고 했으면 그것이 까닭이다.
    pub(crate) fn unread(&self, reason: Reason) -> Reason {
        if self.held { Reason::Busy } else { reason }
    }

    /// 상태를 읽는다. 토큰의 갱신을 다시 해야 하면 같은 것을 한 번 더 읽는다.
    pub(crate) fn read<T: Shows>(
        &mut self,
        ask: impl Fn(&Session) -> Result<T, SessionError>,
    ) -> Result<Result<T, SessionError>, Late> {
        let result = self.ask(&ask, None)?;
        if result.as_ref().is_err_and(refreshes_again) && !self.refreshed {
            self.refreshed = true;
            return self.ask(&ask, None);
        }
        Ok(result)
    }

    /// 성공할 때마다 계정의 표시 이름을 바꾼다.
    pub(crate) fn overview(&mut self) -> Result<Result<SettingsOverview, SessionError>, Late> {
        let result = self.read(Session::overview)?;
        if let Ok(overview) = &result {
            self.login.set_profile(overview.account.clone());
        }
        Ok(result)
    }

    /// 방금 읽은 상태를 뒤의 쓰기의 바탕으로 삼는다.
    pub(crate) fn basis(&self) -> Basis {
        self.login.shown().basis()
    }

    /// `basis`로 만든 쓰기를 보내면 안 되는지.
    pub(crate) fn is_outdated(&mut self, basis: &Basis, scope: Scope) -> bool {
        let outdated = self.login.shown().is_outdated(basis, scope);
        self.changed |= outdated;
        outdated
    }

    /// 비우기를 보낸다. 결과를 모르면 뒤에 읽는 목록에서 자기가 비운 것을 알아본다.
    pub(crate) fn note_clearing(&mut self, slot: SlotId, generation: u64) {
        self.clearing = generation.checked_add(1).map(|made| (slot, made));
    }

    /// 쓰기를 한 번 보낸다. 스스로 다시 보내지 않는다. `basis`를 읽은 뒤 이 로그인이 다른 상태를 보았으면 보내지 않는다. 토큰의 갱신을 다시 해야 하면 읽기로 한다. 그 읽기에서 로그인이 만료된 것으로 나오면 까닭을 만료로 바꾼다.
    pub(crate) fn write<T: Shows>(
        &mut self,
        basis: &Basis,
        scope: Scope,
        send: impl Fn(&Session) -> Result<T, SessionError>,
    ) -> Result<Written<T>, Late> {
        if self.is_outdated(basis, scope) {
            return Ok(Err(Outdated));
        }
        let slot = match scope {
            Scope::Slot(slot) => Some(slot),
            Scope::Account => None,
        };
        let result = self.ask(&send, slot)?;
        let unchanged = |error| RequestError::from(error).leaves_all_unchanged();
        self.changed |= !result.as_ref().is_err_and(unchanged);
        let error = match result {
            Ok(answer) => return Ok(Ok(Ok(answer))),
            Err(error) => error,
        };
        if refreshes_again(&error) && !self.refreshed {
            self.refreshed = true;
            let read = self.overview()?;
            if read.is_err() && self.login_ended {
                return Ok(Ok(Err(expired(error))));
            }
            self.changed |= !self.login.shown().is_at(basis);
        }
        Ok(Ok(Err(error)))
    }

    /// 모든 요청이 지나는 자리다. `slot`은 쓰기가 바꾸는 칸이다.
    fn ask<T: Shows>(
        &mut self,
        ask: &impl Fn(&Session) -> Result<T, SessionError>,
        slot: Option<SlotId>,
    ) -> Result<Result<T, SessionError>, Late> {
        self.check()?;
        let result = ask(self.login.session());
        match &result {
            Ok(answer) => {
                let clearing = self.clearing;
                answer.show(&mut self.login.shown(), Own { slot, clearing });
            }
            Err(error) => {
                let text = describe::session(error);
                tracing::warn!("a request to the Tasty Hub failed: {text}");
                self.held |= asked_to_wait(error).is_some();
                self.login_ended |= *cause(error) == SessionError::LoginRequired;
            }
        }
        self.check()?;
        Ok(result)
    }
}

/// 결과를 확인하지 못한 쓰기면 그 까닭, 아니면 그 오류.
fn cause(error: &SessionError) -> &SessionError {
    match error {
        SessionError::Unconfirmed { cause, .. } => cause,
        error => error,
    }
}

fn expired(error: SessionError) -> SessionError {
    match error {
        SessionError::Unconfirmed { kind, .. } => SessionError::Unconfirmed {
            kind,
            cause: Box::new(SessionError::LoginRequired),
        },
        _ => SessionError::LoginRequired,
    }
}

/// 갱신의 답을 잃어 Hub가 토큰을 바꿨을 수 있다. Hub는 60초 동안만 옛 토큰에 새 쌍을 주므로 사용자의 다음 조작을
/// 기다리지 않고 한 번 더 한다.
fn refreshes_again(error: &SessionError) -> bool {
    matches!(
        cause(error).next_step(),
        NextStep::RefreshAgain { after: None, .. }
    )
}

fn asked_to_wait(error: &SessionError) -> Option<Duration> {
    match error.next_step() {
        NextStep::RetryLater { after }
        | NextStep::RefreshAgain { after, .. }
        | NextStep::ConfirmOutcome { after } => after,
        _ => None,
    }
}
