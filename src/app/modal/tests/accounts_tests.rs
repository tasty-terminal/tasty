//! 계정 창을 실제 창으로 열고 페이지 인스턴스의 열기·전환·멈춤·닫기를 잰다. 플러그인은 요청만 받는 stub 이다.

use std::sync::Arc;

use tasty_model::LogicalPx;
use tasty_plugin_protocol::popup_decl::{PopupDecl, PopupScopeKind, PopupSize};
use tasty_utils::local_path::LocalPathExt as _;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::app::App;
use crate::view::accounts::ui::PageSlot;

const A: &str = "com.example.a";
const B: &str = "com.example.b";

fn package(id: &str) -> tasty_host_plugin::PluginPackage {
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n\
         [[contributes.account_pages]]\nid = \"main\"\ntitle_key = \"{id}\"\npopup_id = \"accounts\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    tasty_host_plugin::PluginPackage {
        dir: std::path::Path::new("/nonexistent").join_local(id),
        manifest,
    }
}

fn manager(ids: &[&str]) -> crate::plugin::PluginManager {
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    manager.install_packages_for_test(ids.iter().map(|id| package(id)).collect());
    manager
}

/// 실행 중인 stub 을 붙이고 페이지의 팝업을 선언한다.
fn start(
    manager: &mut crate::plugin::PluginManager,
    id: &str,
) -> tasty_host_plugin::manager::CallerStub {
    let stub = manager.attach_caller_stub_for_test(id);
    let size = PopupSize {
        width: LogicalPx(480.0),
        height: LogicalPx(320.0),
    };
    let decl = PopupDecl::new(PopupScopeKind::Window, size);
    manager
        .declare_popup(id, "accounts", decl)
        .expect("a declared popup");
    stub
}

fn with_window(body: impl FnOnce(&mut App, WindowId, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    crate::i18n::init("en");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    let mut body = Some(body);
    #[allow(deprecated)] // reason: Resumed 한 번의 ActiveEventLoop면 충분하다
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else {
            return;
        };
        let window =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        tasty_utils::loop_thread::mark();
        body(&mut app, window, active);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

fn open_instance(app: &mut App) -> Option<u64> {
    let view = app.accounts_view_mut().expect("the accounts window");
    view.state().page().map(|page| page.instance())
}

fn selected_plugin(app: &mut App) -> Option<String> {
    let view = app.accounts_view_mut().expect("the accounts window");
    view.state()
        .selected_row()
        .map(|row| row.key.plugin.clone())
}

fn is_stopped(app: &mut App) -> bool {
    let view = app.accounts_view_mut().expect("the accounts window");
    matches!(view.state().slot, PageSlot::Stopped)
}

fn pick(app: &mut App, index: usize) {
    let view = app.accounts_view_mut().expect("the accounts window");
    view.pick_for_test(index);
    app.sync_accounts_window();
}

fn methods(stub: &tasty_host_plugin::manager::CallerStub) -> Vec<String> {
    let popup =
        |(method, _): (String, serde_json::Value)| method.starts_with("popup.").then_some(method);
    stub.drain_requests()
        .into_iter()
        .filter_map(popup)
        .collect()
}

/// 고르면 옛 페이지를 닫고 새 페이지를 열며, 창을 닫으면 페이지도 닫고 다음에 그 페이지를 다시 고른다.
#[test]
fn pages_open_and_close_with_the_selection_and_the_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "pages_open_and_close_with_the_selection_and_the_window",
    ) {
        return;
    }
    with_window(|app, _, active| {
        let mut plugins = manager(&[A, B]);
        let a = start(&mut plugins, A);
        let b = start(&mut plugins, B);
        app.plugin_manager = Some(plugins);
        app.open_accounts_modal(active);
        assert_eq!(
            app.view.active_modal().map(|modal| modal.kind),
            Some(crate::view::ModalKind::Accounts)
        );
        app.sync_accounts_window();
        let first = open_instance(app).expect("the first page");
        assert_eq!(methods(&a), ["popup.open"]);

        let windows = app.view.views.len();
        app.open_accounts_modal(active);
        assert_eq!(app.view.views.len(), windows, "one accounts window");
        app.sync_accounts_window();
        assert_eq!(open_instance(app), Some(first), "the page stays open");

        pick(app, 1);
        assert_ne!(open_instance(app), Some(first));
        assert_eq!(methods(&a), ["popup.closed"]);
        assert_eq!(methods(&b), ["popup.open"]);

        app.close_active_modal();
        assert!(app.view.active_modal_id().is_none());
        assert_eq!(methods(&b), ["popup.closed"]);

        app.open_accounts_modal(active);
        app.sync_accounts_window();
        assert!(open_instance(app).is_some());
        assert_eq!(methods(&a), [""; 0]);
        assert_eq!(methods(&b), ["popup.open"], "the last page comes back");
    });
}

/// 목록이 빈 채로 창을 닫아도 비기 전에 마지막으로 본 페이지를 다시 고른다.
#[test]
fn the_last_page_survives_a_list_that_emptied() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_last_page_survives_a_list_that_emptied",
    ) {
        return;
    }
    with_window(|app, _, active| {
        let mut plugins = manager(&[A, B]);
        let _a = start(&mut plugins, A);
        let _b = start(&mut plugins, B);
        app.plugin_manager = Some(plugins);
        app.open_accounts_modal(active);
        app.sync_accounts_window();
        pick(app, 1);
        assert_eq!(selected_plugin(app).as_deref(), Some(B));

        for id in [A, B] {
            let manager = app.plugin_manager.as_mut().expect("a manager");
            assert!(manager.config.disable(id));
            app.sync_accounts_window();
        }
        assert_eq!(selected_plugin(app), None, "the list is empty");
        app.close_active_modal();

        let manager = app.plugin_manager.as_mut().expect("a manager");
        for id in [A, B] {
            assert!(manager.config.enable(id));
        }
        app.open_accounts_modal(active);
        assert_eq!(selected_plugin(app).as_deref(), Some(B));
    });
}

/// 플러그인이 페이지를 닫으면 멈춘 상태로 남고, 다시 시도할 때만 다시 연다. 실행 중이 아닌 플러그인도 멈춘 상태다.
#[test]
fn a_page_its_plugin_closed_waits_for_a_retry() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_page_its_plugin_closed_waits_for_a_retry",
    ) {
        return;
    }
    with_window(|app, _, active| {
        let mut plugins = manager(&[A, B]);
        let a = start(&mut plugins, A);
        app.plugin_manager = Some(plugins);
        app.open_accounts_modal(active);
        app.sync_accounts_window();
        let first = open_instance(app).expect("the first page");
        app.enqueue_plugin_popup_close(
            first,
            tasty_plugin_protocol::PopupCloseReason::PluginRequest,
        );
        app.dispatch_plugin_popup_events();
        for _ in 0..3 {
            app.sync_accounts_window();
        }
        assert!(is_stopped(app));
        assert_eq!(methods(&a), ["popup.open", "popup.closed"]);

        let view = app.accounts_view_mut().expect("the accounts window");
        view.state_mut().slot = PageSlot::Unopened;
        app.sync_accounts_window();
        assert!(open_instance(app).is_some());

        pick(app, 1);
        assert!(is_stopped(app), "B is not running");
    });
}

/// 계정 페이지로 연 팝업은 메인 창에 장착하지 않고, 메인 창에 떠 있던 같은 팝업은 닫고 페이지로 새로 연다.
#[test]
fn the_same_popup_is_never_in_both_windows() {
    if crate::test_support::rerun_alone(module_path!(), "the_same_popup_is_never_in_both_windows") {
        return;
    }
    with_window(|app, main, active| {
        let mut plugins = manager(&[A]);
        let _a = start(&mut plugins, A);
        let shown = plugins
            .open_popup_instance(A, "accounts", serde_json::Value::Null)
            .expect("the popup");
        app.plugin_manager = Some(plugins);
        app.open_accounts_modal(active);
        app.sync_accounts_window();
        let page = open_instance(app).expect("the page");
        assert_ne!(page, shown);

        let manager = app.plugin_manager.as_mut().expect("a manager");
        assert!(manager.popup_instance(shown).is_none());
        let again = manager.open_popup_instance(A, "accounts", serde_json::Value::Null);
        assert_eq!(again, Some(page));
        let view = app.view.views.get_mut(&main).expect("the main window");
        let state = &mut view.as_main_mut().expect("a MainView").state;
        crate::plugin_bridge::popup_scope::mount_opened_popup(state, manager, page, None);
        assert_eq!(state.popups.plugin_popup_ids().count(), 0);
    });
}
