//! attach 호스트의 파일 일이 멈춘 동안에도 메인 루프의 처리가 바로 돌아오는지, 회신의 내용과 순서가 그대로인지
//! 잰다. 막는 쪽은 시험이 쥔다. 시험 스레드는 메인 루프로 표시하므로 파일 일을 직접 하면 panic한다.

use super::bulk::NO_UPLOADED_BYTES;
use super::*;
use crate::remote::host_jobs::HostJobs;
use crate::runtime::engine::engine_session::EngineSession;
use std::time::Duration;
use tasty_ipc::stream_hub::{GitQueryKind, SinkReceiver};

struct Rig {
    session: EngineSession,
    jobs: HostJobs,
    hub: StreamHub,
    client: u32,
    bulk: u32,
    workspace: u32,
    replies: SinkReceiver,
    bulk_replies: SinkReceiver,
    dir: tempfile::TempDir,
}

/// workspace를 점유한 client와 그 bulk 연결. 전송 폴더는 `dir/in`이고 상한은 1 MiB다.
fn rig() -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut session = crate::state::tests::test_state().1;
    let hub = StreamHub::new();
    let [client, bulk] = [(); 2].map(|()| hub.alloc_id());
    let [replies, bulk_replies] = [client, bulk].map(|id| hub.register(id));
    let engine = session.borrow_mut();
    let workspace = engine.local_workspaces()[0].id;
    let surfaces = engine.local_workspaces()[0].all_surface_ids();
    hub.register_bulk(bulk, workspace, client);
    let occupancy = &mut engine.live.occupancy;
    let lock = occupancy
        .acquire_workspace(workspace, &surfaces, &surfaces, client)
        .expect("the workspace is free");
    occupancy.set_attachment_ready(client, lock.granted_seq, true);
    let transfer = &mut engine.runtime.settings.remote_transfer;
    transfer.dir = dir.path().join_local("in").to_string_lossy().into_owned();
    transfer.max_mb = 1;
    tasty_utils::loop_thread::mark();
    Rig {
        session,
        jobs: HostJobs::default(),
        hub,
        client,
        bulk,
        workspace,
        replies,
        bulk_replies,
        dir,
    }
}

fn next(sink: &SinkReceiver) -> serde_json::Value {
    let frame = sink.recv_timeout(Duration::from_secs(30)).expect("a reply");
    serde_json::from_slice(&frame.payload).expect("json")
}

impl Rig {
    fn begin(&mut self, id: u64, name: &str, size: u64) {
        let engine = &mut self.session.borrow_mut();
        begin_bulk_transfer(
            engine,
            &self.jobs,
            &self.hub,
            self.bulk,
            id,
            name.into(),
            size,
        );
    }

    fn append(&mut self, id: u64, bytes: &[u8]) -> bool {
        let engine = &mut self.session.borrow_mut();
        append_bulk_transfer(engine, &self.hub, self.bulk, id, 0, bytes)
    }

    fn commit(&mut self, id: u64) {
        let engine = &mut self.session.borrow_mut();
        let dir = resolve_bulk_transfer_dir(&engine.runtime.settings);
        let (jobs, hub) = (&self.jobs, &self.hub);
        finalize_bulk_transfer(engine, jobs, hub, self.bulk, id, self.workspace, dir);
    }

    fn saved(&self) -> std::path::PathBuf {
        self.dir.path().join_local("in")
    }
}

fn repository(at: &std::path::Path) {
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .current_dir(at)
            .args(args)
            .output()
            .expect("git runs");
        assert!(done.status.success(), "{done:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(at.join_local("a.txt"), "one\n").expect("file");
    git(&["add", "a.txt"]);
    let author = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    git(&[&author[..], &["commit", "-q", "-m", "first"]].concat());
    std::fs::write(at.join_local("a.txt"), "two\n").expect("file");
}

/// markdown 원문을 mirror에 내주는 surface를 `surface_id`로 연다.
fn open_document(session: &mut EngineSession, surface_id: u32, file: &std::path::Path) {
    // 만들 때 플러그인에 보내는 알림을 받을 곳.
    let (commands, _received) = std::sync::mpsc::channel();
    let mut engine = session.borrow_mut();
    let registry = &engine.runtime.surface_registry;
    let decl = serde_json::json!({"kind": "docs", "display_name_i18n_key": "surface.kind.markdown",
        "rendering": "webview", "mirror_content": true});
    crate::plugin_bridge::remote_kind::register_remote_kind(
        registry,
        "com.example.docs",
        &serde_json::from_value(decl).expect("declaration"),
        commands,
    );
    let kind = registry.get_live("docs").expect("registered");
    let params = serde_json::json!({ "file": file });
    let surface = (kind.create)(surface_id, None, &params).expect("surface");
    engine.install_surface_object_in_new_leaf(surface_id, surface.publish().expect("published"));
}

/// 폴더·Git 상태·diff·markdown 조회는 앞 조회가 멈춰 있어도 바로 돌아오고, 풀리면 물은 순서대로 답한다.
#[test]
fn queries_return_while_the_disk_is_stuck_and_answer_in_order() {
    let mut rig = rig();
    repository(rig.dir.path());
    const DOCUMENT: u32 = 9001;
    let file = rig.dir.path().join_local("a.txt");
    open_document(&mut rig.session, DOCUMENT, &file);
    let at = rig.dir.path().to_string_lossy().into_owned();
    let hold = rig.jobs.hold_queries(rig.client);
    let engine = &mut rig.session.borrow_mut();
    let (jobs, hub, client) = (&rig.jobs, &rig.hub, rig.client);
    content_queries::handle_list_dir_request(engine, jobs, hub, client, 1, &at);
    for (id, kind, diff) in [
        (2, GitQueryKind::Snapshot, None),
        (3, GitQueryKind::Diff, Some("a.txt".to_owned())),
    ] {
        let at = Some(at.clone());
        content_queries::handle_git_query_request(engine, jobs, hub, client, id, 0, kind, at, diff);
    }
    content_queries::handle_markdown_content_request(engine, jobs, hub, client, 4, DOCUMENT);
    assert!(rig.replies.try_recv().is_err(), "a query did not wait");
    drop(hold);
    let answers = [(); 4].map(|()| next(&rig.replies));
    for (answer, id) in answers.iter().zip(1..) {
        assert_eq!(answer["request_id"], id, "{answer}");
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let names: Vec<_> = answers[0]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| entry["name"].as_str().expect("name").to_owned())
        .collect();
    assert_eq!(names, [".git", "a.txt"]);
    let text = answers[1].to_string();
    assert!(
        text.contains("\"modified\"") && text.contains("first"),
        "{text}"
    );
    assert!(answers[2].to_string().contains("two"), "{}", answers[2]);
    assert_eq!(answers[3]["source"], "two\n");
}

/// 저장이 멈춰 있어도 begin·청크·commit은 바로 돌아온다. 저장한 경로를 회신하고, 그사이 연결이 끊겨도 저장한다.
#[test]
fn transfers_return_while_the_disk_is_stuck() {
    let mut rig = rig();
    let hold = rig.jobs.hold_transfers();
    for (id, name) in [(1, "a.bin"), (2, "b.bin")] {
        rig.begin(id, name, 4);
        assert!(rig.append(id, b"data"));
        rig.commit(id);
    }
    assert!(
        rig.bulk_replies.try_recv().is_err(),
        "a commit did not wait"
    );
    assert!(!rig.saved().exists());
    drop(hold);
    for (id, name) in [(1, "a.bin"), (2, "b.bin")] {
        let reply = next(&rig.bulk_replies);
        let path = rig.saved().join_local(name);
        assert_eq!(reply["transfer_id"], id, "{reply}");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["path"], path.to_string_lossy().as_ref());
        assert_eq!(std::fs::read(path).expect("saved"), b"data");
    }

    let hold = rig.jobs.hold_transfers();
    rig.begin(3, "c.bin", 4);
    assert!(rig.append(3, b"gone"));
    rig.commit(3);
    rig.hub.unregister(rig.bulk);
    drop(hold);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let saved = rig.saved().join_local("c.bin");
    while std::fs::read(&saved).ok().as_deref() != Some(b"gone") {
        assert!(std::time::Instant::now() < deadline, "not saved");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
}

/// 폴더가 이미 찼으면 용량 사유가 먼저 오고, 그 전송의 commit은 등록되지 않은 전송처럼 거절한다.
/// 앞 전송이 저장할 파일도 센다.
#[test]
fn a_full_folder_refuses_the_transfer_that_does_not_fit() {
    const HALF: usize = 600 * 1024;
    let mut rig = rig();
    let hold = rig.jobs.hold_transfers();
    rig.begin(1, "a.bin", HALF as u64);
    assert!(rig.append(1, &vec![0; HALF]));
    rig.commit(1);
    rig.begin(2, "b.bin", HALF as u64);
    assert!(rig.append(2, &vec![0; HALF]), "refused before the count");
    rig.commit(2);
    drop(hold);
    assert_eq!(next(&rig.bulk_replies)["ok"], true);
    for reason in ["capacity exceeded", NO_UPLOADED_BYTES] {
        let reply = next(&rig.bulk_replies);
        assert_eq!(reply["transfer_id"], 2, "{reply}");
        assert_eq!(reply["reason"], reason, "{reply}");
    }
    assert!(!rig.saved().join_local("b.bin").exists());
    // 상한보다 큰 전송은 세지 않고 바로 거절한다.
    let _hold = rig.jobs.hold_transfers();
    rig.begin(3, "c.bin", 2 * 1024 * 1024);
    assert_eq!(next(&rig.bulk_replies)["reason"], "capacity exceeded");
    assert!(!rig.append(3, b"x"), "the refused transfer is registered");
}

/// 메인 루프에서 거절한 조회도 앞 조회를 앞지르지 않고 물은 순서대로 사유를 받는다.
#[test]
fn refused_queries_wait_for_the_earlier_ones() {
    let mut rig = rig();
    let at = rig.dir.path().to_string_lossy().into_owned();
    let hold = rig.jobs.hold_queries(rig.client);
    let engine = &mut rig.session.borrow_mut();
    let (jobs, hub, client) = (&rig.jobs, &rig.hub, rig.client);
    content_queries::handle_list_dir_request(engine, jobs, hub, client, 1, &at);
    let (diff, dir) = (GitQueryKind::Diff, Some(at.clone()));
    content_queries::handle_git_query_request(engine, jobs, hub, client, 2, 0, diff, dir, None);
    content_queries::handle_markdown_content_request(engine, jobs, hub, client, 3, 9999);
    engine.live.occupancy.release_all_for_client(client);
    content_queries::handle_list_dir_request(engine, jobs, hub, client, 4, &at);
    assert!(rig.replies.try_recv().is_err(), "a refusal did not wait");
    drop(hold);
    let expected = [
        None,
        Some("missing diff_path for kind=diff"),
        Some("unknown surface"),
        Some("client does not hold a workspace attach"),
    ];
    for (reason, id) in expected.into_iter().zip(1..) {
        let answer = next(&rig.replies);
        assert_eq!(answer["request_id"], id, "{answer}");
        assert_eq!(answer["ok"], reason.is_none(), "{answer}");
        assert_eq!(answer["reason"].as_str(), reason, "{answer}");
    }
}
