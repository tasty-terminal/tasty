use super::{Duration, TastyInstance, json};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Instant;
use tasty_utils::local_path::LocalPathExt as _;

// A shell can write before the native window and its first presentation
// have been published. Keep that setup time outside the measured stall.
fn wait_for_window(app: &TastyInstance) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + super::common::RESPONSE_WAIT,
            Duration::from_millis(25),
            |_| {
                app.call("window.list", json!({}))[0]["id"]
                    .as_u64()
                    .is_some()
            }
        ),
        "window not published: {}",
        app.stderr_tail()
    );
}

struct Connection {
    reader: BufReader<TcpStream>,
    token: Option<tasty_ipc::connection_record::ConnectionToken>,
}
impl Connection {
    fn send(&mut self, request: &Value) {
        let mut wire = request.clone();
        if let Some(token) = self.token.take() {
            wire["connection_token"] = token.expose_hex().into();
        }
        writeln!(self.reader.get_mut(), "{wire}").unwrap();
    }
}
impl std::ops::Deref for Connection {
    type Target = BufReader<TcpStream>;
    fn deref(&self) -> &Self::Target {
        &self.reader
    }
}
impl std::ops::DerefMut for Connection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.reader
    }
}
fn connect(port: u16) -> Connection {
    let socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    Connection {
        reader: BufReader::new(socket),
        token: Some(super::common::connection_token(port).unwrap()),
    }
}

fn envelope(socket: &mut Connection, request: &Value) -> Value {
    socket.send(request);
    let mut line = String::new();
    socket.read_line(&mut line).unwrap();
    let answer: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["id"], request["id"]);
    answer
}

fn exchange(socket: &mut Connection, request: &Value) -> Value {
    let answer = envelope(socket, request);
    answer
        .get("result")
        .unwrap_or_else(|| panic!("{answer}"))
        .clone()
}

fn list_existing(socket: &mut Connection, pane: u64, id: u32) -> Vec<Value> {
    let request = json!({"jsonrpc":"2.0","id":id,"method":"tab.list","params":{"pane_id":pane}});
    exchange(socket, &request)["tabs"]
        .as_array()
        .expect("tab.list result")
        .clone()
}

#[test]
fn same_gui_engine_completes_requests_before_present_resumes() {
    exercise_native_stall("present", "debug stall injected before present");
}

#[test]
fn same_gui_engine_completes_requests_before_window_wait_resumes() {
    exercise_native_stall("window_wait", "debug stall injected before window wait");
}

#[test]
fn same_gui_engine_completes_requests_before_acquire_resumes() {
    exercise_native_stall("acquire", "debug stall injected before acquire");
}

/// 캡처는 창 스레드에서 복사만 맡기고 GPU 결과 대기와 PNG 저장은 다른 스레드가 한다. 그 대기를 늘려 두어도
/// 창이 다음 그리기와 창 요청을 이어 가고, 캡처는 대기가 끝난 뒤 요청한 순서대로 파일로 남는다.
/// 대기가 아직 끝나지 않았다는 것은 지연이 끝났다는 로그 줄이 없는 것으로 확인하고, 지연은 시험이 푼다.
#[test]
fn a_slow_screenshot_readback_does_not_hold_the_window() {
    let app = TastyInstance::spawn_with_env(&[("TASTY_LOG", "warn,tasty::stall=warn")]);
    wait_for_window(&app);
    let log = super::host_log(&app.tasty_home());
    let dir = tempfile::tempdir().unwrap();
    let (held, next) = (
        dir.path().join_local("held.png"),
        dir.path().join_local("next.png"),
    );
    let surface = app.first_surface_id();
    let capture = |path: &std::path::Path| {
        let answer = app.call(
            "ui.screenshot",
            json!({"surface_id": surface, "path": path}),
        );
        assert_eq!(answer["scheduled"], true, "{answer}");
    };
    let complete = |path: &std::path::Path| {
        image::open(path).is_ok_and(|frame| frame.width() > 0 && frame.height() > 0)
    };

    let logged =
        |needle: &str| std::fs::read_to_string(&log).is_ok_and(|lines| lines.contains(needle));
    let ended = "debug stall ended before readback";
    let release = dir.path().join_local("resume");
    // The test ends the stall itself. The stall lasts this long only when the test fails.
    let hold = Duration::from_secs(30);
    let deadline = Instant::now() + hold;
    app.call(
        "debug.gpu.stall",
        json!({"ms": hold.as_millis() as u64, "site": "readback", "release_path": release}),
    );
    let resume = ReleaseOnDrop(&release);
    capture(&held);
    let every = Duration::from_millis(5);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, every, |_| {
            logged("debug stall injected before readback")
        }),
        "the readback never started: {}",
        app.stderr_tail()
    );
    // 창 스레드가 답하는 요청이다. 다음 캡처의 요청은 창을 한 번 더 그리게 한다.
    let drawn = || app.call("system.gpu_stats", json!({}))["windows"][0]["repaint"].clone();
    let before = drawn();
    capture(&next);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, every, |_| drawn() != before),
        "the window waited for the readback: {}",
        app.stderr_tail()
    );
    assert!(!held.exists(), "the held capture finished before its stall");
    assert!(
        !logged(ended),
        "the window drew only after the readback: {}",
        app.stderr_tail()
    );
    drop(resume);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + super::common::RESPONSE_WAIT,
            every,
            |_| next.exists()
        ),
        "the next capture was lost: {}",
        app.stderr_tail()
    );
    assert!(
        complete(&held),
        "the next capture was written before the held one"
    );
    // The stall must have ended by the release file, not by its time limit.
    let lines = std::fs::read_to_string(&log).unwrap();
    let end = lines.lines().find(|line| line.contains(ended));
    assert!(
        end.is_some_and(|line| line.contains("released=true")),
        "the readback stall was not ended by the test: {end:?}\n{}",
        app.stderr_tail()
    );
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + super::common::RESPONSE_WAIT,
            every,
            |_| complete(&next)
        ),
        "the next capture was not finished: {}",
        app.stderr_tail()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn same_gui_engine_completes_requests_before_native_resize_resumes() {
    exercise_native_stall("configure", "debug stall injected before configure");
}

#[test]
fn first_committed_gui_session_runs_before_the_first_device_returns() {
    exercise_native_stall(
        "initial_device",
        "debug stall injected before initial device",
    );
}

/// 첫 세션은 그래픽 장치가 준비되기 전에 요청에 답하고, 그동안 `window.list`는 비어 있다. 공유
/// 하네스가 인스턴스를 넘기기 전에 쓰는 대기는 첫 창이 목록에 오른 뒤에만 돌아온다. 장치 준비를
/// debug 지연으로 늘려, 대기가 없으면 빈 목록을 읽게 한다.
#[test]
fn the_first_window_wait_returns_only_after_the_window_is_listed() {
    let app = TastyInstance::spawn_with_env(&[("TASTY_DEBUG_INITIAL_DEVICE_STALL_MS", "3000")]);
    app.wait_for_first_window();
    let windows = app.call("window.list", json!({}));
    assert_eq!(windows.as_array().map(Vec::len), Some(1), "{windows}");
}

#[test]
fn a_slow_initial_engine_still_shows_native_loading_progress() {
    // With concurrent software GPU starts, device setup alone can outlast
    // 2.5 s. Inject the same six-second stall as the native probes so the
    // engine is still building when the first frame can be presented.
    let app = TastyInstance::spawn_with_env(&[("TASTY_DEBUG_BOOT_ENGINE_DELAY_MS", "6000")]);
    wait_for_window(&app);
    let log = std::fs::read_to_string(super::host_log(&app.tasty_home())).unwrap();
    let shown = log
        .find("T2.9 window_visible")
        .expect("native loader shown");
    let built = log.find("T2.7 engine_wait").expect("initial engine built");
    assert!(log.contains("debug delay before building initial engine"));
    assert!(!log[..shown].contains("boot loading first frame render failed"));
    assert!(
        shown < built,
        "the first visible loading frame waited for the engine"
    );
    assert!(app.call("system.info", json!({}))["instance_id"].is_string());
}

fn queue_native_stats(
    app: &TastyInstance,
    startup: bool,
    deadline: Instant,
    logged: &impl Fn(&str) -> bool,
) -> Connection {
    if !startup {
        let windows = app.call("window.list", json!({}));
        assert!(windows.as_array().unwrap().iter().any(|window| {
            window["workspace_ids"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty())
        }));
        assert_eq!(windows, app.call("view.list", json!({})));
    }
    assert!(
        app.call("tree", json!({}))
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    let mut stats = connect(app.port());
    let request = json!({"jsonrpc":"2.0","id":8,"method":"system.gpu_stats","params":{}});
    stats.send(&request);
    assert!(tasty_utils::test_wait::holds_by_every(
        deadline,
        Duration::from_millis(5),
        |_| { logged("queued native display request method=system.gpu_stats") }
    ));
    stats
}

/// Creates the release file of a debug stall when dropped, also while a failed test unwinds.
struct ReleaseOnDrop<'a>(&'a std::path::Path);
impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        if let Err(error) = std::fs::write(self.0, "") {
            tracing::warn!("the debug stall was not released: {error}");
        }
    }
}

/// `site`에서 창 스레드가 멈춘 동안에도 엔진이 요청을 끝내는지 본다. 창 스레드가 아직 멈춰 있다는 것은
/// 지연이 끝났다는 로그 줄이 없는 것으로 확인하고, 지연은 확인을 마친 시험이 푼다. 부하로 엔진의 응답이
/// 늦어진 것과 창 스레드를 기다린 것을 시각으로 구분하지 않기 위해서다.
fn exercise_native_stall(site: &str, entry: &str) {
    let startup = site == "initial_device";
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join_local("terminal.png");
    let release = dir.path().join_local("resume");
    // The test ends the stall itself. The stall lasts this long only when the test fails.
    let hold = Duration::from_secs(30);
    let hold_ms = hold.as_millis().to_string();
    let mut env = vec![(
        "TASTY_LOG",
        "warn,tasty::stall=warn,tasty::ipc::presentation=debug",
    )];
    if startup {
        env.push(("TASTY_DEBUG_INITIAL_DEVICE_STALL_MS", &hold_ms));
        env.push((
            "TASTY_DEBUG_INITIAL_DEVICE_STALL_RELEASE",
            release.to_str().unwrap(),
        ));
    }
    let app = TastyInstance::spawn_with_env(&env);
    if !startup {
        wait_for_window(&app);
    }
    let log = super::host_log(&app.tasty_home());
    let logged =
        |needle: &str| std::fs::read_to_string(&log).is_ok_and(|lines| lines.contains(needle));
    let pane = app.first_pane_id();
    let terminal = app.first_surface_id();
    let mut socket = connect(app.port());
    let original = list_existing(&mut socket, pane, 1);
    app.set_mark(terminal);
    #[cfg(target_os = "linux")]
    let window = (site == "configure").then(|| {
        let windows = app.call("window.list", json!({}));
        u32::try_from(windows[0]["id"].as_u64().unwrap()).unwrap()
    });
    let started = Instant::now();
    let elapsed =
        |op: &str| tracing::info!("{site} stall: {op} at {} ms", started.elapsed().as_millis());
    let deadline = started + hold;
    let resumed = entry.replace("injected", "ended");
    let stalled = || !logged(&resumed);
    if !startup {
        app.call(
            "debug.gpu.stall",
            json!({"ms":hold.as_millis() as u64, "site": site, "release_path": release}),
        );
    }
    #[cfg(target_os = "linux")]
    if let Some(window) = window {
        use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
        let display = super::common::spawn_diag::child_display();
        let (conn, _) = x11rb::connect(display.as_deref()).unwrap();
        let geometry = conn.get_geometry(window).unwrap().reply().unwrap();
        conn.configure_window(
            window,
            &ConfigureWindowAux::new().width(u32::from(geometry.width) + 13),
        )
        .unwrap()
        .check()
        .unwrap();
    }
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
            logged(entry)
        }),
        "native thread never entered {site}: {}",
        app.stderr_tail()
    );
    std::thread::scope(|s| {
        // Inside the scope: a failed assertion must end the stall before the scope joins the
        // capture thread, whose answer comes only after the stall.
        let resume = ReleaseOnDrop(&release);
        // Queue the pixel-dependent request on its own connection before issuing engine work.
        let mut capture = connect(app.port());
        // The answer comes only after the stall.
        capture
            .get_ref()
            .set_read_timeout(Some(hold + super::common::RESPONSE_WAIT))
            .unwrap();
        let request = json!({"jsonrpc":"2.0","id":7,"method":"ui.screenshot",
            "params":{"surface_id":terminal,"path":image}});
        capture.send(&request);
        let pixels = s.spawn(move || {
            let mut line = String::new();
            capture.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        });
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
                logged("queued native display request method=ui.screenshot")
            }),
            "no queued pixel request at {site}: {}",
            app.stderr_tail()
        );
        let _stats = queue_native_stats(&app, startup, deadline, &logged);
        let unknown = envelope(
            &mut socket,
            &json!({"jsonrpc":"2.0","id":27,"method":"test.unknown_method","params":{}}),
        );
        assert_eq!(unknown["error"]["code"], -32601);
        let _cursor = app.call("surface.cursor_position", json!({"surface_id":terminal}));
        let info = app.call("system.info", json!({}));
        assert_eq!(info["scope"], "engine");
        assert!(
            info["instance_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        );
        let denied = envelope(
            &mut socket,
            &json!({"jsonrpc":"2.0","id":29,"method":"tab.create",
            "session_token":"invalid-session","params":{"pane_id":pane,"type":"empty"}}),
        );
        assert_eq!(denied["error"]["code"], -32001, "{denied}");
        let mut create = json!({"jsonrpc":"2.0","id":30,"method":"tab.create",
            "idempotency_key":"create-during-present","params":{"pane_id":pane,"type":"empty"}});
        let created = exchange(&mut connect(app.port()), &create);
        elapsed("tab.create");
        assert!(stalled(), "tab.create waited for presentation");
        let new_id = created["surface_id"].as_u64().unwrap();
        create["id"] = json!(31);
        let replay = envelope(&mut socket, &create);
        assert_eq!(replay["result"], created);
        assert_eq!(replay["idempotent_replay"], true);
        elapsed("idempotent retry");
        let tabs = list_existing(&mut socket, pane, 2);
        elapsed("tab.list");
        assert_eq!(tabs.len(), original.len() + 1);
        let tab = tabs.iter().find(|tab| tab["surface_id"] == new_id).unwrap();
        // The joined marker occurs only in the output of the shell, never in its echoed input.
        app.send_text(
            terminal,
            "printf '\\033[48;2;0;255;0m%16s\\033[0m%s%s\\n' ' ' STALL_PTY_ ALIVE\n",
        );
        elapsed("surface.send");
        app.wait_for_output(terminal, "STALL_PTY_ALIVE", hold);
        elapsed("shell output");
        app.call("surface.set_mark", json!({"surface_id": terminal}));
        let since = app.call("surface.read_since_mark", json!({"surface_id":terminal}));
        assert!(
            !since["text"].as_str().unwrap().contains("STALL_PTY_ALIVE"),
            "{since}"
        );
        assert_eq!(
            app.call("tab.close", json!({"tab_id":tab["id"]}))["closed"],
            true
        );
        let remaining = list_existing(&mut socket, pane, 3);
        elapsed("tab.close and tab.list");
        assert_eq!(remaining.len(), original.len());
        assert!(remaining.iter().any(|tab| tab["surface_id"] == terminal));
        assert!(remaining.iter().all(|tab| tab["surface_id"] != new_id));
        assert!(stalled(), "PTY or tab operations waited for presentation");
        exercise_second_workspace(&app, hold);
        elapsed("new workspace PTY and retirement");
        assert!(
            stalled(),
            "new PTY or workspace retirement waited for {site}"
        );
        std::fs::write(&release, "").expect("release the debug stall");
        drop(resume);
        let answer = pixels.join().unwrap();
        assert_eq!(answer["result"]["scheduled"], true, "{answer}");
        // The stall must have ended by the release file, not by its time limit.
        let lines = std::fs::read_to_string(&log).unwrap();
        let end = lines.lines().find(|line| line.contains(&resumed));
        assert!(
            end.is_some_and(|line| line.contains("released=true")),
            "the {site} stall was not ended by the test: {end:?}\n{}",
            app.stderr_tail()
        );
    });
    // The reply acknowledges scheduling. The completed PNG proves that presentation resumed.
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(10),
            Duration::from_millis(40),
            |_| image::open(&image).is_ok_and(|frame| frame.width() > 0 && frame.height() > 0),
        ),
        "renderer did not complete capture"
    );
    let painted = image::open(&image).unwrap().to_rgb8();
    assert!(
        painted.rows().any(|row| {
            let mut consecutive = 0;
            row.into_iter().any(|p| {
                if p[0] < 10 && p[1] > 245 && p[2] < 10 {
                    consecutive += 1;
                } else {
                    consecutive = 0;
                }
                consecutive >= 48
            })
        }),
        "the resumed renderer did not paint the green block produced during the stall"
    );
    assert!(app.screen_text_of(terminal).contains("STALL_PTY_ALIVE"));
}

fn exercise_second_workspace(app: &TastyInstance, hold: Duration) {
    let workspace = app.create_workspace("during-native-stall");
    let workspaces = app.call("workspace.list", json!({}));
    assert!(
        workspaces
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["id"] == workspace.id)
    );
    let surfaces = app.call("surface.list", json!({}));
    assert!(
        surfaces
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == workspace.surface_id)
    );
    app.send_text(workspace.surface_id, "printf '%s%s\\n' SECOND_PTY_ ALIVE\n");
    app.wait_for_output(workspace.surface_id, "SECOND_PTY_ALIVE", hold);
    app.call("workspace.close", json!({"id": workspace.id}));
    let workspaces = app.call("workspace.list", json!({}));
    assert!(
        workspaces
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["id"] != workspace.id)
    );
}

/// 창 스레드가 멈춘 동안에도 이어지는 셸 출력과 프로세스 종료가 처리되는지 본다. 판정은 `exercise_native_stall`과
/// 같다. 지연이 끝났다는 로그 줄이 아직 없는지로 가르고, 확인을 마친 시험이 지연을 푼다.
#[test]
fn sustained_pty_events_and_process_exit_progress_while_the_window_is_stalled() {
    let app = TastyInstance::spawn_with_env(&[("TASTY_LOG", "warn,tasty::stall=warn")]);
    wait_for_window(&app);
    let pane = app.first_pane_id();
    let sid = app.call("tab.create", json!({"pane_id":pane,"type":"terminal"}))["surface_id"]
        .as_u64()
        .unwrap();
    app.wait_for_shell(sid);
    let path = app.tasty_home().join_local("observer.jsonl");
    app.call(
        "output.observe_start",
        json!({"surface_id":sid, "parsers":["path"],
        "sink":{"type":"file","path":path}}),
    );
    let log = super::host_log(&app.tasty_home());
    let logged =
        |needle: &str| std::fs::read_to_string(&log).is_ok_and(|lines| lines.contains(needle));
    let ended = "debug stall ended before present";
    let stalled = || !logged(ended);
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join_local("resume");
    // The test ends the stall itself. The stall lasts this long only when the test fails.
    let hold = Duration::from_secs(30);
    let deadline = Instant::now() + hold;
    app.call(
        "debug.gpu.stall",
        json!({"site":"present", "ms":hold.as_millis() as u64, "release_path":release}),
    );
    let resume = ReleaseOnDrop(&release);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
            logged("debug stall injected before present")
        }),
        "the window thread never entered the stall: {}",
        app.stderr_tail()
    );
    let mut socket = connect(app.port());
    for n in 0..66 {
        let marker = format!("RECEIPT_{n:03}");
        let script = format!("printf '\\a\\n/test/observer-%s%s.rs\\n' RECEIPT_ '{n:03}'\n");
        exchange(
            &mut socket,
            &json!({"jsonrpc":"2.0","id":300+n,"method":"surface.send","params":{"surface_id":sid,"text":script}}),
        );
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
                std::fs::read_to_string(&path).is_ok_and(|lines| lines.contains(&marker))
            }),
            "observer did not publish {marker}: {}",
            app.stderr_tail()
        );
    }
    assert!(
        stalled(),
        "the observed output waited for presentation: {}",
        app.stderr_tail()
    );
    let mut exists = || {
        exchange(
            &mut socket,
            &json!({"jsonrpc":"2.0","id":401,"method":"surface.list","params":{}}),
        )
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == sid)
    };
    assert!(
        exists(),
        "the surface closed before its shell exited: {}",
        app.stderr_tail()
    );
    app.send_text(sid, "exit\n");
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| !exists()),
        "the surface stayed after its shell exited: {}",
        app.stderr_tail()
    );
    assert!(
        stalled(),
        "the process exit waited for presentation: {}",
        app.stderr_tail()
    );
    drop(resume);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + super::common::RESPONSE_WAIT,
            Duration::from_millis(5),
            |_| logged(ended)
        ),
        "the stall did not end after its release: {}",
        app.stderr_tail()
    );
    // The stall must have ended by the release file, not by its time limit.
    let lines = std::fs::read_to_string(&log).unwrap();
    let end = lines.lines().find(|line| line.contains(ended));
    assert!(
        end.is_some_and(|line| line.contains("released=true")),
        "the stall was not ended by the test: {end:?}\n{}",
        app.stderr_tail()
    );
}

/// 복원된 뒤 처음 깨어나는 PTY가 창 스레드를 기다리지 않고 두 입력을 순서대로 받는지 본다. 판정은
/// `exercise_native_stall`과 같다. 지연이 끝났다는 로그 줄이 아직 없는지로 가르고, 확인을 마친 시험이 지연을 푼다.
#[cfg(unix)]
#[test]
fn lazy_restored_pty_accepts_its_first_and_second_writes_in_order_during_a_stall() {
    use super::common::SharedHome;
    let home = SharedHome::new();
    let config = home.tasty_home().join_local("config.toml");
    let settings = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        settings.replace("restore_layout = false", "restore_layout = true"),
    )
    .unwrap();
    let (mut process, stderr, port) = start_restoring_gui(&home);
    let mut old = connect(port);
    let mut call = |method: &str, params: Value| {
        exchange(
            &mut old,
            &json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
        )
    };
    let pane = call("pane.list", json!({}))[0]["id"].as_u64().unwrap();
    call("tab.create", json!({"pane_id":pane,"type":"terminal"}));
    call("workspace.create", json!({"name":"secondary"}));
    writeln!(
        old.get_mut(),
        "{}",
        json!({"jsonrpc":"2.0","id":5,"method":"system.shutdown","params":{}})
    )
    .unwrap();
    let stop = Instant::now() + Duration::from_secs(15);
    assert!(
        tasty_utils::test_wait::holds_by_every(stop, Duration::from_millis(20), |_| {
            process.child().try_wait().unwrap().is_some()
        }),
        "the first instance did not exit after its shutdown request: {}",
        stderr.tail()
    );
    drop(process);
    let (_process, stderr, port) = start_restoring_gui(&home);
    let mut first = connect(port);
    let mut second = connect(port);
    let surfaces = exchange(
        &mut first,
        &json!({"jsonrpc":"2.0","id":6,"method":"surface.list","params":{}}),
    );
    let hidden = surfaces
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["type"] == "Pending" && s["kind"] == "terminal")
        .unwrap_or_else(|| panic!("restored surfaces: {surfaces}"));
    let sid = hidden["id"].as_u64().unwrap();
    let log = super::host_log(&home.tasty_home());
    let logged =
        |needle: &str| std::fs::read_to_string(&log).is_ok_and(|lines| lines.contains(needle));
    let ended = "debug stall ended before present";
    let stalled = || !logged(ended);
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join_local("resume");
    // The test ends the stall itself. The stall lasts this long only when the test fails.
    let hold = Duration::from_secs(30);
    let deadline = Instant::now() + hold;
    exchange(
        &mut first,
        &json!({"jsonrpc":"2.0","id":7,"method":"debug.gpu.stall","params":{"site":"present", "ms":hold.as_millis() as u64, "release_path":release}}),
    );
    let resume = ReleaseOnDrop(&release);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
            logged("debug stall injected before present")
        }),
        "the window thread never entered the stall: {}",
        stderr.tail()
    );
    let send = |id: u32, command: &str| json!({"jsonrpc":"2.0","id":id,"method":"surface.send","params":{"surface_id":sid,"text":command}});
    writeln!(
        first.get_mut(),
        "{}",
        send(8, "printf '%s%s\\n' RESTORED_ FIRST\n")
    )
    .unwrap();
    // The activation is durable before the second socket sends any input.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
            let list = exchange(
                &mut second,
                &json!({"jsonrpc":"2.0","id":9,"method":"surface.list","params":{}}),
            );
            list.as_array()
                .unwrap()
                .iter()
                .any(|s| s["id"] == sid && s["pty_ready"] == true)
        }),
        "the first write did not start the restored PTY: {}",
        stderr.tail()
    );
    exchange(
        &mut second,
        &send(10, "printf '%s%s\\n' RESTORED_ SECOND\n"),
    );
    let mut reply = String::new();
    first.read_line(&mut reply).unwrap();
    assert!(
        serde_json::from_str::<Value>(&reply)
            .unwrap()
            .get("result")
            .is_some(),
        "{reply}"
    );
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
            let result = exchange(
                &mut second,
                &json!({"jsonrpc":"2.0","id":11,"method":"surface.screen_text","params":{"surface_id":sid}}),
            );
            let text = result["text"].as_str().unwrap_or("");
            text.find("RESTORED_FIRST")
                .zip(text.find("RESTORED_SECOND"))
                .is_some_and(|(a, b)| a < b)
        }),
        "the screen did not show both writes in order: {}",
        stderr.tail()
    );
    assert!(
        stalled(),
        "the restored PTY waited for presentation: {}",
        stderr.tail()
    );
    drop(resume);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + super::common::RESPONSE_WAIT,
            Duration::from_millis(5),
            |_| logged(ended)
        ),
        "the stall did not end after its release: {}",
        stderr.tail()
    );
    // The stall must have ended by the release file, not by its time limit.
    let lines = std::fs::read_to_string(&log).unwrap();
    let end = lines.lines().find(|line| line.contains(ended));
    assert!(
        end.is_some_and(|line| line.contains("released=true")),
        "the stall was not ended by the test: {end:?}\n{}",
        stderr.tail()
    );
}

#[cfg(unix)]
fn start_restoring_gui(
    home: &super::common::SharedHome,
) -> (
    super::common::spawn_diag::ChildReaper,
    super::common::spawn_diag::StderrCapture,
    u16,
) {
    use super::common::spawn_diag::{ChildReaper, STDERR_TAIL_LINES, StderrCapture, spawn_child};
    let mut cmd = home.host_command();
    cmd.env("TASTY_LOG", "warn,tasty::stall=warn");
    let mut process = ChildReaper::new(spawn_child(cmd).unwrap());
    let stderr = StderrCapture::start(process.child().stderr.take(), STDERR_TAIL_LINES);
    let mut port = None;
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(20),
            Duration::from_millis(50),
            |_| {
                if let Some(p) = home.published_port()
                    && let Ok(response) = super::common::exchange(
                        p,
                        "window.list",
                        &json!({}),
                        Duration::from_secs(2),
                    )
                    && response["result"].as_array().is_some_and(|v| !v.is_empty())
                {
                    port = Some(p);
                    return true;
                }
                false
            }
        ),
        "restored GUI did not attach: {}",
        stderr.tail()
    );
    (process, stderr, port.unwrap())
}
