//! 설정 창 전체를 그려 관계 규칙이 어긋난 채 Save 를 누를 때(R-T12·R-T14 일부). 앱의 닫기 길은 꺼내기 전에
//! [`check_save`] 로 후보를 판정하고 막히면 [`SettingsUiState::save_blocked`] 를 부른다. 여기서는 그 두 호출을
//! 시험이 대신한다(엔진 값 = 열 때 값).

use super::super::*;
use super::{Blocked, check_save};
use crate::settings::PluginSettingValue;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::window_input::tests::Harness;
use tasty_plugin_manifest::{
    SelectOptionDecl, SettingsConditionDecl, SettingsItemDecl, SettingsPageContribute,
    SettingsRuleDecl,
};

pub(in crate::view::settings::ui) const PLUGIN: &str = "probe-plugin";
const RULE: &str = "probe.rule.bypass_needs_inherit";
const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(900.0, 640.0),
};

pub(in crate::view::settings::ui) fn page() -> SettingsPageContribute {
    let option = |value: &str| SelectOptionDecl {
        value: value.into(),
        label_key: format!("probe.option.{value}"),
    };
    let condition = |item: &str, equals: toml::Value| SettingsConditionDecl {
        item: item.into(),
        equals: Some(equals),
        one_of: None,
    };
    SettingsPageContribute {
        id: "page".into(),
        title_key: "probe.page".into(),
        category: SettingsCategory::Plugin,
        items: vec![
            SettingsItemDecl::Select {
                id: "approval".into(),
                label_key: "probe.row.approval".into(),
                storage_key: "default_approval_policy".into(),
                options: ["inherit", "never"].map(option).to_vec(),
                default: "inherit".into(),
            },
            SettingsItemDecl::Toggle {
                id: "auto_bypass".into(),
                label_key: "probe.row.bypass".into(),
                storage_key: "auto_bypass".into(),
                default: false,
            },
        ],
        rules: vec![SettingsRuleDecl {
            id: "bypass-needs-inherit".into(),
            message_key: RULE.into(),
            when: condition("auto_bypass", toml::Value::Boolean(true)),
            require: vec![condition("approval", toml::Value::String("inherit".into()))],
        }],
    }
}

/// 어긋난 값(우회 켬, 승인 정책 never)이 저장된 채 연 설정 창. 처음 탭은 General 이다.
struct Window {
    h: Harness,
    opened: Settings,
    settings: Settings,
    st: SettingsUiState,
    tap: Option<String>,
    formats: FileFormatRegistry,
    handlers: FileHandlerRegistry,
}

impl Window {
    fn open() -> Self {
        Self::open_with(page())
    }

    fn open_with(page: SettingsPageContribute) -> Self {
        crate::i18n::init("en");
        let mut settings = Settings::default();
        settings.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(true));
        settings.set_plugin_setting(
            PLUGIN,
            "default_approval_policy",
            PluginSettingValue::Text("never".into()),
        );
        let mut st = SettingsUiState::new();
        st.font_families = Some(Vec::new());
        st.set_settings_pages(vec![SettingsPageEntry {
            plugin_id: PLUGIN.into(),
            page,
        }]);
        Self {
            h: Harness::new(),
            opened: settings.clone(),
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
            ..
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

    /// 남은 입력 몫을 모두 그리고 빈 패스를 하나 더 그린다. Save 가 나오면 앱처럼 판정해 막힌 결과를 돌려준다.
    fn settle(&mut self) -> (egui::FullOutput, Option<Option<Blocked>>) {
        let mut saved = None;
        loop {
            let more = self.h.has_input();
            let (out, action) = self.pass();
            if action == Some(true) {
                let check = check_save(
                    &self.opened,
                    &self.settings,
                    Some(&self.opened),
                    &self.st.settings_pages,
                );
                if let Some(blocked) = check.blocked.clone() {
                    self.st.save_blocked(blocked);
                }
                saved = Some(check.blocked);
            } else {
                assert_eq!(action, None, "the panel was not cancelled");
            }
            if !more {
                return (out, saved);
            }
        }
    }

    fn click(
        &mut self,
        out: &egui::FullOutput,
        text: &str,
    ) -> (egui::FullOutput, Option<Option<Blocked>>) {
        let at = center_of(out, text);
        self.h.click(&mut self.st, at);
        let first = self.settle();
        let (out, again) = self.settle();
        (out, first.1.or(again))
    }

    fn draft(&self, key: &str) -> Option<PluginSettingValue> {
        self.st
            .draft
            .as_ref()
            .and_then(|d| d.plugin_setting(PLUGIN, key).cloned())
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

fn notice_one() -> String {
    crate::i18n::t_count("settings.relation.save_blocked", 1, &["1"])
}

/// R-T12·R-T14·R-T15: 다른 탭(General)에서 연 값이 어긋난 채 Save 를 누르면 막히고 창의 초안은 그대로이며, 푸터에
/// 개수와 Show 가 나온다. Show 는 그 항목의 탭과 페이지를 열고 그 컨트롤에 포커스를 넣는다. 값을 고치면 알림이
/// 사라지고 다음 Save 는 통과한다.
#[test]
fn a_blocked_save_keeps_the_window_and_show_goes_to_the_item() {
    let mut w = Window::open();
    w.settle();
    let (out, _) = w.settle();
    assert!(!drawn(&out, &notice_one()), "no notice before Save");
    assert!(!drawn(&out, RULE), "the plugin page is not open");

    let (out, saved) = w.click(&out, t("button.save"));
    let blocked = saved
        .expect("Save was pressed")
        .expect("the values break the rule");
    assert_eq!(blocked.items.len(), 1);
    assert!(
        blocked.outside.is_empty(),
        "nothing changed outside the window"
    );
    assert_eq!(
        w.draft("default_approval_policy"),
        Some(PluginSettingValue::Text("never".into())),
        "the window keeps its values"
    );
    assert!(drawn(&out, &notice_one()), "the footer says how many");
    assert!(drawn(&out, t("settings.relation.show")));

    let (out, saved) = w.click(&out, t("settings.relation.show"));
    assert!(saved.is_none());
    assert!(
        drawn(&out, RULE),
        "Show opened the plugin page with the rule line"
    );
    assert!(drawn(&out, &notice_one()), "the notice stays after Show");
    assert_approval_focused(&w, &out);

    if let Some(draft) = w.st.draft.as_mut() {
        draft.set_plugin_setting(
            PLUGIN,
            "default_approval_policy",
            PluginSettingValue::Text("inherit".into()),
        );
    }
    let (out, _) = w.settle();
    assert!(!drawn(&out, &notice_one()), "the notice goes at 0");
    assert!(!drawn(&out, RULE));
    let (_, saved) = w.click(&out, t("button.save"));
    assert_eq!(saved, Some(None), "the fixed values save");
    assert_eq!(
        w.settings.plugin_setting(PLUGIN, "default_approval_policy"),
        Some(&PluginSettingValue::Text("inherit".into()))
    );
}

/// 승인 정책 행의 컨트롤이 키보드 포커스를 가졌다.
fn assert_approval_focused(w: &Window, out: &egui::FullOutput) {
    let focused =
        w.h.ctx
            .memory(|m| m.focused())
            .expect("Show focuses a control");
    let row_y = center_of(out, "probe.row.approval").y;
    let control = w.h.ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        widgets
            .layer_ids()
            .flat_map(|l| widgets.get_layer(l))
            .find(|r| r.id == focused)
            .map(|r| r.interact_rect)
            .expect("the focused widget was drawn")
    });
    assert!(
        control.y_range().contains(row_y),
        "the approval control has the focus: focused {control:?}, row at y {row_y}"
    );
}

/// 규칙 행 앞에 규칙과 관계없는 toggle 이 많아 승인 정책 행이 첫 화면 아래에 있는 페이지.
fn long_page() -> SettingsPageContribute {
    let mut page = page();
    let fillers = (0..24).map(|i| SettingsItemDecl::Toggle {
        id: format!("filler_{i}"),
        label_key: "probe.row.filler".into(),
        storage_key: format!("filler_{i}"),
        default: false,
    });
    page.items.splice(0..0, fillers);
    page
}

/// Show 가 연 행이 첫 화면 아래에 있으면 굴려 보인 뒤 그 컨트롤에 포커스를 넣는다.
#[test]
fn show_focuses_a_control_below_the_first_screen() {
    let mut w = Window::open_with(long_page());
    w.settle();
    let (out, _) = w.settle();
    let (out, saved) = w.click(&out, t("button.save"));
    assert!(matches!(saved, Some(Some(_))), "the values break the rule");
    let (mut out, _) = w.click(&out, t("settings.relation.show"));
    // 굴리기는 egui 스크롤 애니메이션(패스마다 1/60 초)으로 몇 패스에 걸쳐 끝난다.
    for _ in 0..60 {
        if drawn(&out, RULE) {
            break;
        }
        out = w.settle().0;
    }
    assert!(drawn(&out, RULE), "the row was scrolled into view");
    let (out, _) = w.settle();
    assert_approval_focused(&w, &out);
}

/// 규칙 문장이 길어 승인 정책 행이 본문보다 높고, 그 행이 첫 화면 아래에 있는 페이지.
fn tall_row_page() -> SettingsPageContribute {
    let mut page = long_page();
    page.rules[0].message_key = "probe rule sentence ".repeat(400);
    page
}

/// Show 가 연 행이 본문보다 높아도 그 컨트롤이 보이게 굴린 뒤 컨트롤에 포커스를 넣는다.
#[test]
fn show_focuses_the_control_of_a_row_taller_than_the_body() {
    let mut w = Window::open_with(tall_row_page());
    w.settle();
    let (out, _) = w.settle();
    let (out, saved) = w.click(&out, t("button.save"));
    assert!(matches!(saved, Some(Some(_))), "the values break the rule");
    w.click(&out, t("settings.relation.show"));
    for _ in 0..60 {
        if w.h.ctx.memory(|m| m.focused()).is_some() {
            break;
        }
        w.settle();
    }
    let (out, _) = w.settle();
    assert_approval_focused(&w, &out);
}

/// R-T12: Save 와 같은 패스의 본문이 관계를 고치면(푸터 사본은 never 라 막히고 본문이 inherit 로 고침) 막힌
/// 시도의 알림은 그 Save 의 판정(개수 1, 창 밖 문장 없음)을 보이고, 다음 패스의 행에는 표시가 없다. 그 뒤
/// 편집하면 개수는 편집을 따른다.
#[test]
fn a_fix_in_the_save_pass_still_shows_that_saves_notice() {
    let mut w = Window::open();
    w.settle();
    let (out, _) = w.settle();
    let (out, _) = w.click(&out, t("settings.tab.plugin"));
    assert!(drawn(&out, RULE), "the plugin page shows the broken row");

    let at = center_of(&out, t("button.save"));
    w.h.click(&mut w.st, at);
    let mut refused = None;
    loop {
        let more = w.h.has_input();
        let (_, action) = w.pass();
        if action == Some(true) {
            // 앱의 닫기 길처럼 푸터 사본으로 판정한다. 그 패스의 본문은 승인 정책을 고쳐 초안에 넣었다.
            let check = check_save(
                &w.opened,
                &w.settings,
                Some(&w.opened),
                &w.st.settings_pages,
            );
            if let Some(draft) = w.st.draft.as_mut() {
                draft.set_plugin_setting(
                    PLUGIN,
                    "default_approval_policy",
                    PluginSettingValue::Text("inherit".into()),
                );
            }
            if let Some(blocked) = check.blocked.clone() {
                w.st.save_blocked(blocked);
            }
            refused = Some(check.blocked);
        }
        if !more {
            break;
        }
    }
    let blocked = refused
        .expect("Save was pressed")
        .expect("the footer's copy breaks the rule");
    assert_eq!(blocked.items.len(), 1);

    let (out, _) = w.settle();
    assert!(
        drawn(&out, &notice_one()),
        "the notice shows that Save's mismatch, with no outside sentence"
    );
    assert!(!drawn(&out, RULE), "the row shows the fixed draft");

    if let Some(draft) = w.st.draft.as_mut() {
        draft.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(false));
    }
    w.settle();
    let (out, _) = w.settle();
    assert!(
        !drawn(&out, &notice_one()),
        "after an edit the count follows the window and the notice goes at 0"
    );
}

/// 어긋남이 있는 동안 Plugins L1 탭과 그 L2 항목에 표지가 있다(Save 전에도). 표지의 이름은 도움말 키다.
#[test]
fn tabs_holding_a_mismatch_carry_the_mark_before_save() {
    let mut w = Window::open();
    w.settle();
    let (out, _) = w.settle();
    let plugins = center_of(&out, t("settings.tab.plugin"));
    let marks = mark_rects(&w);
    assert!(
        marks
            .iter()
            .any(|r| (r.center().y - plugins.y).abs() < 2.0 && r.left() > plugins.x),
        "a mark after the Plugins label: {marks:?}"
    );

    if let Some(draft) = w.st.draft.as_mut() {
        draft.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(false));
    }
    w.settle();
    w.settle();
    assert!(mark_rects(&w).is_empty(), "no mismatch, no mark");
}

/// 긴 L2 제목은 표지 앞에서 말줄임되어 표지와 겹치지 않는다(정본 항목 간격 `space-sm`).
#[test]
fn a_long_l2_title_stops_before_the_mark() {
    let mut page = page();
    page.title_key = "probe.page.a_title_long_enough_to_run_under_the_mark_at_the_end".into();
    let mut w = Window::open_with(page);
    w.settle();
    let (out, _) = w.settle();
    let (out, _) = w.click(&out, t("settings.tab.plugin"));
    let th = crate::theme::theme();
    let marks = mark_rects(&w);
    let entry_mark = marks
        .iter()
        .find(|m| {
            texts(&out).iter().any(|(text, r)| {
                text.starts_with("probe.page.") && r.y_range().contains(m.center().y)
            })
        })
        .unwrap_or_else(|| panic!("a mark at the end of the L2 entry: {marks:?}"));
    // 말줄임한 galley 도 글은 원문이다. 그린 폭으로 본다.
    let (_, rect) = texts(&out)
        .into_iter()
        .find(|(text, _)| text.starts_with("probe.page."))
        .expect("the L2 title is drawn inside the sidebar");
    assert!(
        rect.right() <= entry_mark.left() - th.spacing_sm.value() + 0.5,
        "the title {rect:?} ends space-sm before the mark {entry_mark:?}"
    );
}

/// 지난 패스에 그린 표지 자리(크기가 `icon-size-xs` 인 hover 영역).
fn mark_rects(w: &Window) -> Vec<egui::Rect> {
    let size = crate::theme::theme().icon_glyph_size_xs.value();
    w.h.ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        widgets
            .layer_ids()
            .flat_map(|l| widgets.get_layer(l))
            .filter(|r| {
                !r.sense.is_focusable()
                    && (r.interact_rect.width() - size).abs() < 0.5
                    && (r.interact_rect.height() - size).abs() < 0.5
            })
            .map(|r| r.interact_rect)
            .collect()
    })
}
