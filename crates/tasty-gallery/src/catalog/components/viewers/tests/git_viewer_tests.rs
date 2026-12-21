use super::*;
use crate::catalog::components::primitives::painted::{Painted, paint};

fn latte() -> Theme {
    let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
    let (partial, is_light) = file.to_partial();
    let mut colors = tasty_themes::mocha_fallback_colors();
    colors.apply_partial(&partial);
    Theme::with_colors(colors, is_light.unwrap_or(true))
}

/// diff 창 표본만 그린다.
fn painted_diff(theme: &Theme) -> Painted {
    paint(|ui| {
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(480.0, 320.0));
        diff_pane(ui, theme, area);
    })
}

/// 커밋 행의 oid는 정본 git 뷰어와 같은 accent-info-raised다.
#[test]
fn commit_rows_ink_the_oid_with_the_raised_info_accent() {
    let latte = latte();
    assert_ne!(
        latte.accent_info(),
        latte.accent_info_raised(),
        "Latte must separate the two info inks"
    );
    for theme in [tasty_themes::mocha_fallback(), latte] {
        let p = paint(|ui| {
            let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 120.0));
            cm_row(
                ui,
                &theme,
                area,
                LogicalPx(0.0),
                "25b2908c",
                &[],
                "fix(build): mark script executable",
                "user",
                "2026-06-30 16:10",
            );
        });
        assert_eq!(
            p.text("25b2908c").color,
            theme.accent_info_raised().to_egui()
        );
    }
}

/// 표본의 hunk·추가·삭제 줄 본문.
const HUNK: &str = "@@ -1,4 +1,6 @@ fn draw";
const ADD: &str = "let strip = section();";
const DEL: &str = "let h = old_head();";

/// hunk·추가·삭제 줄을 칠한 채움은 정본 git-diff-*-bg다.
#[test]
fn diff_rows_fill_with_git_diff_tokens() {
    for theme in [tasty_themes::mocha_fallback(), latte()] {
        let p = painted_diff(&theme);
        for (text, fill) in [
            (HUNK, theme.git_diff_hunk_bg()),
            (ADD, theme.git_diff_add_bg()),
            (DEL, theme.git_diff_del_bg()),
        ] {
            assert_eq!(p.fill_under(p.text(text).rect), fill.to_egui(), "{text}");
        }
    }
}

/// 맥락 줄 본문.
const CTX: &str = "fn draw(ui) {";

/// 같은 줄로 보는 글자 중심 높이 차. 글자 모양마다 보이는 상자가 달라 중심이 1~2px 어긋나고, 줄 사이는
/// 그보다 훨씬 멀다(caption × 1.65).
const ROW_SLACK: f32 = 4.0;

/// `content` 줄과 같은 높이에 그린 줄 번호(숫자만 든 글자)의 색.
fn line_number_inks(p: &Painted, content: &str) -> Vec<egui::Color32> {
    let row_y = p.text(content).rect.center().y;
    let inks: Vec<egui::Color32> = p
        .texts
        .iter()
        .filter(|t| {
            !t.text.is_empty()
                && t.text.chars().all(|c| c.is_ascii_digit())
                && (t.rect.center().y - row_y).abs() < ROW_SLACK
        })
        .map(|t| t.color)
        .collect();
    assert!(!inks.is_empty(), "{content:?} row has a line number");
    inks
}

/// 줄 번호는 행 바탕의 text-muted 칸이다: 맥락 줄은 text-muted, 채운 추가·삭제 줄은 text-muted-raised.
/// Mocha는 두 칸이 같아 Latte에서 갈리는지 먼저 본다.
#[test]
fn diff_line_numbers_take_the_row_ground_muted_ink() {
    let latte = latte();
    assert_ne!(
        latte.text_muted(),
        latte.text_muted_raised(),
        "Latte must separate the two muted inks"
    );
    for theme in [tasty_themes::mocha_fallback(), latte] {
        let p = painted_diff(&theme);
        for (text, ink) in [
            (CTX, theme.text_muted()),
            (ADD, theme.text_muted_raised()),
            (DEL, theme.text_muted_raised()),
        ] {
            for painted in line_number_inks(&p, text) {
                assert_eq!(painted, ink.to_egui(), "{text}");
            }
        }
    }
}

/// `content` 줄과 같은 높이에 그린 부호(`sign`) 글자의 색.
fn sign_ink(p: &Painted, content: &str, sign: &str) -> egui::Color32 {
    let row_y = p.text(content).rect.center().y;
    let signs: Vec<egui::Color32> = p
        .texts
        .iter()
        .filter(|t| t.text == sign && (t.rect.center().y - row_y).abs() < ROW_SLACK)
        .map(|t| t.color)
        .collect();
    assert_eq!(signs.len(), 1, "{content:?} row has one {sign:?}");
    signs[0]
}

/// 줄 본문 잉크는 hunk accent-info-raised, 추가 accent-success-raised, 삭제 accent-danger-raised, 맥락
/// text-primary다. 추가·삭제 부호도 같은 줄 잉크다.
#[test]
fn diff_rows_ink_text_and_sign_with_the_raised_accents() {
    for theme in [tasty_themes::mocha_fallback(), latte()] {
        let p = painted_diff(&theme);
        for (text, ink) in [
            (HUNK, theme.accent_info_raised()),
            (ADD, theme.accent_success_raised()),
            (DEL, theme.accent_danger_raised()),
            (CTX, theme.text_primary()),
        ] {
            assert_eq!(p.text(text).color, ink.to_egui(), "{text}");
        }
        assert_eq!(
            sign_ink(&p, ADD, "+"),
            theme.accent_success_raised().to_egui()
        );
        assert_eq!(
            sign_ink(&p, DEL, "-"),
            theme.accent_danger_raised().to_egui()
        );
    }
}
