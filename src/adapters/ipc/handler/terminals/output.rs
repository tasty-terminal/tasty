//! 출력 관찰의 조회·변경은 Core의 observer_* 함수를 통해 수행한다.

use super::super::pipeline::params::{self, p_try};
use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::app::services::AppServices;
use crate::output_observer::{ObserverError, ObserverSpec, SinkSpec};
use tasty_ipc::protocol::JsonRpcResponse;

pub fn handle_observe_start(
    core: &mut AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let spec = match parse_spec(params) {
        Ok(s) => s,
        Err(e) => return JsonRpcResponse::invalid_params(id, e),
    };
    match core.observer_register(engine, spec) {
        Ok((observer_id, start)) => {
            let info = core.observer_info(&engine.as_ref(), observer_id);
            let reply_id = id.clone();
            // 파일 sink는 worker가 파일을 연 뒤에 답한다.
            core.reply_with_file(
                id,
                move || start.poll(),
                move |_, started| match started {
                    Ok(()) => JsonRpcResponse::success(
                        reply_id,
                        json!({ "observer_id": observer_id, "info": info }),
                    ),
                    Err(e) => observer_error_to_response(reply_id, e),
                },
            )
        }
        Err(e) => observer_error_to_response(id, e),
    }
}

pub fn handle_observe_stop(
    core: &mut AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let observer_id = match p_try!(params::opt_int::<u64>(params, "observer_id", &id)) {
        Some(v) => v,
        None => return JsonRpcResponse::invalid_params(id, "Missing 'observer_id'"),
    };
    match core.observer_unregister(engine, observer_id) {
        // sink가 닫힌 뒤에 답한다. 기다리는 동안 메인 루프는 다른 일을 한다.
        Ok(end) => {
            let reply_id = id.clone();
            core.reply_with_file(
                id,
                move || end.is_finished().then_some(()),
                move |_, ()| {
                    JsonRpcResponse::success(reply_id, json!({ "observer_id": observer_id }))
                },
            )
        }
        Err(e) => observer_error_to_response(id, e),
    }
}

pub fn handle_observe_list(
    core: &AppServices,
    engine: &EngineRef<'_>,
    id: Value,
) -> JsonRpcResponse {
    let items = core.observer_list(engine);
    JsonRpcResponse::success(id, json!({ "observers": items }))
}

pub fn handle_observe_info(
    core: &AppServices,
    engine: &EngineRef<'_>,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let observer_id = match p_try!(params::opt_int::<u64>(params, "observer_id", &id)) {
        Some(v) => v,
        None => return JsonRpcResponse::invalid_params(id, "Missing 'observer_id'"),
    };
    match core.observer_info(engine, observer_id) {
        Some(info) => JsonRpcResponse::success(id, json!(info)),
        None => observer_error_to_response(id, ObserverError::NotFound(observer_id)),
    }
}

fn parse_spec(params: &Value) -> Result<ObserverSpec, String> {
    let surface_id = super::super::pipeline::params::read_u32(params, "surface_id")?;

    let parsers: Vec<String> = match params.get("parsers") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.to_string())
                    .ok_or_else(|| "'parsers' entries must be strings".to_string())
            })
            .collect::<Result<_, _>>()?,
        Some(Value::String(s)) => s
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        _ => {
            return Err(
                "'parsers' must be an array of strings or a comma-separated string".to_string(),
            );
        }
    };

    let kinds: Option<Vec<String>> = match params.get("kinds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => Some(
            arr.iter()
                .map(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .ok_or_else(|| "'kinds' entries must be strings".to_string())
                })
                .collect::<Result<_, _>>()?,
        ),
        Some(Value::String(s)) => Some(
            s.split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
        ),
        _ => {
            return Err(
                "'kinds' must be an array of strings or comma-separated string".to_string(),
            );
        }
    };

    let sink_obj = params
        .get("sink")
        .ok_or_else(|| "Missing 'sink' object".to_string())?;
    let sink_type = sink_obj
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "'sink.type' must be 'memory' or 'file'".to_string())?;
    let sink = match sink_type {
        "memory" => {
            let max_records =
                super::super::pipeline::params::read_int::<usize>(sink_obj, "max_records")?
                    .unwrap_or(10_000);
            SinkSpec::Memory { max_records }
        }
        "file" => {
            let path = sink_obj
                .get("path")
                .and_then(|v| v.as_str())
                .map(PathBuf::from);
            SinkSpec::File { path }
        }
        other => {
            return Err(format!(
                "unknown sink type '{other}' (expected 'memory' or 'file')"
            ));
        }
    };

    Ok(ObserverSpec {
        surface_id,
        parsers,
        kinds,
        sink,
    })
}

fn observer_error_to_response(id: Value, e: ObserverError) -> JsonRpcResponse {
    match &e {
        ObserverError::UnknownParser(_) | ObserverError::InvalidPath(_) => {
            JsonRpcResponse::invalid_params(id, e.to_string())
        }
        ObserverError::NotFound(_) => JsonRpcResponse::invalid_params(id, e.to_string()),
        ObserverError::FileOpen(_) | ObserverError::ThreadSpawn(_) => {
            JsonRpcResponse::internal_error(id, e.to_string())
        }
    }
}

// 스레드 생성 실패도 패닉 대신 IPC 오류로 전달되어야 한다.
#[cfg(test)]
mod observer_error_mapping_tests {
    use super::*;

    fn code_of(e: ObserverError) -> i32 {
        observer_error_to_response(Value::from(1), e)
            .error
            .expect("an ObserverError must map to a JSON-RPC error")
            .code
    }

    #[test]
    fn a_sink_thread_spawn_failure_maps_to_internal_error() {
        assert_eq!(code_of(ObserverError::ThreadSpawn("EAGAIN".into())), -32603);
    }

    #[test]
    fn thread_spawn_and_file_open_are_both_server_side_failures() {
        assert_eq!(
            code_of(ObserverError::ThreadSpawn("EAGAIN".into())),
            code_of(ObserverError::FileOpen("EACCES".into())),
        );
    }

    #[test]
    fn caller_side_mistakes_stay_invalid_params() {
        assert_eq!(code_of(ObserverError::InvalidPath("/x".into())), -32602);
    }

    #[test]
    fn the_spawn_failure_message_names_the_cause() {
        let msg = ObserverError::ThreadSpawn("EAGAIN".into()).to_string();
        assert!(msg.contains("EAGAIN"), "got: {msg}");
    }
}
