//! 메뉴마다 행의 고정 설명이 라벨 뒤 도움말에만 있는지 본다. 쉬는 화면에는 없고, 글리프를 지연 넘게 가리키면
//! 말풍선에 전체 글이 보인다.

use super::*;
use crate::i18n::t;
use crate::settings::Settings;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::settings::ui::select_probe::SCREEN;

type Draw<'a> = &'a mut dyn FnMut(&mut egui::Ui);

struct Page {
    ctx: egui::Context,
    now: f64,
}

impl Page {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            now: 0.0,
        }
    }

    /// 포인터를 `at`에 둔 프레임을 `after`초 뒤에 그리고 보이는 글자를 돌려준다.
    fn frame(
        &mut self,
        at: Option<egui::Pos2>,
        after: f64,
        draw: Draw<'_>,
    ) -> Vec<(String, egui::Rect)> {
        self.now += after;
        let events = vec![at.map_or(egui::Event::PointerGone, egui::Event::PointerMoved)];
        let mut output = self.ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                time: Some(self.now),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| draw(ui)));
            },
        );
        output.textures_delta.clear();
        visible_text_rects(&output, SCREEN)
    }

    fn rest(&mut self, draw: Draw<'_>) -> Vec<(String, egui::Rect)> {
        self.frame(None, 0.02, draw);
        self.frame(None, 0.02, draw)
    }

    /// 라벨과 같은 높이에서 라벨 오른쪽을 훑어 연 말풍선의 글.
    fn help_after(&mut self, label: &str, help: &str, draw: Draw<'_>) -> bool {
        let rest = self.rest(draw);
        let row = rest
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} not drawn: {rest:?}"))
            .1;
        let step = crate::theme::theme().icon_glyph_size_sm.value() / 2.0;
        for i in 0..24 {
            let at = egui::pos2(row.right() + step * i as f32, row.center().y);
            self.frame(Some(at), 0.02, draw);
            self.frame(Some(at), 1.0, draw);
            // 새 말풍선은 첫 프레임에 크기만 잰다.
            if holds(&self.frame(Some(at), 0.02, draw), help) {
                return true;
            }
        }
        false
    }
}

/// 말풍선 글은 백틱 구간을 code run으로 그리므로 백틱을 뺀 글로 견준다.
fn holds(shown: &[(String, egui::Rect)], help: &str) -> bool {
    let wanted = help.replace('`', "");
    shown.iter().any(|(text, _)| text.contains(&wanted))
}

/// `rows`는 (라벨 글, 설명 글)이다.
pub(crate) fn assert_help(rows: &[(&str, &str)], draw: Draw<'_>) {
    let mut page = Page::new();
    let rest = page.rest(draw);
    for (label, help) in rows {
        assert!(
            !holds(&rest, help),
            "{label:?}: the page repeats the help text at rest"
        );
        assert!(
            page.help_after(label, help, draw),
            "{label:?}: no tooltip with {help:?}"
        );
    }
}

/// 번역 키의 쌍을 화면 글로 바꾼다.
pub(crate) fn copy(keys: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    keys.iter()
        .map(|(label, help)| (t(label), t(help)))
        .collect()
}

#[test]
fn general_rows_keep_their_descriptions_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[
        (
            "settings.general.explorer_refresh_file_details_label",
            "settings.general.explorer_refresh_file_details_desc",
        ),
        (
            "settings.general.wheel_line_scroll_label",
            "settings.general.wheel_line_scroll_desc",
        ),
        (
            "settings.general.language_label",
            "settings.general.language_restart_notice",
        ),
        (
            "settings.general.props_time_format_label",
            "settings.general.props_time_format_caption",
        ),
        (
            "settings.general.screenshot_history_label",
            "settings.general.screenshot_history_desc",
        ),
        (
            "settings.general.webhook_allow_external_label",
            "settings.general.webhook_allow_external_notice",
        ),
    ]);
    assert_help(&rows, &mut |ui| draw_general_tab(ui, &mut settings, &[]));
}

/// 예시는 도움말이 아니라 행 아래에 있고 고른 형식을 따른다.
#[test]
fn the_time_example_stays_on_the_page_and_follows_the_format() {
    let example = |format: &str| {
        let mut settings = Settings::default();
        settings.general.explorer_props_time_format = format.into();
        let shown = Page::new().rest(&mut |ui| draw_general_tab(ui, &mut settings, &[]));
        let lead = t("settings.general.props_time_format_example");
        shown
            .into_iter()
            .map(|(text, _)| text)
            .find(|text| text.starts_with(lead))
            .expect("example line drawn")
    };
    let (minutes, seconds) = (example("minutes"), example("seconds"));
    assert!(seconds.len() > minutes.len(), "{minutes:?} {seconds:?}");
}

#[test]
fn accessibility_and_overlay_rows_keep_their_descriptions_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[
        (
            "settings.accessibility.reduced_motion",
            "settings.accessibility.reduced_motion_desc",
        ),
        (
            "settings.accessibility.modifier_hint",
            "settings.accessibility.modifier_hint_desc",
        ),
    ]);
    assert_help(&rows, &mut |ui| draw_accessibility_tab(ui, &mut settings));
    let rows = copy(&[(
        "settings.overlay.toast_duration",
        "settings.overlay.toast_duration_desc",
    )]);
    assert_help(&rows, &mut |ui| draw_overlay_tab(ui, &mut settings));
}

#[test]
fn remote_rows_keep_their_descriptions_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[
        (
            "settings.remote_transfer.dir",
            "settings.remote_transfer.dir_desc",
        ),
        (
            "settings.remote_transfer.max_capacity",
            "settings.remote_transfer.max_capacity_desc",
        ),
    ]);
    assert_help(&rows, &mut |ui| {
        draw_remote_transfer_tab(ui, &mut settings);
    });
    let rows = copy(&[
        (
            "settings.remote_attach.heartbeat_timeout",
            "settings.remote_attach.heartbeat_timeout_desc",
        ),
        (
            "settings.remote_attach.reconnect_window",
            "settings.remote_attach.reconnect_window_desc",
        ),
        (
            "settings.remote_attach.yield_first",
            "settings.remote_attach.yield_first_desc",
        ),
        (
            "settings.remote_attach.allow_local_layout",
            "settings.remote_attach.allow_local_layout_notice",
        ),
    ]);
    assert_help(&rows, &mut |ui| draw_remote_attach_tab(ui, &mut settings));
}

#[test]
fn terminal_rows_keep_their_descriptions_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[(
        "settings.terminal.allow_clipboard_read_label",
        "settings.terminal.allow_clipboard_read_notice",
    )]);
    assert_help(&rows, &mut |ui| draw_terminal_tui_tab(ui, &mut settings));
    let note = t("settings.terminal.mouse_capture_hint_note").replace("**", "");
    let rows = [(t("settings.terminal.mouse_capture_hint_label"), &*note)];
    assert_help(&rows, &mut |ui| {
        draw_terminal_mouse_capture_tab(ui, &mut settings);
    });
}

/// 두 제외 목록의 규칙은 목록 전체의 설명이라 각 목록의 머리글 아래, 목록 앞에 있다.
#[test]
fn the_mouse_capture_lists_have_their_rule_under_the_heading() {
    let mut settings = Settings::default();
    let shown = Page::new().rest(&mut |ui| draw_terminal_mouse_capture_tab(ui, &mut settings));
    let top = |key| {
        shown
            .iter()
            .find(|(text, _)| text == t(key))
            .unwrap_or_else(|| panic!("{key} not drawn"))
            .1
            .top()
    };
    let tops = [
        "settings.terminal.mouse_capture_blacklist_label",
        "settings.terminal.mouse_capture_blacklist_notice",
        "settings.terminal.mouse_capture_banner_blacklist_label",
        "settings.terminal.mouse_capture_banner_blacklist_notice",
    ]
    .map(top);
    assert!(tops.is_sorted(), "{tops:?}");
}

/// 앱별 입력 규칙의 두 설명은 목록 전체의 것이라 규칙 유무와 관계없이 목록 앞에 있다.
#[test]
fn the_terminal_input_notes_come_before_the_rules() {
    let mut empty = Settings::default();
    empty.terminal_input.rules.clear();
    let mut filled = empty.clone();
    filled
        .terminal_input
        .set_rule("claude", true)
        .expect("a valid rule");
    for (mut settings, first_row) in [
        (empty, t("settings.terminal.input_empty")),
        (filled, "claude"),
    ] {
        let shown = Page::new().rest(&mut |ui| draw_terminal_input_tab(ui, &mut settings));
        let tops = [
            t("settings.terminal.input_description"),
            t("settings.terminal.input_notice"),
            first_row,
            t("settings.terminal.input_placeholder"),
        ]
        .map(|wanted| {
            shown
                .iter()
                .find(|(text, _)| text == wanted)
                .unwrap_or_else(|| panic!("{wanted:?} not drawn: {shown:?}"))
                .1
                .top()
        });
        assert!(
            tops.windows(2).all(|pair| pair[0] < pair[1]),
            "{first_row:?}: {tops:?}"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_alt_key_row_keeps_its_description_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[(
        "settings.keybindings.alt_key_label",
        "settings.keybindings.alt_key_desc",
    )]);
    assert_help(&rows, &mut |ui| draw_alt_key(ui, &mut settings));
}

/// 두 행에 공통인 설명은 본문의 안내 줄 하나이고, 행마다의 설명은 그 행의 도움말에만 있다.
#[test]
fn frame_rate_shares_one_note_and_keeps_each_description_in_the_help() {
    let mut settings = Settings::default();
    let note = t("settings.frame_rate.caption");
    let shown = Page::new().rest(&mut |ui| draw_frame_rate_tab(ui, &mut settings));
    let notes = shown.iter().filter(|(text, _)| text == note).count();
    assert_eq!(notes, 1, "{shown:?}");
    let rows = copy(&[
        (
            "settings.frame_rate.output",
            "settings.frame_rate.output_desc",
        ),
        (
            "settings.frame_rate.input",
            "settings.frame_rate.input_desc",
        ),
    ]);
    assert_help(&rows, &mut |ui| draw_frame_rate_tab(ui, &mut settings));
}

/// 색 전체에 공통인 안내는 본문에 한 번, Reset all과 색 그룹 앞에 있다.
#[test]
fn the_colors_page_has_one_intro_note_above_reset_all_and_the_groups() {
    use tasty_sidebar::bars_editor::{BarsPaneState, ToolbarsPaneState};
    let mut settings = Settings::default();
    let mut fonts = PreviewFonts::default();
    let relation = crate::view::settings::ui::plugin_rules::RelationState::default();
    let (mut bars, mut toolbars) = (BarsPaneState::default(), ToolbarsPaneState::default());
    let shown = Page::new().rest(&mut |ui| {
        draw_appearance_tab(
            ui,
            &mut settings,
            &crate::settings_ui::AppearanceSubTab::Colors,
            &mut None,
            &mut fonts,
            (&[], &relation),
            (&mut bars, &mut toolbars, BarBadges::default(), None),
        );
    });
    let intro = t("settings.appearance.colors.intro");
    let count = shown.iter().filter(|(text, _)| text == intro).count();
    assert_eq!(count, 1, "{shown:?}");
    let rect = |wanted: &str| {
        shown
            .iter()
            .find(|(text, _)| text == wanted)
            .unwrap_or_else(|| panic!("{wanted:?} not drawn: {shown:?}"))
            .1
    };
    let bottom = rect(intro).bottom();
    for below in [
        t("settings.appearance.colors.reset_all"),
        t("settings.appearance.colors.group.surfaces"),
        "crust",
    ] {
        let top = rect(below).top();
        assert!(bottom < top, "{below:?}: {bottom} {top}");
    }
}

#[test]
fn misc_rows_keep_their_descriptions_in_the_help() {
    let mut settings = Settings::default();
    let rows = copy(&[
        (
            "settings.task_pipeline.report_append",
            "settings.task_pipeline.report_append_desc",
        ),
        (
            "settings.task_pipeline.report_block",
            "settings.task_pipeline.report_block_desc",
        ),
    ]);
    assert_help(&rows, &mut |ui| draw_task_pipeline_tab(ui, &mut settings));
    let rows = copy(&[(
        "settings.child_graph.show_full_tree",
        "settings.child_graph.show_full_tree_desc",
    )]);
    assert_help(&rows, &mut |ui| draw_child_graph_tab(ui, &mut settings));
    // 스위치 행 셋은 라벨이 같아 훑기는 첫 행을 연다.
    let switch = format!(
        "{} {}: `rss_surge`.",
        t("settings.anomaly.rss_surge.caption"),
        t("settings.anomaly.detector")
    );
    let mut rows = copy(&[
        (
            "settings.anomaly.rss_surge_samples.label",
            "settings.anomaly.rss_surge_samples.caption",
        ),
        (
            "settings.anomaly.slow_loop_threshold.label",
            "settings.anomaly.slow_loop_threshold.caption",
        ),
    ]);
    rows.push((t("settings.anomaly.show_notifications"), &switch));
    assert_help(&rows, &mut |ui| {
        draw_anomaly_detection_tab(ui, &mut settings);
    });
    let rows = copy(&[("settings.budget.cpu", "settings.budget.cpu_desc")]);
    let facts = BudgetFacts::default();
    assert_help(&rows, &mut |ui| {
        draw_budget_tab(ui, &mut settings, &facts);
    });
}
