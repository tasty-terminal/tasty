//! 갤러리 설명(구역 제목, Spec 제목·사용 상황, 묶음 이름, Layout spec 머리·키·값, 노트, Do/Don't)은
//! prose family로, 표본은 앱 글꼴로 그린다(tasty-page `vendor/README.md` Type의 `--tasty-font-prose`).

use super::*;

const SAMPLE: &str = "Sample";

/// 그린 글자와 그 첫 조각의 family.
fn text_families(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::FontFamily)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::FontFamily)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_string(),
                t.galley.job.sections[0].format.font_id.family.clone(),
            )),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in shapes {
        walk(&c.shape, &mut out);
    }
    out
}

#[test]
fn every_description_draws_in_the_prose_family_and_the_specimen_in_the_app_face() {
    let theme = Theme::with_colors(tasty_themes::mocha_fallback_colors(), false);
    let ctx = tasty_egui_theme::new_context();
    crate::fonts::install(&ctx);
    let mut shapes = Vec::new();
    // set_fonts는 다음 프레임부터 보이고, wrap_item은 직전 프레임 크기를 읽는다.
    for _ in 0..3 {
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    section(ui, &theme, "Section title");
                    spec(ui, &theme, "Spec title", Some("Spec when"));
                    cluster(ui, &theme, "Cluster name", |ui| {
                        ui.label(SAMPLE);
                    });
                    column_cluster(ui, &theme, "Column cluster name", |_| {});
                    meta(ui, &theme, &[("Spec key", "Spec value")], &[]);
                    note(ui, &theme, "Note text");
                    do_(ui, &theme, "Do text");
                    dont(ui, &theme, "Dont text");
                })
            });
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let families = text_families(&shapes);
    let family_of = |text: &str| {
        families
            .iter()
            .find(|(t, _)| t == text)
            .map(|(_, f)| f.clone())
            .unwrap_or_else(|| panic!("{text} not drawn: {families:?}"))
    };
    let prose = egui::FontFamily::Name(crate::fonts::PROSE_FAMILY.into());
    assert_eq!(crate::fonts::prose_family(&ctx), prose);
    for text in [
        "SECTION TITLE",
        "Spec title",
        "Spec when",
        "CLUSTER NAME",
        "COLUMN CLUSTER NAME",
        "LAYOUT SPEC",
        "Spec key",
        "Spec value",
        "Note text",
        "Do text",
        "Dont text",
    ] {
        assert_eq!(family_of(text), prose, "{text}");
    }
    assert_eq!(family_of(SAMPLE), egui::FontFamily::Proportional);
}

/// 페이지 머리(h1·소개 문단·HowTo 칸)도 갤러리 설명이라 prose family로 그린다
/// (tasty-page `vendor/gallery/parts/specimen.css`의 `.g-intro`).
#[test]
fn the_page_head_draws_in_the_prose_family() {
    let theme = Theme::with_colors(tasty_themes::mocha_fallback_colors(), false);
    let ctx = tasty_egui_theme::new_context();
    crate::fonts::install(&ctx);
    let category = crate::catalog::Category::Foundations;
    assert!(category.howto(), "this case needs the HowTo cells");
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    crate::host_shell::page_head(ui, &theme, category);
                })
            });
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let families = text_families(&shapes);
    let prose = egui::FontFamily::Name(crate::fonts::PROSE_FAMILY.into());
    assert_eq!(crate::fonts::prose_family(&ctx), prose);
    for text in [category.label(), category.intro(), "USAGE"] {
        let family = families
            .iter()
            .find(|(t, _)| t == text)
            .map(|(_, f)| f.clone())
            .unwrap_or_else(|| panic!("{text} not drawn: {families:?}"));
        assert_eq!(family, prose, "{text}");
    }
}

/// toast 페이지의 본체 함수 설명과 Case 제목도 표본에 관한 설명이라 prose family로 그린다.
/// 예제 카드 안의 toast 메시지는 앱 글꼴 그대로다.
#[test]
fn the_toast_page_describes_its_cases_in_the_prose_family() {
    let theme = Theme::with_colors(tasty_themes::mocha_fallback_colors(), false);
    let ctx = tasty_egui_theme::new_context();
    crate::fonts::install(&ctx);
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    crate::catalog::components::chrome::toast::draw(ui, &theme);
                })
            });
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let families = text_families(&shapes);
    let family_of = |text: &str| {
        families
            .iter()
            .find(|(t, _)| t == text)
            .map(|(_, f)| f.clone())
            .unwrap_or_else(|| panic!("{text} not drawn: {families:?}"))
    };
    let prose = egui::FontFamily::Name(crate::fonts::PROSE_FAMILY.into());
    for text in [
        "ToastViewProps + draw_toast_scopes — 본체와 공유하는 그리기 함수.",
        "Case 1 — Info (blue accent, alpha=1.0)",
    ] {
        assert_eq!(family_of(text), prose, "{text}");
    }
    assert_ne!(family_of("Reloaded settings.json"), prose);
}
