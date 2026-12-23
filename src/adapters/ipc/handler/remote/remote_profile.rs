//! 원격 프로필을 이름으로 관리한다. 비밀값은 담지 않고 passkey 이름으로 참조한다.
//! 이전 tool.ssh/ssh.profile 메서드는 alias 정규화를 거쳐 들어온다.

use super::super::pipeline::params::{self, p_try};
use crate::app::remote::remote_file_commands as files;
use serde_json::{Value, json};

use tasty_ipc::protocol::JsonRpcResponse;
use tasty_remote_profiles::{
    PasskeyCommand, ProfileCommand, RemoteProfile, RemoteProfiles, config_availability,
    enumerate_hosts, imported_as, is_valid_shell, sanitize_passkey_name, shell_to_port_mode,
    user_config_path,
};

/// 존재하지 않는 프로필 이름 또는 SSH alias.
const ERR_NOT_FOUND: i32 = -32040;

fn profile_to_json(p: &RemoteProfile) -> Value {
    serde_json::to_value(p).unwrap_or(Value::Null)
}

pub(crate) fn handle_list(core: &crate::app::services::AppServices, id: Value) -> JsonRpcResponse {
    files::read(
        core,
        id,
        |home| {
            let profiles = RemoteProfiles::load_in(home);
            Value::Array(profiles.profiles.iter().map(profile_to_json).collect())
        },
        |_, id, profiles| JsonRpcResponse::success(id, json!({ "profiles": profiles })),
    )
}

pub(crate) fn handle_get(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter");
    };
    let name = name.to_owned();
    let wanted = name.clone();
    files::read(
        core,
        id,
        move |home| {
            RemoteProfiles::load_in(home)
                .get(&wanted)
                .map_or(Value::Null, profile_to_json)
        },
        move |_, id, profile| match profile {
            Value::Null => not_found(id, &name),
            profile => JsonRpcResponse::success(id, json!({ "profile": profile })),
        },
    )
}

fn not_found(id: Value, name: &str) -> JsonRpcResponse {
    JsonRpcResponse::error(
        id,
        ERR_NOT_FOUND,
        format!("remote profile '{name}' not found"),
    )
}

fn apply_profile_fields(p: &mut RemoteProfile, params: &Value) {
    if let Some(obj) = params.get("fields").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                p.set_field(k.clone(), s.to_string());
            } else if let Some(arr) = v.as_array() {
                let list: Vec<String> = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                p.set_field(k.clone(), list);
            }
        }
    }
}

fn apply_ssh_profile(
    p: &mut RemoteProfile,
    params: &Value,
    id: &Value,
) -> Result<bool, JsonRpcResponse> {
    let mut will_detect = false;
    if let Some(host) = params.get("host").and_then(|v| v.as_str()) {
        p.set_field("host", host.to_string());
    }
    if p.as_ssh().and_then(|v| v.host()).is_none() {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "ssh kind requires 'host'",
        ));
    }
    if let Some(user) = params.get("user").and_then(|v| v.as_str()) {
        p.set_field("user", user.to_string());
    }
    if let Some(port) =
        params::opt_int::<u64>(params, "port", id)?.filter(|v| *v <= u16::MAX as u64)
    {
        p.set_field("port", port.to_string());
    }
    if let Some(opts) = params.get("extra_options").and_then(|v| v.as_array()) {
        let list: Vec<String> = opts
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if !list.is_empty() {
            p.set_field("extra_options", list);
        }
    }
    if let Some(rt) = params.get("remote_tasty").and_then(|v| v.as_str()) {
        p.set_field("remote_tasty", rt.to_string());
    }
    if let Some(pm) = params.get("port_mode").and_then(|v| v.as_str()) {
        p.set_field("port_mode", pm.to_string());
    }
    let shell = params
        .get("shell")
        .and_then(|v| v.as_str())
        .unwrap_or("auto");
    if !is_valid_shell(shell) {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "invalid 'shell' (powershell|cmd|bash|zsh|auto)",
        ));
    }
    p.set_field("shell", shell.to_string());
    if let Some(mode) = shell_to_port_mode(shell) {
        p.set_field("port_mode", mode.to_string());
        p.remove_field("detect_failed");
    } else {
        will_detect = true; // auto → 등록 후 워커 감지
    }
    Ok(will_detect)
}

/// 일반 fields로 프로필을 추가·수정한다. tasty-attach도 같은 입력을 쓴다.
/// ssh의 host/user/port/identity_file/extra_options/shell 편의 인자는 fields/passkey로 변환한다.
/// identity_file은 path passkey이고 shell에서 port_mode를 도출한다.
pub(crate) fn handle_add(
    core: &mut crate::app::services::AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter");
    };
    let kind = params.get("kind").and_then(|v| v.as_str()).unwrap_or("ssh");
    let mut p = RemoteProfile::new(name, kind);
    p.label = params
        .get("label")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    apply_profile_fields(&mut p, params);

    let will_detect = if kind == "ssh" {
        p_try!(apply_ssh_profile(&mut p, params, &id))
    } else {
        false
    };

    let linked = if let Some(reference) = params.get("passkey_ref").and_then(Value::as_str) {
        p.passkey_ref = Some(reference.to_owned());
        None
    } else if let Some(path) = params.get("identity_file").and_then(Value::as_str) {
        let name = format!("{}-key", sanitize_passkey_name(name));
        p.passkey_ref = Some(name.clone());
        Some(PasskeyCommand::Path {
            name,
            path: path.to_owned(),
        })
    } else {
        None
    };
    let name = name.to_owned();
    files::reply(
        core,
        id,
        files::Request::Profile {
            command: Box::new(ProfileCommand::Put(p)),
            linked,
            detect: will_detect,
        },
        move |core, id, output| {
            let detecting = output.begin_detection(core).is_some();
            let files::Value::Profile(saved) = output.value else {
                return JsonRpcResponse::internal_error(id, "unexpected remote profile result");
            };
            JsonRpcResponse::success(
                id,
                json!({"saved":true,"name":name,"replaced":saved.replaced,"detecting":detecting}),
            )
        },
    )
}

/// `remote.profile.detect` { name } → 재감지(프로브 체인)를 워커 스레드에서 실행.
pub(crate) fn handle_detect(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter");
    };
    let name = name.to_owned();
    let wanted = name.clone();
    files::read(
        core,
        id,
        move |home| Value::Bool(RemoteProfiles::load_in(home).get(&wanted).is_some()),
        move |core, id, known| {
            if known != Value::Bool(true) {
                return not_found(id, &name);
            }
            if let Err(error) = core.profile_detections.enqueue(name.clone()) {
                return JsonRpcResponse::internal_error(id, error);
            }
            JsonRpcResponse::success(id, json!({ "detecting": true, "name": name }))
        },
    )
}

/// SSH config와 Include에서 Host alias를 읽는다. Match exec를 실행할 수 있는 ssh -G는 쓰지 않는다.
/// hostname/user/port는 표시용이며 프로필에 복사하지 않는다.
/// config_exists/readable로 파일 부재·읽기 실패·빈 목록을 구분한다.
/// readable은 최상위 파일만 뜻하며 Include 읽기 실패는 코어에서 경고한다.
pub(crate) fn handle_list_local(
    core: &crate::app::services::AppServices,
    id: Value,
) -> JsonRpcResponse {
    files::read_ssh_config(core, id, local_hosts)
}

/// Include가 가리키는 파일까지 모두 읽으므로 메인 루프에서 부르지 않는다.
fn local_hosts(home: Option<&std::path::Path>) -> Value {
    let profiles = RemoteProfiles::load_in(home);
    let aliases: Vec<Value> = enumerate_hosts()
        .into_iter()
        .map(|h| {
            json!({
                "name": h.alias,
                "source": h.source.display().to_string(),
                "hostname": h.hostname,
                "user": h.user,
                "port": h.port,
                "imported_as": imported_as(&profiles, &h.alias),
            })
        })
        .collect();
    let path = user_config_path();
    let avail = config_availability(path.as_deref());
    json!({
        "aliases": aliases,
        "config_path": path.as_ref().map(|p| p.display().to_string()),
        "config_exists": avail.exists,
        "config_readable": avail.readable,
    })
}

/// alias만 host에 저장한다. 실제 접속 설정은 접속 시 SSH가 해석한다.
/// 가져오기는 SSH 연결을 시작하지 않는다. 셸 감지는 detect로 별도 요청한다.
pub(crate) fn handle_import(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(from) = params.get("from").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'from' parameter");
    };
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter");
    };
    let label = params
        .get("label")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    files::import(core, id, from.to_owned(), name.to_owned(), label)
}

pub(crate) fn handle_remove(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'name' parameter");
    };
    let name = name.to_owned();
    files::reply(
        core,
        id,
        files::Request::Profile {
            command: Box::new(ProfileCommand::Remove { name: name.clone() }),
            linked: None,
            detect: false,
        },
        move |_, id, _| JsonRpcResponse::success(id, json!({"removed":true,"name":name})),
    )
}
