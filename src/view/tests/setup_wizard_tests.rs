use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;

fn draw(ctx: &egui::Context, panel: &mut WizardPanel) -> (egui::FullOutput, Option<WizardEnd>) {
    let look = panel.screen.window_theme(ctx, &crate::theme::theme());
    let rect =
        egui::Rect::from_min_size(egui::Pos2::ZERO, tasty_ui_widgets::setup_wizard_size(&look));
    let mut end = None;
    let mut output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ctx| {
            if end.is_none() {
                end = panel.pass(ctx, &look, false);
            }
        },
    );
    output.textures_delta.clear();
    (output, end)
}

#[test]
fn cancel_discards_the_language_preview() {
    if crate::test_support::rerun_alone(module_path!(), "cancel_discards_the_language_preview") {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut panel = WizardPanel::new(&ctx, Settings::default(), Vec::new());
    panel.screen.language_for_test("ko");
    assert_eq!(tasty_i18n::current_language(), "ko");
    panel.screen.action = SetupAction::Quit;
    assert!(matches!(
        draw(&ctx, &mut panel).1,
        Some(WizardEnd::Cancelled)
    ));
    assert_eq!(tasty_i18n::current_language(), "en");
}

#[test]
fn a_refused_finish_shows_the_reason_above_the_buttons_and_preserves_installs_for_retry() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut panel = WizardPanel::new(&ctx, Settings::default(), Vec::new());
    panel.screen.install_for_test("example.plugin");
    panel.screen.finish_for_test(None);
    assert!(matches!(
        draw(&ctx, &mut panel).1,
        Some(WizardEnd::Finished { .. })
    ));
    let reason = crate::i18n::t_count("settings.relation.save_blocked", 1, &["1"]);
    panel.screen.refuse_save(&reason);
    let (output, end) = draw(&ctx, &mut panel);
    assert!(end.is_none());
    let texts = visible_text_rects(&output, egui::Rect::EVERYTHING);
    let line = |label: &str| {
        texts
            .iter()
            .filter(|(text, _)| text == label)
            // Finish도 단계 목록과 버튼에 함께 나온다. 아래쪽의 버튼을 고른다.
            .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
            .unwrap_or_else(|| panic!("{label:?} missing in {texts:?}"))
            .1
    };
    let error = line(&crate::i18n::t_fmt("setup.save_failed", &reason));
    assert!(error.bottom() <= line(crate::i18n::t("setup.finish")).top());
    assert!(error.top() > line(crate::i18n::t("setup.step_plugins")).top());
    panel.screen.action = SetupAction::Next;
    let Some(WizardEnd::Finished { installs, .. }) = draw(&ctx, &mut panel).1 else {
        panic!("Finish retries");
    };
    assert_eq!(installs, ["example.plugin"]);
}
