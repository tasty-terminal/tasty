//! 사용자 팔레트에서 파생 잉크가 page 칸 표의 등급을 지키는지 본다.
//! 잉크는 공개 접근자로 읽고, 바탕은 칸 표의 레시피를 공개 접근자로 합성한다(바탕이기도 한 대상은 정본
//! 값). 합성·대비는 page 측정과 같은 8비트 산술을 이 파일에서 따로 구현한다. 소수 알파 층은 토큰 알파
//! 그대로와 n/255 두 가지로 합성하고, 칸은 두 바탕 모두에서 잰다(page `RULES.md` measure.alpha).
#![allow(clippy::disallowed_methods)] // reason: 대비 판정용 합성 색과 극 쪽 후보 색을 만든다.

use std::collections::BTreeSet;

use tasty_themes::{LATTE_TOML_TEXT, MOCHA_TOML_TEXT, ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::generated_ink_grounds::{GROUNDS, MEASUREMENTS};
use tasty_type_appearance::ink_fit::Bed;
use tasty_type_appearance::ink_fit::{InkFitOutcome, InkTarget, Layer, Pole};
use tasty_type_appearance::theme::{Theme, ThemeColors};

/// 바탕 사슬을 따라갈 최대 깊이.
const MAX_DEPTH: usize = 16;

/// 대상의 공개 접근자.
fn public(target: InkTarget) -> fn(&Theme) -> HexColor {
    use InkTarget as T;
    match target {
        T::AccentSuccessInk => Theme::accent_success_ink,
        T::AccentWarningGlyph => Theme::accent_warning_glyph,
        T::AccentDangerRaised => Theme::accent_danger_raised,
        T::NotifyWarningFg => Theme::notify_warning_fg,
        T::TextOnActive => Theme::text_on_active,
        T::AccentPrimaryOnActive => Theme::accent_primary_on_active,
        T::AccentWarningRaised => Theme::accent_warning_raised,
        T::AccentAttentionRaised => Theme::accent_attention_raised,
        T::AccentInfoRaised => Theme::accent_info_raised,
        T::TextMuted => Theme::text_muted,
        T::AccentWarningOnActive => Theme::accent_warning_on_active,
        T::AccentSuccessOnActive => Theme::accent_success_on_active,
        T::AccentDangerOnActive => Theme::accent_danger_on_active,
        T::AccentAgentOnActive => Theme::accent_agent_on_active,
        T::AccentAttachedRaised => Theme::accent_attached_raised,
        T::AccentAttachedOnActive => Theme::accent_attached_on_active,
        T::BorderControl => Theme::border_control,
        T::BorderControlRaised => Theme::border_control_raised,
        T::ControlThumb => Theme::control_thumb,
        T::TextOnActiveHover => Theme::text_on_active_hover,
        T::TextQuiet => Theme::text_quiet,
        T::GlyphDim => Theme::glyph_dim,
        T::GlyphDimRaised => Theme::glyph_dim_raised,
        T::StatusIdle => Theme::status_idle,
        T::AccentPrimaryRaised => Theme::accent_primary_raised,
        T::AccentAgentRaised => Theme::accent_agent_raised,
        T::AccentMoveRaised => Theme::accent_move_raised,
        T::AccentPrimaryStrong => Theme::accent_primary_strong,
        T::AccentInfoStrong => Theme::accent_info_strong,
        T::AccentSuccessStrong => Theme::accent_success_strong,
        T::AccentWarningStrong => Theme::accent_warning_strong,
        T::AccentAttentionStrong => Theme::accent_attention_strong,
        T::AccentDangerStrong => Theme::accent_danger_strong,
        T::AccentAgentStrong => Theme::accent_agent_strong,
        T::AccentAttachedStrong => Theme::accent_attached_strong,
        T::AccentInfoOnActive => Theme::accent_info_on_active,
        T::AccentAttentionOnActive => Theme::accent_attention_on_active,
        T::AccentMoveOnActive => Theme::accent_move_on_active,
        T::ViCursorFg => Theme::vi_cursor_fg,
        T::AccentDataStrong => Theme::accent_data_strong,
        T::SearchMatchActiveUnfocusedFg => Theme::search_match_active_unfocused_fg,
        T::SearchMatchSelectedFg => Theme::search_match_selected_fg,
        T::TextSecondaryRaised => Theme::text_secondary_raised,
        T::TextMutedRaised => Theme::text_muted_raised,
        T::ControlThumbRaised => Theme::control_thumb_raised,
        T::TextOnWindowClose => Theme::text_on_window_close,
        T::TextOnAccent => Theme::text_on_accent,
    }
}

// --- page 측정 산술 -----------------------------------------------------------------------------

/// 불투명 바탕 위 sRGB source-over, 채널마다 8비트 반올림(.5는 올림).
fn over(top: HexColor, ground: HexColor) -> HexColor {
    let a = u32::from(top.a());
    let ch = |t: u8, g: u8| ((u32::from(t) * a + u32::from(g) * (255 - a)) * 2 + 255) / 510;
    let ch = |t: u8, g: u8| u8::try_from(ch(t, g)).expect("a channel byte");
    HexColor::from_rgb(
        ch(top.r(), ground.r()),
        ch(top.g(), ground.g()),
        ch(top.b(), ground.b()),
    )
}

/// 채널을 토큰 알파(알파 바이트 `byte` × `percent`%) 그대로 합성한다. 알파는 유리수
/// `byte × percent / 25500`이라 몫과 나머지로 정확히 반올림한다(.5는 올림).
fn over_fraction(top: HexColor, byte: u8, percent: u8, ground: HexColor) -> HexColor {
    const DEN: u64 = 255 * 100;
    let a = u64::from(byte) * u64::from(percent);
    let ch = |t: u8, g: u8| {
        let num = u64::from(t) * a + u64::from(g) * (DEN - a);
        let (q, r) = (num / DEN, num % DEN);
        u8::try_from(q + u64::from(2 * r >= DEN)).expect("a channel byte")
    };
    HexColor::from_rgb(
        ch(top.r(), ground.r()),
        ch(top.g(), ground.g()),
        ch(top.b(), ground.b()),
    )
}

fn luminance(c: HexColor) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG 2 대비. 반투명 잉크는 바탕 위에 합성한 뒤 잰다.
fn contrast(ink: HexColor, ground: HexColor) -> f64 {
    let ink = if ink.a() < u8::MAX {
        over(ink, ground)
    } else {
        ink
    };
    let (a, b) = (luminance(ink), luminance(ground));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn four(ratio: f64) -> String {
    format!("{ratio:.4}")
}

/// 바탕 하나: 위층부터 처음 만나는 불투명 층까지 합성한다. 바탕이기도 한 대상은 보정 전 정본 값이다
/// (page `RULES.md` §11 Order).
/// `token`이 참이면 소수 알파 층을 토큰 알파 그대로, 거짓이면 그리는 값(n/255)으로 합성한다.
fn ground_with(
    th: &Theme,
    ground: u16,
    token: bool,
    mut host: Option<u16>,
    bed: Bed,
) -> Option<HexColor> {
    let mut layers: Vec<(HexColor, Option<u8>)> = Vec::new();
    let mut cur = Some(ground);
    for _ in 0..MAX_DEPTH {
        let (name, layer, parent) = GROUNDS[usize::from(cur?)];
        let mut top = match layer {
            Layer::Read(read) => (read(th), None),
            Layer::Mix(read, _) if !token => (read(th), None),
            Layer::Mix(_, mix) => {
                let (c, percent) = mix(th);
                (c, Some(percent))
            }
            Layer::Target(t) => (th.canonical_ink(t), None),
        };
        let surface = match bed {
            Bed::Token => None,
            Bed::Terminal => Some(th.surface("terminal")),
            Bed::Markdown => Some(th.surface("markdown")),
        };
        if let Some(colors) = surface {
            match name {
                "term" => top = (colors.focused_bg, None),
                "term-unfocused" => top = (colors.unfocused_bg, None),
                _ => {}
            }
        }
        cur = parent.or_else(|| host.take());
        if cur.is_none() || (top.0.a() == u8::MAX && top.1.is_none_or(|p| p >= 100)) {
            return Some(layers.into_iter().rev().fold(
                top.0.with_alpha(u8::MAX),
                |under, (t, a)| match a {
                    Some(p) => over_fraction(t, t.a(), p, under),
                    None => over(t, under),
                },
            ));
        }
        layers.push(top);
    }
    None
}

/// 바탕 하나의 잴 색: 토큰 알파 합성과, 그와 다르면 n/255 합성.
fn ground(th: &Theme, ground: u16, host: Option<u16>, bed: Bed) -> Vec<HexColor> {
    let mut out = Vec::new();
    for c in [true, false]
        .into_iter()
        .filter_map(|t| ground_with(th, ground, t, host, bed))
    {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// 불투명 바탕(층이 하나뿐이라 두 알파가 같다)의 색.
fn opaque(th: &Theme, ground: u16) -> Option<HexColor> {
    ground_with(th, ground, true, None, Bed::Token)
}

fn ground_id(id: &str) -> u16 {
    let i = GROUNDS
        .iter()
        .position(|(g, _, _)| *g == id)
        .unwrap_or_else(|| panic!("no ground {id}"));
    u16::try_from(i).expect("ground index")
}

/// 대상의 칸: (바탕 index, 합성 바탕, 등급). 맨 아래 층의 RGB를 불투명하게 읽는다.
fn cells(th: &Theme, target: InkTarget) -> Vec<(u16, HexColor, f64)> {
    MEASUREMENTS
        .iter()
        .filter(|(t, ..)| *t == target)
        .flat_map(|&(_, g, grade, host, bed)| {
            ground(th, g, host, bed)
                .into_iter()
                .map(move |c| (g, c, grade))
        })
        .collect()
}

/// 공개 값이 등급 미만인 칸.
fn below(th: &Theme) -> Vec<String> {
    InkTarget::ALL
        .into_iter()
        .flat_map(|t| {
            let ink = public(t)(th);
            cells(th, t)
                .into_iter()
                .filter(move |&(_, g, grade)| contrast(ink, g) < grade)
                .map(move |(g, bg, grade)| {
                    format!(
                        "{} on {} {} < {grade}",
                        t.name(),
                        GROUNDS[usize::from(g)].0,
                        four(contrast(ink, bg))
                    )
                })
        })
        .collect()
}

/// 채널만 극과 `t`%로 섞고 알파는 `v`의 것을 둔다(page `RULES.md` §11 R1 1단계). 채널은 8비트로
/// 반올림한다(.5는 올림).
fn toward(v: HexColor, t: u8, pole: Pole) -> HexColor {
    let p = match pole {
        Pole::White => u32::from(u8::MAX),
        Pole::Black => 0,
    };
    let (keep, step) = (u32::from(100 - t), u32::from(t));
    let ch = |x: u8| {
        u8::try_from((2 * (u32::from(x) * keep + p * step) + 100) / 200).expect("a channel byte")
    };
    HexColor::from_rgba(ch(v.r()), ch(v.g()), ch(v.b()), v.a())
}

const fn band(is_light: bool) -> Pole {
    if is_light { Pole::Black } else { Pole::White }
}

// --- fixture ------------------------------------------------------------------------------------

fn hex(s: &str) -> HexColor {
    HexColor::from_hex(s).unwrap_or_else(|| panic!("{s}"))
}

fn builtin(toml: &str) -> ThemeColors {
    let mut colors = mocha_fallback_colors();
    let file = ThemeFile::parse(toml).expect("theme toml");
    colors.apply_partial(&file.to_partial().0);
    colors
}

fn mocha_colors() -> ThemeColors {
    builtin(MOCHA_TOML_TEXT)
}

fn latte_colors() -> ThemeColors {
    builtin(LATTE_TOML_TEXT)
}

/// U1: 다크, crust·mantle·base #000, text #fff.
fn u1_colors() -> ThemeColors {
    let mut c = mocha_colors();
    (c.crust, c.mantle, c.base) = (hex("#000000"), hex("#000000"), hex("#000000"));
    c.text = hex("#ffffff");
    c
}

fn u1() -> Theme {
    Theme::with_colors(u1_colors(), false)
}

/// U2: 라이트, crust·mantle·base #fff, text #000.
fn u2() -> Theme {
    let mut c = latte_colors();
    (c.crust, c.mantle, c.base) = (hex("#ffffff"), hex("#ffffff"), hex("#ffffff"));
    c.text = hex("#000000");
    Theme::with_colors(c, true)
}

/// U3: U1에 green #444444.
fn u3() -> Theme {
    let mut c = u1_colors();
    c.green = hex("#444444");
    Theme::with_colors(c, false)
}

/// 모든 색 #123456 위에 서로 다른 거의 검정 17색(`theme.rs` `distinct_colors`). surface는 Mocha.
fn distinct_colors() -> ThemeColors {
    let d = hex("#123456");
    let mut c = mocha_colors();
    for f in [
        &mut c.overlay0,
        &mut c.overlay2,
        &mut c.peach,
        &mut c.teal,
        &mut c.lavender,
        &mut c.flamingo,
        &mut c.pink,
        &mut c.maroon,
        &mut c.rosewater,
        &mut c.selection_bg,
        &mut c.vi_cursor_bg,
        &mut c.search_match_bg,
        &mut c.search_match_active_bg,
        c.search_match_active_fg.as_mut().unwrap(),
        &mut c.ansi_black,
        &mut c.ansi_red,
        &mut c.ansi_green,
        &mut c.ansi_yellow,
        &mut c.ansi_blue,
        &mut c.ansi_magenta,
        &mut c.ansi_cyan,
        &mut c.ansi_white,
        &mut c.ansi_bright_black,
        &mut c.ansi_bright_red,
        &mut c.ansi_bright_green,
        &mut c.ansi_bright_yellow,
        &mut c.ansi_bright_blue,
        &mut c.ansi_bright_magenta,
        &mut c.ansi_bright_cyan,
        &mut c.ansi_bright_white,
    ] {
        *f = d;
    }
    let near_black = [
        &mut c.crust,
        &mut c.mantle,
        &mut c.base,
        &mut c.surface0,
        &mut c.surface1,
        &mut c.surface2,
        &mut c.overlay1,
        &mut c.subtext0,
        &mut c.subtext1,
        &mut c.text,
        &mut c.placeholder,
        &mut c.blue,
        &mut c.green,
        &mut c.red,
        &mut c.yellow,
        &mut c.sky,
        &mut c.mauve,
    ];
    for (r, f) in (1u8..).zip(near_black) {
        *f = HexColor::from_rgb(r, 0, 0);
    }
    c
}

fn distinct(light: bool) -> Theme {
    Theme::with_colors(distinct_colors(), light)
}

/// #484848 사례: 다크, crust·mantle·base·surface0·터미널 focused 배경 #484848, overlay1 #444444.
fn track_raised_case() -> Theme {
    let mut c = mocha_colors();
    let g = hex("#484848");
    (c.crust, c.mantle, c.base, c.surface0) = (g, g, g, g);
    c.overlay1 = hex("#444444");
    c.surface_themes
        .get_mut("terminal")
        .expect("mocha terminal surface")
        .focused_bg = g;
    Theme::with_colors(c, false)
}

/// 1.4 실패 예: 다크, crust #000, surface0 #777.
fn failure_case() -> Theme {
    let mut c = mocha_colors();
    c.crust = hex("#000000");
    c.surface0 = hex("#777777");
    Theme::with_colors(c, false)
}

/// 1.3 불투명 위층: Mocha, base #1e1e2e80, search_match_active_bg #1e1e2e.
fn opaque_top_case() -> Theme {
    let mut c = mocha_colors();
    c.base = hex("#1e1e2e80");
    c.search_match_active_bg = hex("#1e1e2e");
    Theme::with_colors(c, false)
}

/// 1.4 실패 기록이 남은 대상.
fn failed(th: &Theme) -> BTreeSet<&'static str> {
    th.ink_fit_record()
        .iter()
        .filter(|e| matches!(e.outcome, InkFitOutcome::Failed { .. }))
        .map(|e| e.target.name())
        .collect()
}

/// 흰 raised 트랙: 다크, overlay1 #ffffff. 고정 흰 손잡이 `control_thumb_raised`가 트랙과 같은 색이다.
fn white_track_raised_case() -> Theme {
    let mut c = mocha_colors();
    c.overlay1 = hex("#ffffff");
    Theme::with_colors(c, false)
}

/// 반투명 sky: Mocha 다크에 `[accent] sky = "#89dceb80"`(알파 128).
fn translucent_sky_case() -> Theme {
    let mut c = mocha_colors();
    c.sky = hex("#89dceb80");
    Theme::with_colors(c, false)
}

/// 공개 값이 정본과 다른 대상.
fn moved(th: &Theme) -> BTreeSet<&'static str> {
    InkTarget::ALL
        .into_iter()
        .filter(|&t| public(t)(th) != th.canonical_ink(t))
        .map(InkTarget::name)
        .collect()
}

// --- 시험 ---------------------------------------------------------------------------------------

/// 내장 Mocha·Latte에서는 맞춤 기록이 비고 공개 값이 정본과 같다.
#[test]
fn builtin_themes_keep_every_canonical_ink() {
    for (name, th) in [
        ("mocha", Theme::with_colors(mocha_colors(), false)),
        ("latte", Theme::with_colors(latte_colors(), true)),
    ] {
        assert!(
            th.ink_fit_record().is_empty(),
            "{name}: {:?}",
            th.ink_fit_record()
        );
        assert!(moved(&th).is_empty(), "{name}: {:?}", moved(&th));
        assert!(below(&th).is_empty(), "{name}: {:?}", below(&th));
    }
}

/// 재현 팔레트와 거의 검정 팔레트에서 대상 47개의 공개 값이 모든 칸의 등급을 넘는다. 후보가 없어
/// 정본으로 돌아간 대상(U3 `text_on_accent`)의 칸만 남는다.
#[test]
fn fitted_inks_meet_every_grade_in_user_palettes() {
    for (name, th, unfit) in [
        ("U1", u1(), &[][..]),
        ("U2", u2(), &[]),
        ("U3", u3(), &["text_on_accent"]),
        ("near-black dark", distinct(false), &[]),
        ("near-black light", distinct(true), &[]),
        ("white raised track", white_track_raised_case(), &[]),
    ] {
        assert_eq!(failed(&th), unfit.iter().copied().collect(), "{name}");
        let bad: Vec<String> = below(&th)
            .into_iter()
            .filter(|b| !unfit.iter().any(|u| b.starts_with(&format!("{u} on "))))
            .collect();
        assert!(bad.is_empty(), "{name}:\n{}", bad.join("\n"));
    }
    // 테두리 잉크 `border_control`은 맞춰 옮겨지지만, 꺼진 스위치 트랙은 정본 값으로 칠하고 손잡이는
    // 그 위에서 잰다(page `RULES.md` §11 Order).
    let th = distinct(false);
    let canonical = th.canonical_ink(InkTarget::BorderControl);
    assert_ne!(th.border_control(), canonical);
    assert_eq!(th.switch_track_bg(), canonical);
    assert_eq!(opaque(&th, ground_id("track")), Some(canonical));
    assert!(contrast(th.control_thumb(), th.switch_track_bg()) >= 3.0);
}

/// band 역할 `text_on_accent`도 대상이다. U3에서는 `fill-success` 두 칸을 통과하는 후보가 두 극 모두
/// 없어 정본 값으로 돌아가고(page `RULES.md` §11 Limits), 다른 팔레트에서는 옮겨진다.
#[test]
fn text_on_accent_falls_back_when_no_value_passes_every_fill() {
    assert!(InkTarget::ALL.contains(&InkTarget::TextOnAccent));
    let record = |th: &Theme| {
        th.ink_fit_record()
            .iter()
            .find(|e| e.target == InkTarget::TextOnAccent)
            .map(|e| e.outcome.clone())
    };
    let th = u3();
    // 다크의 정본 식은 앱 바탕(`crust`)이다(`theme.rs` `text_on_accent_canonical`).
    assert_eq!(th.canonical_ink(InkTarget::TextOnAccent), th.crust);
    assert_eq!(th.text_on_accent(), th.crust);
    assert_eq!(
        record(&th),
        Some(InkFitOutcome::Failed {
            below: vec!["fill-success", "fill-success"]
        })
    );
    let fill = opaque(&th, ground_id("fill-success")).expect("opaque fill");
    assert_eq!(four(contrast(th.text_on_accent(), fill)), "2.1561");

    let th = distinct(false);
    assert_eq!(
        record(&th),
        Some(InkFitOutcome::Fitted {
            value: hex("#bdbdbd"),
            t: 74,
            pole: Pole::White
        })
    );
    // 순수 별칭은 원천의 맞춘 값을 읽고, band 역할 `notify_warning_fg`의 정본 식은 정본 값을 읽는다.
    assert_eq!(th.attention_completion_fg(), hex("#bdbdbd"));
    assert_eq!(
        th.canonical_ink(InkTarget::NotifyWarningFg),
        th.canonical_ink(InkTarget::TextOnAccent)
    );
    let th = track_raised_case();
    assert_eq!(
        record(&th),
        Some(InkFitOutcome::Fitted {
            value: hex("#1c1c1c"),
            t: 61,
            pole: Pole::Black
        })
    );
}

/// 고정색도 대상이다. 흰 raised 트랙 위 흰 손잡이는 흰 극으로는 맞출 수 없어 검정 쪽으로 옮겨지고, 별칭
/// `switch_thumb_raised_bg`가 그 값을 읽는다. 트랙은 정본 값이다.
#[test]
fn fixed_colors_are_fitted_like_any_derived_ink() {
    let th = white_track_raised_case();
    let target = InkTarget::ControlThumbRaised;
    assert_eq!(th.canonical_ink(target), hex("#ffffff"));
    let track = opaque(&th, ground_id("track-raised")).expect("opaque track");
    assert_eq!(track, hex("#ffffff"));
    assert_eq!(
        th.ink_fit_record()
            .iter()
            .find(|e| e.target == target)
            .map(|e| e.outcome.clone()),
        Some(InkFitOutcome::Fitted {
            value: hex("#949494"),
            t: 42,
            pole: Pole::Black
        })
    );
    assert_eq!(th.control_thumb_raised(), hex("#949494"));
    assert_eq!(th.switch_thumb_raised_bg(), hex("#949494"));
    assert!(contrast(th.control_thumb_raised(), track) >= 3.0);

    // `text_on_window_close`의 바탕 `fill-close`는 테마와 무관한 고정색이라 흰 글리프가 늘 통과한다.
    let mocha = Theme::with_colors(mocha_colors(), false);
    for th in [
        u3(),
        distinct(false),
        distinct(true),
        track_raised_case(),
        th,
    ] {
        assert_eq!(
            opaque(&th, ground_id("fill-close")),
            opaque(&mocha, ground_id("fill-close"))
        );
        assert_eq!(th.text_on_window_close(), hex("#ffffff"));
        assert!(!moved(&th).contains("text_on_window_close"));
    }
}

/// U3에서 맞춘 세 잉크의 값. 성공 강조색이 #444444라 성공 글자 세 역할이 흰색 쪽으로 옮겨진다.
#[test]
fn the_reproduced_palette_moves_three_inks() {
    let th = u3();
    let want = BTreeSet::from([
        "accent_success_ink",
        "accent_success_on_active",
        "accent_success_strong",
    ]);
    assert_eq!(moved(&th), want);
    // 성공 틴트(0.12) 바탕을 토큰 알파 그대로도 재서 성공 글자는 n/255만 잴 때(#cbcbcb, t 72)보다 한 단계
    // 더 간다.
    assert_eq!(th.accent_success_ink().to_hex(), "#cdcdcd");
    assert_eq!(th.accent_success_on_active().to_hex(), "#cbcbcb");
    assert_eq!(th.accent_success_strong().to_hex(), "#bcbcbc");
    let fitted = |target: InkTarget| {
        th.ink_fit_record()
            .iter()
            .find(|e| e.target == target)
            .map(|e| e.outcome.clone())
    };
    assert_eq!(
        fitted(InkTarget::AccentSuccessInk),
        Some(InkFitOutcome::Fitted {
            value: hex("#cdcdcd"),
            t: 73,
            pole: Pole::White
        })
    );
    assert!(matches!(
        fitted(InkTarget::AccentSuccessStrong),
        Some(InkFitOutcome::Fitted { t: 64, .. })
    ));
}

/// U3 성공 글자는 성공 틴트를 앱 바탕에 올린 바탕 위에서 4.5 이상이다. 틴트는 토큰 알파(0.12)와
/// n/255(31/255) 두 가지로 합성한다.
#[test]
fn the_success_ink_reads_on_its_tint() {
    let th = u3();
    let tint = over(th.tint_success_bg(), th.bg_app());
    assert!(contrast(th.accent_success_raised(), tint) >= 4.5);
    let grounds = ground(&th, ground_id("tint-success@crust"), None, Bed::Token);
    assert!(grounds.contains(&tint));
    for g in grounds {
        assert!(contrast(th.accent_success_raised(), g) >= 4.5);
    }
}

/// 성공 틴트 알파: 12% × 255(정수 퍼센트 color-mix, .5는 올림).
const TINT_FILL_ALPHA_BYTE: u8 = 31;

/// 사용자 지정색과 그 별칭은 맞춤과 상관없이 정본이다.
#[test]
fn user_colors_and_non_targets_keep_their_values() {
    let th = u3();
    assert_eq!(th.accent_success(), th.green);
    assert_eq!(th.accent_success_fill(), th.green);
    assert_eq!(
        th.tint_success_bg(),
        th.green.with_alpha(TINT_FILL_ALPHA_BYTE)
    );
    assert_eq!(th.text_primary(), th.text);
    assert_eq!(th.bg_app(), th.crust);

    for light in [false, true] {
        let th = distinct(light);
        let fields: [(&str, HexColor, HexColor); 11] = [
            ("text_primary", th.text_primary(), th.text),
            ("text_secondary", th.text_secondary(), th.subtext1),
            ("text_placeholder", th.text_placeholder(), th.placeholder),
            ("accent_primary", th.accent_primary(), th.blue),
            ("accent_success", th.accent_success(), th.green),
            ("accent_danger", th.accent_danger(), th.red),
            ("accent_agent", th.accent_agent(), th.mauve),
            ("border_attached", th.border_attached(), th.lavender),
            ("accent_route", th.accent_route(), th.lavender),
            ("attention_completion", th.attention_completion(), th.blue),
            ("border_focus", th.border_focus(), th.blue),
        ];
        for (name, got, want) in fields {
            assert_eq!(got, want, "{name} light={light}");
        }
    }
}

/// 공개 값이 정본과 다른 대상의 합집합이 대상 47개 중 바탕이 고정색인 `text_on_window_close`를 뺀
/// 전부다.
#[test]
fn every_target_moves_in_some_palette() {
    let all: BTreeSet<&str> = [
        distinct(false),
        distinct(true),
        track_raised_case(),
        white_track_raised_case(),
    ]
    .iter()
    .flat_map(moved)
    .collect();
    let targets: BTreeSet<&str> = InkTarget::ALL.into_iter().map(InkTarget::name).collect();
    assert_eq!(
        targets.difference(&all).copied().collect::<Vec<_>>(),
        ["text_on_window_close"]
    );
}

/// 후보가 칸 전부를 통과하는지.
fn candidate_fits(th: &Theme, target: InkTarget, cand: HexColor) -> bool {
    cells(th, target)
        .iter()
        .all(|&(_, g, grade)| contrast(cand, g) >= grade)
}

/// 맞춘 값은 고른 극의 가장 작은 t이고, 반대 극이면 band 극으로는 어느 t도 안 된다.
#[test]
fn each_fit_takes_the_smallest_step_on_its_pole() {
    let mut checked = 0;
    for th in [
        u3(),
        distinct(false),
        distinct(true),
        track_raised_case(),
        failure_case(),
        opaque_top_case(),
        translucent_sky_case(),
    ] {
        for entry in th.ink_fit_record() {
            let InkFitOutcome::Fitted { value, t, pole } = entry.outcome else {
                continue;
            };
            let target = entry.target;
            let v = th.canonical_ink(target);
            assert_eq!(entry.canonical, v);
            assert_eq!(value, toward(v, t, pole), "{}", target.name());
            assert_eq!(public(target)(&th), value, "{}", target.name());
            assert!(candidate_fits(&th, target, value), "{}", target.name());
            for step in 1..t {
                assert!(
                    !candidate_fits(&th, target, toward(v, step, pole)),
                    "{} passes at t {step} < {t}",
                    target.name()
                );
            }
            if pole != band(th.is_light) {
                assert!(
                    (1..=100).all(|s| !candidate_fits(
                        &th,
                        target,
                        toward(v, s, band(th.is_light))
                    )),
                    "{} fits on the band pole",
                    target.name()
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 0);
}

/// R1 1단계는 채널만 옮기고 알파를 둔다. 반투명 sky(알파 128)를 읽는 `accent_info_raised`는 알파 128
/// 후보로는 두 극 모두 통과하지 못해 `v`로 돌아간다(premultiplied `color-mix`로 섞으면 알파가 195로 올라
/// 맞춰진다).
#[test]
fn a_translucent_ink_keeps_its_alpha_when_fitted() {
    let th = translucent_sky_case();
    let target = InkTarget::AccentInfoRaised;
    let v = th.canonical_ink(target);
    assert_eq!(v.a(), 128);
    assert!(matches!(
        th.ink_fit_record()
            .iter()
            .find(|e| e.target == target)
            .map(|e| &e.outcome),
        Some(InkFitOutcome::Failed { .. })
    ));
    assert_eq!(th.accent_info_raised(), v);

    // 맞춰지는 반투명 sky에서도 맞춘 값은 정본 알파 그대로다.
    let mut fitted = 0;
    for alpha in 129..u8::MAX {
        let mut c = mocha_colors();
        c.sky = hex("#89dceb").with_alpha(alpha);
        let th = Theme::with_colors(c, false);
        for entry in th.ink_fit_record() {
            if let InkFitOutcome::Fitted { value, t, pole } = entry.outcome {
                assert_eq!(
                    value.a(),
                    entry.canonical.a(),
                    "{} {alpha}",
                    entry.target.name()
                );
                assert_eq!(value, toward(entry.canonical, t, pole));
                if entry.canonical.a() < u8::MAX {
                    fitted += 1;
                }
            }
        }
    }
    assert!(fitted > 0, "some translucent sky fits");
}

/// 정본 track 위 판정. `track-raised` 사례에서 테두리 잉크 `border_control_raised`는 자기 칸으로
/// 맞춰지고, 꺼진 스위치 트랙은 정본 값으로 칠해 흰 손잡이 대비가 그대로다.
#[test]
fn the_raised_track_paints_with_the_canonical_border() {
    let th = track_raised_case();
    let target = InkTarget::BorderControlRaised;
    let canonical = th.canonical_ink(target);
    assert_ne!(th.border_control_raised(), canonical, "the ink moves");
    assert!(matches!(
        th.ink_fit_record().iter().find(|e| e.target == target),
        Some(e) if matches!(e.outcome, InkFitOutcome::Fitted { .. })
    ));
    assert_eq!(th.switch_track_raised_bg(), canonical);
    let track = opaque(&th, ground_id("track-raised")).expect("opaque track");
    assert_eq!(track, canonical);
    assert_eq!(four(contrast(th.control_thumb_raised(), track)), "9.7398");
    // 바탕을 정본으로 읽으니 손잡이 조건 없이 맞춰지고, 이 사례에서 남는 미달 칸이 없다.
    assert_eq!(th.border_control_raised(), hex("#b2b2b2"));
    assert!(below(&th).is_empty(), "{:?}", below(&th));
}

/// 두 극 모두 안 되는 입력에서는 정본을 두고 남는 미달 칸을 기록한다.
#[test]
fn an_unfittable_ink_keeps_its_canonical_value() {
    let th = failure_case();
    let target = InkTarget::AccentInfoRaised;
    assert_eq!(th.accent_info_raised(), th.canonical_ink(target));
    let entry = th
        .ink_fit_record()
        .iter()
        .find(|e| e.target == target)
        .expect("a record for accent_info_raised");
    assert!(
        matches!(&entry.outcome, InkFitOutcome::Failed { below } if !below.is_empty()),
        "{:?}",
        entry.outcome
    );
}

/// 바탕 합성은 처음 만나는 불투명 위층에서 멈춘다.
#[test]
fn an_opaque_top_layer_is_the_ground() {
    let th = opaque_top_case();
    assert_eq!(th.search_match_active_unfocused_fg().to_hex(), "#86868e");
    let entry = th
        .ink_fit_record()
        .iter()
        .find(|e| e.target == InkTarget::SearchMatchActiveUnfocusedFg)
        .expect("a record");
    assert!(matches!(
        entry.outcome,
        InkFitOutcome::Fitted {
            t: 46,
            pole: Pole::White,
            ..
        }
    ));
}

/// 밝기를 바꾸면 같은 색으로 새로 만든 Theme과 같은 기록이 된다.
#[test]
fn switching_the_band_refits_the_inks() {
    let mut th = Theme::with_colors(mocha_colors(), false);
    let fitted = |th: &Theme| {
        th.ink_fit_record()
            .iter()
            .filter(|e| matches!(e.outcome, InkFitOutcome::Fitted { .. }))
            .count()
    };
    assert_eq!(fitted(&th), 0);
    th.set_is_light(true);
    let fresh = Theme::with_colors(mocha_colors(), true);
    assert_eq!(th.ink_fit_record(), fresh.ink_fit_record());
    assert_eq!(fitted(&th), 31);
}

/// 이 파일의 독립 합성도 정확히 반 단계인 채널을 올린다. blue #a5a5a533을 22%로 crust #282828 위에 올리면
/// 토큰 알파는 51 × 22 / 25500이고 채널은 정확히 45.5라 46(#2e2e2e)이다. n/255(11/255) 합성은 #2d2d2d다.
/// 4.5 등급 후보 #949494는 n/255 바탕에서는 통과하고 토큰 알파 바탕에서는 미달이다.
#[test]
fn the_independent_composite_rounds_an_exact_half_step_up() {
    let (blue, crust) = (hex("#a5a5a533"), hex("#282828"));
    let token = over_fraction(blue, blue.a(), 22, crust);
    let rounded = over(hex("#a5a5a50b"), crust);
    assert_eq!(
        (token.to_hex(), rounded.to_hex()),
        ("#2e2e2e".into(), "#2d2d2d".into())
    );
    let candidate = hex("#949494");
    assert!(
        contrast(candidate, rounded) >= 4.5,
        "{}",
        four(contrast(candidate, rounded))
    );
    assert!(
        contrast(candidate, token) < 4.5,
        "{}",
        four(contrast(candidate, token))
    );
}

#[test]
fn component_backings_and_both_cursor_beds_keep_their_own_colors() {
    let mut colors = mocha_colors();
    colors.blue = hex("#00000080");
    colors.vi_cursor_bg = hex("#00000080");
    let terminal = colors.surface_themes.get_mut("terminal").unwrap();
    terminal.focused_bg = hex("#00000022");
    terminal.unfocused_bg = hex("#ffffff11");
    let markdown = colors.surface_themes.get_mut("markdown").unwrap();
    markdown.focused_bg = hex("#00ff0022");
    markdown.unfocused_bg = hex("#ff000033");
    let theme = Theme::with_colors(colors, false);
    let rows = |target| {
        cells(&theme, target)
            .into_iter()
            .map(|(_, c, _)| c)
            .collect::<Vec<_>>()
    };
    let cursor = rows(InkTarget::ViCursorFg);
    assert!(cursor.contains(&hex("#000000")));
    assert!(cursor.contains(&hex("#7f7f7f")));
    let find = rows(InkTarget::TextOnAccent);
    assert!(find.contains(&hex("#007f00")));
    assert!(find.contains(&hex("#7f0000")));
    let body = rows(InkTarget::TextMuted);
    assert!(body.contains(&hex("#00ff00")));
    assert!(body.contains(&hex("#ff0000")));
    assert_eq!(theme.ink_ground("fill-primary").unwrap().0, hex("#000000"));
}
