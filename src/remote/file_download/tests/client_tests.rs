use super::*;
use base64::Engine;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty_ipc::file_download::CHUNK_BYTES;
use tasty_ipc::file_download::{
    CONFIRM_ABOVE_BYTES, DownloadOutcome, DownloadRefusal, FileDownloadMsg, FileIdentity,
};
use tasty_remote::connection::ConnectionEpoch;
use tasty_remote::terminal_read::REPLY_LIMIT;

const WS: u32 = 3;

fn epoch() -> ConnectionEpoch {
    tasty_remote::connection::channel().0.epoch()
}

fn view(epoch: &ConnectionEpoch, capable: bool, connected: bool) -> SessionView {
    SessionView {
        workspace: WS,
        capable,
        connected,
        epoch: epoch.clone(),
    }
}

fn client_at(root: &Path) -> Client {
    Client::new(root.to_path_buf(), std::sync::Arc::new(|| {}))
}

/// 접수한 디스크 일이 끝나 루프가 깨어난 회전. 보낼 요청을 돌려준다.
fn synced(client: &mut Client, sessions: &[SessionView]) -> Vec<(u32, FileDownloadMsg)> {
    synced_at(client, sessions, Instant::now())
}

fn synced_at(
    client: &mut Client,
    sessions: &[SessionView],
    now: Instant,
) -> Vec<(u32, FileDownloadMsg)> {
    client.settle_disk();
    client.sync_at(sessions, now)
}

/// 보낼 요청을 서버 처리부로 답해 결과를 돌려준다. 한 번의 메인 루프 회전과 같다.
fn turn(client: &mut Client, epoch: &ConnectionEpoch) -> usize {
    let sends = synced(client, &[view(epoch, true, true)]);
    let n = sends.len();
    for (_, msg) in sends {
        let FileDownloadMsg::FileDownloadRequest {
            request_id,
            path,
            op,
        } = msg
        else {
            panic!("client sent a result");
        };
        let outcome = crate::remote::file_download::answer(Path::new(&path), &op);
        client.receive(epoch, request_id, outcome);
    }
    n
}

fn run_until_idle(client: &mut Client, epoch: &ConnectionEpoch) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..100 {
        if turn(client, epoch) == 0 {
            break;
        }
        events.extend(client.take_events());
    }
    events.extend(client.take_events());
    events
}

fn fixture(size: u64) -> (tempfile::TempDir, PathBuf, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("remote.bin");
    let content: Vec<u8> = (0..size).map(|i| (i * 7 % 256) as u8).collect();
    std::fs::write(&path, &content).unwrap();
    (dir, path, content)
}

/// 접수한 디스크 일이 끝난 뒤의 실행별 폴더 수.
fn runs(client: &mut Client, root: &Path) -> usize {
    client.settle_disk();
    std::fs::read_dir(root).map_or(0, |entries| entries.count())
}

#[test]
fn exactly_one_mib_downloads_without_asking_into_a_run_folder() {
    let (_remote, path, content) = fixture(CONFIRM_ABOVE_BYTES);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    let events = run_until_idle(&mut client, &epoch);
    let [
        Event::Done {
            id: done,
            workspace,
            path: local,
        },
    ] = events.as_slice()
    else {
        panic!("expected one Done without Confirm, got {events:?}");
    };
    assert_eq!(*done, id);
    assert_eq!(*workspace, WS);
    assert_eq!(local.file_name().unwrap(), "remote.bin");
    assert_eq!(local.parent().unwrap().parent().unwrap(), root.path());
    assert!(client.owns(local));
    assert_eq!(std::fs::read(local).unwrap(), content);
}

#[test]
fn one_byte_over_asks_once_and_sends_no_chunk_before_the_answer() {
    let (_remote, path, content) = fixture(CONFIRM_ABOVE_BYTES + 1);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    let events = run_until_idle(&mut client, &epoch);
    assert_eq!(
        events,
        vec![Event::Confirm {
            id,
            name: "remote.bin".into(),
            size: CONFIRM_ABOVE_BYTES + 1
        }]
    );
    assert!(synced(&mut client, &[view(&epoch, true, true)]).is_empty());
    assert_eq!(
        runs(&mut client, root.path()),
        0,
        "nothing is written before the answer"
    );
    client.confirm(id);
    let events = run_until_idle(&mut client, &epoch);
    let [Event::Done { path: local, .. }] = events.as_slice() else {
        panic!("confirmed download must finish without asking again, got {events:?}");
    };
    assert_eq!(std::fs::read(local).unwrap(), content);
}

#[test]
fn cancelling_at_the_question_sends_nothing_and_leaves_no_file() {
    let (_remote, path, _) = fixture(CONFIRM_ABOVE_BYTES + 1);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    run_until_idle(&mut client, &epoch);
    client.cancel(id);
    assert_eq!(
        client.take_events(),
        vec![Event::Failed {
            id,
            failure: Failure::Cancelled
        }]
    );
    assert!(synced(&mut client, &[view(&epoch, true, true)]).is_empty());
    assert_eq!(runs(&mut client, root.path()), 0);
}

#[test]
fn cancelling_mid_transfer_stops_requests_and_removes_the_partial_file() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &epoch); // stat
    turn(&mut client, &epoch); // first chunk
    assert_eq!(runs(&mut client, root.path()), 1);
    client.cancel(id);
    assert!(synced(&mut client, &[view(&epoch, true, true)]).is_empty());
    assert_eq!(runs(&mut client, root.path()), 0);
}

#[test]
fn folders_are_refused_without_creating_anything() {
    let remote = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, remote.path().to_string_lossy().into_owned())
        .unwrap();
    assert_eq!(
        run_until_idle(&mut client, &epoch),
        vec![Event::Failed {
            id,
            failure: Failure::Refused(DownloadRefusal::Directory)
        }]
    );
    assert_eq!(runs(&mut client, root.path()), 0);
}

#[test]
fn a_server_name_with_path_parts_stays_inside_the_run_folder() {
    for name in ["../../x", "..\\..\\x", "/etc/x", "x"] {
        assert_eq!(safe_file_name(name), "x", "{name}");
    }
    for name in ["", "..", ".", "a/..", "dir/"] {
        assert_eq!(safe_file_name(name), "download", "{name:?}");
    }
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    let sends = {
        synced(&mut client, &[view(&epoch, true, true)]);
        client.start(WS, "/remote/x".into()).unwrap();
        synced(&mut client, &[view(&epoch, true, true)])
    };
    let FileDownloadMsg::FileDownloadRequest { request_id, .. } = &sends[0].1 else {
        panic!();
    };
    client.receive(
        &epoch,
        *request_id,
        DownloadOutcome::Stat {
            name: "../../escaped".into(),
            identity: FileIdentity {
                size: 1,
                modified_ns: None,
                created_ns: None,
                file_id: None,
            },
        },
    );
    let sends = synced(&mut client, &[view(&epoch, true, true)]);
    let FileDownloadMsg::FileDownloadRequest { request_id, .. } = &sends[0].1 else {
        panic!();
    };
    client.receive(
        &epoch,
        *request_id,
        DownloadOutcome::Chunk {
            offset: 0,
            data_b64: "eA==".into(),
            eof: true,
        },
    );
    synced(&mut client, &[view(&epoch, true, true)]);
    let events = client.take_events();
    let [Event::Done { path, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(path.file_name().unwrap(), "escaped");
    assert_eq!(path.parent().unwrap().parent().unwrap(), root.path());
    assert!(!root.path().parent().unwrap().join_local("escaped").exists());
}

#[test]
fn a_lost_or_replaced_connection_fails_and_removes_the_partial_file() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    for replace in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut client = client_at(root.path());
        let first = epoch();
        synced(&mut client, &[view(&first, true, true)]);
        let id = client
            .start(WS, path.to_string_lossy().into_owned())
            .unwrap();
        turn(&mut client, &first); // stat
        turn(&mut client, &first); // first chunk
        // 다음 조각을 보낸 뒤 연결이 바뀌거나 끊긴다.
        let sends = synced(&mut client, &[view(&first, true, true)]);
        assert_eq!(sends.len(), 1);
        let after = if replace {
            vec![view(&epoch(), true, true)]
        } else {
            Vec::new()
        };
        synced(&mut client, &after);
        assert_eq!(
            client.take_events(),
            vec![Event::Failed {
                id,
                failure: Failure::Disconnected
            }],
            "replace={replace}"
        );
        assert_eq!(runs(&mut client, root.path()), 0);
        // 옛 연결의 늦은 결과는 버린다.
        let FileDownloadMsg::FileDownloadRequest { request_id, .. } = &sends[0].1 else {
            panic!();
        };
        client.receive(
            &first,
            *request_id,
            DownloadOutcome::Chunk {
                offset: CHUNK_BYTES,
                data_b64: String::new(),
                eof: false,
            },
        );
        assert!(client.take_events().is_empty());
    }
}

#[test]
fn a_file_changed_during_the_transfer_fails_and_removes_the_partial_file() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &epoch); // stat
    turn(&mut client, &epoch); // first chunk
    std::fs::write(&path, b"replaced").unwrap();
    let events = run_until_idle(&mut client, &epoch);
    assert_eq!(
        events,
        vec![Event::Failed {
            id,
            failure: Failure::Refused(DownloadRefusal::Changed)
        }]
    );
    assert_eq!(runs(&mut client, root.path()), 0);
}

#[test]
fn an_old_server_or_a_missing_connection_refuses_at_start() {
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    assert_eq!(client.start(WS, "/a".into()), Err(Failure::Disconnected));
    synced(&mut client, &[view(&epoch, false, true)]);
    assert_eq!(client.start(WS, "/a".into()), Err(Failure::Unsupported));
    synced(&mut client, &[view(&epoch, true, false)]);
    assert_eq!(client.start(WS, "/a".into()), Err(Failure::Disconnected));
}

/// 보낸 요청 하나를 꺼낸다.
fn one_request(sends: &[(u32, FileDownloadMsg)]) -> u64 {
    let [(_, FileDownloadMsg::FileDownloadRequest { request_id, .. })] = sends else {
        panic!("expected one request, got {sends:?}");
    };
    *request_id
}

fn no_done(events: &[Event]) -> bool {
    !events.iter().any(|e| matches!(e, Event::Done { .. }))
}

#[test]
fn a_new_connection_while_waiting_for_confirmation_fails_without_sending() {
    let (_remote, path, _) = fixture(CONFIRM_ABOVE_BYTES + 1);
    for capable in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut client = client_at(root.path());
        let first = epoch();
        synced(&mut client, &[view(&first, true, true)]);
        let id = client
            .start(WS, path.to_string_lossy().into_owned())
            .unwrap();
        let events = run_until_idle(&mut client, &first);
        assert!(matches!(events.as_slice(), [Event::Confirm { .. }]));
        // 확인을 기다리는 사이 새 세대가 Connected 로 들어온다(옛 서버일 수도 있다).
        let second = epoch();
        assert!(synced(&mut client, &[view(&second, capable, true)]).is_empty());
        let events = client.take_events();
        assert_eq!(
            events,
            vec![Event::Failed {
                id,
                failure: Failure::Disconnected
            }],
            "capable={capable}"
        );
        client.confirm(id);
        assert!(synced(&mut client, &[view(&second, capable, true)]).is_empty());
        assert!(client.take_events().is_empty());
        assert_eq!(runs(&mut client, root.path()), 0);
    }
}

#[test]
fn a_new_connection_between_chunks_fails_and_removes_the_partial_file() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let first = epoch();
    synced(&mut client, &[view(&first, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &first); // stat
    turn(&mut client, &first); // 첫 조각을 받았고 다음 요청은 아직 보내지 않았다.
    assert_eq!(runs(&mut client, root.path()), 1);
    let second = epoch();
    assert!(synced(&mut client, &[view(&second, true, true)]).is_empty());
    let events = client.take_events();
    assert_eq!(
        events,
        vec![Event::Failed {
            id,
            failure: Failure::Disconnected
        }]
    );
    assert_eq!(runs(&mut client, root.path()), 0);
}

#[test]
fn a_lost_result_frame_ends_the_downloads_of_that_connection() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let first = epoch();
    synced(&mut client, &[view(&first, true, true)]);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &first); // stat
    turn(&mut client, &first); // 첫 조각
    let request_id = one_request(&synced(&mut client, &[view(&first, true, true)]));
    // 다른 연결의 손실 알림은 상관없다.
    client.lost_frames(&epoch());
    assert!(client.take_events().is_empty());
    client.lost_frames(&first);
    assert_eq!(
        client.take_events(),
        vec![Event::Failed {
            id,
            failure: Failure::Disconnected
        }]
    );
    assert_eq!(runs(&mut client, root.path()), 0);
    // 늦게 온 결과는 버린다.
    client.receive(
        &first,
        request_id,
        DownloadOutcome::Chunk {
            offset: CHUNK_BYTES,
            data_b64: String::new(),
            eof: false,
        },
    );
    assert!(client.take_events().is_empty());
}

#[test]
fn a_lost_result_frame_spares_downloads_that_await_no_answer() {
    let (_remote, big, content) = fixture(CONFIRM_ABOVE_BYTES + 1);
    let (_remote2, small, small_content) = fixture(CHUNK_BYTES * 2);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let first = epoch();
    synced(&mut client, &[view(&first, true, true)]);
    // 확인을 기다리는 다운로드.
    let asking = client
        .start(WS, big.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &first); // stat
    assert!(matches!(
        client.take_events().as_slice(),
        [Event::Confirm { id, .. }] if *id == asking
    ));
    // 첫 조각을 받고 다음 조각을 아직 요청하지 않은 다운로드.
    let between = client
        .start(WS, small.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &first); // stat
    turn(&mut client, &first); // 첫 조각
    client.lost_frames(&first);
    assert!(client.take_events().is_empty(), "no answer was pending");
    client.confirm(asking);
    let events = run_until_idle(&mut client, &first);
    let mut done: Vec<(u64, Vec<u8>)> = events
        .iter()
        .map(|e| match e {
            Event::Done { id, path, .. } => (*id, std::fs::read(path).unwrap()),
            other => panic!("expected only Done, got {other:?}"),
        })
        .collect();
    done.sort_by_key(|(id, _)| *id);
    assert_eq!(done, vec![(asking, content), (between, small_content)]);
}

#[test]
fn a_request_without_an_answer_times_out_after_the_reply_limit() {
    let (_remote, path, _) = fixture(CHUNK_BYTES * 3);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let first = epoch();
    let start = Instant::now();
    synced_at(&mut client, &[view(&first, true, true)], start);
    let id = client
        .start(WS, path.to_string_lossy().into_owned())
        .unwrap();
    turn(&mut client, &first); // stat
    turn(&mut client, &first); // 첫 조각
    one_request(&synced_at(&mut client, &[view(&first, true, true)], start));
    // 상한까지는 기다린다.
    assert!(
        synced_at(
            &mut client,
            &[view(&first, true, true)],
            start + REPLY_LIMIT
        )
        .is_empty()
    );
    assert!(client.take_events().is_empty());
    assert_eq!(runs(&mut client, root.path()), 1);
    synced_at(
        &mut client,
        &[view(&first, true, true)],
        start + REPLY_LIMIT + Duration::from_millis(1),
    );
    let events = client.take_events();
    assert_eq!(
        events,
        vec![Event::Failed {
            id,
            failure: Failure::TimedOut
        }]
    );
    assert!(no_done(&events));
    assert_eq!(runs(&mut client, root.path()), 0);
}

/// 크기 `size` 인 파일의 stat 을 받은 뒤 첫 조각 요청까지 진행한다. (client, 요청 id, 폴더)
fn after_stat(size: u64) -> (Client, ConnectionEpoch, u64, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    synced(&mut client, &[view(&epoch, true, true)]);
    client.start(WS, "/remote/f".into()).unwrap();
    let stat = one_request(&synced(&mut client, &[view(&epoch, true, true)]));
    client.receive(
        &epoch,
        stat,
        DownloadOutcome::Stat {
            name: "f".into(),
            identity: FileIdentity {
                size,
                modified_ns: None,
                created_ns: None,
                file_id: None,
            },
        },
    );
    let read = one_request(&synced(&mut client, &[view(&epoch, true, true)]));
    (client, epoch, read, root)
}

fn chunk(offset: u64, bytes: &[u8], eof: bool) -> DownloadOutcome {
    DownloadOutcome::Chunk {
        offset,
        data_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
        eof,
    }
}

#[test]
fn chunks_that_disagree_with_the_size_fail_as_a_protocol_error() {
    // 크기보다 짧은데 끝이라고 한다.
    let (mut client, epoch, read, root) = after_stat(4);
    client.receive(&epoch, read, chunk(0, b"ab", true));
    let events = client.take_events();
    assert!(
        matches!(
            events.as_slice(),
            [Event::Failed {
                failure: Failure::Protocol,
                ..
            }]
        ),
        "short eof: {events:?}"
    );
    assert_eq!(runs(&mut client, root.path()), 0);

    // 크기에 닿았는데 끝이라고 하지 않는다.
    let (mut client, epoch, read, root) = after_stat(4);
    client.receive(&epoch, read, chunk(0, b"abcd", false));
    let events = client.take_events();
    assert!(
        matches!(
            events.as_slice(),
            [Event::Failed {
                failure: Failure::Protocol,
                ..
            }]
        ),
        "size without eof: {events:?}"
    );
    assert_eq!(runs(&mut client, root.path()), 0);

    // 크기를 넘는다.
    let (mut client, epoch, read, root) = after_stat(4);
    client.receive(&epoch, read, chunk(0, b"abcdef", true));
    let events = client.take_events();
    assert!(
        matches!(
            events.as_slice(),
            [Event::Failed {
                failure: Failure::Protocol,
                ..
            }]
        ),
        "oversized: {events:?}"
    );
    assert_eq!(runs(&mut client, root.path()), 0);

    // 맞는 조각은 끝난다(대조군).
    let (mut client, epoch, read, _root) = after_stat(4);
    client.receive(&epoch, read, chunk(0, b"abcd", true));
    synced(&mut client, &[view(&epoch, true, true)]);
    assert!(matches!(
        client.take_events().as_slice(),
        [Event::Done { .. }]
    ));
}

/// Given 디스크 스레드가 멈춘 동안, When 크기 응답·조각·취소를 처리하면, Then 처리는 바로 돌아오고 다 쓰기 전에는
/// 다음 조각을 요청하지 않는다. 풀리면 이어 받고, 취소한 다운로드의 폴더는 앞선 쓰기 뒤에 지워진다.
#[test]
fn a_stuck_disk_holds_back_only_the_download() {
    let (_remote, path, content) = fixture(CHUNK_BYTES * 2);
    let root = tempfile::tempdir().unwrap();
    let mut client = client_at(root.path());
    let epoch = epoch();
    let up = [view(&epoch, true, true)];
    client.sync(&up);
    let path = path.to_string_lossy().into_owned();
    let kept = client.start(WS, path.clone()).unwrap();
    let answer = |client: &mut Client, sends: Vec<(u32, FileDownloadMsg)>| {
        for (_, msg) in sends {
            let FileDownloadMsg::FileDownloadRequest {
                request_id,
                path,
                op,
            } = msg
            else {
                panic!("client sent a result");
            };
            let outcome = crate::remote::file_download::answer(Path::new(&path), &op);
            client.receive(&epoch, request_id, outcome);
        }
    };

    let hold = client.hold_disk();
    let sends = client.sync(&up);
    answer(&mut client, sends); // stat. 폴더 만들기가 줄에 선다.
    assert!(client.sync(&up).is_empty(), "the file is not created yet");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    drop(hold);
    let sends = synced(&mut client, &up);
    assert_eq!(sends.len(), 1, "the first chunk is requested once");

    let hold = client.hold_disk();
    answer(&mut client, sends);
    assert!(client.sync(&up).is_empty(), "the chunk is not written yet");
    let dropped = client.start(WS, path).unwrap();
    let sends = client.sync(&up);
    answer(&mut client, sends); // 둘째 다운로드의 stat.
    client.cancel(dropped);
    assert_eq!(
        client.take_events(),
        vec![Event::Failed {
            id: dropped,
            failure: Failure::Cancelled
        }]
    );
    drop(hold);
    let events = run_until_idle(&mut client, &epoch);
    let [Event::Done { id, path, .. }] = events.as_slice() else {
        panic!("the kept download finishes: {events:?}");
    };
    assert_eq!(*id, kept);
    assert_eq!(std::fs::read(path).unwrap(), content);
    assert_eq!(
        runs(&mut client, root.path()),
        1,
        "only the finished run stays"
    );
}

/// 마지막 조각을 쓰는 동안 취소하거나 연결이 끊기면 다 쓴 파일과 폴더도 지운다.
#[test]
fn ending_during_the_last_write_removes_the_finished_file() {
    for cancelled in [true, false] {
        let (mut client, epoch, read, root) = after_stat(4);
        let hold = client.hold_disk();
        client.receive(&epoch, read, chunk(0, b"abcd", true));
        let failure = if cancelled {
            let id = client.receiving()[0].id;
            client.cancel(id);
            Failure::Cancelled
        } else {
            client.sync(&[view(&epoch, true, false)]);
            Failure::Disconnected
        };
        drop(hold);
        assert_eq!(runs(&mut client, root.path()), 0, "cancelled={cancelled}");
        client.sync(&[view(&epoch, true, true)]);
        let events = client.take_events();
        assert!(
            matches!(events.as_slice(), [Event::Failed { failure: f, .. }] if *f == failure),
            "cancelled={cancelled}: {events:?}"
        );
    }
}

/// 디스크 일이 끝났어도 그 결과를 거둘 때 연결이 끊겼거나 다른 세대면 성공으로 끝내지 않는다.
#[test]
fn a_finished_write_does_not_complete_a_download_of_a_gone_connection() {
    for after in [
        Vec::new(),
        vec![view(&epoch(), true, true)],
        vec![view(&epoch(), true, false)],
    ] {
        let (mut client, epoch, read, root) = after_stat(4);
        client.receive(&epoch, read, chunk(0, b"abcd", true));
        assert_eq!(runs(&mut client, root.path()), 1, "the file is written");
        client.sync(&after);
        let events = client.take_events();
        assert!(
            matches!(
                events.as_slice(),
                [Event::Failed {
                    failure: Failure::Disconnected,
                    ..
                }]
            ),
            "{events:?}"
        );
        assert_eq!(runs(&mut client, root.path()), 0);
    }
}
