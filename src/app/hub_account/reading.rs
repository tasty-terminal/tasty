//! 저장 칸을 읽고, 이 컴퓨터의 기록에 있는 것(기기 이름, 토큰과 데이터 키를 둔 곳)을 상태에 맞춘다.

use tasty_account_hub::DeviceName;
use tasty_hub_account::{
    LoginMark, ReadError, RecordWrite, RecordsProblem, Reply, Snapshot, StoredAt, parse_device_name,
};

use super::state::{Listed, LoginState, SlotsState};
use super::{Answer, HubAccount, HubEvent, Wake};

/// [`Account::settled`](tasty_hub_account::Account::settled)의 답. `mark`는 물어본 로그인이다.
pub(super) struct Settled {
    mark: Option<LoginMark>,
    record: RecordWrite,
    stored: Option<StoredAt>,
}

/// 바꾸는 중인 기기 이름.
pub(super) struct Naming {
    name: String,
    reply: Reply<Result<RecordWrite, RecordsProblem>>,
}

/// 화면에 쓰는 기기 이름. 없으면 빈 글이다.
pub(super) fn shown_name(name: Option<String>) -> String {
    name.unwrap_or_default()
}

impl HubAccount {
    /// 저장 칸을 새로 읽는다. 앞서 맡긴 읽기의 답은 버린다. 로그인하지 않았으면 읽지 않는다.
    pub(super) fn read_slots(&mut self, wake: &Wake) {
        let signed_in = matches!(self.state.login, LoginState::SignedIn { .. });
        let Some(login) = self.login.clone().filter(|_| signed_in) else {
            return;
        };
        self.reads += 1;
        let number = self.reads;
        self.state.slots = SlotsState::Loading;
        login.read(
            self.held.attempts.pending(),
            self.answer(wake, move |result| Answer::Read(number, result)),
        );
    }

    /// 앞 로그인의 저장 칸과 이름을 버린다. 늦게 온 답도 버린다.
    pub(super) fn leave_slots(&mut self) {
        self.reads += 1;
        self.state.session += 1;
        self.drop_received();
        self.state.clearing.clear();
        self.drop_saves();
        self.drop_key_work();
        self.state.slots = SlotsState::Unread;
        self.state.profile = None;
    }

    /// 받는 중이거나 받은 칸을 버린다. 창도 그것으로 만든 미리보기를 버리고, 적용을 맡긴 가져오기만 끝까지 간다.
    pub(super) fn drop_received(&mut self) {
        self.leave_get();
        self.state.dropped += 1;
    }

    /// Hub에서 읽은 목록을 보인다.
    pub(super) fn show_list(&mut self, number: u64, snapshot: Snapshot, wake: &Wake) {
        self.held.list_shown(number);
        self.state.returning = false;
        let learned = self.held.learn(&snapshot);
        for slot in &learned.cleared {
            if !self.is_cleared_by_left_work(*slot) {
                self.cleared_late(slot.get());
            }
        }
        let listed = Listed { number, snapshot };
        self.state.slots = SlotsState::Loaded(listed.clone());
        // 저장과 비우기의 말은 앞의 암호 변경이 되었는지에 달려 있다.
        let unsure = self.judge_keys(&listed, learned.unsure) || learned.unsure;
        self.choose_unsent(&listed.snapshot, &learned.cleared, unsure);
        self.saves_listed(wake);
        self.keys_listed(wake);
    }

    /// 마지막으로 읽은 계정의 이름을 옮긴다. 어떤 일이든 목록을 읽었을 수 있고, 그 일이 실패했어도 이름은 새것이다. 그래서 답을
    /// 받을 때마다 부른다.
    pub(super) fn show_profile(&mut self) {
        if let Some(profile) = self.login.as_ref().and_then(|login| login.profile()) {
            self.state.profile = Some(profile);
        }
    }

    pub(super) fn slots_read(
        &mut self,
        number: u64,
        result: Result<Snapshot, ReadError>,
        wake: &Wake,
    ) {
        if number != self.reads {
            return;
        }
        self.state.slots = match result {
            // 답을 잃기 전에 맡긴 읽기다. 들고 있는 데이터 키를 함께 넘겨 다시 읽으면 암호를 묻지 않는다.
            Ok(snapshot) if self.held.attempts.can_open(&snapshot) => {
                self.hand_made_key(&snapshot);
                return self.read_slots(wake);
            }
            Ok(snapshot) => {
                self.show_list(number, snapshot, wake);
                return self.settle(wake);
            }
            Err(ReadError::Request(error)) if error.login_ended() => {
                return self.expire(wake);
            }
            Err(ReadError::KeyStore(error)) => SlotsState::KeyStore(error),
            // 버려진 읽기도 로그인이 그대로면 읽지 못한 것이다. 기다리는 채로 두지 않는다.
            Err(error) => SlotsState::Failed(error.reason()),
        };
        self.tell_unsent();
        self.saves_unread(wake);
        self.keys_unread(wake);
        self.settle(wake);
    }

    /// Hub가 로그인이 끝났다고 했다. 보지 않은 변경이나 충돌이 남아 있으면 저장 칸이 그대로라고 하지 않는다.
    pub(super) fn expire(&mut self, wake: &Wake) {
        self.drop_seen_conflict();
        self.tell_unsent();
        self.guess_keys();
        self.expire_saves();
        // 이 컴퓨터에서 한 일이 없는 충돌은 모르는 변경이 아니다.
        let conflict = self.state.conflict.is_some_and(|words| !words.untouched);
        let unsure = self.held.has_unseen() || conflict || self.has_untold_saves();
        // 요청은 한 줄로 나가므로 기다리던 비우기는 보내지 않은 것이다.
        let waiting = self.state.clearing.iter().map(|_| HubEvent::ClearExpired);
        self.events.extend(waiting);
        self.state.returning = true;
        self.unname_imports();
        self.login = None;
        self.leave_slots();
        self.state.sign_out.drop_failure();
        self.state.login = LoginState::Expired { unsure };
        self.settle(wake);
    }

    /// 앞서 맡긴 일이 끝난 뒤의 기록과, 토큰과 데이터 키를 둔 곳을 알아본다. 결과에 그 값이 없는 일 뒤에 부른다.
    pub(super) fn settle(&self, wake: &Wake) {
        let mark = self.login.as_ref().map(tasty_hub_account::Login::mark);
        let done = self.answer(wake, Answer::Settled);
        let Some(account) = &self.account else {
            return;
        };
        let asked = account.settled(self.login.as_ref(), move |record, stored| {
            done(Settled {
                mark,
                record,
                stored,
            });
        });
        if let Err(error) = asked {
            tracing::warn!("could not check the Tasty Hub record: {error}");
        }
    }

    pub(super) fn settled(&mut self, settled: Settled) {
        let current = self.login.as_ref().map(tasty_hub_account::Login::mark);
        if let (Some(now), LoginState::SignedIn { storage }) =
            (settled.stored, &mut self.state.login)
            && settled.mark == current
        {
            *storage = now.login;
            self.state.keys.storage = now.key;
        }
        self.note_record(settled.record);
    }

    /// `name`을 이 컴퓨터의 기기 이름으로 쓴다. 쓸 수 없는 이름은 창이 보내지 않는다.
    pub(super) fn set_device_name(&mut self, name: &str, wake: &Wake) {
        let Ok(name) = parse_device_name(name) else {
            tracing::warn!("a device name that cannot be used was not set");
            return;
        };
        let Some(account) = &self.account else {
            return;
        };
        self.naming = Some(Naming {
            name: name
                .as_ref()
                .map(DeviceName::as_str)
                .map(str::to_owned)
                .unwrap_or_default(),
            reply: account.local().set_device_name(name),
        });
        // 이름을 쓴 다음에 끝나므로 답을 거둘 때 메인 루프를 깨운다.
        self.settle(wake);
    }

    pub(super) fn poll_naming(&mut self) {
        let Some(answer) = self.naming.as_ref().and_then(|naming| naming.reply.poll()) else {
            return;
        };
        let Some(naming) = self.naming.take() else {
            return;
        };
        match answer {
            Ok(Ok(record)) => {
                self.state.device_name = naming.name.into();
                // 파일에 쓰지 못했으면 저장했다고 말하지 않는다. 기록을 쓰지 못했다는 알림이, 앞서 닫았어도 다시 말한다.
                if record == RecordWrite::Written {
                    self.events.push(HubEvent::DeviceSaved);
                } else {
                    self.record_closed = false;
                    self.state.names_unsaved += 1;
                }
                self.note_record(record);
            }
            Ok(Err(problem)) => {
                tracing::warn!("could not set the device name: {problem:?}");
            }
            Err(stopped) => tracing::warn!("could not set the device name: {stopped}"),
        }
    }
}
