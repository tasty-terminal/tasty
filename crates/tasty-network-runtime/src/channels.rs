//! 흐름상 하위로 열어 두는 요청 채널. 마스터와 허브가 구성 적용 · 해제 · 넘기는 요청을 하위에 보낼 때 쓴다.
//!
//! 하위의 기기 ID를 기기 ID 기록에서 프로필로 찾아 채널을 연다. 채널 하나는 요청을 하나씩 처리하므로 같은
//! 하위로 가는 요청은 줄을 선다. 끊긴 채널은 다음 요청 때 다시 연다.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_ipc::remote_link::RequestError;

use crate::NetworkNodes;
use crate::below::Channel;
use crate::service::lock;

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

/// 하위에 보낸 요청이 답을 얻지 못한 까닭.
#[derive(Debug)]
pub(crate) enum CallError {
    /// 하위에 닿지 못했고 아무것도 보내지 않았다.
    NotSent(String),
    /// 보냈지만 답을 받지 못했다. 처리됐는지 모른다.
    NoAnswer(String),
    /// 하위가 오류로 답했다. 그 오류 객체다.
    Remote(Value),
    /// 하위의 답이 한 프레임을 넘었다.
    TooLarge,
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

    fn line(&self, device_id: &str) -> Arc<Line> {
        Arc::clone(
            lock(&self.inner.channels.held)
                .entry(device_id.to_string())
                .or_default(),
        )
    }

    /// 하위 하나에 요청을 보내고 `timeout`까지 답을 기다린다. 채널이 없으면 열고, 쥐고 있던 채널이 끊겨
    /// 있었으면 한 번 다시 열어 보낸다.
    ///
    /// `timeout`은 이 호출을 시작한 때부터 잰다. 채널을 얻는 데 그 시간을 다 썼으면 요청을 보내지 않는다.
    /// 보내는 쪽이 기다리기를 그만둔 요청이 뒤늦게 하위에 닿지 않게 한다. `params`는 보내는 때에 남은
    /// 시간을 받아 요청을 만든다.
    pub(crate) fn call_below(
        &self,
        device_id: &str,
        method: &str,
        params: &dyn Fn(Duration) -> Value,
        timeout: Duration,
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
        let line = self.line(device_id);
        let mut open = crate::view::lock_io(&line.open);
        let was_held = open.is_some();
        let first = match open.take() {
            Some(channel) => channel,
            None => self.open_line(device_id).map_err(CallError::NotSent)?,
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
                let keep = !matches!(other, Err(RequestError::Protocol(_)));
                if keep {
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
        let again = match self.open_line(device_id) {
            Ok(channel) => channel,
            Err(error) if not_written => return Err(CallError::NotSent(error)),
            Err(error) => return Err(CallError::NoAnswer(error)),
        };
        let timeout = match left() {
            Ok(left) => left,
            Err(late) => {
                *open = Some(again);
                return Err(late);
            }
        };
        let answer = again.call(method, params(timeout), timeout);
        if !matches!(
            answer,
            Err(RequestError::Io(_) | RequestError::Closed(_) | RequestError::Protocol(_))
        ) {
            *open = Some(again);
        }
        settled(answer)
    }

    /// 하위의 기기 ID를 기기 ID 기록에서 프로필로 찾아 채널을 연다. 그 프로필에서 다른 기기가 답하면 열지
    /// 않는다. 확인한 기기 ID는 기록에 적는다.
    pub(crate) fn open_line(&self, device_id: &str) -> Result<Box<dyn Channel>, String> {
        let dir = self.dir().map_err(|refusal| refusal.message)?;
        let peers = self.read_peers(&dir);
        let profile = peers
            .profile_of(device_id)
            .ok_or("no profile is recorded for that device")?
            .to_string();
        let channel = self.inner.below.open(&profile)?;
        let seen = channel.device_id();
        self.record_peers(&dir, &[(profile.clone(), seen.clone())]);
        if seen != device_id {
            return Err(format!(
                "the profile {profile} now reaches another device ({seen})"
            ));
        }
        Ok(channel)
    }
}

/// 채널을 얻는 사이에 시한이 지나 보내지 않은 요청의 까닭.
const TOO_LATE: &str = "the timeout passed before the request could be sent";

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
