//! 설정 창 전체를 그려 Display의 배율 카드를 누르면 초안에서 고른 배율이 읽히는지 본다.

use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::settings::live_scale::{picked, settle};
use crate::view::window_input::tests::Harness;

const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(900.0, 640.0),
};

#[test]
fn pressing_a_scale_card_is_read_from_the_draft_without_save() {
    crate::i18n::init("en");
    let mut opened = Settings::default();
    let mut settings = opened.clone();
    let mut st = SettingsUiState::new();
    st.font_families = Some(Vec::new());
    st.active_tab = SettingsTab::Appearance;
    st.appearance_sub_tab = AppearanceSubTab::Display;
    let formats = FileFormatRegistry::new(std::sync::Arc::new(
        tasty_file_format::FileFormatRegistry::new(),
    ));
    let handlers = FileHandlerRegistry::new(std::sync::Arc::new(
        tasty_file_handler::FileHandlerRegistry::new(),
    ));
    let mut tap = None;
    let mut h = Harness::new();
    // 남은 입력을 모두 그리고 빈 패스를 하나 더 그린다.
    let mut draw = |h: &mut Harness, st: &mut SettingsUiState, settings: &mut Settings| loop {
        let more = h.has_input();
        let mut out = h.run_pass(st, |ctx, pass| {
            let action = draw_settings_panel(
                ctx,
                SettingsPanelCtx {
                    settings: &mut *settings,
                    ui_state: &mut *pass.state,
                    captured_double_tap: &mut tap,
                    file_format: &formats,
                    file_handler: &handlers,
                },
            );
            assert_eq!(action, None, "the window stays open");
        });
        out.textures_delta.clear();
        if !more {
            return out;
        }
    };
    draw(&mut h, &mut st, &mut settings);
    let out = draw(&mut h, &mut st, &mut settings);
    assert_eq!(picked(&opened, st.draft().expect("draft")), None);

    let label = t("settings.appearance.ui_scale_large");
    let at = visible_text_rects(&out, SCREEN)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, rect)| rect.center())
        .expect("the large card is drawn");
    h.click(&mut st, at);
    draw(&mut h, &mut st, &mut settings);
    let scale = picked(&opened, st.draft().expect("draft")).expect("the pick waits for the app");
    assert_eq!(scale, "large");
    assert_eq!(
        settings.appearance.ui_scale, opened.appearance.ui_scale,
        "the pick does not go through Save"
    );

    settle(&mut opened, st.draft_mut().expect("draft"), &scale);
    draw(&mut h, &mut st, &mut settings);
    assert_eq!(
        picked(&opened, st.draft().expect("draft")),
        None,
        "an applied pick is not applied again"
    );
}
