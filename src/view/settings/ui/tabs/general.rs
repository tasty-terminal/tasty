use super::choice::{Choice, choice_select};
use crate::adapters::ui::surface::explorer::props_time;
use crate::i18n::{LanguageEntry, t};
use crate::settings::Settings;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    LanguageOption, LanguageSelectLabels, SettingsRow, language_select, settings_label_column,
    vspace,
};

/// 휠 한 칸의 이동 거리 범위. 0이면 설정 화면도 스크롤할 수 없으므로 제외한다.
const WHEEL_LINE_SCROLL_MIN: LogicalPx = LogicalPx(10.0);
const WHEEL_LINE_SCROLL_MAX: LogicalPx = LogicalPx(200.0);

pub fn draw_general_tab(ui: &mut egui::Ui, settings: &mut Settings, languages: &[LanguageEntry]) {
    let th = crate::theme::theme();
    vspace(ui, th.spacing_sm);

    let alert = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        crate::adapters::ui::chrome::icons::ALERT_TRIANGLE
            .image(rect.height(), c)
            .paint_at(ui, rect);
    };
    let rows = [
        SettingsRow::new(t("settings.general.restore_layout_label")),
        SettingsRow::new(t("settings.general.restore_surface_content_label")),
        SettingsRow::new(t("settings.general.workspace_categories_label")),
        SettingsRow::new(t(
            "settings.general.workspace_switch_crosses_category_label",
        )),
        SettingsRow::new(t("settings.general.explorer_refresh_file_details_label"))
            .caption(t("settings.general.explorer_refresh_file_details_desc")),
        SettingsRow::new(t("settings.general.wheel_line_scroll_label"))
            .caption(t("settings.general.wheel_line_scroll_desc")),
        SettingsRow::new(t("settings.general.close_behavior_label")),
        SettingsRow::new(t("settings.general.language_label"))
            .caption(t("settings.general.language_restart_notice")),
        // caption 에 고른 형식의 예시를 mono 로 붙이므로 아래에서 직접 그린다.
        SettingsRow::new(t("settings.general.props_time_format_label")),
        SettingsRow::new(t("settings.general.screenshot_history_label"))
            .caption(t("settings.general.screenshot_history_desc")),
        SettingsRow::new(t("settings.general.webhook_allow_external_label"))
            .warning(t("settings.general.webhook_allow_external_notice"), &alert),
    ];
    let col = settings_label_column(ui, &th, &rows);
    let [
        restore_layout,
        restore_content,
        categories,
        crosses_category,
        explorer_details,
        wheel_row,
        close_behavior,
        language,
        props_time,
        history,
        webhook,
    ] = rows;

    ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();
    restore_layout.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(ui, &th, &mut settings.general.restore_layout, None, true);
    });
    restore_content.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(
            ui,
            &th,
            &mut settings.general.restore_surface_content,
            None,
            true,
        );
    });
    categories.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(
            ui,
            &th,
            &mut settings.general.workspace_categories_enabled,
            None,
            true,
        );
    });
    crosses_category.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(
            ui,
            &th,
            &mut settings.general.workspace_switch_crosses_category,
            None,
            true,
        );
    });
    explorer_details.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(
            ui,
            &th,
            &mut settings.general.explorer_refresh_file_details,
            None,
            true,
        );
    });

    // 휠 한 칸이 스크롤하는 거리. 이 한 값이 host UI 위젯과 plugin 표면 양쪽에
    // 걸린다(docs/surfaces/terminal/index.md) — 어느 한쪽만 바뀌면 같은 창에서 표면마다 이동량이 갈린다.
    wheel_row.show(ui, &th, col, |ui| {
        let mut wheel = settings.general.wheel_line_scroll as f64;
        if super::number::number_field(
            ui,
            &th,
            "general_wheel_line_scroll",
            &super::number::NumberSpec::int(
                WHEEL_LINE_SCROLL_MIN.value() as f64,
                WHEEL_LINE_SCROLL_MAX.value() as f64,
            )
            .suffix(t("settings.number.unit_pt")),
            &mut wheel,
        ) {
            settings.general.wheel_line_scroll = wheel as f32;
        }
    });

    close_behavior.show(ui, &th, col, |ui| {
        choice_select(
            ui,
            &th,
            "close_behavior",
            &mut settings.general.close_behavior,
            &[
                Choice {
                    value: "ask",
                    label: t("settings.general.close_behavior_ask"),
                },
                Choice {
                    value: "minimize",
                    label: t("settings.general.close_behavior_minimize"),
                },
                Choice {
                    value: "quit",
                    label: t("settings.general.close_behavior_quit"),
                },
            ],
            th.field_width_lg,
        );
    });

    language.show(ui, &th, col, |ui| {
        // 라벨 = `[meta] name`, 없으면 코드 (`LanguageEntry::label`).
        let options: Vec<LanguageOption<'_>> = languages
            .iter()
            .map(|l| LanguageOption {
                code: &l.code,
                label: l.label(),
            })
            .collect();
        let labels = LanguageSelectLabels {
            missing_suffix: t("settings.general.language_missing_suffix"),
        };
        language_select(
            ui,
            &th,
            "language_select",
            &mut settings.general.language,
            &options,
            &labels,
            th.field_width_lg.value(),
            true,
        );
    });

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = th.settings_row_caption_gap().value();
        props_time.show(ui, &th, col, |ui| {
            let labels = [
                t("settings.general.props_time_format_minutes"),
                t("settings.general.props_time_format_seconds"),
                t("settings.general.props_time_format_seconds_offset"),
            ];
            let choices: Vec<Choice<'_>> = props_time::FORMATS
                .iter()
                .zip(labels)
                .map(|(&(value, _), label)| Choice { value, label })
                .collect();
            choice_select(
                ui,
                &th,
                "explorer_props_time_format",
                &mut settings.general.explorer_props_time_format,
                &choices,
                th.field_width_lg,
            );
        });
        props_time_caption(ui, &th, &settings.general.explorer_props_time_format);
    });

    // 경고 callout 은 스위치 상태와 관계없이 항상 그린다.
    history.show(ui, &th, col, |ui| {
        let mut limit = settings.general.screenshot_history as f64;
        if super::number::number_field(
            ui,
            &th,
            "general_screenshot_history",
            &super::number::NumberSpec::int(
                0.0,
                tasty_settings::general::SCREENSHOT_HISTORY_MAX as f64,
            ),
            &mut limit,
        ) {
            settings.general.screenshot_history = limit as usize;
        }
    });
    webhook.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(ui, &th, &mut settings.webhook.allow_external, None, true);
    });
}

/// 시각 형식 행의 caption. 바뀌는 필드를 말하고 고른 형식의 고정 예시를 mono 로 붙인다.
/// 다른 행의 caption 과 같은 폭(`measure-md`, 남은 폭이 더 좁으면 그 폭)에서 줄을 바꾼다.
fn props_time_caption(ui: &mut egui::Ui, th: &crate::theme::Theme, setting: &str) {
    let size = th.font_size_caption.value();
    let mut job = egui::text::LayoutJob::default();
    let muted =
        egui::TextFormat::simple(egui::FontId::proportional(size), th.text_muted().to_egui());
    job.append(
        &format!(
            "{} {} ",
            t("settings.general.props_time_format_caption"),
            t("settings.general.props_time_format_example")
        ),
        0.0,
        muted,
    );
    job.append(
        &props_time::example(setting),
        0.0,
        egui::TextFormat::simple(egui::FontId::monospace(size), th.text_secondary().to_egui()),
    );
    job.wrap.max_width = th.measure_md.value().min(ui.available_width());
    ui.add(egui::Label::new(job).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::settings::ui::select_probe as probe;

    fn draw(settings: &mut Settings) -> impl FnMut(&mut egui::Ui) + '_ {
        move |ui| draw_general_tab(ui, settings, &[])
    }

    /// 종료 동작 트리거는 바로 아래 언어 트리거와 같은 Select 상자(높이 select-height, 폭 field-width-lg)다.
    #[test]
    fn close_behavior_trigger_matches_the_language_trigger() {
        let th = crate::theme::theme();
        let ctx = tasty_egui_theme::new_context();
        let mut settings = Settings::default();
        let out = probe::frame(&ctx, &mut draw(&mut settings));
        let close = probe::trigger_around(&out, t("settings.general.close_behavior_ask"))
            .expect("close behavior is drawn as a Select trigger");
        // 빈 언어 목록이라 현재 코드는 목록 밖 행으로 보인다.
        let lang_text = format!(
            "{} {}",
            settings.general.language,
            t("settings.general.language_missing_suffix")
        );
        let lang =
            probe::trigger_around(&out, &lang_text).expect("language is drawn as a Select trigger");
        assert_eq!(close.height(), th.select_height().value());
        assert_eq!(close.height(), lang.height());
        assert_eq!(close.width(), th.field_width_lg.value());
        assert_eq!(close.width(), lang.width());
    }

    /// 고른 옵션은 기존과 같은 문자열로 저장된다.
    #[test]
    fn picking_close_behavior_stores_the_same_strings() {
        let ctx = tasty_egui_theme::new_context();
        let mut settings = Settings::default();
        for (from, to, stored) in [
            (
                "settings.general.close_behavior_ask",
                "settings.general.close_behavior_quit",
                "quit",
            ),
            (
                "settings.general.close_behavior_quit",
                "settings.general.close_behavior_minimize",
                "minimize",
            ),
            (
                "settings.general.close_behavior_minimize",
                "settings.general.close_behavior_ask",
                "ask",
            ),
        ] {
            probe::pick(&ctx, &mut draw(&mut settings), t(from), t(to));
            assert_eq!(settings.general.close_behavior, stored);
        }
    }

    /// 설정 파일의 목록 밖 값은 그대로 보존되고 0번 옵션으로 바로잡을 수 있다.
    #[test]
    fn an_unknown_close_behavior_is_kept_until_a_listed_one_is_picked() {
        let ctx = tasty_egui_theme::new_context();
        let mut settings = Settings::default();
        settings.general.close_behavior = "bogus".into();
        let missing = format!("bogus {}", t("settings.choice_missing_suffix"));
        let out = probe::frame(&ctx, &mut draw(&mut settings));
        assert!(probe::trigger_around(&out, &missing).is_some());
        assert_eq!(settings.general.close_behavior, "bogus");
        probe::pick(
            &ctx,
            &mut draw(&mut settings),
            &missing,
            t("settings.general.close_behavior_ask"),
        );
        assert_eq!(settings.general.close_behavior, "ask");
    }

    /// 탐색기 파일 정보 자동 갱신은 기본 꺼짐이고, 행의 스위치로 켜고 끈다. caption 이 비용을 설명한다.
    #[test]
    fn the_explorer_file_details_switch_is_off_by_default_and_toggles() {
        let ctx = tasty_egui_theme::new_context();
        let mut settings = Settings::default();
        assert!(!settings.general.explorer_refresh_file_details);
        let out = probe::frame(&ctx, &mut draw(&mut settings));
        let label = *probe::text_rects(
            &out,
            t("settings.general.explorer_refresh_file_details_label"),
        )
        .first()
        .expect("label drawn");
        // 스위치는 같은 행 오른쪽, 라벨 열 뒤에 있다. 행 높이 가운데를 오른쪽으로 훑어 누른다.
        let mut x = label.right();
        while !settings.general.explorer_refresh_file_details && x < probe::SCREEN.right() {
            probe::click(
                &ctx,
                egui::pos2(x, label.center().y),
                &mut draw(&mut settings),
            );
            x += 4.0;
        }
        assert!(
            settings.general.explorer_refresh_file_details,
            "스위치로 켠다"
        );
        probe::click(
            &ctx,
            egui::pos2(x - 4.0, label.center().y),
            &mut draw(&mut settings),
        );
        assert!(
            !settings.general.explorer_refresh_file_details,
            "다시 누르면 끈다"
        );
        assert!(
            settings.general.workspace_switch_crosses_category
                == Settings::default()
                    .general
                    .workspace_switch_crosses_category
        );
    }
}
