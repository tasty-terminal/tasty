//! 브라우저가 넘긴 링크를 실행 중인 인스턴스의 확인 화면으로 전달한다.
use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use tasty_ipc::instance_file::{self, InstanceState};

static LINK: Mutex<Option<String>> = Mutex::new(None);

fn queue() -> std::sync::MutexGuard<'static, Option<String>> {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    crate::poison::recover_mutex(LINK.lock(), "Hub install link queue", &REPORTED)
}

pub(crate) fn enqueue(url: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        url.starts_with("tasty://") && url.len() <= 1024,
        "invalid install link"
    );
    let mut slot = queue();
    anyhow::ensure!(slot.is_none(), "another review is pending");
    *slot = Some(url.to_owned());
    Ok(())
}
pub(crate) fn pending() -> bool {
    queue().is_some()
}
pub(crate) fn take() -> Option<String> {
    queue().take()
}

pub(super) fn forward(home: &Path) -> anyhow::Result<std::process::ExitCode> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let port = loop {
        if let InstanceState::Live(record) = instance_file::read_state(home)
            && let Some(port) = record.port
        {
            break port;
        }
        anyhow::ensure!(Instant::now() < deadline, "Tasty did not finish starting");
        tasty_utils::time::sleep(Duration::from_millis(100));
    };
    let wait = Duration::from_secs(5);
    let stream = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), wait)?;
    stream.set_read_timeout(Some(wait))?;
    stream.set_write_timeout(Some(wait))?;
    let mut client = tasty_ipc::client::IpcConnection::new(stream)?;
    let request = tasty_ipc::protocol::JsonRpcRequest {
        jsonrpc: "2.0".into(),
        method: "system.hub_review".into(),
        params: serde_json::json!({"url":take()}),
        id: Some(serde_json::json!(1)),
        session_token: None,
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
    };
    let response = client.send(&request)?;
    anyhow::ensure!(response["queued"] == true, "Tasty did not receive the link");
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(target_os = "macos")]
pub(crate) mod macos;

/// ShellExecute inserts a single slash between a scheme authority and query.
/// Normalize only that exact boundary, keeping the Hub parser strict.
#[cfg(any(windows, test))]
pub(super) fn from_windows_shell(url: &str) -> std::borrow::Cow<'_, str> {
    match url.strip_prefix("tasty://install/?") {
        Some(query) => format!("tasty://install?{query}").into(),
        None => url.into(),
    }
}

#[cfg(test)]
mod shell_tests {
    use super::from_windows_shell;

    #[test]
    fn windows_shell_preserves_only_the_empty_path() {
        let link = "tasty://install?v=1&kind=theme&slug=demo&version=1.0.0";
        assert_eq!(from_windows_shell(&link.replace("?", "/?")), link);
        assert_eq!(from_windows_shell(link), link);
        for path in ["//", "/extra", "/.", "/%2f", ":443/"] {
            let other = link.replace('?', &format!("{path}?"));
            assert_eq!(from_windows_shell(&other), other);
        }
    }
}
