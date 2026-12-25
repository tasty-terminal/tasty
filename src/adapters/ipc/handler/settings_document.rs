//! 설정 문서를 파일로 내보내고 가져오는 메서드. 실행은 `app::settings`의 settings_export·settings_import가 맡고
//! 여기에는 파라미터 해석과 응답만 둔다.

use std::path::PathBuf;

use serde_json::{Value, json};
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_settings::Settings;
use tasty_settings_share::doc::{MAX_DEVICE_NAME_CHARS, SectionKind};

use super::pipeline::params::p_try;
use crate::app::App;
use crate::app::settings::settings_export::{self, ExportFailure, ExportOptions};
use crate::app::settings::settings_import::{ImportOptions, ImportSource, NOT_READY};

/// 이 모듈이 맡은 메서드면 처리한다. `settings`는 지금 적용 중인 설정이고, 엔진이 아직 없으면 `None`이다.
pub(crate) fn dispatch(
    app: &mut App,
    settings: impl FnOnce(&App) -> Option<Settings>,
    method: &str,
    id: Value,
    params: &Value,
) -> Option<JsonRpcResponse> {
    let handle = match method {
        "settings.export_document" => export,
        "settings.import_document" => import,
        "settings.get_import_recovery" => return Some(recovery_result(app, id)),
        _ => return None,
    };
    Some(match settings(app) {
        Some(settings) => handle(app, settings, id, params),
        None => failed(id, NOT_READY, "settings are not loaded yet"),
    })
}

fn recovery_result(app: &App, id: Value) -> JsonRpcResponse {
    JsonRpcResponse::success(id, json!({ "recovery": app.settings_import.recovery() }))
}

/// 실행하지 못한 요청의 응답. 파라미터 오류가 아닌 실패에는 언제나 `reason`이 있다.
fn failed(id: Value, reason: &str, message: impl Into<String>) -> JsonRpcResponse {
    JsonRpcResponse::error_with_data(id, -32000, message.into(), json!({ "reason": reason }))
}

fn export(app: &mut App, settings: Settings, id: Value, params: &Value) -> JsonRpcResponse {
    let path = p_try!(path(params, &id));
    let overwrite = p_try!(flag(params, "overwrite", &id));
    let sections = p_try!(sections(params, &id)).unwrap_or_else(settings_export::all_sections);
    let device_name = match params.get("device_name") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if name.chars().count() <= MAX_DEVICE_NAME_CHARS => {
            Some(name.clone())
        }
        Some(_) => {
            return JsonRpcResponse::invalid_params(
                id,
                format!(
                    "'device_name' must be a string of at most {MAX_DEVICE_NAME_CHARS} characters"
                ),
            );
        }
    };
    let options = ExportOptions {
        path,
        overwrite,
        sections,
        device_name,
    };
    match app.start_settings_document_export(settings, options) {
        Ok(pending) => app.services.reply_with_file(
            id.clone(),
            move || pending.poll(),
            move |_, result| match result {
                Ok(report) => JsonRpcResponse::success(id, report),
                Err(error) => export_failed(id, error),
            },
        ),
        Err(error) => export_failed(id, error),
    }
}

fn export_failed(id: Value, error: ExportFailure) -> JsonRpcResponse {
    let mut data = json!({ "reason": error.reason });
    if let Some(cause) = error.cause {
        data["cause"] = json!(cause.name());
    }
    JsonRpcResponse::error_with_data(id, -32000, error.message, data)
}

fn import(app: &mut App, settings: Settings, id: Value, params: &Value) -> JsonRpcResponse {
    let options = ImportOptions {
        source: ImportSource::File(p_try!(path(params, &id))),
        sections: p_try!(sections(params, &id)),
        dry_run: p_try!(flag(params, "dry_run", &id)),
        preview: Default::default(),
    };
    let reply = app.start_settings_document_import(&settings, options);
    app.plugin_file_reply(id, reply)
}

/// 파일 경로. 호출자의 폴더를 모르므로 절대 경로만 받는다.
fn path(params: &Value, id: &Value) -> Result<PathBuf, JsonRpcResponse> {
    params
        .get("path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            JsonRpcResponse::invalid_params(id.clone(), "'path' must be an absolute file path")
        })
}

fn flag(params: &Value, key: &str, id: &Value) -> Result<bool, JsonRpcResponse> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("'{key}' must be a boolean"),
        )),
    }
}

/// 고른 섹션. 없으면 호출한 메서드의 기본값을 쓴다. 모르는 이름과 빈 목록은 거절한다.
fn sections(params: &Value, id: &Value) -> Result<Option<Vec<SectionKind>>, JsonRpcResponse> {
    let invalid = |message: String| JsonRpcResponse::invalid_params(id.clone(), message);
    let names = match params.get("sections") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(names)) if !names.is_empty() => names,
        Some(_) => {
            return Err(invalid(
                "'sections' must be a non-empty array of section names".to_owned(),
            ));
        }
    };
    let mut kinds = Vec::new();
    for name in names {
        let kind = name
            .as_str()
            .and_then(SectionKind::from_name)
            .ok_or_else(|| {
                let known: Vec<_> = SectionKind::ALL.iter().map(|kind| kind.name()).collect();
                invalid(format!(
                    "unknown section {name}; known: {}",
                    known.join(", ")
                ))
            })?;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    Ok(Some(kinds))
}

#[cfg(test)]
mod tests;
