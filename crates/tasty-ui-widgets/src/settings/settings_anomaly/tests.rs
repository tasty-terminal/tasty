use super::*;

const CAPTION: &str = "Flags a process whose memory keeps rising across consecutive samples.";

/// 한 프레임을 그리고 (보이는 글, 그린 컨트롤 수)를 돌려준다.
fn frame(
    ctx: &egui::Context,
    theme: &Theme,
    width: f32,
    at: Option<egui::Pos2>,
    time: f64,
) -> (Vec<(String, egui::Rect)>, usize) {
    let sections = ["rss_surge", "slow_loop", "call_burst"].map(|detector| AnomalySection {
        title: "Section",
        caption: CAPTION,
        detector,
        rows: [
            SettingsRow::new("Notify"),
            SettingsRow::new("First"),
            SettingsRow::new("Second"),
        ],
    });
    let mut controls = 0;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 2000.0),
        )),
        time: Some(time),
        events: at.map(egui::Event::PointerMoved).into_iter().collect(),
        ..Default::default()
    };
    let mut output = ctx.run_pass(input, |ctx| {
        controls = 0;
        egui::Area::new(egui::Id::unique("settings"))
            .fixed_pos(egui::Pos2::ZERO)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.set_max_width(width);
                settings_anomaly(ui, theme, "Notice", "Detector", &sections, |ui, _, _| {
                    controls += 1;
                    ui.label("Control");
                });
            });
    });
    output.textures_delta.clear();
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    (texts, controls)
}

/// 섹션 설명과 감지기 이름은 스위치 행의 도움말에만 있고, 그 행을 가리키면 자기 감지기 이름이 보인다.
#[test]
fn a_switch_row_help_holds_the_section_caption_and_its_detector() {
    let theme = tasty_themes::mocha_fallback();
    for width in [
        theme.settings_content_max_width().value(),
        theme.measure_md.value() / 2.0,
    ] {
        let ctx = tasty_egui_theme::new_context();
        frame(&ctx, &theme, width, None, 0.0);
        let (rest, controls) = frame(&ctx, &theme, width, None, 0.1);
        assert_eq!(controls, 9);
        assert!(!rest.iter().any(|(text, _)| text.contains(CAPTION)));
        let labels: Vec<egui::Rect> = rest
            .iter()
            .filter(|(text, _)| text == "Notify")
            .map(|(_, rect)| *rect)
            .collect();
        assert_eq!(labels.len(), 3);
        let mut time = 1.0;
        for (label, detector) in labels
            .into_iter()
            .zip(["rss_surge", "slow_loop", "call_burst"])
        {
            let x =
                label.right() + (theme.help_hint_gap() + theme.icon_glyph_size_sm / 2.0).value();
            let at = Some(egui::pos2(x, label.center().y));
            let mut shown = Vec::new();
            for _ in 0..3 {
                shown = frame(&ctx, &theme, width, at, time).0;
                time += 1.0;
            }
            let want = format!("{CAPTION} Detector: {detector}.");
            assert!(
                shown.iter().any(|(text, _)| *text == want),
                "{want:?}: {shown:?}"
            );
        }
    }
}
