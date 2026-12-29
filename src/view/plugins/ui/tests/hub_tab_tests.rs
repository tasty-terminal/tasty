//! Tasty Hub 탭과 Installed 탭의 업데이트를 창 전체로 그려 확인한다.

use std::sync::Arc;

use super::super::tests::{draw_window, plugin, run_window};
use super::super::text_probe::visible_text_rects;
use super::super::*;
use crate::app::plugins::plugin_glue::hub_fetch::tests::FakeHub;
use crate::view::hub_plugins::HubPlugins;

const ONE: &str = "com.tasty.image";
const TWO: &str = "com.tasty.markdown";
const NEW: &str = "com.tasty.claude";
const WINDOW: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(720.0, 480.0),
};

struct Window {
    ctx: egui::Context,
    snapshot: PluginsSnapshot,
    state: PluginsUiState,
    actions: Vec<PluginsAction>,
}

impl Window {
    fn new(hub: FakeHub, tab: PluginsTab) -> Self {
        crate::i18n::init("en");
        Self {
            ctx: tasty_egui_theme::new_context(),
            snapshot: PluginsSnapshot {
                plugins: vec![plugin(ONE), plugin(TWO)],
                ..Default::default()
            },
            state: PluginsUiState {
                active_tab: tab,
                hub: HubPlugins::with_hub(Arc::new(hub)),
                ..Default::default()
            },
            actions: Vec::new(),
        }
    }
    fn texts(&mut self) -> Vec<(String, egui::Rect)> {
        let mut shown = Vec::new();
        for _ in 0..3 {
            let out = draw_window(
                &self.ctx,
                &self.snapshot,
                &mut self.state,
                &mut self.actions,
            );
            shown = visible_text_rects(&out, WINDOW);
        }
        shown
    }
    fn shows(&mut self, text: &str) -> bool {
        self.texts().iter().any(|(shown, _)| shown.contains(text))
    }
    /// 글자가 `text`인 자리를 누른다.
    fn press(&mut self, text: &str) {
        let texts = self.texts();
        let at = texts
            .iter()
            .find(|(shown, _)| shown == text)
            .unwrap_or_else(|| panic!("{text:?} is not on screen: {texts:?}"))
            .1
            .center();
        self.press_at(at);
    }
    fn press_at(&mut self, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            self.run(vec![event]);
        }
    }
    fn run(&mut self, events: Vec<egui::Event>) -> bool {
        run_window(
            &self.ctx,
            &self.snapshot,
            &mut self.state,
            &mut self.actions,
            events,
        )
    }
    /// `text`가 보일 때까지 작업 스레드의 결과를 거두며 그린다.
    fn wait_for(&mut self, text: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !self.shows(text) {
            assert!(
                std::time::Instant::now() < deadline,
                "{text:?} never came: {:?}",
                self.texts()
            );
            tasty_utils::time::sleep(std::time::Duration::from_millis(5));
        }
    }
}

fn hub(home: &std::path::Path) -> FakeHub {
    FakeHub::new(home, &[(ONE, "2.0.0"), (NEW, "1.0.0")])
}

fn escape() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 찾기를 누르기 전에는 hub를 읽지 않는다. 설치된 것에는 업데이트를, 없는 것에는 설치를 준다.
#[test]
fn the_tab_loads_only_after_the_button_and_installs_a_row() {
    let home = tempfile::tempdir().unwrap();
    let mut w = Window::new(hub(home.path()), PluginsTab::Hub);
    assert!(w.shows(t("hub.plugins.intro")));
    w.press(t("hub.plugins.find"));
    w.wait_for(&format!("Name {NEW}"));
    assert!(w.shows(t("hub.plugins.update_available")));
    w.press(t("hub.plugins.install"));
    w.wait_for(t("plugin_auth.waiting_note"));
    let [PluginsAction::HubInstall(install)] = &w.actions[..] else {
        panic!("{:?}", w.actions);
    };
    assert_eq!(install.package.id(), NEW);
}

/// 다음 쪽부터 끝까지 비었으면 한 번 누른 뒤 다음 버튼이 꺼져 더 읽지 않는다.
#[test]
fn the_next_button_reads_the_empty_rest_only_once() {
    use std::sync::atomic::Ordering::SeqCst;
    let home = tempfile::tempdir().unwrap();
    let hub = FakeHub::new(
        home.path(),
        &[(ONE, "1.0.0"), (TWO, "1.0.0"), ("x", "1.0.0")],
    )
    .paged(1)
    .uncertified(TWO)
    .uncertified("x");
    let reads = hub.reads();
    let mut w = Window::new(hub, PluginsTab::Hub);
    w.press(t("hub.plugins.find"));
    w.wait_for(&format!("Name {ONE}"));
    assert_eq!(reads.load(SeqCst), 1);
    // 다음 버튼은 쪽 번호 바로 오른쪽이다.
    for _ in 0..2 {
        let texts = w.texts();
        let (_, count) = texts.iter().find(|(text, _)| text == "1 / 3").unwrap();
        w.press_at(count.right_center() + egui::vec2(16.0, 0.0));
        w.wait_for(&format!("Name {ONE}"));
        // 2쪽과 3쪽, 다시 1쪽.
        assert_eq!(reads.load(SeqCst), 4);
    }
}

/// 확인한 뒤 새 버전이 있는 행이 옛 버전과 새 버전을 보이고, 상세 바에서 업데이트한다.
#[test]
fn an_update_found_by_the_check_starts_from_the_detail_bar() {
    let home = tempfile::tempdir().unwrap();
    let mut w = Window::new(hub(home.path()), PluginsTab::List);
    w.state.selected_id = Some(ONE.into());
    w.press(t("hub.plugins.check_updates"));
    w.wait_for("v1.0.0 → 2.0.0");
    assert!(w.shows("Updates available: 1"));
    w.press(t("hub.plugins.update"));
    w.wait_for(t("plugin_auth.waiting_note"));
    assert!(
        matches!(&w.actions[..], [PluginsAction::HubUpdate(update)] if update.package.id() == ONE)
    );
}

/// 경고가 상세 바를 대신하고, Esc가 그것만 닫는다. 도는 동안의 Esc는 아무것도 닫지 않는다.
#[test]
fn escape_answers_the_version_warning_and_leaves_a_running_job() {
    let home = tempfile::tempdir().unwrap();
    let mut w = Window::new(hub(home.path()).made_for(ONE, "99.0.0"), PluginsTab::List);
    w.state.selected_id = Some(ONE.into());
    w.press(t("hub.plugins.check_updates"));
    w.wait_for("v1.0.0 → 2.0.0");
    w.press(t("hub.plugins.update"));
    w.wait_for(t("hub.plugins.version_warn_title"));
    assert!(!w.shows(t("plugins.uninstall")));
    assert!(!w.run(vec![escape()]), "the warning takes the key");
    assert!(!w.shows(t("hub.plugins.version_warn_title")));
    assert!(w.run(vec![escape()]), "nothing takes the next one");

    w.press(t("hub.plugins.update"));
    w.wait_for(t("hub.plugins.update_anyway"));
    w.press(t("hub.plugins.update_anyway"));
    assert!(w.state.hub.busy());
    assert!(!w.run(vec![escape()]));
    assert!(w.state.hub.busy());
}

/// 다른 행을 고르거나 필터가 선택한 행을 가리면 그 행에 묻던 것을 닫는다.
#[test]
fn a_question_goes_with_the_row_it_was_asked_on() {
    for hide in [
        (|state: &mut PluginsUiState| state.selected_id = Some(TWO.into())) as fn(&mut _),
        |state: &mut PluginsUiState| state.filter = "markdown".into(),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut w = Window::new(hub(home.path()).made_for(ONE, "99.0.0"), PluginsTab::List);
        w.state.selected_id = Some(ONE.into());
        w.press(t("hub.plugins.check_updates"));
        w.wait_for("v1.0.0 → 2.0.0");
        w.press(t("hub.plugins.update"));
        w.wait_for(t("hub.plugins.version_warn_title"));
        hide(&mut w.state);
        w.texts();
        assert!(!w.state.hub.takes_escape());
    }
}

/// 업데이트를 받는 동안 필터나 탭이 그 행을 가렸으면, 나중에 온 경고는 상세 바에 뜨지 않는다.
#[test]
fn a_question_that_comes_after_its_row_was_hidden_is_never_shown() {
    let hides: [fn(&mut Window); 2] = [
        |w| w.state.filter = "markdown".into(),
        |w| w.press(t("plugins.tab_add")),
    ];
    for hide in hides {
        let home = tempfile::tempdir().unwrap();
        // 자리를 가릴 때까지 받기가 끝나지 않는다.
        let gate = Arc::new(std::sync::Barrier::new(2));
        let hub = hub(home.path())
            .made_for(ONE, "99.0.0")
            .held_by(gate.clone());
        let mut w = Window::new(hub, PluginsTab::List);
        w.state.selected_id = Some(ONE.into());
        w.press(t("hub.plugins.check_updates"));
        w.wait_for("v1.0.0 → 2.0.0");
        w.press(t("hub.plugins.update"));
        assert!(w.shows(t("hub.plugins.downloading")));
        hide(&mut w);
        w.texts();
        assert!(w.state.hub.busy());
        gate.wait();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while w.state.hub.busy() {
            assert!(
                std::time::Instant::now() < deadline,
                "the download is stuck"
            );
            assert!(!w.shows(t("hub.plugins.version_warn_title")));
            tasty_utils::time::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!w.state.hub.takes_escape() && w.actions.is_empty());
        w.state.active_tab = PluginsTab::List;
        w.state.filter.clear();
        assert!(!w.shows(t("hub.plugins.version_warn_title")));
        assert!(w.shows(t("plugins.uninstall")), "the usual bar is back");
    }
}
