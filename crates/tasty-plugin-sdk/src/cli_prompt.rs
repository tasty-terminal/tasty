//! 명령을 실행한 CLI 사용자에게 묻기 — 예/아니오, 선택지, 자유 입력.
//!
//! 터미널에서 실행한 `tasty <plugin> <command>`는 요청에 채널(`_tasty_cli_prompt`)을 싣는다.
//! [`CliPrompt::from_request`]가 그 채널을 꺼내고, 질문 메서드는 사용자가 답하거나 기한이 지날 때까지
//! 기다렸다가 돌아온다. 채널이 없는 호출(스크립트·에이전트·다른 플러그인·원격)은 `None`이므로 묻지 않고
//! 기본 동작을 한다. 기한이 지나거나 사용자가 입력을 닫아도 오류가 아니다. [`Answer`]로 구별한다.
//!
//! # 기한
//!
//! 기본 기한은 30초이고 호스트가 1초~120초로 맞춘다. 처리기 안에서 바로 부르면 그동안 worker 가 다음
//! 요청을 받지 못한다. 호스트의 ping 무응답 기준(60초)을 넘길 수 있으면(긴 기한, 질문 여러 개)
//! [`IpcMethodCtx::defer`](crate::plugin::IpcMethodCtx::defer)로 답을 미루고 다른 스레드에서 묻는다.
//! 호스트는 namespace 호출 하나를 150초까지만 기다린다(`crate::deferred` 모듈 문서).
//!
//! 질문 앞에 보이는 플러그인 ID는 호스트가 호출자에서 얻는다. 이 메서드를 모르는 구 호스트는 호출을
//! 거절하므로 [`PluginError::HostCall`]을 받으면 묻지 않은 것으로 처리한다.

use std::time::Duration;

use serde_json::{Value, json};

use crate::{HostHandle, PluginError};

/// CLI가 요청에 싣는 채널의 키.
pub const CHANNEL_KEY: &str = "_tasty_cli_prompt";

/// 호스트의 응답을 기한보다 이만큼 더 기다린다. 호스트는 기한을 메인 루프 회차에 확인한다.
const REPLY_MARGIN: Duration = Duration::from_secs(15);
const DEFAULT_WAIT: Duration = Duration::from_secs(30);

/// 질문 하나의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer<T> {
    Value(T),
    /// 사용자가 입력을 닫았다.
    Cancelled,
    /// 기한 안에 답이 없었다.
    TimedOut,
}

impl<T> Answer<T> {
    /// 답이 있으면 그 값.
    pub fn value(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Cancelled | Self::TimedOut => None,
        }
    }
}

/// 이 호출을 실행한 CLI 사용자에게 묻는 통로.
#[derive(Clone)]
pub struct CliPrompt {
    host: HostHandle,
    channel: String,
    wait: Duration,
}

impl CliPrompt {
    /// 요청에 채널이 있으면 통로를 만든다. 없으면 물어볼 사용자가 없다.
    pub fn from_request(host: &HostHandle, params: &Value) -> Option<Self> {
        let channel = params.get(CHANNEL_KEY)?.as_str()?.to_string();
        Some(Self {
            host: host.clone(),
            channel,
            wait: DEFAULT_WAIT,
        })
    }

    /// 답을 기다릴 시간. 호스트가 1초~120초로 맞춘다.
    pub fn with_timeout(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// 예/아니오. `default`는 빈 줄로 답했을 때의 값이다.
    pub fn confirm(
        &self,
        message: &str,
        default: Option<bool>,
    ) -> Result<Answer<bool>, PluginError> {
        self.ask(json!({ "kind": "confirm", "message": message, "default": default }))
            .and_then(|answer| typed(answer, Value::as_bool))
    }

    /// 선택지 중 하나. 2개에서 20개까지 줄 수 있다.
    pub fn choose(
        &self,
        message: &str,
        choices: &[&str],
        default: Option<&str>,
    ) -> Result<Answer<String>, PluginError> {
        self.ask(
            json!({ "kind": "choice", "message": message, "choices": choices, "default": default }),
        )
        .and_then(|answer| typed(answer, |v| v.as_str().map(str::to_owned)))
    }

    /// 자유 입력 한 줄. 입력은 화면에 보인다. 비밀값을 받는 데 쓰지 않는다.
    pub fn text(
        &self,
        message: &str,
        default: Option<&str>,
    ) -> Result<Answer<String>, PluginError> {
        self.ask(json!({ "kind": "text", "message": message, "default": default }))
            .and_then(|answer| typed(answer, |v| v.as_str().map(str::to_owned)))
    }

    fn ask(&self, mut params: Value) -> Result<Answer<Value>, PluginError> {
        params["channel"] = json!(self.channel);
        params["timeout_ms"] = json!(u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX));
        let mut host = self.host.clone();
        host.timeout = self
            .wait
            .clamp(Duration::from_secs(1), Duration::from_secs(120))
            + REPLY_MARGIN;
        parse_outcome(&host.call(METHOD, params)?)
    }
}

const METHOD: &str = "cli_prompt.ask";

fn malformed(reply: &Value) -> PluginError {
    PluginError::HostCall {
        method: METHOD.into(),
        message: format!("unexpected reply: {reply}"),
        code: None,
    }
}

fn parse_outcome(reply: &Value) -> Result<Answer<Value>, PluginError> {
    match (
        reply.get("answered").and_then(Value::as_bool),
        reply.get("reason").and_then(Value::as_str),
    ) {
        (Some(true), _) => reply
            .get("value")
            .cloned()
            .map(Answer::Value)
            .ok_or_else(|| malformed(reply)),
        (Some(false), Some("cancelled")) => Ok(Answer::Cancelled),
        (Some(false), Some("timeout")) => Ok(Answer::TimedOut),
        _ => Err(malformed(reply)),
    }
}

fn typed<T>(
    answer: Answer<Value>,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Answer<T>, PluginError> {
    match answer {
        Answer::Value(value) => read(&value)
            .map(Answer::Value)
            .ok_or_else(|| malformed(&value)),
        Answer::Cancelled => Ok(Answer::Cancelled),
        Answer::TimedOut => Ok(Answer::TimedOut),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_outcomes_are_told_apart_and_a_wrong_type_is_an_error() {
        let answered = parse_outcome(&json!({"answered": true, "value": true})).unwrap();
        assert_eq!(
            typed(answered, Value::as_bool).unwrap(),
            Answer::Value(true)
        );
        assert_eq!(
            parse_outcome(&json!({"answered": false, "reason": "timeout"})).unwrap(),
            Answer::TimedOut
        );
        assert_eq!(
            parse_outcome(&json!({"answered": false, "reason": "cancelled"})).unwrap(),
            Answer::Cancelled
        );
        for bad in [
            json!({}),
            json!({"answered": true}),
            json!({"answered": false, "reason": "?"}),
        ] {
            assert!(parse_outcome(&bad).is_err(), "{bad}");
        }
        assert!(typed(Answer::Value(json!("yes")), Value::as_bool).is_err());
        assert_eq!(Answer::Value(1).value(), Some(1));
        assert_eq!(Answer::<u8>::TimedOut.value(), None);
    }
}
