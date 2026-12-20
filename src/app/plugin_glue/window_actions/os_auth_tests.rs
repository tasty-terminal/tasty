//! 플러그인 창에서 누른 작업과 IPC 요청이 OS 인증을 몇 번 요청하는지 잰다. OS는 요청을 세는 대역으로 바꾼다.
//! Plugins 창은 GPU가 있어야 만들어지므로 창이 소유하는 상태([`PluginsUiState`])를 시험이 들고, 창이 부르는 처리
//! 함수부터 부른다. 창이 사라지면 이 상태도 함께 버려진다.
//! `App`을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`와 대역이 프로세스에 하나뿐이라 새 프로세스에서
//! 혼자 돈다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tasty_host_plugin::install_approval::{
    AuthResult,
    Operation::{self, Install, Remove, Update},
    record::{Problem, Status, check},
};
use tasty_utils::local_path::LocalPathExt as _;

use crate::app::App;
use crate::app::plugin_glue::file_install::ReviewedSource;
use crate::app::plugin_glue::install_trust::InstallChoice;
use crate::app::plugin_glue::{lifecycle::manifest_digest, os_approval::test_os};
use crate::app::plugin_settings_conform::test_support::{current_home, gui};
use crate::plugins_ui::PluginsUiState;
use crate::view::{ModalKind, ViewAction, ViewBase, ViewCtx, ui::View};

const IDS: [&str; 4] = [
    "org.example.one",
    "org.example.two",
    "org.example.three",
    "org.example.four",
];
/// 번들 업데이트가 쓰는 내장 플러그인.
const BUILTIN: &str = "com.tasty.html";

fn write_package(dir: &Path, id: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join_local("tasty-plugin.toml"),
        format!(
            "manifest_version=1\nid=\"{id}\"\nname=\"{id}\"\nversion=\"1.0.0\"\napi_version=\"1\"\n\
             [entry]\ntype=\"process\"\ncommand=\"unused\"\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join_local("unused"), "payload").unwrap();
}

struct Fixture {
    app: App,
    home: PathBuf,
    /// 다음 OS 인증의 답.
    answer: Arc<Mutex<AuthResult>>,
}

impl Fixture {
    /// 승인 기록이 없는 플러그인 넷을 설치 폴더에 둔다. 시험 묶음은 실행할 수 없으므로 모두 꺼 둔다.
    fn new(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> Self {
        let home = current_home();
        std::fs::write(
            home.join_local("plugins.toml"),
            format!("[disabled]\nids = {:?}\n", [&IDS[..], &[BUILTIN]].concat()),
        )
        .unwrap();
        let mut app = gui::app(event_loop, &home);
        let mut manager = gui::manager(&app);
        for id in IDS {
            let dir = home.join_local("plugins").join_local(id);
            write_package(&dir, id);
            manager
                .rejected
                .push(tasty_host_plugin::discovery::RejectedPlugin {
                    id: id.into(),
                    name: id.into(),
                    version: "1.0.0".into(),
                    authors: Vec::new(),
                    description: String::new(),
                    homepage: String::new(),
                    builtin: false,
                    reason: tasty_host_plugin::discovery::RejectionReason::ApprovalRequired(
                        Problem::Missing,
                    ),
                    fingerprint: None,
                    cause: None,
                    unverified: None,
                    manifest_sha256: manifest_digest(&dir).unwrap(),
                    dir,
                });
        }
        app.plugin_manager = Some(manager);
        let answer = Arc::new(Mutex::new(AuthResult::Approved));
        let next = answer.clone();
        test_os::install(move |_| next.lock().unwrap().clone());
        Self { app, home, answer }
    }
    fn answer(&self, result: AuthResult) {
        *self.answer.lock().unwrap() = result;
    }
    fn dir(&self, id: &str) -> PathBuf {
        self.home.join_local("plugins").join_local(id)
    }
    fn approve_current(&mut self, id: &str, window: &PluginsUiState) {
        let digest = manifest_digest(&self.dir(id)).unwrap();
        self.app
            .handle_register_unverified(id, digest, window.os_auth.grant());
    }
    /// 활성 모달을 닫고 인증하지 않은 Plugins 창을 활성 모달로 연다.
    fn open_window(&mut self) {
        self.app.close_active_modal();
        assert!(self.app.view.views.is_empty());
        self.app.open_modal(
            Box::new(PluginsWindow(PluginsUiState::default())),
            winit::window::WindowId::from(u64::MAX / 2),
            ModalKind::Plugins,
        );
    }
    /// 활성 모달로 열린 Plugins 창이 소유한 상태.
    fn window(&self) -> &PluginsUiState {
        let id = self.app.view.active_modal_id().expect("an open window");
        self.app.view.views[&id]
            .as_any()
            .downcast_ref()
            .expect("the plugins window")
    }
    /// 활성 모달로 열린 Plugins 창에서 현재 파일 승인을 누른다.
    fn approve_in_window(&mut self, id: &str) {
        let digest = manifest_digest(&self.dir(id)).unwrap();
        let grant = self.window().os_auth.grant();
        self.app.handle_register_unverified(id, digest, grant);
    }
    /// 대기열을 모두 끝내고 그동안 OS에 요청한 작업을 돌려준다.
    fn asked(&mut self) -> Vec<Operation> {
        gui::tick_until(
            &mut self.app,
            "플러그인 파일 작업이 끝나지 않았다",
            |app| app.plugin_files_pending() == 0,
        );
        test_os::take_asked()
    }
    fn approved(&self, id: &str) -> bool {
        matches!(check(&self.home, &self.dir(id), id), Status::Approved)
    }
    fn ipc(&mut self, method: &str, params: serde_json::Value) {
        let (tx, _rx) = std::sync::mpsc::sync_channel(4);
        let request = serde_json::from_value(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": method, "params": params,
        }))
        .unwrap();
        self.app.ipc_step_app_methods(
            &crate::ipc::server::IpcCommand::new(request, tx),
            &crate::ipc::caller::CallerContext::local(),
        );
    }
    fn source(&self, id: &str) -> PathBuf {
        let dir = self.home.join_local("sources").join_local(id);
        write_package(&dir, id);
        dir
    }
}

fn alone(test: &str, body: impl FnOnce(Fixture)) {
    alone_with_events(test, |fixture, _| body(fixture));
}

fn alone_with_events(
    test: &str,
    body: impl FnOnce(Fixture, &mut winit::event_loop::EventLoop<crate::AppEvent>),
) {
    if crate::test_support::rerun_alone(module_path!(), test) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let fixture = Fixture::new(&event_loop);
    body(fixture, &mut event_loop);
}

/// Given 승인 기록이 없는 플러그인들, When 한 창에서 현재 파일 승인·제거·추가·재설치를 차례로 누름, Then OS에는 처음 한
/// 번만 묻고 작업은 모두 끝난다. 창을 새로 열면 다시 묻는다.
#[test]
fn one_window_asks_once_for_all_four_actions() {
    alone("one_window_asks_once_for_all_four_actions", |mut f| {
        let window = PluginsUiState::default();
        f.approve_current(IDS[0], &window);
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[0]));
        f.approve_current(IDS[1], &window);
        assert_eq!(f.asked(), []);
        assert!(f.approved(IDS[1]));

        f.app
            .handle_uninstall(IDS[0].into(), window.os_auth.grant());
        assert_eq!(f.asked(), []);
        assert!(!f.dir(IDS[0]).exists());

        let source = f.source("org.example.added");
        f.app.handle_install(
            source.to_str().unwrap(),
            InstallChoice::AllowUnverified,
            manifest_digest(&source).unwrap(),
            window.os_auth.grant(),
        );
        assert_eq!(f.asked(), []);
        assert!(f.approved("org.example.added"));

        let source = f.source(IDS[2]);
        std::fs::write(source.join_local("unused"), "restored").unwrap();
        let previous = manifest_digest(&f.dir(IDS[2])).unwrap();
        f.app
            .enqueue_reinstall(
                ReviewedSource {
                    manifest_sha256: manifest_digest(&source).unwrap(),
                    source,
                    choice: InstallChoice::AllowUnverified,
                },
                IDS[2].into(),
                previous,
                window.os_auth.grant(),
                |_, result| assert!(result.is_ok(), "{result:?}"),
            )
            .unwrap();
        assert_eq!(f.asked(), []);
        assert!(f.approved(IDS[2]));
        assert_eq!(
            std::fs::read(f.dir(IDS[2]).join_local("unused")).unwrap(),
            b"restored"
        );

        drop(window);
        f.approve_current(IDS[3], &PluginsUiState::default());
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[3]));
    });
}

/// Given OS 인증이 취소·실패·불가로 끝난 창, When 다시 누름, Then 매번 다시 묻고 그때까지 아무것도 바꾸지 않는다.
#[test]
fn a_window_without_a_success_asks_every_time() {
    alone("a_window_without_a_success_asks_every_time", |mut f| {
        let window = PluginsUiState::default();
        for result in [
            AuthResult::Cancelled,
            AuthResult::Failed("os".into()),
            AuthResult::Unavailable("os".into()),
        ] {
            f.answer(result);
            f.approve_current(IDS[0], &window);
            assert_eq!(f.asked(), [Install]);
            assert!(!f.approved(IDS[0]));
        }
        f.app
            .handle_uninstall(IDS[0].into(), window.os_auth.grant());
        assert_eq!(f.asked(), [Remove]);
        assert!(f.dir(IDS[0]).exists());
        f.answer(AuthResult::Approved);
        f.approve_current(IDS[0], &window);
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[0]));
    });
}

/// Given 인증한 창과 대기열에 든 두 작업, When 작업이 돌기 전에 창이 사라짐, Then 두 작업이 각각 다시 묻는다. 늦게 받은
/// 승인은 새 창으로 이어지지 않는다.
#[test]
fn queued_work_does_not_outlive_its_window_approval() {
    alone(
        "queued_work_does_not_outlive_its_window_approval",
        |mut f| {
            let window = PluginsUiState::default();
            f.approve_current(IDS[0], &window);
            assert_eq!(f.asked(), [Install]);
            f.approve_current(IDS[1], &window);
            f.approve_current(IDS[2], &window);
            drop(window);
            let reopened = PluginsUiState::default();
            assert_eq!(f.asked(), [Install, Install]);
            assert!(f.approved(IDS[1]) && f.approved(IDS[2]));
            assert!(!reopened.os_auth.approved());
            f.approve_current(IDS[3], &reopened);
            assert_eq!(f.asked(), [Install]);
        },
    );
}

/// Given Plugins 창이 활성 모달로 열려 있음, When IPC로 설치·제거를 요청함, Then 그 창이 인증했어도 매번 묻고, 인증하지
/// 않았으면 IPC 승인이 끝나도 그 창에 인증이 생기지 않는다.
#[test]
fn ipc_requests_neither_use_nor_grant_a_window_approval() {
    alone(
        "ipc_requests_neither_use_nor_grant_a_window_approval",
        |mut f| {
            let install = |f: &mut Fixture, id: &str| {
                let source = f.source(id);
                let params = serde_json::json!({"path": source, "allow_unverified": true});
                f.ipc("plugin.install", params);
                assert_eq!(f.asked(), [Install]);
                assert!(f.approved(id));
            };
            let remove = |f: &mut Fixture, id: &str| {
                f.ipc("plugin.remove", serde_json::json!({"id": id}));
                assert_eq!(f.asked(), [Remove]);
                assert!(!f.dir(id).exists());
            };

            f.open_window();
            f.approve_in_window(IDS[0]);
            assert_eq!(f.asked(), [Install]);
            assert!(f.window().os_auth.approved());
            install(&mut f, "org.example.ipc");
            remove(&mut f, "org.example.ipc");
            remove(&mut f, IDS[0]);
            f.approve_in_window(IDS[1]);
            assert_eq!(f.asked(), []);

            f.open_window();
            install(&mut f, "org.example.ipc");
            assert!(!f.window().os_auth.approved(), "an IPC install stayed");
            remove(&mut f, "org.example.ipc");
            assert!(!f.window().os_auth.approved(), "an IPC removal stayed");
            f.approve_in_window(IDS[2]);
            assert_eq!(f.asked(), [Install]);
        },
    );
}

/// GPU 없이 창 목록에 넣는 Plugins 창. 실제 창처럼 [`PluginsUiState`]를 소유한다.
struct PluginsWindow(PluginsUiState);

impl crate::view::ui::sealed::Sealed for PluginsWindow {}

impl View for PluginsWindow {
    fn base(&self) -> &ViewBase {
        unreachable!("this window has no native window")
    }
    fn base_mut(&mut self) -> &mut ViewBase {
        unreachable!("this window has no native window")
    }
    fn handle_event(
        &mut self,
        _event: winit::event::WindowEvent,
        _ctx: &mut ViewCtx<'_>,
    ) -> ViewAction {
        unreachable!("this window receives no window event")
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        &self.0
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        &mut self.0
    }
}

/// Given 인증한 Plugins 창이 모달로 열려 있고 두 작업이 대기 중, When macOS 최소화가 쓰는 경로로 창을 모두 없앰, Then
/// 모달 창도 버려져 두 작업이 각각 다시 묻는다.
#[test]
fn parking_every_window_drops_the_plugin_window_approval() {
    alone(
        "parking_every_window_drops_the_plugin_window_approval",
        |mut f| {
            f.open_window();
            f.approve_in_window(IDS[0]);
            assert_eq!(f.asked(), [Install]);
            f.approve_in_window(IDS[1]);
            assert_eq!(f.asked(), []);
            f.approve_in_window(IDS[2]);
            f.approve_in_window(IDS[3]);
            f.app.park_all_windows();
            assert!(f.app.view.views.is_empty() && !f.app.view.is_modal_active());
            assert_eq!(f.asked(), [Install, Install]);
            assert!(f.approved(IDS[2]) && f.approved(IDS[3]));
        },
    );
}

/// 번들 검토 요청만 기록하고 선택한 응답을 보낸다.
#[derive(Default)]
struct ReviewPrompt {
    accept: bool,
    bodies: Vec<String>,
}

impl winit::application::ApplicationHandler<crate::AppEvent> for ReviewPrompt {
    fn resumed(&mut self, _: &winit::event_loop::ActiveEventLoop) {}
    fn window_event(
        &mut self,
        _: &winit::event_loop::ActiveEventLoop,
        _: winit::window::WindowId,
        _: winit::event::WindowEvent,
    ) {
    }
    fn user_event(&mut self, _: &winit::event_loop::ActiveEventLoop, event: crate::AppEvent) {
        if let crate::AppEvent::ReviewPluginUpgrade { body, reply, .. } = event {
            self.bodies.push(body);
            if self.accept {
                reply.send(()).expect("the update waits for the review");
            }
        }
    }
}

/// Given Plugins 창이 활성 모달로 열려 있음, When IPC로 번들 업데이트를 요청함, Then 그 창이 인증했어도 매번 묻고, 인증하지
/// 않았으면 IPC 승인이 끝나도 그 창에 인증이 생기지 않는다.
#[test]
fn ipc_bundle_updates_neither_use_nor_grant_a_window_approval() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    alone_with_events(
        "ipc_bundle_updates_neither_use_nor_grant_a_window_approval",
        |mut f, event_loop| {
            let bundle = f.home.join_local("bundle");
            write_package(&bundle.join_local(BUILTIN), BUILTIN);
            let _bundle =
                tasty_test_support::EnvVarGuard::set("TASTY_BUILTIN_PLUGINS_DIR", &bundle);
            let mut prompt = ReviewPrompt {
                accept: true,
                ..Default::default()
            };
            let mut update = |f: &mut Fixture| {
                f.ipc(
                    "plugin.upgrade_builtins",
                    serde_json::json!({"force": true}),
                );
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                assert!(
                    tasty_utils::test_wait::holds_by(deadline, || {
                        event_loop.pump_app_events(Some(std::time::Duration::ZERO), &mut prompt);
                        gui::tick(&mut f.app);
                        f.app.plugin_files_pending() == 0
                    }),
                    "the bundle update did not finish"
                );
                assert_eq!(f.asked(), [Update]);
                assert!(f.approved(BUILTIN));
            };

            f.open_window();
            f.approve_in_window(IDS[0]);
            assert_eq!(f.asked(), [Install]);
            assert!(f.window().os_auth.approved());
            update(&mut f);
            update(&mut f);
            f.approve_in_window(IDS[1]);
            assert_eq!(f.asked(), []);

            f.open_window();
            update(&mut f);
            assert!(!f.window().os_auth.approved(), "an IPC update stayed");
            f.approve_in_window(IDS[2]);
            assert_eq!(f.asked(), [Install]);
        },
    );
}

/// Given 플러그인 관리자가 없는 앱에 열린 Plugins 창, When 헤더의 X를 누름, Then 창이 닫힌다. 다른 동작은 창을 그대로 둔다.
#[test]
fn the_header_close_works_without_a_plugin_manager() {
    use crate::plugins_ui::PluginsAction;
    alone(
        "the_header_close_works_without_a_plugin_manager",
        |mut f| {
            f.open_window();
            f.app.plugin_manager = None;
            let id = f.app.view.active_modal_id().expect("an open window");
            let press = |f: &mut Fixture, action: PluginsAction| {
                let grant = f.window().os_auth.grant();
                f.app.run_plugins_window_actions(id, vec![action], grant);
            };
            press(
                &mut f,
                PluginsAction::Uninstall {
                    id: IDS[0].to_owned(),
                },
            );
            assert!(f.app.view.is_modal_active());
            press(&mut f, PluginsAction::Close);
            assert!(!f.app.view.is_modal_active());
            assert!(f.app.view.views.is_empty());
        },
    );
}

/// Given one new bundled plugin, When the user defers, then approves, then
/// checks again, Then no file changes before approval and no third prompt appears.
#[test]
fn startup_bundle_review_is_optional_and_silent_when_current() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    alone_with_events(
        "startup_bundle_review_is_optional_and_silent_when_current",
        |mut f, event_loop| {
            let bundle = f.home.join_local("bundle");
            let source = bundle.join_local(BUILTIN);
            write_package(&source, BUILTIN);
            let _bundle =
                tasty_test_support::EnvVarGuard::set("TASTY_BUILTIN_PLUGINS_DIR", &bundle);
            let mut check = |f: &mut Fixture, accept| {
                let mut prompt = ReviewPrompt {
                    accept,
                    ..Default::default()
                };
                f.app.check_startup_plugin_updates();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                assert!(tasty_utils::test_wait::holds_by(deadline, || {
                    event_loop.pump_app_events(Some(std::time::Duration::ZERO), &mut prompt);
                    gui::tick(&mut f.app);
                    f.app.plugin_files_pending() == 0
                }));
                prompt.bodies
            };
            let deferred = check(&mut f, false);
            assert_eq!(deferred.len(), 1);
            assert!(deferred[0].contains(BUILTIN));
            assert!(f.asked().is_empty());
            assert!(!f.dir(BUILTIN).exists());

            assert_eq!(check(&mut f, true), deferred);
            assert_eq!(f.asked(), [Update]);
            assert!(f.approved(BUILTIN));
            assert!(check(&mut f, true).is_empty());
            assert!(f.asked().is_empty());

            let manifest = source.join_local("tasty-plugin.toml");
            let next = std::fs::read_to_string(&manifest)
                .unwrap()
                .replace("1.0.0", "1.1.0");
            std::fs::write(&manifest, next).unwrap();
            let upgrade = check(&mut f, false);
            assert_eq!(upgrade.len(), 1);
            assert!(upgrade[0].contains("1.0.0 → 1.1.0"));
            assert!(f.asked().is_empty());
            assert!(f.approved(BUILTIN));
        },
    );
}
