//! 원격 File Picker 머리 줄의 호스트 배지가 그리는 글자와 글꼴.
use super::*;

/// `host` 배지를 그린 마지막 프레임의 도형.
fn painted_shapes(host: &str) -> Vec<egui::Shape> {
    painted_shapes_in(&tasty_themes::theme(), host)
}

/// `th` 로 `host` 배지를 그린 마지막 프레임의 도형.
fn painted_shapes_in(th: &Theme, host: &str) -> Vec<egui::Shape> {
    let ctx = tasty_egui_theme::new_context();
    // 글리프는 SVG 그림이다. 로더가 없으면 글리프 자리에 경고 글자가 칠해진다.
    egui_extras::install_image_loaders(&ctx);
    let mut out = Vec::new();
    // 첫 프레임은 폰트가 확정되지 않아 galley 가 비는 경우가 있어 두 번 돈다.
    for _ in 0..2 {
        let mut full = ctx.run_pass(egui::RawInput::default(), |ctx| {
            egui::Area::new(egui::Id::unique("fp_host_badge_test"))
                // 등장 페이드가 색을 반투명하게 바꾸지 않도록 끈다.
                .fade_in(false)
                .show(ctx, |ui| {
                    host_badge(
                        ui,
                        th,
                        host,
                        tasty_i18n::t("attach.mirror_pill_label"),
                        crate::label_font_family(),
                    )
                });
        });
        full.textures_delta.clear();
        out = full.shapes.into_iter().map(|c| c.shape).collect();
    }
    out
}

/// `host` 배지를 한 프레임 그리고 칠한 글자마다 (문자열, 글꼴)을 모은다.
fn painted_badge(host: &str) -> Vec<(String, egui::FontId)> {
    painted_shapes(host)
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => {
                let font = text.galley.job.sections.first()?.format.font_id.clone();
                Some((text.galley.text().to_owned(), font))
            }
            _ => None,
        })
        .collect()
}

/// 배지의 채움·테두리·글자 잉크는 `fp-host-badge-bg`·`fp-host-badge-border`·`fp-host-badge-fg` 토큰 색이다.
#[test]
fn the_host_badge_paints_the_badge_tokens() {
    let th = tasty_themes::theme();
    let shapes = painted_shapes("work-laptop-attach");
    let fills: Vec<_> = shapes
        .iter()
        .filter_map(|s| match s {
            // 글리프 그림도 텍스처를 입힌 사각형이라 텍스처 없는 사각형(배지 틀)만 본다.
            egui::Shape::Rect(r)
                if r.fill != egui::Color32::TRANSPARENT
                    && r.fill_texture_id() == egui::TextureId::default() =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .collect();
    let strokes: Vec<_> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.stroke.color),
            _ => None,
        })
        .collect();
    let inks: Vec<_> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.fallback_color),
            _ => None,
        })
        .collect();
    assert_eq!(fills, vec![th.fp_host_badge_bg().to_egui()], "fill");
    assert_eq!(strokes, vec![th.fp_host_badge_border().to_egui()], "border");
    assert_eq!(inks, vec![th.fp_host_badge_fg().to_egui()], "ink");
}

/// 프로필 이름이 없는 attach(빈 호스트)는 글리프만 남기지 않고 `attach.mirror_pill_label` 낱말을 label 글꼴로 그린다.
/// 호스트 이름은 지금처럼 mono 로 그린다.
#[test]
fn the_host_badge_draws_the_no_host_word_in_the_label_font() {
    let caption = tasty_themes::theme().font_size_caption.value();
    let word = tasty_i18n::t("attach.mirror_pill_label").to_string();
    assert!(!word.is_empty());
    assert_eq!(painted_badge(""), vec![(word, crate::label_font(caption))]);
    assert_eq!(
        painted_badge("work-laptop-attach"),
        vec![(
            "work-laptop-attach".to_owned(),
            egui::FontId::monospace(caption)
        )]
    );
}

const JA_PROBE: &str = "FILE_PICKER_HOST_BADGE_JA_PROBE";
const JA_PROBE_TEST: &str = "explorer::file_picker::host_badge_tests::the_host_badge_no_host_word_takes_the_ja_label_family_in_a_probe_process";

/// en에서는 label 글꼴 가족이 고정폭이라 빈 호스트 낱말을 mono로 되돌려도 위 시험이 지나간다. 가족이 갈리는 ja로
/// 아래 탐침 시험만 새 프로세스에서 실행해 낱말이 label 가족(UI sans)이고 이름은 고정폭인지 본다
/// (label 글꼴 조회는 프로세스 환경을 한 번 읽어 캐시한다). 이 시험은 환경과 관계없이 늘 탐침을 실행한다.
#[test]
fn the_host_badge_no_host_word_takes_the_ja_label_family() {
    let exe = std::env::current_exe().expect("test binary path");
    let out = std::process::Command::new(&exe)
        .args(["--ignored", "--exact", JA_PROBE_TEST])
        .env(JA_PROBE, "1")
        .env("TASTY_LOCALE", "ja")
        .output()
        .expect("run the test binary again");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "TASTY_LOCALE=ja: {stdout}");
    // 다시 실행한 프로세스가 탐침 시험 하나를 실제로 돌렸는지 본다(이름이 어긋나면 0개가 돌고 성공한다).
    assert!(stdout.contains("1 passed"), "TASTY_LOCALE=ja: {stdout}");
}

/// 위 시험이 TASTY_LOCALE=ja 새 프로세스에서만 부르는 탐침. 같은 프로세스의 다른 시험이 쓰는 label 글꼴 캐시를
/// 건드리지 않도록 무시 시험으로 둔다.
#[test]
#[ignore = "the_host_badge_no_host_word_takes_the_ja_label_family runs it in its own process"]
fn the_host_badge_no_host_word_takes_the_ja_label_family_in_a_probe_process() {
    std::env::var(JA_PROBE).expect("the parent test sets the probe");
    let sans = egui::FontFamily::Name(egui::epaint::text::MONO_LINE_SANS_FAMILY.into());
    assert_eq!(crate::label_font_family(), sans);
    let word = painted_badge("");
    assert_eq!(word.len(), 1, "{word:?}");
    assert_eq!(word[0].1.family, sans);
    let named = painted_badge("work-laptop-attach");
    assert_eq!(named.len(), 1, "{named:?}");
    assert_eq!(named[0].1.family, egui::FontFamily::Monospace);
}

/// 배지의 글리프와 글자 잉크는 accent-info-raised 다(디자인 FpHostBadge). 채움·테두리만 accent-info 틴트다.
#[test]
fn the_host_badge_paints_its_glyph_and_text_in_the_host_badge_ink() {
    let th = tasty_themes::theme();
    let ctx = tasty_egui_theme::new_context();
    egui_extras::install_image_loaders(&ctx);
    let mut glyphs = Vec::new();
    let mut texts = Vec::new();
    for _ in 0..2 {
        let mut full = ctx.run_pass(egui::RawInput::default(), |ctx| {
            egui::Area::new(egui::Id::unique("fp_host_badge_ink_test"))
                .fade_in(false)
                .show(ctx, |ui| {
                    host_badge(
                        ui,
                        &th,
                        "work-laptop-attach",
                        "",
                        crate::label_font_family(),
                    )
                });
        });
        full.textures_delta.clear();
        glyphs.clear();
        texts.clear();
        for clipped in full.shapes {
            match clipped.shape {
                egui::Shape::Rect(r) if r.brush.is_some() => glyphs.push(r.fill),
                egui::Shape::Text(t) => texts.push(t.fallback_color),
                _ => {}
            }
        }
    }
    let raised: egui::Color32 = th.fp_host_badge_fg().into();
    assert_eq!(glyphs, vec![raised]);
    assert_eq!(texts, vec![raised]);
}

/// 글리프 크기와 글리프 ↔ 글자 간격은 `fp-host-badge-icon-size`·`fp-host-badge-gap` 토큰이고 UI 배율을 따른다.
#[test]
fn the_host_badge_measures_its_glyph_and_gap_from_the_badge_tokens() {
    let colors = tasty_themes::mocha_fallback().to_colors();
    for (zoom, icon, gap) in [(0.85_f32, 10.0, 3.0), (1.0, 12.0, 4.0), (1.2, 14.0, 5.0)] {
        let th = Theme::with_colors_and_zoom(colors.clone(), false, zoom);
        assert_eq!(th.fp_host_badge_icon_size().value(), icon, "zoom {zoom}");
        assert_eq!(th.fp_host_badge_gap().value(), gap, "zoom {zoom}");
        let shapes = painted_shapes_in(&th, "work-laptop-attach");
        let glyph = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if r.brush.is_some() => Some(r.rect),
                _ => None,
            })
            .expect("the badge paints its glyph");
        let text = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) => Some(t.pos.x),
                _ => None,
            })
            .expect("the badge paints its host text");
        assert!(
            (glyph.width() - icon).abs() < 0.51,
            "zoom {zoom}: {glyph:?}"
        );
        assert!(
            (text - glyph.right() - gap).abs() < 0.51,
            "zoom {zoom}: glyph {glyph:?} text {text}"
        );
    }
}
