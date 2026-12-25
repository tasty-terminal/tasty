//! 플러그인이 명령 처리 중에 묻는 질문을 이 터미널에서 받아 답한다.
//!
//! 표준 입력과 표준 오류가 모두 터미널일 때만 dynamic plugin 요청에 채널(`_tasty_cli_prompt`)을 싣는다.
//! 채널이 없으면 플러그인은 묻지 않으므로 스크립트·에이전트 호출은 전과 같이 동작한다. 원래 요청이
//! 응답을 기다리는 동안 별도 연결로 `cli_prompt.pending`을 읽고, 질문이 오면 표준 오류에 보이고 표준
//! 입력에서 한 줄을 읽어 `cli_prompt.answer`로 보낸다. 이 메서드를 모르는 구 호스트면 조용히 그만둔다.
//! 질문 문구는 플러그인이 정한 것이고, 앞에 붙는 플러그인 ID는 호스트가 호출자에서 얻은 값이다.

use std::io::{BufRead, IsTerminal, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};
use tasty_ipc::client::{IpcConnection, JsonRpcCallError};
use tasty_ipc::protocol::JsonRpcRequest;

/// dynamic plugin 요청에 CLI가 붙이는 예약 키. 값은 32자리 소문자 16진수 채널이다.
pub const CHANNEL_KEY: &str = "_tasty_cli_prompt";

const POLL: Duration = Duration::from_millis(250);

/// 터미널에서 실행한 명령이면 요청에 채널을 싣고 질문을 받는 스레드를 띄운다.
/// 스레드는 프로세스가 끝날 때 함께 끝난다.
pub fn attach(request: &mut JsonRpcRequest, port_file: Option<&str>) {
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return;
    }
    let Some(params) = request.params.as_object_mut() else {
        return;
    };
    let channel = new_channel();
    params.insert(CHANNEL_KEY.into(), Value::from(channel.as_str()));
    let port_file = port_file.map(str::to_owned);
    let spawned = std::thread::Builder::new()
        .name("cli-prompt".into())
        .spawn(move || {
            if let Err(e) = serve(&channel, port_file.as_deref()) {
                tracing::debug!("cli prompt channel ended: {e}");
            }
        });
    if let Err(e) = spawned {
        tracing::debug!("cli prompt thread could not start: {e}");
    }
}

/// 채널 이름. 로컬 IPC 호출자는 이미 모든 메서드를 부를 수 있으므로 비밀이 아니라 서로 다른
/// 실행을 가르는 값이다. OS가 시드를 주는 [`RandomState`] 두 개의 해시를 쓴다.
fn new_channel() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

fn call(conn: &mut IpcConnection, method: &str, params: Value) -> Result<Value> {
    conn.send(&JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
        jsonrpc: "2.0".into(),
        method: method.into(),
        params,
        id: Some(Value::from(1)),
        session_token: None,
    })
}

fn serve(channel: &str, port_file: Option<&str>) -> Result<()> {
    let port = crate::port_file::read_port(port_file)?;
    let mut conn = IpcConnection::local(
        TcpStream::connect(("127.0.0.1", port))?,
        crate::port_file::read_matching_record(port_file)?,
    )?;
    loop {
        let reply = call(
            &mut conn,
            "cli_prompt.pending",
            json!({ "channel": channel }),
        )?;
        let Some(question) = reply.get("question").filter(|q| !q.is_null()) else {
            tasty_utils::time::sleep(POLL);
            continue;
        };
        let Some(ask_id) = question.get("ask_id").and_then(Value::as_u64) else {
            anyhow::bail!("question without ask_id");
        };
        let mut answer = json!({ "channel": channel, "ask_id": ask_id });
        match ask(question)? {
            Some(value) => answer["value"] = value,
            None => answer["cancelled"] = json!(true),
        }
        if let Err(e) = call(&mut conn, "cli_prompt.answer", answer) {
            // 답하는 사이 기한이 지났다. 플러그인은 답 없이 진행했다.
            if e.downcast_ref::<JsonRpcCallError>().is_none() {
                return Err(e);
            }
            crate::out::errln!("{}", tasty_i18n::t("cli.plugin_prompt.expired"));
        }
    }
}

/// 질문을 보이고 맞는 답이 올 때까지 읽는다. 입력이 닫히면 `None`(취소)이다.
fn ask(question: &Value) -> Result<Option<Value>> {
    let stdin = std::io::stdin();
    let mut stderr = std::io::stderr();
    loop {
        stderr.write_all(render(question).as_bytes())?;
        stderr.flush()?;
        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            return Ok(None);
        }
        match parse_reply(question, line.trim_end_matches(['\r', '\n'])) {
            Some(value) => return Ok(Some(value)),
            None => crate::out::errln!("{}", tasty_i18n::t("cli.plugin_prompt.invalid")),
        }
    }
}

fn choices(question: &Value) -> Vec<&str> {
    question
        .get("choices")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// 질문 한 번을 화면에 보일 문자열. 입력을 같은 줄에서 받도록 개행 없이 끝난다.
fn render(question: &Value) -> String {
    let plugin = question
        .get("plugin_id")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let message = question
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("");
    let default = question.get("default").filter(|d| !d.is_null());
    let mut out = format!("[{plugin}] {message}");
    match question.get("kind").and_then(Value::as_str) {
        Some("confirm") => out.push_str(match default.and_then(Value::as_bool) {
            Some(true) => " [Y/n] ",
            Some(false) => " [y/N] ",
            None => " [y/n] ",
        }),
        Some("choice") => {
            let list = choices(question);
            for (index, choice) in list.iter().enumerate() {
                out.push_str(&format!("\n  {}) {choice}", index + 1));
            }
            out.push('\n');
            out.push_str(&tasty_i18n::t_fmt(
                "cli.plugin_prompt.select",
                &list.len().to_string(),
            ));
            if let Some(default) = default.and_then(Value::as_str) {
                out.push_str(&format!(" [{default}]"));
            }
            out.push_str(": ");
        }
        _ => {
            if let Some(default) = default.and_then(Value::as_str) {
                out.push_str(&format!(" [{default}]"));
            }
            out.push_str(": ");
        }
    }
    out
}

/// 입력 한 줄을 답으로 읽는다. 질문에 맞지 않으면 `None`이고 다시 묻는다.
/// 빈 줄은 기본값이다. 자유 입력은 기본값이 없으면 빈 문자열을 답으로 보낸다.
fn parse_reply(question: &Value, line: &str) -> Option<Value> {
    let default = question.get("default").filter(|d| !d.is_null());
    match question.get("kind").and_then(Value::as_str) {
        Some("confirm") => match line.trim().to_ascii_lowercase().as_str() {
            "" => default.filter(|d| d.is_boolean()).cloned(),
            "y" | "yes" => Some(json!(true)),
            "n" | "no" => Some(json!(false)),
            _ => None,
        },
        Some("choice") => {
            let list = choices(question);
            let typed = line.trim();
            if typed.is_empty() {
                return default.filter(|d| d.is_string()).cloned();
            }
            if let Some(choice) = list.iter().find(|c| **c == typed) {
                return Some(json!(choice));
            }
            let index = typed.parse::<usize>().ok()?.checked_sub(1)?;
            list.get(index).map(|choice| json!(choice))
        }
        Some("text") if line.is_empty() => Some(
            default
                .filter(|d| d.is_string())
                .cloned()
                .unwrap_or_else(|| json!("")),
        ),
        Some("text") => Some(json!(line)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_is_32_lowercase_hex_and_differs_per_call() {
        let (a, b) = (new_channel(), new_channel());
        for channel in [&a, &b] {
            assert_eq!(channel.len(), 32);
            assert!(
                channel
                    .bytes()
                    .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            );
        }
        assert_ne!(a, b);
    }

    #[test]
    fn confirm_reads_yes_no_and_the_default() {
        let none = json!({"kind": "confirm", "plugin_id": "p", "message": "ok?"});
        let no = json!({"kind": "confirm", "plugin_id": "p", "message": "ok?", "default": false});
        assert_eq!(render(&none), "[p] ok? [y/n] ");
        assert_eq!(render(&no), "[p] ok? [y/N] ");
        assert_eq!(parse_reply(&none, "Y"), Some(json!(true)));
        assert_eq!(parse_reply(&none, " no "), Some(json!(false)));
        assert_eq!(parse_reply(&none, ""), None);
        assert_eq!(parse_reply(&none, "maybe"), None);
        assert_eq!(parse_reply(&no, ""), Some(json!(false)));
    }

    #[test]
    fn choice_reads_a_number_or_the_choice_itself() {
        let q = json!({"kind": "choice", "plugin_id": "p", "message": "mode", "choices": ["plan", "auto"], "default": "auto"});
        let shown = render(&q);
        assert!(
            shown.starts_with("[p] mode\n  1) plan\n  2) auto\n"),
            "{shown}"
        );
        assert!(shown.ends_with(" [auto]: "), "{shown}");
        assert_eq!(parse_reply(&q, "1"), Some(json!("plan")));
        assert_eq!(parse_reply(&q, "auto"), Some(json!("auto")));
        assert_eq!(parse_reply(&q, ""), Some(json!("auto")));
        for bad in ["0", "3", "x", "-1"] {
            assert_eq!(parse_reply(&q, bad), None, "{bad}");
        }
    }

    #[test]
    fn text_keeps_the_line_and_falls_back_to_the_default_on_an_empty_line() {
        let plain = json!({"kind": "text", "plugin_id": "p", "message": "name"});
        let named = json!({"kind": "text", "plugin_id": "p", "message": "name", "default": "main"});
        assert_eq!(render(&plain), "[p] name: ");
        assert_eq!(render(&named), "[p] name [main]: ");
        assert_eq!(parse_reply(&plain, " a b "), Some(json!(" a b ")));
        assert_eq!(parse_reply(&plain, ""), Some(json!("")));
        assert_eq!(parse_reply(&named, ""), Some(json!("main")));
    }
}
