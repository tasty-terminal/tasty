use super::*;
use crate::outbound::Remote;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::Receiver;
use tasty_utils::local_path::LocalPathExt as _;

/// `127.0.0.1:port`로 가는 attach 프로필 `desk`와 그 포트의 연결 레코드를 둔 홈.
fn home_with_profile(port: u16) -> tasty_test_support::IsolatedHome {
    let home = browse::probe_home(port);
    let folder = tasty_utils::path::tasty_home().expect("test home");
    std::fs::write(
        folder.join_local("remote-profiles.toml"),
        format!(
            "version = 1\n\n[[profile]]\nname = \"desk\"\nkind = \"tasty-attach\"\n\n\
             [profile.fields]\nhost = \"127.0.0.1:{port}\"\n"
        ),
    )
    .expect("profile");
    home
}

/// `answers`의 순서대로 연결을 하나씩 받아 `result`로 답하는 상대. 물어 온 메서드를 돌려준다.
fn peer(answers: Vec<Value>) -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for result in answers {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(socket.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            tx.send(request["method"].as_str().unwrap().to_owned())
                .unwrap();
            let answer = json!({"jsonrpc": "2.0", "id": 1, "result": result});
            writeln!(socket, "{answer}").unwrap();
        }
    });
    (port, rx)
}

fn ask_desk() -> Result<(Option<String>, CheckedPeer), Failure> {
    // 버리면 시도를 취소하므로 답을 받을 때까지 둔다.
    let mut remote = Remote::new();
    let token = remote.begin_attempt(None, None).unwrap();
    ask("desk", &token).map(|value| match value {
        ResultValue::Checked { instance, peer } => (instance, peer),
        ResultValue::Listed { .. } | ResultValue::Created(_) => panic!("not a check"),
    })
}

#[test]
fn a_master_answers_with_its_role_graph_and_instance() {
    let graph = json!({"config": null, "nodes": [], "links": []});
    let info = json!({"network_role": "master", "instance_id": "peer"});
    let (port, asked) = peer(vec![info, graph.clone()]);
    let _home = home_with_profile(port);
    let (instance, checked) = ask_desk().unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(instance.as_deref(), Some("peer"));
    assert_eq!(checked.role.as_deref(), Some("master"));
    assert_eq!(checked.graph, Some(graph));
    assert_eq!(
        asked.iter().collect::<Vec<_>>(),
        ["system.info", "network.show"]
    );
}

/// 마스터가 아니면 그래프를 묻지 않는다. 옛 버전의 답에는 역할이 없다.
#[test]
fn a_peer_that_is_not_a_master_is_asked_only_for_its_role() {
    for (info, role) in [
        (
            json!({"network_role": "leaf", "instance_id": "peer"}),
            Some("leaf"),
        ),
        (json!({"instance_id": "peer"}), None),
    ] {
        let (port, asked) = peer(vec![info]);
        let _home = home_with_profile(port);
        let (_, checked) = ask_desk().unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(checked.role.as_deref(), role);
        assert_eq!(checked.graph, None);
        assert_eq!(asked.iter().collect::<Vec<_>>(), ["system.info"]);
    }
}

#[test]
fn an_unreachable_peer_fails_with_a_translated_reason() {
    tasty_i18n::init("en");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepting = std::thread::spawn(move || drop(listener.accept().unwrap()));
    let _home = home_with_profile(port);
    let failure = ask_desk().expect_err("the peer closed the connection");
    accepting.join().unwrap();
    assert_eq!(failure.cause, FailureCause::Other);
    let shown = tasty_i18n::t_args(
        "cli.remote_check.no_ipc_response",
        &[&port.to_string(), &format!("127.0.0.1:{port}")],
    );
    assert_eq!(failure.message, shown);
}

#[test]
fn a_passed_deadline_is_told_apart_from_other_failures() {
    use std::io::{Error, ErrorKind};
    for (kind, expected) in [
        (ErrorKind::TimedOut, FailureCause::TimedOut),
        (ErrorKind::WouldBlock, FailureCause::TimedOut),
        (ErrorKind::ConnectionRefused, FailureCause::Other),
    ] {
        let error = anyhow::Error::new(Error::from(kind)).context("read");
        assert_eq!(FailureCause::of(&error), expected, "{kind:?}");
    }
    let unanswered = anyhow::Error::new(tasty_ipc::remote_link::RequestError::TimedOut);
    assert_eq!(FailureCause::of(&unanswered), FailureCause::TimedOut);
    let moved = anyhow::Error::new(crate::transport::TargetChanged).context("create");
    assert_eq!(FailureCause::of(&moved), FailureCause::TargetChanged);
}

#[test]
fn a_cancelled_check_does_not_reach_the_peer() {
    let (port, asked) = peer(vec![json!({"network_role": "master"})]);
    let _home = home_with_profile(port);
    let mut remote = Remote::new();
    let token = remote.begin_attempt(None, None).unwrap();
    remote.cancel_attempt(&token);
    assert!(ask("desk", &token).is_err());
    assert!(asked.try_recv().is_err());
}
