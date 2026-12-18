//! 호스트와의 양방향 NDJSON 채널.
//!
//! connect로 TCP 연결을 열고 authenticate로 인증 응답을 읽는다.
//! 인증 읽기에는 5초의 소켓 timeout을 적용한다. 전체 핸드셰이크 시간의 상한은 아니다.
//! 인증 후에는 send_event로 알림을 보내고 try_recv로 요청을 받는다.

use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::time::Duration;

use tasty_plugin_protocol::{
    AuthMessage, PluginEvent, PluginRequest, PluginResponse, protocol::AuthAckEnvelope,
};

use crate::env::PluginEnv;
use crate::error::{PluginError, Result};

/// AuthAck 읽기에 적용하는 소켓 timeout.
pub(crate) const AUTH_ACK_TIMEOUT: Duration = Duration::from_secs(5);
/// 정상 메시지 루프에서의 read timeout. `try_recv` 패턴을 흉내내기 위해 짧게.
const RUN_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// 시험 이음새(`tasty_utils::socket_inherit::seam`)의 자리 이름.
#[cfg(all(test, windows))]
const SEAM_CONNECT: &str = "plugin-sdk.connect";
#[cfg(all(test, windows))]
const SEAM_WRITER: &str = "plugin-sdk.writer";

pub struct Connection {
    writer: TcpStream,
    reader: BufReader<TcpStream>,
    /// [`Self::try_recv`] 가 read timeout 사이에 이어 붙이는 미완성 줄. 이유는 `runtime.rs`
    /// 메인 recv 루프의 줄 버퍼 주석과 같다.
    partial: Vec<u8>,
}

/// 호스트가 plugin에 보낼 수 있는 메시지.
#[derive(Debug, Clone)]
pub enum HostMessage {
    Request(PluginRequest),
}

impl Connection {
    /// 호스트 포트에 TCP connect만 한다. AuthMessage는 아직 송신하지 않는다.
    /// 후속으로 [`Connection::authenticate`]를 반드시 호출해야 핸드셰이크가 완료된다.
    pub fn connect(env: &PluginEnv) -> Result<Self> {
        let stream = TcpStream::connect(("127.0.0.1", env.host_port)).map_err(|source| {
            PluginError::Connect {
                port: env.host_port,
                source,
            }
        })?;
        #[cfg(all(test, windows))]
        tasty_utils::socket_inherit::seam::created(SEAM_CONNECT, &stream, None);
        // 이 뒤에 plugin이 std `Command`로 띄우는 자식이 호스트 연결을 쥐지 않게 한다.
        tasty_utils::socket_inherit::disable_inherit(&stream)?;
        #[cfg(all(test, windows))]
        tasty_utils::socket_inherit::seam::cleared(SEAM_CONNECT, &stream, None);
        // 작은 메시지를 보낼 때의 전송 지연을 줄이기 위해 Nagle을 끈다.
        // 설정 실패는 경고로 남기고 연결을 계속 사용한다.
        if let Err(e) = stream.set_nodelay(true) {
            tracing::warn!("plugin: TCP_NODELAY on the host channel failed: {e}");
        }
        let writer = tasty_utils::socket_inherit::try_clone_uninherited(&stream)?;
        #[cfg(all(test, windows))]
        tasty_utils::socket_inherit::seam::cleared(SEAM_WRITER, &writer, None);
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
            partial: Vec::new(),
        })
    }

    /// 인증 메시지를 보내고 응답 한 줄을 읽는다. 읽기 동안 AUTH_ACK_TIMEOUT을
    /// 적용한 뒤 정상 루프의 50ms timeout으로 되돌린다. 거절 응답은 HandshakeRejected,
    /// 읽기 시간 초과나 빈 응답은 HandshakeTimeout으로 처리한다.
    pub fn authenticate(&mut self, env: &PluginEnv) -> Result<()> {
        let auth = AuthMessage {
            plugin_id: env.plugin_id.clone(),
            token: env.token.clone(),
        };
        let line = serde_json::to_string(&auth)?;
        tasty_plugin_protocol::write_line(&mut self.writer, &line)?;

        self.set_read_timeout(AUTH_ACK_TIMEOUT)?;
        let mut ack_line = String::new();
        let read_result = self.reader.read_line(&mut ack_line);
        // 정상 루프 timeout으로 복구.
        self.set_read_timeout(RUN_READ_TIMEOUT)?;
        match read_result {
            Ok(0) => Err(PluginError::HandshakeTimeout),
            Ok(_) => {
                let trim = ack_line.trim();
                if trim.is_empty() {
                    return Err(PluginError::HandshakeTimeout);
                }
                let env_msg: AuthAckEnvelope = serde_json::from_str(trim)?;
                if env_msg.auth_ack.ok {
                    Ok(())
                } else {
                    Err(PluginError::HandshakeRejected {
                        reason: env_msg.auth_ack.reason,
                    })
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                Err(PluginError::HandshakeTimeout)
            }
            Err(e) => Err(PluginError::Io(e)),
        }
    }

    /// 읽기 timeout을 읽는 쪽 핸들에 건다. writer는 같은 연결을 복제한 다른 핸들이고, Windows에서는
    /// 복제한 핸들 사이에 읽기 timeout이 공유되지 않는다(writer에 걸면 reader의 읽기는 timeout 없이 막힌다).
    fn set_read_timeout(&self, timeout: Duration) -> Result<()> {
        self.reader.get_ref().set_read_timeout(Some(timeout))?;
        Ok(())
    }

    /// [`connect`](Self::connect) + [`authenticate`](Self::authenticate) 조합.
    pub fn connect_and_authenticate(env: &PluginEnv) -> Result<Self> {
        let mut conn = Self::connect(env)?;
        conn.authenticate(env)?;
        Ok(conn)
    }

    /// 내부 stream/reader 분리. runtime이 Arc<Mutex<TcpStream>>로 감싸기 위해 사용.
    pub fn into_parts(self) -> (TcpStream, BufReader<TcpStream>) {
        (self.writer, self.reader)
    }

    /// `{"event": <PluginEvent>}` 형태로 호스트에 알림 송신.
    pub fn send_event(&mut self, event: &PluginEvent) -> Result<()> {
        let payload = serde_json::json!({ "event": event });
        let line = serde_json::to_string(&payload)?;
        tasty_plugin_protocol::write_line(&mut self.writer, &line)?;
        Ok(())
    }

    /// 호스트의 요청에 대한 응답. id는 원 요청의 id를 그대로 echo.
    pub fn send_response(&mut self, response: &PluginResponse) -> Result<()> {
        let line = serde_json::to_string(response)?;
        tasty_plugin_protocol::write_line(&mut self.writer, &line)?;
        Ok(())
    }

    /// (테스트용) 짧은 AuthAck 타임아웃으로 authenticate 수행. handshake 거부/timeout
    /// 분기를 빠르게 검증하기 위해 사용.
    #[cfg(test)]
    fn authenticate_with_timeout(&mut self, env: &PluginEnv, timeout: Duration) -> Result<()> {
        let auth = AuthMessage {
            plugin_id: env.plugin_id.clone(),
            token: env.token.clone(),
        };
        let line = serde_json::to_string(&auth)?;
        tasty_plugin_protocol::write_line(&mut self.writer, &line)?;
        self.set_read_timeout(timeout)?;
        let mut ack_line = String::new();
        let read_result = self.reader.read_line(&mut ack_line);
        self.set_read_timeout(RUN_READ_TIMEOUT)?;
        match read_result {
            Ok(0) => Err(PluginError::HandshakeTimeout),
            Ok(_) => {
                let trim = ack_line.trim();
                if trim.is_empty() {
                    return Err(PluginError::HandshakeTimeout);
                }
                let env_msg: AuthAckEnvelope = serde_json::from_str(trim)?;
                if env_msg.auth_ack.ok {
                    Ok(())
                } else {
                    Err(PluginError::HandshakeRejected {
                        reason: env_msg.auth_ack.reason,
                    })
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                Err(PluginError::HandshakeTimeout)
            }
            Err(e) => Err(PluginError::Io(e)),
        }
    }

    /// 호스트로부터 한 줄 수신. timeout이면 `Ok(None)` — 그때까지 받은 줄 앞부분은
    /// 버리지 않고 다음 호출이 이어 붙인다.
    pub fn try_recv(&mut self) -> Result<Option<HostMessage>> {
        match self.reader.read_until(b'\n', &mut self.partial) {
            Ok(0) => Err(PluginError::HostClosed),
            Ok(_) => {
                let line = std::mem::take(&mut self.partial);
                let trim = line.trim_ascii();
                if trim.is_empty() {
                    return Ok(None);
                }
                let req: PluginRequest = serde_json::from_slice(trim)?;
                Ok(Some(HostMessage::Request(req)))
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                Ok(None)
            }
            Err(e) => Err(PluginError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Barrier};
    use std::thread;

    /// 가짜 호스트 동작 결정.
    enum FakeHostBehavior {
        AckOk,
        AckReject(&'static str),
        DropWithoutAck,
    }

    /// 임의 포트에 listen하고 첫 connection의 AuthMessage 한 줄을 읽은 뒤
    /// behavior에 따라 AuthAck를 보낸다. 그 후 잠시 대기.
    fn spawn_fake_host(behavior: FakeHostBehavior) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let cloned = stream.try_clone().expect("clone");
            let mut reader = BufReader::new(cloned);
            let mut line = String::new();
            reader.read_line(&mut line).expect("fake host: read auth");
            match behavior {
                FakeHostBehavior::AckOk => {
                    writeln!(stream, "{{\"auth_ack\":{{\"ok\":true}}}}")
                        .expect("fake host: write ack");
                    stream.flush().expect("fake host: flush ack");
                    // 메시지 루프 빠져나가지 않도록 잠시 대기.
                    tasty_utils::time::sleep(Duration::from_millis(200));
                }
                FakeHostBehavior::AckReject(reason) => {
                    writeln!(
                        stream,
                        "{{\"auth_ack\":{{\"ok\":false,\"reason\":\"{reason}\"}}}}"
                    )
                    .expect("fake host: write reject");
                    stream.flush().expect("fake host: flush reject");
                    tasty_utils::time::sleep(Duration::from_millis(50));
                }
                FakeHostBehavior::DropWithoutAck => {
                    // 아무것도 보내지 않고 잠시 보관 (SDK가 read_timeout으로 끊을 때까지).
                    tasty_utils::time::sleep(Duration::from_millis(400));
                }
            }
        });
        (port, handle)
    }

    fn env_for(port: u16) -> PluginEnv {
        PluginEnv {
            plugin_id: "com.test.plugin".into(),
            host_port: port,
            token: "test-token".into(),
            host_api_version: "1".into(),
            plugin_dir: None,
            data_dir: None,
            config_path: None,
            log_path: None,
            locale: "en".into(),
            locale_font: None,
            locale_font_face: 0,
            handle_endpoint: None,
        }
    }

    #[test]
    fn authenticate_success_when_host_acks_ok() {
        let (port, handle) = spawn_fake_host(FakeHostBehavior::AckOk);
        let env = env_for(port);
        let mut conn = Connection::connect(&env).expect("connect");
        conn.authenticate(&env).expect("auth ok");
        drop(conn);
        handle.join().expect("fake host thread");
    }

    #[test]
    fn authenticate_returns_handshake_rejected_when_host_acks_false() {
        let (port, handle) = spawn_fake_host(FakeHostBehavior::AckReject("token mismatch"));
        let env = env_for(port);
        let mut conn = Connection::connect(&env).expect("connect");
        let err = conn.authenticate(&env).expect_err("should be rejected");
        match err {
            PluginError::HandshakeRejected { reason } => {
                assert_eq!(reason.as_deref(), Some("token mismatch"));
            }
            other => panic!("expected HandshakeRejected, got {other:?}"),
        }
        handle.join().expect("fake host thread");
    }

    #[test]
    fn authenticate_times_out_when_host_silent() {
        let (port, handle) = spawn_fake_host(FakeHostBehavior::DropWithoutAck);
        let env = env_for(port);
        let mut conn = Connection::connect(&env).expect("connect");
        // 빠른 타임아웃으로 검증 (실제 코드는 5s).
        let err = conn
            .authenticate_with_timeout(&env, Duration::from_millis(150))
            .expect_err("should time out");
        assert!(
            matches!(err, PluginError::HandshakeTimeout),
            "expected HandshakeTimeout, got {err:?}"
        );
        handle.join().expect("fake host thread");
    }

    /// 연결한 소켓에 TCP_NODELAY를 설정했는지 확인한다.
    #[test]
    fn connect_disables_nagle_on_the_host_channel() {
        let (port, handle) = spawn_fake_host(FakeHostBehavior::AckOk);
        let env = env_for(port);
        let conn = Connection::connect_and_authenticate(&env).expect("ok");
        let (writer, reader) = conn.into_parts();
        assert!(writer.nodelay().unwrap(), "writer must have TCP_NODELAY");
        assert!(
            reader.get_ref().nodelay().unwrap(),
            "reader shares the socket"
        );
        drop((writer, reader));
        handle.join().expect("fake host thread");
    }

    /// read timeout(50 ms)이 줄 중간에 걸려도 줄이 온전히 도착해야 한다. 조각 사이를
    /// timeout 보다 길게 두고, 자르는 자리를 멀티바이트 문자 한가운데로 잡는다 — 그 자리는
    /// `read_line` 이 UTF-8 검사로 앞 조각을 지워 버리는 갈래다.
    #[test]
    fn try_recv_joins_a_line_split_across_read_timeouts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let req = PluginRequest::new("ping", serde_json::json!({ "note": "한글 조각" }), 42);
        let line = format!("{}\n", serde_json::to_string(&req).unwrap());
        let bytes = line.into_bytes();
        let cut = bytes
            .iter()
            .position(|b| *b >= 0x80)
            .expect("the line carries a multibyte character")
            + 1;
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut auth = String::new();
            reader.read_line(&mut auth).expect("fake host: read auth");
            writeln!(stream, "{{\"auth_ack\":{{\"ok\":true}}}}").expect("fake host: ack");
            stream.flush().expect("fake host: flush ack");
            for (i, chunk) in [&bytes[..cut], &bytes[cut..]].into_iter().enumerate() {
                if i > 0 {
                    tasty_utils::time::sleep(RUN_READ_TIMEOUT * 3);
                }
                stream.write_all(chunk).expect("fake host: write chunk");
                stream.flush().expect("fake host: flush chunk");
            }
            tasty_utils::time::sleep(Duration::from_millis(200));
        });
        let env = env_for(port);
        let mut conn = Connection::connect_and_authenticate(&env).expect("ok");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        // holds_by 로 바꾸지 않는다. try_recv 는 소켓 읽기 기한을 새로 여는 수신이라 기한 뒤 호출은 관측이
        // 아니라 새 대기가 된다. 지금 꼴은 모든 수신을 기한 전에 시작한다.
        let got = loop {
            assert!(
                std::time::Instant::now() < deadline,
                "the split line never arrived whole"
            );
            match conn.try_recv().expect("the split line must parse") {
                Some(HostMessage::Request(r)) => break r,
                None => continue,
            }
        };
        assert_eq!(got.id, 42);
        assert_eq!(got.params["note"], "한글 조각");
        handle.join().expect("fake host thread");
    }

    #[test]
    fn connect_and_authenticate_composes_both_steps() {
        let (port, handle) = spawn_fake_host(FakeHostBehavior::AckOk);
        let env = env_for(port);
        let conn = Connection::connect_and_authenticate(&env).expect("ok");
        drop(conn);
        handle.join().expect("fake host thread");
    }

    /// 별도 가짜 호스트 두 개에 동시에 연결해 각각의 인증 결과를 받는지 확인한다.
    #[test]
    fn handshake_is_robust_to_concurrent_connects() {
        let barrier = Arc::new(Barrier::new(2));
        let (port1, h1) = spawn_fake_host(FakeHostBehavior::AckOk);
        let (port2, h2) = spawn_fake_host(FakeHostBehavior::AckReject("nope"));

        let b1 = barrier.clone();
        let t1 = thread::spawn(move || {
            let env = env_for(port1);
            b1.wait();
            let mut c = Connection::connect(&env).unwrap();
            c.authenticate(&env)
        });
        let b2 = barrier.clone();
        let t2 = thread::spawn(move || {
            let env = env_for(port2);
            b2.wait();
            let mut c = Connection::connect(&env).unwrap();
            c.authenticate(&env)
        });
        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        assert!(r1.is_ok(), "concurrent ok-host should succeed: {r1:?}");
        assert!(
            matches!(r2, Err(PluginError::HandshakeRejected { .. })),
            "concurrent reject-host should be rejected: {r2:?}"
        );
        h1.join().expect("fake host1 thread");
        h2.join().expect("fake host2 thread");
    }

    /// 다른 stream으로 connect → host가 stream을 종료하면 timeout(0 bytes) 분기로 떨어진다.
    #[test]
    fn handshake_returns_timeout_when_host_closes_immediately() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // 입력 다 안 읽고 즉시 종료.
            drop(stream);
        });
        let env = env_for(port);
        let mut conn = Connection::connect(&env).expect("connect");
        let err = conn
            .authenticate_with_timeout(&env, Duration::from_millis(500))
            .expect_err("should not succeed");
        assert!(
            matches!(err, PluginError::HandshakeTimeout | PluginError::Io(_)),
            "expected timeout or io error after host close, got {err:?}"
        );
        handle.join().expect("fake host thread");
    }

    /// 호스트가 깨진 envelope를 보내면 JSON 에러로 떨어진다 (Handshake* 가 아님).
    /// 이건 정상 호스트에선 없지만, 프로토콜 회귀 방지용.
    #[test]
    fn handshake_rejects_unparseable_ack() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let cloned = stream.try_clone().unwrap();
            let mut reader = BufReader::new(cloned);
            let mut line = String::new();
            reader.read_line(&mut line).expect("fake host: read auth");
            writeln!(stream, "not-json garbage").expect("fake host: write garbage");
            stream.flush().expect("fake host: flush garbage");
            tasty_utils::time::sleep(Duration::from_millis(50));
        });
        let env = env_for(port);
        let mut conn = Connection::connect(&env).expect("connect");
        let err = conn.authenticate(&env).expect_err("should fail to parse");
        assert!(
            matches!(err, PluginError::Json(_)),
            "expected Json error, got {err:?}"
        );
        handle.join().expect("fake host thread");
    }

    /// 호스트 연결 원본(이음새가 연결 직후 상속을 일부러 켠다)과 writer 복제(복제 이음새가 끄기 전에
    /// 켠다)는 끈 뒤 상속 플래그가 꺼져 있다. 끄는 호출이 빠지거나 평범한 `try_clone()` 으로 돌아가면
    /// std 가 돌려준 값과 상관없이 실패한다.
    #[cfg(windows)]
    #[test]
    fn the_host_channel_sockets_are_not_inheritable() {
        use tasty_utils::socket_inherit::is_inheritable;
        use tasty_utils::socket_inherit::seam::{self, CLONE, Scope, Seen};
        let set_then_cleared = |created: &[Seen], cleared: &[Seen]| {
            !created.is_empty()
                && created.iter().all(|seen| seen.inheritable)
                && !cleared.is_empty()
                && cleared.iter().all(|seen| !seen.inheritable)
        };
        let connect_seam = seam::arm(SEAM_CONNECT, Scope::Thread);
        let clone_seam = seam::arm(CLONE, Scope::Thread);
        let writer_seam = seam::arm(SEAM_WRITER, Scope::Thread);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let conn = Connection::connect(&env_for(port)).expect("connect");
        let (_host, _) = listener.accept().expect("accept");
        let reader = is_inheritable(conn.reader.get_ref()).expect("reader");
        let writer = is_inheritable(&conn.writer).expect("writer");
        let connect_seen = (connect_seam.created(), connect_seam.cleared());
        let writer_seen = (clone_seam.created(), writer_seam.cleared());
        assert!(
            !reader
                && !writer
                && set_then_cleared(&connect_seen.0, &connect_seen.1)
                && set_then_cleared(&writer_seen.0, &writer_seen.1),
            "reader {reader}, writer {writer}, connect {connect_seen:?}, \
             writer (clone seam, cleared) {writer_seen:?}"
        );
    }
}
