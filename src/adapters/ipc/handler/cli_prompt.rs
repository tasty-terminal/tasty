//! 플러그인이 자기 명령을 실행한 CLI 사용자에게 묻는 질문(`cli_prompt.*`).
//!
//! 플러그인은 명령을 처리하는 도중 `cli_prompt.ask`로 질문을 맡기고 답을 기다린다. 질문은 CLI가
//! 요청에 실은 채널(`_tasty_cli_prompt`)에 걸리고, 그 CLI만 `cli_prompt.pending`으로 가져가
//! `cli_prompt.answer`로 답한다. 채널은 CLI가 만든 난수라 다른 호출자는 그 질문을 보거나 답하지 못한다.
//!
//! 질문한 플러그인의 ID는 호출자에서 얻는다. 플러그인이 보낸 값으로 정하지 않으므로 다른 플러그인을
//! 사칭할 수 없다. 기한·문구 길이·선택지 수·동시 질문 수의 상한은 여기서 강제한다.
//! 계약은 docs/dev-guide/plugin-development.md "CLI 사용자에게 묻기"에 있다.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use crate::app::services::AppServices;

/// 질문을 받지 않았거나 답을 받지 않았다. `data.reason`이 사유다.
pub(crate) const REFUSED: i32 = -32026;

/// 플러그인이 기한을 주지 않았을 때의 답 대기 시간.
const DEFAULT_WAIT: Duration = Duration::from_secs(30);
/// 플러그인이 정할 수 있는 기한의 범위. 상한은 호스트가 namespace 호출 하나를 기다리는 시간보다 짧다.
const MIN_WAIT: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(120);
/// 문구·선택지·답의 길이 상한(문자 수)과 선택지 수 상한.
const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_CHOICE_CHARS: usize = 200;
const MAX_CHOICES: usize = 20;
const MAX_ANSWER_CHARS: usize = 4000;
/// 동시에 열어 둘 수 있는 질문 수. 채널 하나에는 질문이 하나만 열린다.
const MAX_OPEN: usize = 64;

/// 질문의 종류와 그 종류의 인자.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Confirm {
        default: Option<bool>,
    },
    Choice {
        choices: Vec<String>,
        default: Option<String>,
    },
    Text {
        default: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Open,
    Answered(Value),
    Cancelled,
}

/// 질문이 끝난 모양. 플러그인은 셋 모두 성공 응답으로 받는다.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Answered(Value),
    Cancelled,
    TimedOut,
}

#[derive(Debug)]
struct Question {
    ask_id: u64,
    plugin_id: String,
    message: String,
    kind: Kind,
    deadline: Instant,
    state: State,
}

/// 열려 있는 질문. 채널이 키다.
#[derive(Debug, Default)]
pub(crate) struct Prompts {
    next_id: u64,
    by_channel: HashMap<String, Question>,
}

/// 거절 사유. `data.reason`에 그대로 싣는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    NotPlugin,
    ChannelBusy,
    TooManyQuestions,
    NoQuestion,
    InvalidAnswer,
}

impl Refusal {
    fn reason(self) -> &'static str {
        match self {
            Self::NotPlugin => "not_plugin",
            Self::ChannelBusy => "channel_busy",
            Self::TooManyQuestions => "too_many_questions",
            Self::NoQuestion => "no_question",
            Self::InvalidAnswer => "invalid_answer",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::NotPlugin => "cli_prompt.ask is accepted only from a plugin",
            Self::ChannelBusy => "this channel already has an open question",
            Self::TooManyQuestions => "too many questions are open",
            Self::NoQuestion => "no open question with this channel and ask_id",
            Self::InvalidAnswer => "the answer does not fit the question",
        }
    }

    fn response(self, id: Value) -> JsonRpcResponse {
        JsonRpcResponse::error_with_data(
            id,
            REFUSED,
            self.message(),
            json!({ "reason": self.reason() }),
        )
    }
}

impl Prompts {
    /// 기한이 지난 질문을 지운다. 답을 기다리던 호출이 사라져 남은 질문도 여기서 정리된다.
    fn purge(&mut self, now: Instant) {
        self.by_channel.retain(|_, q| now < q.deadline);
    }

    fn open(
        &mut self,
        channel: &str,
        plugin_id: &str,
        message: String,
        kind: Kind,
        wait: Duration,
        now: Instant,
    ) -> Result<u64, Refusal> {
        self.purge(now);
        if self.by_channel.contains_key(channel) {
            return Err(Refusal::ChannelBusy);
        }
        if self.by_channel.len() >= MAX_OPEN {
            return Err(Refusal::TooManyQuestions);
        }
        self.next_id += 1;
        let ask_id = self.next_id;
        self.by_channel.insert(
            channel.to_string(),
            Question {
                ask_id,
                plugin_id: plugin_id.to_string(),
                message,
                kind,
                deadline: now + wait,
                state: State::Open,
            },
        );
        Ok(ask_id)
    }

    /// 질문이 끝났으면 결과를 꺼낸다. 끝난 질문은 지운다. 질문이 이미 없으면 기한이 지난 것으로 본다.
    fn take_outcome(&mut self, channel: &str, ask_id: u64, now: Instant) -> Option<Outcome> {
        let Some(question) = self.by_channel.get(channel).filter(|q| q.ask_id == ask_id) else {
            return Some(Outcome::TimedOut);
        };
        let outcome = match &question.state {
            State::Answered(value) => Outcome::Answered(value.clone()),
            State::Cancelled => Outcome::Cancelled,
            State::Open if now >= question.deadline => Outcome::TimedOut,
            State::Open => return None,
        };
        self.by_channel.remove(channel);
        Some(outcome)
    }

    /// 채널에 열려 있는 질문을 CLI에 보일 모양으로 돌려준다.
    fn pending(&self, channel: &str, now: Instant) -> Option<Value> {
        let q = self.by_channel.get(channel)?;
        if q.state != State::Open || now >= q.deadline {
            return None;
        }
        let remaining = q.deadline.saturating_duration_since(now);
        let mut out = json!({
            "ask_id": q.ask_id,
            "plugin_id": q.plugin_id,
            "message": q.message,
            "remaining_ms": u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
        });
        match &q.kind {
            Kind::Confirm { default } => {
                out["kind"] = json!("confirm");
                out["default"] = json!(default);
            }
            Kind::Choice { choices, default } => {
                out["kind"] = json!("choice");
                out["choices"] = json!(choices);
                out["default"] = json!(default);
            }
            Kind::Text { default } => {
                out["kind"] = json!("text");
                out["default"] = json!(default);
            }
        }
        Some(out)
    }

    fn answer(
        &mut self,
        channel: &str,
        ask_id: u64,
        answer: Option<&Value>,
        now: Instant,
    ) -> Result<(), Refusal> {
        let question = self
            .by_channel
            .get_mut(channel)
            .filter(|q| q.ask_id == ask_id && q.state == State::Open && now < q.deadline)
            .ok_or(Refusal::NoQuestion)?;
        question.state = match answer {
            None => State::Cancelled,
            Some(value) => State::Answered(checked_answer(&question.kind, value)?),
        };
        Ok(())
    }
}

/// 답이 질문 종류에 맞는지 본다. 선택지 질문은 선택지 중 하나여야 한다.
fn checked_answer(kind: &Kind, value: &Value) -> Result<Value, Refusal> {
    let fits = match kind {
        Kind::Confirm { .. } => value.is_boolean(),
        Kind::Choice { choices, .. } => value
            .as_str()
            .is_some_and(|v| choices.iter().any(|c| c == v)),
        Kind::Text { .. } => value
            .as_str()
            .is_some_and(|v| v.chars().count() <= MAX_ANSWER_CHARS),
    };
    if fits {
        Ok(value.clone())
    } else {
        Err(Refusal::InvalidAnswer)
    }
}

static POISONED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn prompts() -> MutexGuard<'static, Prompts> {
    static PROMPTS: OnceLock<Mutex<Prompts>> = OnceLock::new();
    crate::poison::recover_mutex(
        PROMPTS.get_or_init(Mutex::default).lock(),
        "cli prompts",
        &POISONED,
    )
}

/// 채널은 CLI가 만든 32자리 소문자 16진수다.
fn channel_of(params: &Value) -> Result<&str, String> {
    params
        .get("channel")
        .and_then(Value::as_str)
        .filter(|c| c.len() == 32 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .ok_or_else(|| "'channel' must be 32 lowercase hex characters".to_string())
}

fn bounded_text(params: &Value, key: &str, max_chars: usize) -> Result<Option<String>, String> {
    match params.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|v| v.chars().count() <= max_chars)
            .map(|v| Some(v.to_string()))
            .ok_or_else(|| format!("'{key}' must be a string of at most {max_chars} characters")),
    }
}

fn parse_kind(params: &Value) -> Result<Kind, String> {
    match params.get("kind").and_then(Value::as_str) {
        Some("confirm") => match params.get("default").filter(|v| !v.is_null()) {
            None => Ok(Kind::Confirm { default: None }),
            Some(Value::Bool(default)) => Ok(Kind::Confirm {
                default: Some(*default),
            }),
            Some(_) => Err("'default' of a confirm question must be true or false".into()),
        },
        Some("choice") => {
            let choices: Vec<String> = params
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|list| {
                    list.iter()
                        .map(|c| {
                            c.as_str()
                                .filter(|c| !c.is_empty() && c.chars().count() <= MAX_CHOICE_CHARS)
                                .map(str::to_string)
                        })
                        .collect()
                })
                .filter(|list: &Vec<String>| (2..=MAX_CHOICES).contains(&list.len()))
                .ok_or_else(|| {
                    format!(
                        "'choices' must be 2 to {MAX_CHOICES} non-empty strings of at most \
                         {MAX_CHOICE_CHARS} characters"
                    )
                })?;
            if (1..choices.len()).any(|i| choices[..i].contains(&choices[i])) {
                return Err("'choices' must not repeat a value".into());
            }
            let default = bounded_text(params, "default", MAX_CHOICE_CHARS)?;
            if default.as_ref().is_some_and(|d| !choices.contains(d)) {
                return Err("'default' must be one of 'choices'".into());
            }
            Ok(Kind::Choice { choices, default })
        }
        Some("text") => Ok(Kind::Text {
            default: bounded_text(params, "default", MAX_ANSWER_CHARS)?,
        }),
        _ => Err("'kind' must be confirm, choice or text".into()),
    }
}

/// 기한. 생략하면 [`DEFAULT_WAIT`]이고 범위 밖의 값은 범위 끝으로 맞춘다.
fn parse_wait(params: &Value) -> Result<Duration, String> {
    Ok(
        super::pipeline::params::read_int::<u64>(params, "timeout_ms")?
            .map_or(DEFAULT_WAIT, |ms| {
                Duration::from_millis(ms).clamp(MIN_WAIT, MAX_WAIT)
            }),
    )
}

fn outcome_response(id: Value, outcome: Outcome) -> JsonRpcResponse {
    JsonRpcResponse::success(
        id,
        match outcome {
            Outcome::Answered(value) => json!({ "answered": true, "value": value }),
            Outcome::Cancelled => json!({ "answered": false, "reason": "cancelled" }),
            Outcome::TimedOut => json!({ "answered": false, "reason": "timeout" }),
        },
    )
}

/// `cli_prompt.ask {channel, kind, message, choices?, default?, timeout_ms?}`. 답·취소·기한 만료 뒤에
/// 응답한다. 기한은 메인 루프가 도는 회차에 확인하므로 그만큼 늦을 수 있다.
pub(crate) fn handle_ask(
    core: &AppServices,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let CallerContext::Plugin { plugin_id } = caller else {
        return Refusal::NotPlugin.response(id);
    };
    let parsed = channel_of(params).and_then(|channel| {
        let message = bounded_text(params, "message", MAX_MESSAGE_CHARS)?
            .filter(|m| !m.trim().is_empty())
            .ok_or_else(|| "'message' is required".to_string())?;
        Ok((channel, message, parse_kind(params)?, parse_wait(params)?))
    });
    let (channel, message, kind, wait) = match parsed {
        Ok(parsed) => parsed,
        Err(reason) => return JsonRpcResponse::invalid_params(id, reason),
    };
    let ask_id = match prompts().open(channel, plugin_id, message, kind, wait, core.now_instant()) {
        Ok(ask_id) => ask_id,
        Err(refusal) => return refusal.response(id),
    };
    let channel = channel.to_string();
    core.reply_with_file(
        id.clone(),
        move || prompts().take_outcome(&channel, ask_id, Instant::now()),
        move |_, outcome| outcome_response(id, outcome),
    )
}

/// `cli_prompt.pending {channel}` → `{question}`. 열려 있는 질문이 없으면 `question`은 null이다.
pub(crate) fn handle_pending(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    match channel_of(params) {
        Ok(channel) => JsonRpcResponse::success(
            id,
            json!({ "question": prompts().pending(channel, core.now_instant()) }),
        ),
        Err(reason) => JsonRpcResponse::invalid_params(id, reason),
    }
}

/// `cli_prompt.answer {channel, ask_id, value}` 또는 `{channel, ask_id, cancelled: true}`.
pub(crate) fn handle_answer(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let channel = match channel_of(params) {
        Ok(channel) => channel,
        Err(reason) => return JsonRpcResponse::invalid_params(id, reason),
    };
    let ask_id = match super::pipeline::params::read_int::<u64>(params, "ask_id") {
        Ok(Some(ask_id)) => ask_id,
        Ok(None) => return JsonRpcResponse::invalid_params(id, "missing 'ask_id'"),
        Err(reason) => return JsonRpcResponse::invalid_params(id, reason),
    };
    let cancelled = params.get("cancelled").and_then(Value::as_bool) == Some(true);
    let value = params.get("value").filter(|v| !v.is_null());
    if cancelled == value.is_some() {
        return JsonRpcResponse::invalid_params(id, "give either 'value' or 'cancelled: true'");
    }
    match prompts().answer(channel, ask_id, value, core.now_instant()) {
        Ok(()) => JsonRpcResponse::success(id, json!({ "accepted": true })),
        Err(refusal) => refusal.response(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CH: &str = "0123456789abcdef0123456789abcdef";

    fn confirm() -> Kind {
        Kind::Confirm { default: None }
    }

    #[test]
    fn a_question_is_answered_once_and_then_gone() {
        let now = Instant::now();
        let mut prompts = Prompts::default();
        let ask = prompts
            .open(
                CH,
                "com.example.a",
                "ok?".into(),
                confirm(),
                DEFAULT_WAIT,
                now,
            )
            .unwrap();
        assert_eq!(prompts.take_outcome(CH, ask, now), None);
        let shown = prompts.pending(CH, now).unwrap();
        assert_eq!(shown["plugin_id"], "com.example.a");
        assert_eq!(shown["kind"], "confirm");
        assert_eq!(shown["remaining_ms"], 30_000);

        assert_eq!(
            prompts.answer(CH, ask, Some(&json!("yes")), now),
            Err(Refusal::InvalidAnswer)
        );
        prompts.answer(CH, ask, Some(&json!(true)), now).unwrap();
        assert_eq!(prompts.pending(CH, now), None);
        assert_eq!(
            prompts.answer(CH, ask, Some(&json!(false)), now),
            Err(Refusal::NoQuestion)
        );
        assert_eq!(
            prompts.take_outcome(CH, ask, now),
            Some(Outcome::Answered(json!(true)))
        );
        assert!(prompts.by_channel.is_empty());
    }

    #[test]
    fn the_deadline_closes_the_question_and_frees_the_channel() {
        let now = Instant::now();
        let mut prompts = Prompts::default();
        let ask = prompts
            .open(CH, "p", "ok?".into(), confirm(), DEFAULT_WAIT, now)
            .unwrap();
        assert_eq!(
            prompts.open(CH, "p", "again?".into(), confirm(), DEFAULT_WAIT, now),
            Err(Refusal::ChannelBusy)
        );
        let late = now + DEFAULT_WAIT;
        assert_eq!(prompts.pending(CH, late), None);
        assert_eq!(
            prompts.answer(CH, ask, Some(&json!(true)), late),
            Err(Refusal::NoQuestion)
        );
        assert_eq!(prompts.take_outcome(CH, ask, late), Some(Outcome::TimedOut));
        // 답을 기다리던 호출이 사라져 남은 질문도 다음 질문이 열릴 때 치운다.
        let abandoned = prompts
            .open(CH, "p", "ok?".into(), confirm(), DEFAULT_WAIT, late)
            .unwrap();
        let next = prompts
            .open(
                CH,
                "p",
                "ok?".into(),
                confirm(),
                DEFAULT_WAIT,
                late + DEFAULT_WAIT,
            )
            .unwrap();
        assert_ne!(abandoned, next);
        assert_eq!(
            prompts.take_outcome(CH, abandoned, late + DEFAULT_WAIT),
            Some(Outcome::TimedOut)
        );
    }

    #[test]
    fn cancelling_and_another_callers_channel() {
        let now = Instant::now();
        let mut prompts = Prompts::default();
        let ask = prompts
            .open(CH, "p", "ok?".into(), confirm(), DEFAULT_WAIT, now)
            .unwrap();
        let other = "f".repeat(32);
        assert_eq!(prompts.pending(&other, now), None);
        assert_eq!(
            prompts.answer(&other, ask, Some(&json!(true)), now),
            Err(Refusal::NoQuestion)
        );
        assert_eq!(
            prompts.answer(CH, ask + 1, Some(&json!(true)), now),
            Err(Refusal::NoQuestion)
        );
        prompts.answer(CH, ask, None, now).unwrap();
        assert_eq!(prompts.take_outcome(CH, ask, now), Some(Outcome::Cancelled));
    }

    #[test]
    fn open_questions_are_capped() {
        let now = Instant::now();
        let mut prompts = Prompts::default();
        for i in 0..MAX_OPEN {
            let channel = format!("{i:032x}");
            prompts
                .open(&channel, "p", "ok?".into(), confirm(), DEFAULT_WAIT, now)
                .unwrap();
        }
        assert_eq!(
            prompts.open(CH, "p", "ok?".into(), confirm(), DEFAULT_WAIT, now),
            Err(Refusal::TooManyQuestions)
        );
    }

    #[test]
    fn question_parameters_are_checked_and_the_wait_is_clamped() {
        assert_eq!(parse_wait(&json!({})).unwrap(), DEFAULT_WAIT);
        assert_eq!(parse_wait(&json!({"timeout_ms": 5})).unwrap(), MIN_WAIT);
        assert_eq!(
            parse_wait(&json!({"timeout_ms": 45_000})).unwrap(),
            Duration::from_secs(45)
        );
        assert_eq!(
            parse_wait(&json!({"timeout_ms": 9_999_999})).unwrap(),
            MAX_WAIT
        );
        assert!(parse_wait(&json!({"timeout_ms": "30"})).is_err());

        assert_eq!(
            parse_kind(&json!({"kind": "confirm", "default": false})).unwrap(),
            Kind::Confirm {
                default: Some(false)
            }
        );
        assert!(parse_kind(&json!({"kind": "confirm", "default": "no"})).is_err());
        assert_eq!(
            parse_kind(&json!({"kind": "choice", "choices": ["a", "b"], "default": "b"})).unwrap(),
            Kind::Choice {
                choices: vec!["a".into(), "b".into()],
                default: Some("b".into())
            }
        );
        for bad in [
            json!({"kind": "choice", "choices": ["a"]}),
            json!({"kind": "choice", "choices": ["a", "a"]}),
            json!({"kind": "choice", "choices": ["a", ""]}),
            json!({"kind": "choice", "choices": ["a", "b"], "default": "c"}),
            json!({"kind": "password"}),
            json!({}),
        ] {
            assert!(parse_kind(&bad).is_err(), "{bad}");
        }
        assert!(channel_of(&json!({"channel": CH})).is_ok());
        for bad in [
            json!({}),
            json!({"channel": "abc"}),
            json!({"channel": CH.to_uppercase()}),
        ] {
            assert!(channel_of(&bad).is_err(), "{bad}");
        }

        let choice = Kind::Choice {
            choices: vec!["a".into(), "b".into()],
            default: None,
        };
        assert!(checked_answer(&choice, &json!("b")).is_ok());
        assert_eq!(
            checked_answer(&choice, &json!("c")),
            Err(Refusal::InvalidAnswer)
        );
        let text = Kind::Text { default: None };
        assert!(checked_answer(&text, &json!("")).is_ok());
        assert_eq!(
            checked_answer(&text, &json!("x".repeat(MAX_ANSWER_CHARS + 1))),
            Err(Refusal::InvalidAnswer)
        );
    }
}
