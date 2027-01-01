//! 흐름상 하위로 열어 두는 요청 채널. 마스터와 허브가 구성 적용 · 해제 · 넘기는 요청을 하위에 보낼 때 쓴다.
//!
//! 하위의 기기 ID를 기기 ID 기록에서 프로필로 찾아 채널을 연다. 채널 하나는 요청을 하나씩 처리하므로 같은
//! 하위로 가는 요청은 줄을 선다. 제출만은 요청마다 채널을 따로 연다([`WhenBusy::Apart`]). 끊긴 채널은 다음 요청 때
//! 다시 연다.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_ipc::protocol::{
    ERR_COMMAND_QUEUE_FULL, ERR_CONNECTION_LIMIT_REACHED, ERR_EXPIRED_BEFORE_RUN,
    ERR_FIRST_LINE_IDLE,
};
use tasty_ipc::remote_link::RequestError;
use tasty_network_nodes::OFFER_METHOD;
use tasty_settings::NetworkRole;

use crate::below::Channel;
use crate::results::SUBMIT_METHOD;
use crate::service::lock;
use crate::{ERR_NETWORK_REFUSED, NetworkNodes};

/// 하위 하나로 가는 채널. 아직 열지 않았거나 끊겼으면 비어 있다.
#[derive(Default)]
struct Line {
    open: Mutex<Option<Box<dyn Channel>>>,
}

/// 하위의 기기 ID마다의 채널.
#[derive(Default)]
pub(crate) struct Channels {
    held: Mutex<BTreeMap<String, Arc<Line>>>,
}

/// 채널을 열지 못한 까닭.
#[derive(Debug)]
pub(crate) enum OpenError {
    /// 그 기기로 가는 프로필이 기기 ID 기록에 없다. 다시 해도 같다.
    NoProfile,
    Other(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProfile => f.write_str(NO_PROFILE),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl From<OpenError> for CallError {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::NoProfile => Self::NoProfile,
            OpenError::Other(why) => Self::NotSent(why),
        }
    }
}

pub(crate) const NO_PROFILE: &str = "no profile is recorded for that device";

/// 하위에 보낸 요청이 답을 얻지 못한 까닭.
#[derive(Debug)]
pub(crate) enum CallError {
    /// 그 기기로 가는 프로필이 이 노드의 기기 ID 기록에 없다. 아무것도 보내지 않았고 다시 해도 같다.
    NoProfile,
    /// 하위에 닿지 못했고 아무것도 보내지 않았다.
    NotSent(String),
    /// 보냈지만 답을 받지 못했다. 처리됐는지 모른다.
    NoAnswer(String),
    /// 하위가 오류로 답했다. 그 오류 객체다.
    Remote(Value),
    /// 하위의 답이 한 프레임을 넘었다.
    TooLarge,
}

/// 하위로 열어 둔 채널을 쓰는 방법. 다른 요청이 그 채널을 쓰고 있을 때 하는 일이 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhenBusy {
    /// 앞 요청이 끝나기를 기다린다.
    Wait,
    /// 이번 요청에만 쓰는 채널을 하나 더 연다.
    OpenAnother,
    /// 열어 둔 채널을 쓰지 않고 언제나 이번 요청에만 쓰는 채널을 연다.
    Apart,
}

impl WhenBusy {
    /// 마지막 노드가 처리할 `method`를 보낼 때 하는 일. 가능 여부는 여러 노드에 한꺼번에 묻고 짧게
    /// 기다린다. 꺼진 노드에 접속하는 질문이 같은 하위를 거치는 다른 질문의 시간을 다 쓰지 않게 한다.
    ///
    /// 제출은 맡은 노드가 접수를 정할 때까지 답이 없다. 열어 둔 채널로 보내면 그동안, 그리고 보낸 쪽이 시한을 넘겨
    /// 그만둔 뒤에도 그 노드가 답할 때까지, 같은 하위로 가는 조회와 취소가 막힌다.
    pub(crate) fn of(method: &str) -> Self {
        match method {
            OFFER_METHOD | "agent.budget_list" => Self::OpenAnother,
            SUBMIT_METHOD => Self::Apart,
            _ => Self::Wait,
        }
    }
}

impl NetworkNodes {
    /// 흐름상 하위 목록을 바꾼다. 목록에서 빠진 하위의 채널은 닫고, 새 하위의 채널은 뒤에서 연다.
    pub(crate) fn hold(&self, below: &[String]) {
        let unopened: Vec<String> = {
            let mut held = lock(&self.inner.channels.held);
            held.retain(|device_id, _| below.contains(device_id));
            below
                .iter()
                .filter(|device_id| !held.contains_key(*device_id))
                .cloned()
                .collect()
        };
        if unopened.is_empty() {
            return;
        }
        for device_id in &unopened {
            self.line(device_id);
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("network-channels".into())
            .spawn(move || {
                for device_id in unopened {
                    // 그사이 목록에서 빠진 하위의 자리를 다시 만들지 않는다.
                    let listed = lock(&service.inner.channels.held)
                        .get(&device_id)
                        .cloned();
                    let Some(line) = listed else {
                        continue;
                    };
                    let mut open = crate::view::lock_io(&line.open);
                    if open.is_some() {
                        continue;
                    }
                    match service.open_line(&device_id) {
                        Ok(channel) => *open = Some(channel),
                        Err(error) => {
                            tracing::debug!(%device_id, %error, "the channel to a node below did not open; the next request opens it");
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::debug!(%error, "the channel thread did not start; the next request opens the channels");
        }
    }

    /// 지금 채널을 둔 하위의 기기 ID.
    #[cfg(test)]
    pub(crate) fn held(&self) -> Vec<String> {
        lock(&self.inner.channels.held).keys().cloned().collect()
    }

    /// 그 하위로 열어 둔 채널이 있는가.
    #[cfg(test)]
    pub(crate) fn has_open_line(&self, device_id: &str) -> bool {
        lock(&self.line(device_id).open).is_some()
    }

    fn line(&self, device_id: &str) -> Arc<Line> {
        Arc::clone(
            lock(&self.inner.channels.held)
                .entry(device_id.to_string())
                .or_default(),
        )
    }

    /// 하위 하나에 요청을 보내고 `timeout`까지 답을 기다린다. 채널이 없으면 열고, 쥐고 있던 채널이 끊겨
    /// 있었으면 한 번 다시 열어 보낸다. 따로 연 채널([`WhenBusy`])은 답을 받은 뒤 버린다.
    ///
    /// `timeout`은 이 호출을 시작한 때부터 잰다. 채널을 얻는 데 그 시간을 다 썼으면 요청을 보내지 않는다.
    /// 보내는 쪽이 기다리기를 그만둔 요청이 뒤늦게 하위에 닿지 않게 한다. `params`는 보내는 때에 남은
    /// 시간을 받아 요청을 만든다.
    ///
    /// 첫 요청을 쓴 뒤 답을 받기 전에 채널이 끊겼으면 하위는 그 요청을 처리했을 수 있다. 그때는 다시 보낸
    /// 요청이 처리된 결과를 얻지 못하는 한 [`CallError::NoAnswer`]다.
    pub(crate) fn call_below(
        &self,
        device_id: &str,
        method: &str,
        params: &dyn Fn(Duration) -> Value,
        timeout: Duration,
        when_busy: WhenBusy,
    ) -> Result<Value, CallError> {
        let deadline = Instant::now() + timeout;
        let left = || {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                Err(CallError::NotSent(TOO_LATE.into()))
            } else {
                Ok(left)
            }
        };
        crate::view::off_main("a request to a node below");
        let on_its_own = || {
            let channel = self.open_line(device_id)?;
            let timeout = left()?;
            settled(channel.call(method, params(timeout), timeout))
        };
        if when_busy == WhenBusy::Apart {
            return on_its_own();
        }
        let line = self.line(device_id);
        let mut open = match (line.open.try_lock(), when_busy) {
            (Ok(open), _) => open,
            (Err(TryLockError::WouldBlock), WhenBusy::OpenAnother) => return on_its_own(),
            (Err(_), _) => crate::view::lock_io(&line.open),
        };
        // 프로필이 바뀐 채널은 버리고 새 프로필로 다시 연다.
        if open.as_ref().is_some_and(|channel| channel.stale()) {
            *open = None;
        }
        let was_held = open.is_some();
        let first = match open.take() {
            Some(channel) => channel,
            None => self.open_line(device_id)?,
        };
        let timeout = match left() {
            Ok(left) => left,
            Err(late) => {
                *open = Some(first);
                return Err(late);
            }
        };
        let failure = match first.call(method, params(timeout), timeout) {
            Err(error @ (RequestError::Io(_) | RequestError::Closed(_))) => error,
            other => {
                if keeps_channel(&other, when_busy) {
                    *open = Some(first);
                }
                return settled(other);
            }
        };
        drop(first);
        let not_written = matches!(failure, RequestError::Io(_));
        if !was_held {
            return Err(broken(not_written, &failure));
        }
        // 쥐고 있던 채널이 그사이에 끊겼다. 다시 열어 한 번 더 보낸다.
        let ended = |answer: Result<Value, CallError>| {
            if not_written {
                answer
            } else {
                answer.map_err(after_a_lost_answer)
            }
        };
        let again = match self.open_line(device_id) {
            Ok(channel) => channel,
            Err(error) => return ended(Err(error.into())),
        };
        let timeout = match left() {
            Ok(left) => left,
            Err(late) => {
                *open = Some(again);
                return ended(Err(late));
            }
        };
        let answer = again.call(method, params(timeout), timeout);
        if keeps_channel(&answer, when_busy) {
            *open = Some(again);
        }
        ended(settled(answer))
    }

    /// 노드 하나에 요청을 보내고 `timeout`까지 답을 기다린다. 그 노드로 열어 둔 하위 채널이 있으면 그
    /// 채널로 보내고, 없으면 이번 요청에만 쓰는 채널을 연다. 흐름상 하위가 아닌 노드에 해제를 다시 보낼 때
    /// 쓴다.
    pub(crate) fn call_node(
        &self,
        device_id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        if lock(&self.inner.channels.held).contains_key(device_id) {
            return self.call_below(
                device_id,
                method,
                &|_| params.clone(),
                timeout,
                WhenBusy::Wait,
            );
        }
        let channel = self.open_line(device_id)?;
        settled(channel.call(method, params, timeout))
    }

    /// 하위의 프로필이 바뀌었다. 그 하위로 열어 둔 채널을 버려 다음 요청이 새 프로필로 열게 한다.
    pub(crate) fn drop_line(&self, device_id: &str) {
        let line = lock(&self.inner.channels.held).get(device_id).cloned();
        if let Some(line) = line {
            *crate::view::lock_io(&line.open) = None;
        }
    }

    /// 접속 프로필 `changed`의 설정이 바뀌었다. 이 노드가 마스터이거나 소속이 있는 허브면, 그 프로필로 가는
    /// 머신 목록의 연결을 한 번 열어 기기 ID를 확인한다. 흐름에 쓰이지 않아 열어 둔 채널이 없는 연결도
    /// 다음 접속을 기다리지 않고 다른 기기가 나타난 것을 안다(`saw_device`). 사본만 보고 스레드를
    /// 띄우므로 부른 쪽은 기다리지 않는다.
    pub fn profile_changed(&self, changed: &str) {
        let uses_profiles = match self.settings().role {
            NetworkRole::Master => true,
            NetworkRole::Hub => {
                matches!(self.seen(|view| view.membership.clone()), Ok(Some(_)))
            }
            NetworkRole::Leaf => false,
        };
        if !uses_profiles {
            return;
        }
        let (service, changed) = (self.clone(), changed.to_string());
        let spawned = std::thread::Builder::new()
            .name("network-profile".into())
            .spawn(move || service.check_profile(&changed));
        if let Err(error) = spawned {
            tracing::warn!(%error, "the thread that checks a changed profile did not start");
        }
    }

    fn check_profile(&self, changed: &str) {
        let (Ok(dir), Ok(targets)) = (self.dir(), self.targets()) else {
            return;
        };
        for profile in self.inner.below.profiles_using(changed) {
            if !targets.iter().any(|target| target.profile == profile) {
                continue;
            }
            match self.inner.below.open(&profile) {
                Ok(channel) => self.saw_device(&dir, &profile, &channel.device_id()),
                Err(error) => {
                    tracing::debug!(%profile, %error, "the changed profile did not open; the next connection checks its device");
                }
            }
        }
    }

    /// 하위의 기기 ID를 기기 ID 기록에서 프로필로 찾아 채널을 연다. 그 프로필에서 다른 기기가 답하면 열지
    /// 않고, 하위 연결에 다른 기기가 나타난 것으로 다룬다(`saw_device`).
    pub(crate) fn open_line(&self, device_id: &str) -> Result<Box<dyn Channel>, OpenError> {
        let dir = self
            .dir()
            .map_err(|refusal| OpenError::Other(refusal.message))?;
        // 기록을 읽지 못한 것은 프로필 기록이 없는 것과 다르다.
        let peers = self.load_peers(&dir).map_err(OpenError::Other)?;
        let profile = peers
            .profile_of(device_id)
            .ok_or(OpenError::NoProfile)?
            .to_string();
        let channel = self.inner.below.open(&profile).map_err(OpenError::Other)?;
        let seen = channel.device_id();
        self.saw_device(&dir, &profile, &seen);
        if seen != device_id {
            return Err(OpenError::Other(format!(
                "the profile {profile} now reaches another device ({seen})"
            )));
        }
        Ok(channel)
    }
}

/// 채널을 얻는 사이에 시한이 지나 보내지 않은 요청의 까닭.
const TOO_LATE: &str = "the timeout passed before the request could be sent";

/// 요청을 처리하던 중의 실패. 저장소가 바빠 시작하지 못한 것도 이 코드로 답한다.
const INTERNAL_ERROR: i32 = -32603;

/// 요청에 적는 남은 시간(밀리초).
pub(crate) fn millis(left: Duration) -> u64 {
    u64::try_from(left.as_millis()).unwrap_or(u64::MAX)
}

fn broken(not_written: bool, failure: &RequestError) -> CallError {
    let why = format!("{failure:?}");
    if not_written {
        CallError::NotSent(why)
    } else {
        CallError::NoAnswer(why)
    }
}

/// 이 답을 받은 뒤에도 채널을 다음 요청에 쓰는가. 시한을 넘긴 가능 여부 질문의 채널은 버린다. 하위가
/// 꺼진 노드에 아직 접속하는 중일 수 있고, 그동안 그 채널의 다음 요청에는 답하지 않는다.
fn keeps_channel(answer: &Result<Value, RequestError>, when_busy: WhenBusy) -> bool {
    match answer {
        Err(RequestError::Io(_) | RequestError::Closed(_) | RequestError::Protocol(_)) => false,
        Err(RequestError::TimedOut) => when_busy == WhenBusy::Wait,
        _ => true,
    }
}

/// 앞서 보낸 요청의 답을 잃은 뒤 다시 보낸 요청의 실패. 다시 보낸 요청이 처리되지 않았다는 답은 앞의
/// 요청도 처리되지 않았다는 뜻이 아니므로, 처리됐는지 모르는 것으로 바꾼다.
fn after_a_lost_answer(error: CallError) -> CallError {
    let why = match &error {
        CallError::NoProfile | CallError::NotSent(_) => crate::membership::describe(&error),
        CallError::Remote(answer) if not_run(answer) => answer["message"]
            .as_str()
            .map_or_else(|| answer.to_string(), str::to_string),
        _ => return error,
    };
    CallError::NoAnswer(format!(
        "the answer to the first request was lost, and the request sent again was not run: {why}"
    ))
}

/// 요청을 처리하지 않았다는 오류인가: 넘기는 노드가 아래로 보내지 않았거나, 네트워크의 요청으로 받지
/// 않았거나, 명령을 시작하지 않았거나, 저장하지 못했다.
fn not_run(error: &Value) -> bool {
    if let Some(sent) = error.pointer("/data/relay/sent") {
        return sent == false;
    }
    let code = error["code"].as_i64();
    [
        ERR_NETWORK_REFUSED,
        ERR_CONNECTION_LIMIT_REACHED,
        ERR_COMMAND_QUEUE_FULL,
        ERR_FIRST_LINE_IDLE,
        ERR_EXPIRED_BEFORE_RUN,
        INTERNAL_ERROR,
    ]
    .iter()
    .any(|known| code == Some(i64::from(*known)))
}

fn settled(answer: Result<Value, RequestError>) -> Result<Value, CallError> {
    match answer {
        Ok(value) => Ok(value),
        Err(RequestError::Remote(error)) => Err(CallError::Remote(error)),
        Err(RequestError::ResponseTooLarge) => Err(CallError::TooLarge),
        Err(RequestError::TimedOut) => {
            Err(CallError::NoAnswer("no answer within the timeout".into()))
        }
        Err(RequestError::Io(error)) => Err(CallError::NotSent(error.to_string())),
        Err(other) => Err(CallError::NoAnswer(format!("{other:?}"))),
    }
}
