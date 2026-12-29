//! 플러그인 창에서 누른 작업과 IPC 요청이 OS 인증을 몇 번 요청하는지 잰다. OS는 요청을 세는 대역으로 바꾼다.
//! Plugins 창은 GPU가 있어야 만들어지므로 창이 부르는 처리 함수부터 부른다.
//! `App`을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`와 대역이 프로세스에 하나뿐이라 새 프로세스에서
//! 혼자 돈다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tasty_host_plugin::install_approval::{
    AuthResult,
    Operation::{self, Install, Remove, Update},
    record::{Problem, Status, check, load_installed},
};
use tasty_utils::local_path::LocalPathExt as _;

use crate::app::App;
use crate::app::plugins::plugin_glue::file_install::ReviewedSource;
use crate::app::plugins::plugin_glue::hub_fetch::{
    PluginHub as _,
    tests::{FakeHub, wait_until_gone},
};
use crate::app::plugins::plugin_glue::hub_install::{HubInstall, HubProgress};
use crate::app::plugins::plugin_glue::install_trust::InstallChoice;
use crate::app::plugins::plugin_glue::{lifecycle::manifest_digest, os_approval::test_os};
use crate::app::plugins::plugin_settings_conform::test_support::{current_home, gui};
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
    /// Plugins 창에서 현재 파일 승인을 누른다.
    fn approve_current(&mut self, id: &str) {
        let digest = manifest_digest(&self.dir(id)).unwrap();
        self.app.handle_register_unverified(id, digest);
    }
    /// 활성 모달을 닫고 Plugins 창을 활성 모달로 연다.
    fn open_window(&mut self) {
        self.app.close_active_modal();
        assert!(self.app.view.views.is_empty());
        self.app.open_modal(
            Box::new(PluginsWindow(PluginsUiState::default())),
            winit::window::WindowId::from(u64::MAX / 2),
            ModalKind::Plugins,
        );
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

/// Given 승인 기록이 없는 플러그인들, When 한 창에서 현재 파일 승인·제거·추가·재설치를 차례로 누름, Then 작업마다 OS에
/// 한 번씩 묻고 작업은 모두 끝난다.
#[test]
fn every_action_of_one_window_asks_the_os() {
    alone("every_action_of_one_window_asks_the_os", |mut f| {
        f.approve_current(IDS[0]);
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[0]));
        f.approve_current(IDS[1]);
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[1]));

        f.app.handle_uninstall(IDS[0].into());
        assert_eq!(f.asked(), [Remove]);
        assert!(!f.dir(IDS[0]).exists());

        let source = f.source("org.example.added");
        f.app.handle_install(
            source.to_str().unwrap(),
            InstallChoice::AllowUnverified,
            manifest_digest(&source).unwrap(),
        );
        assert_eq!(f.asked(), [Install]);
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
                |_, result| assert!(result.is_ok(), "{result:?}"),
            )
            .unwrap();
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[2]));
        assert_eq!(
            std::fs::read(f.dir(IDS[2]).join_local("unused")).unwrap(),
            b"restored"
        );
    });
}

/// Given OS 인증이 취소·실패·불가로 끝남, When 다시 누름, Then 매번 다시 묻고 그때까지 아무것도 바꾸지 않는다.
#[test]
fn an_action_without_a_success_changes_nothing() {
    alone("an_action_without_a_success_changes_nothing", |mut f| {
        for result in [
            AuthResult::Cancelled,
            AuthResult::Failed("os".into()),
            AuthResult::Unavailable("os".into()),
        ] {
            f.answer(result);
            f.approve_current(IDS[0]);
            assert_eq!(f.asked(), [Install]);
            assert!(!f.approved(IDS[0]));
        }
        f.app.handle_uninstall(IDS[0].into());
        assert_eq!(f.asked(), [Remove]);
        assert!(f.dir(IDS[0]).exists());
        f.answer(AuthResult::Approved);
        f.approve_current(IDS[0]);
        assert_eq!(f.asked(), [Install]);
        assert!(f.approved(IDS[0]));
    });
}

/// Given 대기열에 든 두 작업, When 차례로 돎, Then 앞 작업의 성공과 무관하게 각각 묻는다.
#[test]
fn queued_actions_each_ask_the_os() {
    alone("queued_actions_each_ask_the_os", |mut f| {
        f.approve_current(IDS[0]);
        f.approve_current(IDS[1]);
        assert_eq!(f.asked(), [Install, Install]);
        assert!(f.approved(IDS[0]) && f.approved(IDS[1]));
    });
}

/// Given Plugins 창이 활성 모달로 열려 있음, When 창의 작업과 IPC 설치·제거를 섞어 요청함, Then 요청마다 묻는다.
#[test]
fn ipc_requests_and_window_actions_each_ask_the_os() {
    alone(
        "ipc_requests_and_window_actions_each_ask_the_os",
        |mut f| {
            f.open_window();
            f.approve_current(IDS[0]);
            assert_eq!(f.asked(), [Install]);

            let source = f.source("org.example.ipc");
            let params = serde_json::json!({"path": source, "allow_unverified": true});
            f.ipc("plugin.install", params);
            assert_eq!(f.asked(), [Install]);
            assert!(f.approved("org.example.ipc"));
            for id in ["org.example.ipc", IDS[0]] {
                f.ipc("plugin.remove", serde_json::json!({"id": id}));
                assert_eq!(f.asked(), [Remove]);
                assert!(!f.dir(id).exists());
            }
            f.approve_current(IDS[1]);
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

/// Given Plugins 창이 모달로 열려 있고 두 작업이 대기 중, When macOS 최소화가 쓰는 경로로 창을 모두 없앰, Then
/// 모달 창이 버려져도 두 작업은 각각 묻고 끝난다.
#[test]
fn parking_every_window_keeps_queued_actions_asking() {
    alone(
        "parking_every_window_keeps_queued_actions_asking",
        |mut f| {
            f.open_window();
            f.approve_current(IDS[2]);
            f.approve_current(IDS[3]);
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

/// Given Plugins 창이 활성 모달로 열려 있음, When IPC로 번들 업데이트를 거듭 요청함, Then 요청마다 묻는다.
#[test]
fn ipc_bundle_updates_each_ask_the_os() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    alone_with_events("ipc_bundle_updates_each_ask_the_os", |mut f, event_loop| {
        let bundle = f.home.join_local("bundle");
        write_package(&bundle.join_local(BUILTIN), BUILTIN);
        let _bundle = tasty_test_support::EnvVarGuard::set("TASTY_BUILTIN_PLUGINS_DIR", &bundle);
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
        f.approve_current(IDS[0]);
        assert_eq!(f.asked(), [Install]);
        update(&mut f);
        update(&mut f);
        f.approve_current(IDS[1]);
        assert_eq!(f.asked(), [Install]);
    });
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
                f.app.run_plugins_window_actions(id, vec![action]);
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

/// Tasty Hub에서 받아 푼 `id`의 `version`. `min`이 있으면 그 Tasty 이상을 요구한다. 버전
/// 경고에는 아직 답하지 않았다.
fn from_hub(home: &Path, id: &str, version: &str, min: Option<&'static str>) -> HubInstall {
    let mut hub = FakeHub::new(home, &[(id, version)]);
    if let Some(min) = min {
        hub = hub.made_for(id, min);
    }
    let (item, id) = (format!("item-{id}"), id.to_owned());
    // 창처럼 메인 루프가 아닌 스레드에서 푼다.
    let package = std::thread::spawn(move || hub.fetch(&item, &id).unwrap());
    let package = package.join().unwrap();
    HubInstall {
        any_tasty: package.any_tasty(false),
        package: Arc::new(package),
        progress: HubProgress::new(Arc::new(|| {})),
    }
}

const HUB: &str = "org.example.hub";

/// Given Tasty Hub에서 받은 플러그인, When 설치·업데이트·제거함, Then 작업마다 OS에 한 번 묻고 답이 창에 전해지며
/// 받아 푼 폴더는 남지 않는다.
#[test]
fn every_hub_job_asks_the_os_once() {
    alone("every_hub_job_asks_the_os_once", |mut f| {
        for (version, operation) in [("1.0.0", Install), ("2.0.0", Update)] {
            let job = from_hub(&f.home, HUB, version, None);
            let (progress, unpacked) = (job.progress.clone(), job.package.dir());
            if operation == Install {
                f.app.handle_hub_install(job);
            } else {
                f.app.handle_hub_update(job);
            }
            assert_eq!(f.asked(), [operation]);
            assert!(matches!(progress.answer(), Some(AuthResult::Approved)));
            assert!(f.approved(HUB));
            assert_eq!(
                std::fs::read_to_string(f.dir(HUB).join_local("unused")).unwrap(),
                format!("payload {version}")
            );
            wait_until_gone(&unpacked);
        }
        let progress = HubProgress::new(Arc::new(|| {}));
        f.app.handle_hub_uninstall(HUB.into(), progress.clone());
        assert_eq!(f.asked(), [Remove]);
        assert!(matches!(progress.answer(), Some(AuthResult::Approved)));
        assert!(!f.dir(HUB).exists());
    });
}

/// Given 설치된 플러그인, When 새 버전의 OS 인증이 취소됨, Then 옛 파일과 승인이 그대로다. 새 설치도 남기지 않는다.
#[test]
fn a_canceled_hub_job_changes_nothing() {
    alone("a_canceled_hub_job_changes_nothing", |mut f| {
        f.app
            .handle_hub_install(from_hub(&f.home, HUB, "1.0.0", None));
        assert_eq!(f.asked(), [Install]);
        f.answer(AuthResult::Cancelled);
        let job = from_hub(&f.home, HUB, "2.0.0", None);
        let (progress, unpacked) = (job.progress.clone(), job.package.dir());
        f.app.handle_hub_update(job);
        assert_eq!(f.asked(), [Update]);
        assert!(matches!(progress.answer(), Some(AuthResult::Cancelled)));
        assert!(f.approved(HUB));
        wait_until_gone(&unpacked);
        assert_eq!(
            std::fs::read(f.dir(HUB).join_local("unused")).unwrap(),
            b"payload 1.0.0"
        );
        let other = "org.example.other";
        f.app
            .handle_hub_install(from_hub(&f.home, other, "1.0.0", None));
        assert_eq!(f.asked(), [Install]);
        assert!(!f.dir(other).exists());
    });
}

/// Given 더 높은 Tasty를 요구하는 플러그인, When 경고를 거치지 않고 설치함, Then OS에 묻지 않고 거절한다. 경고를
/// 보고 계속하면 설치하고 다음 실행에서도 읽는다.
#[test]
fn a_plugin_for_a_newer_tasty_installs_only_after_the_warning() {
    alone(
        "a_plugin_for_a_newer_tasty_installs_only_after_the_warning",
        |mut f| {
            f.app
                .handle_hub_install(from_hub(&f.home, HUB, "1.0.0", Some("99.0.0")));
            assert!(f.asked().is_empty());
            assert!(!f.dir(HUB).exists());
            let mut job = from_hub(&f.home, HUB, "1.0.0", Some("99.0.0"));
            job.any_tasty = true;
            f.app.handle_hub_install(job);
            assert_eq!(f.asked(), [Install]);
            assert!(f.approved(HUB));
            assert!(load_installed(&f.dir(HUB)).is_ok());
        },
    );
}

/// Given 실행 중인 Tasty보다 패치만 높은 것을 요구하는 플러그인, When 경고 없이 설치하고 업데이트함, Then 거절하지 않고
/// 다음 실행에서도 읽는다.
#[test]
fn a_plugin_a_patch_ahead_installs_and_updates_without_the_warning() {
    alone(
        "a_plugin_a_patch_ahead_installs_and_updates_without_the_warning",
        |mut f| {
            let job = from_hub(&f.home, HUB, "1.0.0", Some("1.0.1"));
            f.app.handle_hub_install(job);
            assert_eq!(f.asked(), [Install]);
            assert!(f.approved(HUB));
            assert_eq!(load_installed(&f.dir(HUB)).unwrap().version, "1.0.0");
            let job = from_hub(&f.home, HUB, "2.0.0", Some("1.0.1"));
            f.app.handle_hub_update(job);
            assert_eq!(f.asked(), [Update]);
            assert!(f.approved(HUB));
            assert_eq!(load_installed(&f.dir(HUB)).unwrap().version, "2.0.0");
        },
    );
}
