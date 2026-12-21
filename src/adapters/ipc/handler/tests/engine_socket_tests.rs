//! Exercise the engine phase through the real loopback transport with the window left on the
//! waiting thread. The GUI process-level present-stall regression lives in tests/e2e_tests.
use super::*;
use crate::adapters::production::tcp_ipc_server::TcpIpcServer;
use crate::ipc::request_scope::RequestPresentation;
use crate::ipc::window_port::IpcWindow;
use crate::ports::ipc_server::IpcServerPort;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tasty_utils::local_path::LocalPathExt as _;

#[test]
fn a_tcp_read_runs_on_the_session_owner_and_returns_only_window_effects() {
    let _home = crate::test_support::TastyHomeGuard::new();
    let (mut window, mut session) = crate::state::tests::test_state();
    let mut services = super::cli_entry_tests::test_core();
    let pane = window.focused_pane_id(&session.core_state);
    let surface = window.focused_surface_id(&session.core_state).unwrap();
    let presentation = RequestPresentation::capture(
        &window,
        #[cfg(feature = "gui")]
        Some(services.navigation_proofs.clone()),
    );
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (wake_tx, wake_rx) = mpsc::sync_channel(1);
    let (inbound_tx, _inbound_rx) = mpsc::channel();
    let endpoint = TcpIpcServer::start_with_port_file(
        Some(tmp.path().join_local("port").to_str().unwrap().to_owned()),
        Some(Arc::new(move || {
            let _wake = wake_tx.try_send(());
        })),
        tasty_ipc::stream_hub::StreamContext {
            hub: tasty_ipc::stream_hub::StreamHub::new(),
            inbound_tx,
            waker: Arc::new(|| {}),
            heartbeat_timeout: Default::default(),
        },
        Default::default(),
    )
    .unwrap();
    let port = endpoint.port();
    use tasty_ipc::connection_record::{read_record, record_path_for};
    let token = read_record(&record_path_for(&tmp.path().join_local("port")))
        .unwrap()
        .token;
    let journal = crate::app::journal::JournalApplication::new(Arc::new(|| {})).unwrap();
    let (response, effects) = std::thread::scope(|threads| {
        let client = threads.spawn(move || {
            let mut socket = BufReader::new(TcpStream::connect(("127.0.0.1", port)).unwrap());
            socket.get_ref().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let request = serde_json::json!({"connection_token":token.expose_hex(),"jsonrpc":"2.0","id":17,"method":"tab.list","params":{"pane_id":pane}});
            writeln!(socket.get_mut(), "{request}").unwrap();
            let mut line = String::new();
            socket.read_line(&mut line).unwrap();
            serde_json::from_str::<serde_json::Value>(&line).unwrap()
        });
        let session = &mut session;
        let owner = threads.spawn(move || {
            wake_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            let mut cmd = endpoint.try_recv().unwrap();
            let mut progress = pipeline::gate::GateProgress::default();
            let mut scope = presentation.begin(&session.core_state);
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            let admitted = loop {
                assert!(std::time::Instant::now() < deadline, "gate did not settle");
                services.poll_memory_writer();
                match crate::app::requests_in::request_gate::admit_on_session(
                    &mut services,
                    &journal,
                    session,
                    scope.gate_scope(),
                    cmd,
                    &mut progress,
                ) {
                    IpcAdmission::Admitted(admitted) => break admitted,
                    IpcAdmission::Answered => panic!("read was denied"),
                    IpcAdmission::Pending(waiting) => {
                        cmd = waiting;
                        std::thread::yield_now();
                    }
                }
            };
            let checked = admitted.checked();
            let (reply, effects) =
                dispatch_engine(&mut services, scope, &mut session.borrow_mut(), &checked);
            let reply = reply.finish(&mut services, |_, _, _| {
                panic!("tab.list required a window")
            });
            let Handled::Now(reply) = reply else {
                panic!("tab.list deferred");
            };
            crate::ipc::server::send_response(&admitted.command().response_tx, reply);
            effects.unwrap()
        });
        (client.join().unwrap(), owner.join().unwrap())
    });
    effects.apply(&mut window, &session.core_state);
    assert_eq!(response["id"], 17);
    assert!(
        response["result"]["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tab| tab["surface_id"] == surface)
    );
}
