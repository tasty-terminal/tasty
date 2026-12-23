//! `network.*`: 이 머신의 네트워크 역할과 라벨과 소속, 마스터의 제외 목록과 구성과 그래프, 라벨 재조회,
//! 거부 목록과 소속 벗기, 새 작업의 임시 거부, 이 프로그램 밖에서 고친 접속 프로필의 알림.
//!
//! 역할과 라벨, 제외 목록, 거부 목록은 설정(`[network]`)이라 설정 변경 경계를 지난다. 구성은 다른 머신에
//! 접속해 기다리므로 여기서는 시작만 하고 진행은 `network.configure_status`로 읽는다. 라벨 재조회도 같다.
//! 종료(`network.shutdown`)는 기록을 남긴 뒤에 답하고 끈다(`crate::app::services::planned_shutdown`).
//! 소속 벗기, 손으로 하는 로컬 실행과 그 기록 넣기, 넘긴 workflow의 질의는 파일이나 엔진을 기다리므로 따로 띄운
//! 스레드에서 하고, 끝나면 답한다.

use serde_json::{Value, json};
use tasty_settings::{NetworkRole, Settings};

use crate::app::services::AppServices;
use crate::app::services::planned_shutdown::Recorded;
use crate::app::settings::settings_change::SettingsChange;
use crate::ipc::protocol::JsonRpcResponse;
use tasty_network_runtime::{ERR_NETWORK_REFUSED, Refusal};

pub(crate) fn handle(
    core: &AppServices,
    settings: &Settings,
    out: &mut crate::ipc::window_port::IntentOutbox,
    id: Value,
    method: &str,
    params: &Value,
) -> JsonRpcResponse {
    match method {
        "network.role_get" => JsonRpcResponse::success(id, role_view(settings)),
        "network.labels_get" => JsonRpcResponse::success(id, labels_view(settings)),
        "network.role_set" => {
            let Some(role) = params
                .get("role")
                .and_then(Value::as_str)
                .and_then(NetworkRole::parse)
            else {
                return JsonRpcResponse::invalid_params(
                    id,
                    "'role' must be \"master\", \"hub\" or \"leaf\"",
                );
            };
            core.request_settings_change(
                id,
                SettingsChange::NetworkRole(role),
                |intent| out.push(intent),
                |id, _changed, settings| JsonRpcResponse::success(id, role_view(settings)),
            )
        }
        "network.labels_set" => {
            let labels = match labels_param(params) {
                Ok(labels) => labels,
                Err(message) => return JsonRpcResponse::invalid_params(id, message),
            };
            core.request_settings_change(
                id,
                SettingsChange::NetworkLabels(labels),
                |intent| out.push(intent),
                |id, _changed, settings| JsonRpcResponse::success(id, labels_view(settings)),
            )
        }
        "network.configure" => {
            let limits = timeout_param(params).and_then(|timeout_ms| {
                Ok((
                    timeout_ms,
                    max_response_param(params)?,
                    node_param(params, "under")?,
                ))
            });
            match limits {
                Ok((timeout_ms, max_response_bytes, under)) => answer(
                    id,
                    core.network
                        .start_configure(timeout_ms, max_response_bytes, under),
                ),
                Err(message) => JsonRpcResponse::invalid_params(id, message),
            }
        }
        "network.membership" => answer(id, core.network.membership()),
        "network.pending" => answer(id, core.network.pending()),
        "network.labels_refresh" => match node_param(params, "device_id") {
            Ok(node) => answer(id, core.network.start_labels_refresh(node)),
            Err(message) => JsonRpcResponse::invalid_params(id, message),
        },
        "network.exclude_list" => JsonRpcResponse::success(id, exclude_view(settings)),
        "network.exclude_add" | "network.exclude_remove" => {
            let Some(device_id) = params
                .get("device_id")
                .and_then(Value::as_str)
                .filter(|device_id| device_id_ok(device_id))
            else {
                return JsonRpcResponse::invalid_params(
                    id,
                    "'device_id' must be a device ID (64 lowercase hex characters)",
                );
            };
            if let Err(refusal) = core.network.exclude_change_allowed() {
                return answer(id, Err(refusal));
            }
            core.request_settings_change(
                id,
                SettingsChange::NetworkExclude {
                    device_id: device_id.to_string(),
                    add: method == "network.exclude_add",
                },
                |intent| out.push(intent),
                |id, _changed, settings| JsonRpcResponse::success(id, exclude_view(settings)),
            )
        }
        "network.reject_list" => JsonRpcResponse::success(id, reject_view(settings)),
        "network.reject_add" | "network.reject_remove" => {
            let Some(device_id) = params
                .get("device_id")
                .and_then(Value::as_str)
                .filter(|device_id| device_id_ok(device_id))
            else {
                return JsonRpcResponse::invalid_params(
                    id,
                    "'device_id' must be a device ID (64 lowercase hex characters)",
                );
            };
            // 거부한 마스터가 지금의 마스터면 설정이 서비스로 옮겨질 때 소속을 벗는다.
            core.request_settings_change(
                id,
                SettingsChange::NetworkReject {
                    device_id: device_id.to_string(),
                    add: method == "network.reject_add",
                },
                |intent| out.push(intent),
                |id, _changed, settings| JsonRpcResponse::success(id, reject_view(settings)),
            )
        }
        "network.membership_leave" => {
            let (network, reply_id) = (core.network.clone(), id.clone());
            answer_later(core, id, "network-leave", move || {
                answer(reply_id, network.leave())
            })
        }
        "network.decline_new_get" => {
            JsonRpcResponse::success(id, decline_new_view(core.network.declines_new()))
        }
        "network.decline_new_set" => {
            let Some(on) = params.get("decline_new").and_then(Value::as_bool) else {
                return JsonRpcResponse::invalid_params(id, "'decline_new' must be a boolean");
            };
            // 켜고 끄는 것은 요청이 온 순서대로 여기서 한다. 답만 접수하던 제출이 정해질 때까지 미룬다.
            core.network.decline_new(on);
            let (network, reply_id) = (core.network.clone(), id.clone());
            answer_later(core, id, "network-decline-new", move || {
                // 기다리는 사이에 다른 요청이 바꿨을 수 있으므로 기다림이 끝난 순간의 상태로 답한다.
                JsonRpcResponse::success(reply_id, decline_new_view(network.settle_decline_new()))
            })
        }
        "network.pending_run_local" => {
            let item = node_param(params, "origin").and_then(|origin| {
                let seq = seq_param(params)?.ok_or("Missing required 'seq'")?;
                Ok((origin.map(str::to_string), seq))
            });
            let (origin, seq) = match item {
                Ok(item) => item,
                Err(message) => return JsonRpcResponse::invalid_params(id, message),
            };
            let (network, reply_id) = (core.network.clone(), id.clone());
            answer_later(core, id, "network-run-local", move || {
                answer(reply_id, network.run_here(origin.as_deref(), seq))
            })
        }
        "network.handed_over" => match seq_param(params) {
            Ok(None) => answer(id, core.network.handed_over()),
            Ok(Some(seq)) => {
                let (network, reply_id) = (core.network.clone(), id.clone());
                answer_later(core, id, "network-handed-over", move || {
                    answer(reply_id, network.ask_handed_over(seq))
                })
            }
            Err(message) => JsonRpcResponse::invalid_params(id, message),
        },
        "network.record_add" => match params.get("run_id").and_then(Value::as_str) {
            Some(run_id) => record_add(core, id, run_id.to_string()),
            None => JsonRpcResponse::invalid_params(id, "Missing required 'run_id'"),
        },
        "network.shutdown" => match params.get("resume") {
            None | Some(Value::Null) => shut_down(core, id, false),
            Some(Value::Bool(resume)) => shut_down(core, id, *resume),
            Some(_) => JsonRpcResponse::invalid_params(id, "'resume' must be a boolean"),
        },
        "network.profile_changed" => match params.get("name").and_then(Value::as_str) {
            Some(name) => {
                core.network.profile_changed(name);
                JsonRpcResponse::success(id, json!({ "name": name }))
            }
            None => JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter"),
        },
        "network.configure_status" => {
            let config_id = match params.get("config_id") {
                None | Some(Value::Null) => None,
                Some(Value::String(config_id)) => Some(config_id.as_str()),
                Some(_) => {
                    return JsonRpcResponse::invalid_params(id, "'config_id' must be a string");
                }
            };
            answer(id, core.network.configure_status(config_id))
        }
        "network.show" => match params.get("failed") {
            None | Some(Value::Null) => answer(id, core.network.show(false)),
            Some(Value::Bool(failed)) => answer(id, core.network.show(*failed)),
            Some(_) => JsonRpcResponse::invalid_params(id, "'failed' must be a boolean"),
        },
        _ => JsonRpcResponse::method_not_found(id, method),
    }
}

fn role_view(settings: &Settings) -> Value {
    json!({ "role": settings.network.role.as_str() })
}

fn labels_view(settings: &Settings) -> Value {
    json!({ "labels": settings.network.labels })
}

fn exclude_view(settings: &Settings) -> Value {
    json!({ "exclude": settings.network.exclude })
}

fn reject_view(settings: &Settings) -> Value {
    json!({ "reject_masters": settings.network.reject_masters })
}

fn decline_new_view(on: bool) -> Value {
    json!({ "decline_new": on })
}

/// 파일이나 다른 스레드를 기다리는 일을 따로 띄운 스레드에서 하고, 끝나면 그 결과로 답한다. `what`은 스레드 이름이자
/// 결과 없이 끝났을 때의 설명이다.
fn answer_later(
    core: &AppServices,
    id: Value,
    what: &'static str,
    work: impl FnOnce() -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let (tx, rx) = std::sync::mpsc::channel::<JsonRpcResponse>();
    let wake = core.reply_wake();
    let spawned = std::thread::Builder::new()
        .name(what.to_string())
        .spawn(move || {
            if tx.send(work()).is_err() {
                tracing::debug!(what, "the caller left before the reply");
            }
            wake();
        });
    if let Err(error) = spawned {
        return JsonRpcResponse::internal_error(
            id,
            format!("could not start the thread {what}: {error}"),
        );
    }
    let lost_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(response) => Some(response),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(JsonRpcResponse::internal_error(
                    lost_id.clone(),
                    format!("{what} ended without a result"),
                ))
            }
        },
        |_, response| response,
    )
}

/// 끝난 로컬 실행의 기록을 읽어 "위로 올릴 목록"에 담는다.
fn record_add(core: &AppServices, id: Value, run_id: String) -> JsonRpcResponse {
    let (own, network) = (core.workflows.clone(), core.network.clone());
    super::agent::engine_call::reply_in_thread(
        core,
        id,
        "network-record-add",
        move || {
            let run = crate::app::services::workflows::records::finished(&own, &run_id)?;
            Ok(network.record_local_run(&run_id, run))
        },
        |_, id, recorded| answer(id, recorded),
    )
}

/// 항목의 순번. 1부터다.
fn seq_param(params: &Value) -> Result<Option<u64>, String> {
    match super::params::read_int::<u64>(params, "seq")? {
        Some(0) => Err("'seq' must be a whole number from 1".to_string()),
        other => Ok(other),
    }
}

/// 기록을 남기면 답하고 이 Tasty를 끈다. 남기지 못하면 끄지 않고 까닭을 답한다. 네트워크에 속하지 않아도 된다.
fn shut_down(core: &AppServices, id: Value, resume: bool) -> JsonRpcResponse {
    let recorded = match core.plan_shutdown(resume) {
        Ok(recorded) => recorded,
        Err(refusal) => return answer(id, Err(refusal)),
    };
    let reply_id = id.clone();
    core.reply_with_file(
        id,
        move || match recorded.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(Refusal {
                reason: "shutdown_unsaved",
                message: "recording the shutdown ended without a result".into(),
            })),
        },
        move |_, outcome| {
            let view = |recorded: Recorded| {
                json!({
                    "shutting_down": true,
                    "resume": recorded.resume,
                    "stopping": recorded.stopping,
                })
            };
            answer(reply_id, outcome.map(view))
        },
    )
}

/// 기기 ID의 모양인가. 공개키 32바이트를 소문자 16진수로 적은 64자다.
fn device_id_ok(device_id: &str) -> bool {
    device_id.len() == 64
        && device_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 받지 않은 요청은 `-32026`과 `data.reason`으로 답한다.
pub(super) fn answer(id: Value, result: Result<Value, Refusal>) -> JsonRpcResponse {
    match result {
        Ok(value) => JsonRpcResponse::success(id, value),
        Err(refusal) => {
            let mut response = JsonRpcResponse::error(id, ERR_NETWORK_REFUSED, refusal.message);
            if let Some(error) = response.error.as_mut() {
                error.data = Some(json!({ "reason": refusal.reason }));
            }
            response
        }
    }
}

/// `labels`: 라벨 문자열의 배열. 같은 라벨은 한 번만 남기고 준 순서를 지킨다.
fn labels_param(params: &Value) -> Result<Vec<String>, String> {
    let Some(given) = params.get("labels").and_then(Value::as_array) else {
        return Err("'labels' must be an array of labels".to_string());
    };
    let mut labels: Vec<String> = Vec::new();
    for label in given {
        let Some(label) = label
            .as_str()
            .filter(|label| tasty_settings::network_label_ok(label))
        else {
            return Err(format!(
                "{label} is not a label ([a-z0-9_.-], 1 to 64 characters)"
            ));
        };
        if !labels.iter().any(|kept| kept == label) {
            labels.push(label.to_string());
        }
    }
    let bytes = tasty_settings::network_labels_bytes(&labels);
    if bytes > tasty_settings::NETWORK_LABELS_MAX_BYTES {
        return Err(format!(
            "the labels take {bytes} bytes, above the limit of {}",
            tasty_settings::NETWORK_LABELS_MAX_BYTES
        ));
    }
    Ok(labels)
}

/// 노드를 가리키는 기기 ID. 없어도 된다.
fn node_param<'a>(params: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(device_id)) if device_id_ok(device_id) => Ok(Some(device_id)),
        Some(_) => Err(format!(
            "'{name}' must be a device ID (64 lowercase hex characters)"
        )),
    }
}

/// `timeout_ms`: 구성 한 번의 응답 대기 시한. 없으면 기본값이다.
fn timeout_param(params: &Value) -> Result<u64, String> {
    let (lo, hi) = tasty_network_runtime::TIMEOUT_MS_RANGE;
    match super::params::read_int::<u64>(params, "timeout_ms")? {
        None => Ok(tasty_network_nodes::DEFAULT_TIMEOUT_MS),
        Some(ms) if (lo..=hi).contains(&ms) => Ok(ms),
        Some(_) => Err(format!(
            "'timeout_ms' must be a whole number from {lo} to {hi}"
        )),
    }
}

/// `max_response_bytes`: 구성 응답 하나의 크기 제한. 없으면 기본값이다.
fn max_response_param(params: &Value) -> Result<u64, String> {
    let (lo, hi) = tasty_network_runtime::MAX_RESPONSE_BYTES_RANGE;
    match super::params::read_int::<u64>(params, "max_response_bytes")? {
        None => Ok(tasty_network_nodes::DEFAULT_MAX_RESPONSE_BYTES),
        Some(bytes) if (lo..=hi).contains(&bytes) => Ok(bytes),
        Some(_) => Err(format!(
            "'max_response_bytes' must be a whole number from {lo} to {hi}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_keep_their_order_and_drop_repeats() {
        let labels = labels_param(&json!({"labels": ["os.linux", "gpu", "os.linux"]})).unwrap();
        assert_eq!(labels, ["os.linux", "gpu"]);
        assert_eq!(
            labels_param(&json!({"labels": []})).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_bad_label_or_shape_is_refused() {
        for params in [
            json!({}),
            json!({"labels": "gpu"}),
            json!({"labels": ["GPU"]}),
            json!({"labels": [""]}),
            json!({"labels": [3]}),
        ] {
            assert!(labels_param(&params).is_err(), "{params}");
        }
    }

    #[test]
    fn a_node_is_named_by_its_device_id_or_left_out() {
        let id = "ab".repeat(32);
        assert_eq!(node_param(&json!({}), "under"), Ok(None));
        assert_eq!(node_param(&json!({"under": null}), "under"), Ok(None));
        assert_eq!(
            node_param(&json!({"under": id}), "under"),
            Ok(Some(id.as_str()))
        );
        for bad in [json!("node-b"), json!(3), json!("AB".repeat(32))] {
            assert!(node_param(&json!({"under": bad}), "under").is_err());
        }
    }

    #[test]
    fn the_timeout_defaults_and_stays_in_range() {
        assert_eq!(timeout_param(&json!({})).unwrap(), 10_000);
        assert_eq!(timeout_param(&json!({"timeout_ms": 1000})).unwrap(), 1000);
        for bad in [
            json!(999),
            json!(600_001),
            json!("5"),
            json!(-1),
            json!(1.5),
        ] {
            assert!(timeout_param(&json!({"timeout_ms": bad})).is_err());
        }
    }
}
