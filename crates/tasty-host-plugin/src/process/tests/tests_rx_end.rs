//! 연결이 끝난 사실은 다른 이벤트 없이도 호스트 루프를 깨운다.

use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::channel_bytes::{
    ChannelLedger, ChannelLimits, Direction, MeteredReceiver, metered_channel,
};
use crate::protocol::{PluginEvent, PluginResponse};

const LIMIT: Duration = Duration::from_secs(10);

/// 깨울 때마다 신호를 하나 보낸다.
struct Signals(Mutex<mpsc::Sender<()>>);

impl tasty_terminal::waker_factory::WakerFactory for Signals {
    fn make_targeted_waker(&self, _surface_id: u32) -> tasty_terminal::Waker {
        self.make_default_waker()
    }

    fn make_default_waker(&self) -> tasty_terminal::Waker {
        let signal = self.0.lock().expect("wake sender").clone();
        Arc::new(move || {
            // reason: the test may have stopped listening already.
            let _ = signal.send(());
        })
    }

    fn note_drained(&self, _surface_id: Option<u32>) {}

    fn forget_surface(&self, _surface_id: u32) {}
}

struct Rig {
    plugin: TcpStream,
    wakes: mpsc::Receiver<()>,
    responses: MeteredReceiver<PluginResponse>,
    events: MeteredReceiver<PluginEvent>,
}

fn rig() -> Rig {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
    let plugin = TcpStream::connect(listener.local_addr().expect("address")).expect("connect");
    let (host, _) = listener.accept().expect("accept");
    let ledger = ChannelLedger::new(ChannelLimits::default());
    let (resp_tx, responses) = metered_channel(8, ledger.open_queue("rx", Direction::Response));
    let (event_tx, events) = metered_channel(8, ledger.open_queue("rx", Direction::Event));
    let (wake, wakes) = mpsc::channel();
    super::spawn_rx_thread(
        "com.example.rx",
        host,
        Arc::new(Signals(Mutex::new(wake))),
        Arc::new(Mutex::new(Instant::now())),
        resp_tx,
        event_tx,
    )
    .expect("receive thread");
    Rig {
        plugin,
        wakes,
        responses,
        events,
    }
}

/// 깨어난 루프가 바로 연결 끊김을 본다. 다음 깨움이 없을 수 있으므로 먼저 깨우고 나중에 닫으면 안 된다.
fn assert_the_end_wakes(rig: &Rig) {
    rig.wakes
        .recv_timeout(LIMIT)
        .expect("the closed connection wakes the loop");
    assert!(matches!(
        rig.events.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(matches!(
        rig.responses.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn a_closed_connection_wakes_the_loop_after_its_channels_end() {
    let rig = rig();
    rig.plugin
        .shutdown(std::net::Shutdown::Both)
        .expect("shutdown");
    assert_the_end_wakes(&rig);
}

/// 마지막 응답을 처리한 깨움 뒤에도 연결 끊김은 따로 깨운다.
#[test]
fn a_connection_closed_after_an_answer_wakes_the_loop_again() {
    let mut rig = rig();
    rig.plugin
        .write_all(b"{\"id\":3,\"result\":null}\n")
        .expect("answer");
    rig.wakes
        .recv_timeout(LIMIT)
        .expect("the answer wakes the loop");
    assert_eq!(rig.responses.try_recv().expect("the answer").id, 3);
    assert!(rig.wakes.try_recv().is_err());
    rig.plugin
        .shutdown(std::net::Shutdown::Both)
        .expect("shutdown");
    assert_the_end_wakes(&rig);
}
