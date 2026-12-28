//! Appearance › Bars·Toolbars를 설정 창 전체로 그린다: 자리(L2 순서), 초안 쓰기 규칙, 메뉴의 포인터·키 경로, 섹션
//! 전환과 막힌 Save가 창 상태에 하는 일.

use super::*;
use crate::settings::{BarWidgetSettings, BarsSettings};
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::window_input::tests::Harness;
use tasty_settings::BarEdge;
use tasty_sidebar::bars_editor::OpenMenu;

const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(900.0, 900.0),
};

struct Window {
    h: Harness,
    settings: Settings,
    st: SettingsUiState,
    tap: Option<String>,
    formats: FileFormatRegistry,
    handlers: FileHandlerRegistry,
}

impl Window {
    /// Appearance › Bars를 연 설정 창.
    fn open(settings: Settings) -> Self {
        Self::open_at(settings, "bars")
    }

    /// Appearance의 `section`을 연 설정 창.
    fn open_at(settings: Settings, section: &str) -> Self {
        crate::i18n::init("en");
        let mut st = SettingsUiState::new();
        st.font_families = Some(Vec::new());
        assert!(st.select_tab_by_key("appearance"));
        assert!(st.select_section_by_key(section));
        Self {
            h: Harness::new(),
            settings,
            st,
            tap: None,
            formats: FileFormatRegistry::new(std::sync::Arc::new(
                tasty_file_format::FileFormatRegistry::new(),
            )),
            handlers: FileHandlerRegistry::new(std::sync::Arc::new(
                tasty_file_handler::FileHandlerRegistry::new(),
            )),
        }
    }

    fn pass(&mut self) -> (egui::FullOutput, Option<bool>) {
        let Self {
            h,
            settings,
            st,
            tap,
            formats,
            handlers,
        } = self;
        let mut action = None;
        let mut out = h.run_pass(st, |ctx, pass| {
            action = draw_settings_panel(
                ctx,
                SettingsPanelCtx {
                    settings: &mut *settings,
                    ui_state: &mut *pass.state,
                    captured_double_tap: &mut *tap,
                    file_format: &*formats,
                    file_handler: &*handlers,
                },
            );
        });
        out.textures_delta.clear();
        (out, action)
    }

    /// 남은 입력을 모두 그리고 빈 패스를 하나 더 그린다. 마지막 패스의 출력과 Save·Cancel 결과.
    fn settle(&mut self) -> (egui::FullOutput, Option<bool>) {
        let mut result = None;
        loop {
            let more = self.h.has_input();
            let (out, action) = self.pass();
            result = result.or(action);
            if !more {
                return (out, result);
            }
        }
    }

    fn click(&mut self, out: &egui::FullOutput, text: &str) -> (egui::FullOutput, Option<bool>) {
        let at = center_of(out, text);
        self.h.click(&mut self.st, at);
        let (_, first) = self.settle();
        let (out, again) = self.settle();
        (out, first.or(again))
    }

    fn key(&mut self, key: egui::Key) -> egui::FullOutput {
        self.h.key(&mut self.st, key, None);
        self.settle();
        self.settle().0
    }

    /// 내용 칸을 끝까지 내린다. 휠 스크롤은 여러 패스에 걸쳐 나뉘어 들어가므로 패스를 여럿 그린다.
    fn scroll_to_end(&mut self) -> egui::FullOutput {
        self.h
            .wheel(egui::pos2(500.0, 300.0), egui::vec2(0.0, -4000.0));
        for _ in 0..30 {
            self.pass();
        }
        self.settle().0
    }

    /// Bars에서 끝까지 내린 창을 Toolbars로 바꾼 뒤 맨 위로 올린다.
    fn scroll_to_top(&mut self) -> egui::FullOutput {
        self.h
            .wheel(egui::pos2(500.0, 300.0), egui::vec2(0.0, 4000.0));
        for _ in 0..30 {
            self.pass();
        }
        self.settle().0
    }

    fn draft_bars(&self) -> &BarsSettings {
        &self.st.draft.as_ref().expect("the window has a draft").bars
    }
}

fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    visible_text_rects(out, SCREEN)
}

fn drawn(out: &egui::FullOutput, wanted: &str) -> bool {
    texts(out).iter().any(|(text, _)| text == wanted)
}

fn center_of(out: &egui::FullOutput, wanted: &str) -> egui::Pos2 {
    let all = texts(out);
    all.iter()
        .find(|(text, _)| text == wanted)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("{wanted:?} is not drawn: {all:?}"))
}

/// Appearance L2는 정본 `settings_window.jsx`의 고정 항목 순서다: Display, Bars, Toolbars, Tasty.
#[test]
fn bars_follows_display_in_the_appearance_list() {
    crate::i18n::init("en");
    let mut st = SettingsUiState::new();
    let labels: Vec<String> = build_appearance_sections(&mut st)
        .into_iter()
        .map(|s| s.label)
        .collect();
    let at = |key: &str| {
        labels
            .iter()
            .position(|l| l == t(key))
            .unwrap_or_else(|| panic!("{key} in {labels:?}"))
    };
    assert_eq!(
        at("settings.appearance.subtab.bars"),
        at("settings.appearance.subtab.display") + 1
    );
    assert_eq!(
        at("settings.appearance.subtab.toolbars"),
        at("settings.appearance.subtab.bars") + 1
    );
    assert_eq!(
        at("settings.appearance.subtab.tasty"),
        at("settings.appearance.subtab.toolbars") + 1
    );
}

/// `debug.settings.open`의 subtab `bars`는 Appearance 안에서만 풀린다.
#[test]
fn the_bars_key_opens_the_section_inside_appearance() {
    let mut st = SettingsUiState::new();
    assert!(st.select_tab_by_key("appearance"));
    assert_eq!(st.apply_debug_tabs(None, Some("bars")).subtab, Some(true));
    assert_eq!(st.appearance_sub_tab, AppearanceSubTab::Bars);
    let mut st = SettingsUiState::new();
    assert_eq!(
        st.apply_debug_tabs(Some("appearance"), Some("bars")).subtab,
        Some(true)
    );
    assert_eq!(st.appearance_sub_tab, AppearanceSubTab::Bars);
    assert!(!st.select_tab_by_key("terminal") || !st.select_section_by_key("bars"));
    let mut st = SettingsUiState::new();
    assert_eq!(
        st.apply_debug_tabs(Some("appearance"), Some("toolbars"))
            .subtab,
        Some(true)
    );
    assert_eq!(st.appearance_sub_tab, AppearanceSubTab::Toolbars);
}

/// 섹션을 열어 그리기만 하고 Save하면 `[bars]`는 연 값 그대로다. 해석 전 꼴(번호 없는 도구 모음, 길이 없음, 모르는
/// 종류)도 고치지 않는다.
#[test]
fn drawing_the_section_writes_nothing_to_the_draft() {
    let mut settings = Settings::default();
    settings.bars.top.on = true;
    settings.bars.top.widgets = vec![
        BarWidgetSettings {
            kind: "toolbar".to_string(),
            length: None,
            n: None,
        },
        BarWidgetSettings {
            kind: "clock".to_string(),
            length: None,
            n: None,
        },
    ];
    let opened = settings.bars.clone();
    let mut w = Window::open(settings);
    w.settle();
    let out = w.scroll_to_end();
    assert!(
        drawn(&out, t("settings.bars.add_widget")),
        "the section is drawn"
    );
    assert_eq!(w.draft_bars(), &opened);
    let (_, saved) = w.click(&out, t("button.save"));
    assert_eq!(saved, Some(true));
    assert_eq!(w.settings.bars, opened);
}

/// Add widget을 누르면 메뉴가 열리고, 기본 배치에서 첫 사용 가능 항목(Toolbar 2)을 Enter로 고르면 초안 왼쪽 끝에 도구
/// 모음 2와 빈 항목 목록이 생긴다. Escape는 메뉴만 닫고 창은 그대로다.
#[test]
fn add_widget_opens_its_menu_and_enter_places_a_toolbar() {
    let mut w = Window::open(Settings::default());
    w.settle();
    let out = w.scroll_to_end();
    let (out, _) = w.click(&out, t("settings.bars.add_widget"));
    assert_eq!(
        w.st.bars.menu.as_ref().map(|(m, _)| m.clone()),
        Some(OpenMenu::AddWidget)
    );
    let toolbar_two = tasty_i18n::fill_args(t("settings.bars.widget_toolbar"), &["2"]);
    assert!(drawn(&out, &toolbar_two), "the menu offers Toolbar 2");
    w.key(egui::Key::Enter);
    assert_eq!(w.st.bars.menu, None);
    let left = &w.draft_bars().left.widgets;
    assert_eq!(
        left.last().map(|x| (x.kind.as_str(), x.n)),
        Some(("toolbar", Some(2)))
    );
    assert_eq!(w.draft_bars().toolbars.get("2"), Some(&Vec::new()));

    let out = w.scroll_to_end();
    w.click(&out, t("settings.bars.add_widget"));
    assert!(w.st.bars.menu.is_some());
    let (_, result) = {
        w.h.key(&mut w.st, egui::Key::Escape, None);
        w.settle()
    };
    assert_eq!(result, None, "Escape leaves the window open");
    assert_eq!(w.st.bars.menu, None, "Escape closes the menu");
}

/// 메뉴를 연 채 다른 섹션으로 가면 메뉴와 편집 글자를 버린다. 고른 변은 남는다.
#[test]
fn leaving_the_section_drops_its_menu_and_keeps_the_chosen_edge() {
    let mut w = Window::open(Settings::default());
    w.settle();
    w.st.bars.edge = Some(BarEdge::Top);
    w.st.bars.menu = Some((OpenMenu::AddWidget, None));
    w.st.bars.typed = Some(("logo".to_string(), "12".to_string()));
    w.st.apply_debug_tabs(None, Some("display"));
    w.settle();
    assert_eq!(w.st.bars.menu, None);
    assert_eq!(w.st.bars.typed, None);
    assert_eq!(w.st.bars.edge, Some(BarEdge::Top));
}

/// 푸터 Save가 관계 규칙에 막히면 창이 닫히지 않고 Bars 편집과 고른 변이 남는다.
#[test]
fn a_refused_save_keeps_the_sections_window_state() {
    use super::plugin_rules::save_tests::{PLUGIN, page};
    use crate::settings::PluginSettingValue;

    let mut opened = Settings::default();
    opened.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(true));
    opened.set_plugin_setting(
        PLUGIN,
        "default_approval_policy",
        PluginSettingValue::Text("never".into()),
    );
    let mut w = Window::open(opened.clone());
    w.st.set_settings_pages(vec![SettingsPageEntry {
        plugin_id: PLUGIN.into(),
        page: page(),
    }]);
    w.settle();
    w.st.bars.edge = Some(BarEdge::Left);
    let out = w.scroll_to_end();
    w.click(&out, t("settings.bars.add_widget"));
    let out = w.key(egui::Key::Enter);
    let draft = w.draft_bars().clone();
    assert_ne!(draft, opened.bars);

    let (_, action) = w.click(&out, t("button.save"));
    let mut close = crate::view::settings::SettingsClose::default();
    close.panel_result(action, false);
    assert!(close.should_close && close.committed);
    assert_eq!(w.settings.bars, draft);
    let check = plugin_rules::check_save(&opened, &w.settings, Some(&opened), &w.st.settings_pages);
    assert!(!crate::app::modal::allow_modal_close(
        Some(&check),
        |blocked| {
            close.refuse_save(&mut w.st, blocked);
        }
    ));
    assert!(!close.should_close && !close.committed);
    let (out, _) = w.settle();
    assert!(drawn(&out, t("settings.relation.show")));
    assert_eq!(w.st.active_tab, SettingsTab::Appearance);
    assert_eq!(w.st.appearance_sub_tab, AppearanceSubTab::Bars);
    assert_eq!(w.st.bars.edge, Some(BarEdge::Left));
    assert_eq!(w.draft_bars(), &draft);
}

/// Bars에서 더한 도구 모음은 같은 초안이라 Toolbars Select에 바로 있다. 고른 번호가 사라지면 첫 번호다.
#[test]
fn a_toolbar_added_in_bars_is_offered_in_toolbars() {
    let mut w = Window::open(Settings::default());
    w.settle();
    let out = w.scroll_to_end();
    w.click(&out, t("settings.bars.add_widget"));
    w.key(egui::Key::Enter);
    assert_eq!(w.draft_bars().toolbars.get("2"), Some(&Vec::new()));
    w.st.apply_debug_tabs(None, Some("toolbars"));
    w.st.toolbars.toolbar = Some(2);
    w.settle();
    let out = w.scroll_to_top();
    let two = format!(
        "{} · {}",
        tasty_i18n::fill_args(t("settings.bars.widget_toolbar"), &["2"]),
        t("settings.bars.edge_left")
    );
    assert!(
        drawn(&out, &two),
        "the select shows {two}: {:?}",
        texts(&out)
    );
    assert!(drawn(&out, t("settings.toolbars.no_items")));
    w.st.toolbars.toolbar = Some(9);
    let (out, _) = w.settle();
    let one = format!(
        "{} · {}",
        tasty_i18n::fill_args(t("settings.bars.widget_toolbar"), &["1"]),
        t("settings.bars.edge_left")
    );
    assert!(
        drawn(&out, &one),
        "a number that left falls back to Toolbar 1"
    );
}

/// Toolbars를 그리기만 하면 초안은 그대로다. Add item을 누르고 Enter를 치면 첫 사용 가능 항목(Collapse)이 도구 모음
/// 1의 끝에 붙는다.
#[test]
fn add_item_puts_the_first_free_item_at_the_end_of_the_toolbar() {
    let settings = Settings::default();
    let opened = settings.bars.clone();
    let mut w = Window::open_at(settings, "toolbars");
    w.settle();
    let out = w.scroll_to_end();
    assert!(drawn(&out, t("settings.toolbars.add_item")));
    assert_eq!(w.draft_bars(), &opened);
    w.click(&out, t("settings.toolbars.add_item"));
    assert!(w.st.toolbars.menu.is_some());
    w.key(egui::Key::Enter);
    assert_eq!(w.st.toolbars.menu, None);
    assert_eq!(
        w.draft_bars().resolve().items(1),
        ["tools", "plugins", "accounts", "settings", "collapse"]
    );
}
