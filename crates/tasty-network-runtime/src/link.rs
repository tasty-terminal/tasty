//! 머신 하나로 가는 접속과 구성 요청. 접속마다 스레드 하나가 돌고, 결과는 구성 요청을 모으는 쪽에 알린다.

use std::sync::mpsc;
use std::time::Instant;

use serde_json::Value;
use tasty_ipc::remote_link::RequestError;
use tasty_network_nodes::{
    CONFIGURE_METHOD, ConfigureRequest, ConfigureResponse, LinkReport, LinkResult,
};

use crate::below::{Below, Target};

/// 머신 하나로 가는 접속이 모으는 쪽에 알리는 것.
pub(crate) enum Told {
    /// handshake가 상대의 기기 ID를 확인했다.
    Identified {
        machine: String,
        device_id: String,
    },
    Done {
        machine: String,
        report: LinkReport,
    },
}

/// 모으는 쪽에 알린다. 모으는 쪽이 시한을 넘겨 먼저 끝났으면 받는 쪽이 없다. 그 머신의 결과는 이미
/// "응답 없음"으로 적혔고, 이번에 확인한 기기 ID는 기록되지 않는다.
pub(crate) fn tell(tx: &mpsc::Sender<Told>, told: Told) {
    if tx.send(told).is_err() {
        tracing::debug!("a configure link answered after its collector ended");
    }
}

pub(crate) fn failed(
    machine: &str,
    to: Option<&str>,
    result: LinkResult,
    detail: String,
) -> LinkReport {
    LinkReport {
        machine: machine.to_string(),
        result,
        to: to.map(str::to_string),
        detail: Some(detail),
        response: None,
    }
}

/// 머신 하나에 접속해 구성 요청을 보낸다. 제외 목록의 기기에는 요청을 보내지 않는다. 그 프로필의 기기 ID
/// 기록(`recorded`)이 목록에 있으면 접속하지 않고, 기록이 없으면 handshake로 확인한 뒤에 거른다.
/// `deadline`은 답을 기다리는 끝이고, 요청의 `remaining_ms`는 보내는 때에 그 끝까지 남은 시간으로 적는다.
pub(crate) fn dial(
    below: &dyn Below,
    target: &Target,
    recorded: Option<String>,
    mut request: ConfigureRequest,
    deadline: Instant,
    tx: &mpsc::Sender<Told>,
) {
    let machine = target.machine.as_str();
    let done = |report: LinkReport| {
        tell(
            tx,
            Told::Done {
                machine: machine.to_string(),
                report,
            },
        );
    };
    let excluded = |id: &str| request.exclude.iter().any(|out| out == id);
    if let Some(id) = recorded.as_deref().filter(|id| excluded(id)) {
        return done(failed(
            machine,
            Some(id),
            LinkResult::Excluded,
            "on the exclude list".into(),
        ));
    }
    let channel = match below.open(&target.profile) {
        Ok(channel) => channel,
        Err(error) => {
            return done(failed(
                machine,
                recorded.as_deref(),
                LinkResult::Unreachable,
                error,
            ));
        }
    };
    let device_id = channel.device_id();
    tell(
        tx,
        Told::Identified {
            machine: machine.to_string(),
            device_id: device_id.clone(),
        },
    );
    if excluded(&device_id) {
        return done(failed(
            machine,
            Some(&device_id),
            LinkResult::Excluded,
            "on the exclude list".into(),
        ));
    }
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        // 접속이 시한을 다 썼다. 답을 기다릴 시간이 없는 요청은 보내지 않는다.
        return done(failed(
            machine,
            Some(&device_id),
            LinkResult::NoResponse,
            "the connection took the whole configure timeout".into(),
        ));
    }
    request.remaining_ms = u64::try_from(left.as_millis()).unwrap_or(u64::MAX);
    let params = match serde_json::to_value(&request) {
        Ok(params) => params,
        Err(error) => {
            return done(failed(
                machine,
                Some(&device_id),
                LinkResult::Unreachable,
                error.to_string(),
            ));
        }
    };
    let answer = channel.call(CONFIGURE_METHOD, params, left);
    done(report_of(machine, device_id, answer));
}

/// 구성 요청의 답을 연결선의 결과로 옮긴다.
fn report_of(machine: &str, device_id: String, answer: Result<Value, RequestError>) -> LinkReport {
    let fail = |result, detail: String| failed(machine, Some(&device_id), result, detail);
    match answer {
        Ok(answer) => match serde_json::from_value::<ConfigureResponse>(answer) {
            Ok(response) => LinkReport {
                machine: machine.to_string(),
                result: LinkResult::of_answer(&response),
                to: Some(device_id),
                detail: None,
                response: Some(response),
            },
            Err(error) => fail(
                LinkResult::Unreachable,
                format!("the answer is not a configure answer: {error}"),
            ),
        },
        Err(RequestError::Remote(error)) if is_method_not_found(&error) => fail(
            LinkResult::OldVersion,
            "the peer does not know network.configure".into(),
        ),
        Err(RequestError::TimedOut) => fail(
            LinkResult::NoResponse,
            "no answer within the configure timeout".into(),
        ),
        // 상대가 크기 제한에 맞춘 응답도 한 프레임에 실리지 못했다. 실린 정보가 없는 실패 응답으로 다룬다.
        Err(RequestError::ResponseTooLarge) => fail(
            LinkResult::TooLarge,
            "the answer did not fit in one frame".into(),
        ),
        Err(error) => fail(LinkResult::Unreachable, describe(&error)),
    }
}

fn is_method_not_found(error: &Value) -> bool {
    error.get("code").and_then(Value::as_i64)
        == Some(i64::from(tasty_ipc::protocol::METHOD_NOT_FOUND))
}

fn describe(error: &RequestError) -> String {
    match error {
        RequestError::Remote(value) => format!("the peer refused: {value}"),
        other => format!("{other:?}"),
    }
}
