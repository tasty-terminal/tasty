//! 연결 실패 토스트 표본(`remote-connect-failed-toast`)의 자리·View·카드 글·배치를 잰다.
//! 기대 글은 lang 파일을 이 시험에서 따로 읽어 만든다. 표본의 짧은 사유는 줄이지 않고, 긴 사유는 앞 51자와 뒤 104자만
//! 남겨 토스트 전체가 200자가 된다.

use std::collections::HashMap;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_type_appearance::theme::Theme;
use tasty_type_appearance::toast_kind::ToastKind;

use super::remote_views::remote_connect_toast::{
    LANGS, LONG_PROFILE, PROFILE, RAW_SAMPLE, REMOTE_NUMBER, Reason, VIEWS, reason, spec,
    toast_text, view_cards,
};
use super::settings_pages::settings_font_rejected::themes;

const SPEC_ID: &str = "remote-connect-failed-toast";
const TOL: f32 = 0.5;

/// 시안 View 이름(`remote-connect-toast.jsx`), 순서대로.
const PAGE_VIEW_NAMES: [&str; 3] = [
    "remote-connect-toast-reasons",
    "remote-connect-toast-languages",
    "remote-connect-toast-shortened",
];

/// `lang/{code}.toml`을 점 키로 펼친 표.
fn lang_table(code: &str) -> HashMap<String, String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join_local("../../lang")
        .join_local(format!("{code}.toml"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} 을 읽지 못했다: {e}", path.display()));
    let value: toml::Value = toml::from_str(&text)
        .unwrap_or_else(|e| panic!("{} 을 해석하지 못했다: {e}", path.display()));
    let mut map = HashMap::new();
    tasty_i18n::flatten_catalog_toml("", &value, &mut map);
    map
}

fn value(table: &HashMap<String, String>, key: &str) -> String {
    table
        .get(key)
        .unwrap_or_else(|| panic!("lang 에 {key} 가 없다"))
        .clone()
}

/// 기본 문장 + " (" + 사유 + ")" 를 줄이지 않고 만든다(사유가 자리 안에 드는 경우만 쓴다).
fn expected(lang: &str, reason_key: Option<&str>, arg: &str) -> String {
    let table = lang_table(lang);
    let base = value(&table, "attach.toast.mirror_connect_failed");
    let reason = match reason_key {
        Some(key) => tasty_i18n::fill_args(&value(&table, key), &[arg]),
        None => arg.to_owned(),
    };
    format!("{base} ({reason})")
}

#[test]
fn the_spec_follows_the_right_pane_states() {
    let pages = crate::catalog::pages();
    let section = pages
        .iter()
        .flat_map(|p| &p.sections)
        .find(|s| s.id == "remote-workspace-attach")
        .expect("remote-workspace-attach 절");
    let ids: Vec<&str> = section.specs.iter().map(|s| s.id).collect();
    let states = ids
        .iter()
        .position(|id| *id == "remote-workspace-attach-states")
        .expect("states Spec");
    assert_eq!(ids.get(states + 1), Some(&SPEC_ID), "절의 순서: {ids:?}");
    let hits = pages
        .iter()
        .flat_map(|p| &p.sections)
        .flat_map(|s| &s.specs)
        .filter(|s| s.id == SPEC_ID)
        .count();
    assert_eq!(hits, 1);
    let page = pages
        .iter()
        .find(|p| p.sections.iter().any(|s| s.id == "remote-workspace-attach"))
        .expect("절이 든 페이지");
    assert_eq!(page.category, crate::catalog::Category::Overlays);
}

#[test]
fn the_views_are_the_designs_three_in_order() {
    let names: Vec<&str> = VIEWS.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, PAGE_VIEW_NAMES);
    let counts: Vec<usize> = (0..VIEWS.len()).map(|i| view_cards(i).len()).collect();
    assert_eq!(counts, [5, 8, 1]);
}

#[test]
fn every_reason_in_en_reads_as_the_app_builds_it() {
    let texts: Vec<String> = view_cards(0).into_iter().map(|(_, t)| t).collect();
    let want = [
        expected("en", Some("remote.row.reason.target_changed"), PROFILE),
        expected("en", Some("remote.row.reason.incompatible"), PROFILE),
        expected("en", Some("remote.row.reason.chain"), REMOTE_NUMBER),
        expected(
            "en",
            None,
            &value(&lang_table("en"), "cli.attach.force_detached"),
        ),
        expected("en", None, RAW_SAMPLE),
    ];
    assert_eq!(texts, want);
}

#[test]
fn every_language_keeps_the_whole_reason() {
    let cards = view_cards(1);
    let lens: Vec<(String, usize)> = cards
        .iter()
        .map(|(l, t)| (l.clone(), t.chars().count()))
        .collect();
    // 프로필을 넣은 target_changed 토스트 전체 문자열의 글자 수. 아래에서 생략 표시가 없는지도 본다.
    let target: Vec<usize> = lens.iter().step_by(2).map(|(_, n)| *n).collect();
    assert_eq!(target, [178, 98, 98, 63], "{lens:?}");
    for (i, lang) in LANGS.iter().enumerate() {
        let (_, target) = &cards[i * 2];
        let (_, forced) = &cards[i * 2 + 1];
        assert_eq!(
            target,
            &expected(lang, Some("remote.row.reason.target_changed"), PROFILE)
        );
        let force = value(&lang_table(lang), "cli.attach.force_detached");
        assert_eq!(forced, &expected(lang, None, &force));
        assert!(!forced.contains('…') && !target.contains('…'));
    }
}

#[test]
fn the_shortened_card_cuts_the_reason_51_before_and_104_after() {
    let [(_, text)] = view_cards(2).try_into().expect("카드 하나");
    assert_eq!(text.chars().count(), 200);
    assert_eq!(text.matches('…').count(), 1);
    let table = lang_table("en");
    let base = value(&table, "attach.toast.mirror_connect_failed");
    let full = tasty_i18n::fill_args(
        &value(&table, "remote.row.reason.target_changed"),
        &[LONG_PROFILE],
    );
    let inner = text
        .strip_prefix(&format!("{base} ("))
        .and_then(|t| t.strip_suffix(')'))
        .expect("기본 문장과 괄호는 그대로");
    let (head, tail) = inner.split_once('…').expect("가운데 …");
    assert_eq!(head.chars().count(), 51);
    assert_eq!(tail.chars().count(), 104);
    assert!(full.starts_with(head) && full.ends_with(tail));
    assert_eq!(
        text,
        toast_text("en", &reason("en", Reason::TargetChanged(LONG_PROFILE)))
    );
}

#[test]
fn the_when_keeps_the_closed_window_exception() {
    let when = spec().when.expect("when");
    assert!(when.contains("closed or shows another View"), "{when}");
}

/// 호스트가 그리는 제목과 `when`이 가용 폭이 훨씬 넓어도 저장된 본문 열(좁은 창의 310) 안에서 줄을 바꾼다.
#[test]
fn the_host_title_and_when_wrap_inside_a_narrow_body_column() {
    const BODY: f32 = 310.0;
    let theme = tasty_themes::mocha_fallback();
    let sp = spec();
    let when = sp.when.expect("when");
    let ctx = tasty_egui_theme::new_context();
    crate::fonts::install(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(4000.0, 4000.0),
        )),
        ..Default::default()
    };
    let mut left = 0.0;
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        out = ctx.run_pass(input.clone(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.data_mut(|d| {
                        d.insert_temp(crate::catalog::spec::body_column_width_id(), BODY)
                    });
                    left = ui.max_rect().left();
                    crate::catalog::spec::spec(ui, &theme, sp.title, sp.when);
                })
            });
        });
        out.textures_delta.clear();
    }
    let mut texts = Vec::new();
    let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Vec(v) => stack.extend(v),
            egui::Shape::Text(t) => texts.push(t),
            _ => {}
        }
    }
    let when_galley = texts
        .iter()
        .find(|t| t.galley.text() == when)
        .expect("when 글");
    assert!(
        when_galley.galley.rows.len() > 1,
        "when 이 줄을 바꾸지 않았다"
    );
    assert!(texts.iter().any(|t| t.galley.text() == sp.title), "제목");
    for t in &texts {
        let right = t.visual_bounding_rect().right();
        assert!(
            right <= left + BODY + TOL,
            "{:?} 의 오른쪽 {right} 이 본문 열 끝 {} 밖",
            t.galley.text(),
            left + BODY
        );
    }
}

/// 그린 결과: 펼친 도형(자른 사각형과 함께)과 본문 열 왼쪽 끝.
struct Drawn {
    shapes: Vec<(egui::Shape, egui::Rect)>,
    left: f32,
}

/// View 틀(페이지 테마의 bg-panel 바탕, border-default 테두리)인지.
fn is_view_frame(shape: &egui::Shape) -> bool {
    let th = theme();
    matches!(shape, egui::Shape::Rect(r)
        if r.fill == th.bg_panel().to_egui() && r.stroke.color == th.border_default().to_egui())
}

/// 본문 열 폭을 `body`로 저장하고 가용 폭이 훨씬 넓은 화면에서 표본을 두 프레임 그린다.
fn render(body: f32) -> Drawn {
    let theme = tasty_themes::mocha_fallback();
    let ctx = tasty_egui_theme::new_context();
    crate::fonts::install(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(4000.0, 20000.0),
        )),
        ..Default::default()
    };
    let mut left = 0.0;
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        out = ctx.run_pass(input.clone(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.data_mut(|d| {
                        d.insert_temp(crate::catalog::spec::body_column_width_id(), body)
                    });
                    left = ui.max_rect().left();
                    super::remote_views::remote_connect_toast::draw(ui, &theme);
                })
            });
        });
        out.textures_delta.clear();
    }
    let mut shapes = Vec::new();
    let mut stack: Vec<(egui::Shape, egui::Rect)> = out
        .shapes
        .into_iter()
        .map(|c| (c.shape, c.clip_rect))
        .collect();
    while let Some((shape, clip)) = stack.pop() {
        match shape {
            egui::Shape::Vec(v) => stack.extend(v.into_iter().map(|s| (s, clip))),
            s => shapes.push((s, clip)),
        }
    }
    Drawn { shapes, left }
}

impl Drawn {
    /// View 틀 셋의 아래 끝. 그 아래의 Meta·Note·Dont 는 공용 헬퍼가 그리므로 배치 판정에서 뺀다.
    fn views_bottom(&self) -> f32 {
        self.shapes
            .iter()
            .filter(|(s, _)| is_view_frame(s))
            .map(|(s, _)| s.visual_bounding_rect().bottom())
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// View 영역 안의 도형.
    fn in_views(&self) -> impl Iterator<Item = &(egui::Shape, egui::Rect)> {
        let bottom = self.views_bottom();
        assert!(bottom.is_finite(), "View 틀이 없다");
        self.shapes
            .iter()
            .filter(move |(s, _)| s.visual_bounding_rect().top() < bottom)
    }

    fn texts(&self) -> Vec<(String, egui::Rect)> {
        self.shapes
            .iter()
            .filter_map(|(s, _)| match s {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect()
    }

    /// 채움이 `fill`이고 테두리가 `edge`인 사각형(바깥 크기), 위에서 아래·왼쪽에서 오른쪽 순.
    fn rects(&self, fill: egui::Color32, edge: Option<egui::Color32>) -> Vec<egui::Rect> {
        let mut out: Vec<egui::Rect> = self
            .in_views()
            .filter_map(|(s, _)| match s {
                egui::Shape::Rect(r)
                    if r.fill == fill && edge.is_none_or(|e| r.stroke.color == e) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| {
            (a.top(), a.left())
                .partial_cmp(&(b.top(), b.left()))
                .unwrap()
        });
        out
    }

    /// 두 테마의 테마 틀, 모서리 틀, 카드.
    fn frames(&self) -> (Vec<egui::Rect>, Vec<egui::Rect>, Vec<egui::Rect>) {
        let (mut pairs, mut corners, mut cards) = (Vec::new(), Vec::new(), Vec::new());
        for (_, th) in &themes(&tasty_themes::mocha_fallback()) {
            pairs.extend(self.rects(th.bg_app().to_egui(), Some(th.border_default().to_egui())));
            corners.extend(self.rects(th.bg_app().to_egui(), Some(th.border_frame().to_egui())));
            let bg = tasty_ui_widgets::toast_card_colors(th, ToastKind::Error, 1.0).bg;
            cards.extend(self.rects(bg, None));
        }
        for list in [&mut pairs, &mut corners, &mut cards] {
            list.sort_by(|a, b| {
                (a.top(), a.left())
                    .partial_cmp(&(b.top(), b.left()))
                    .unwrap()
            });
        }
        (pairs, corners, cards)
    }
}

fn theme() -> Theme {
    tasty_themes::mocha_fallback()
}

/// 모서리 바깥 폭 → 카드가 놓이는 안쪽 폭.
fn corner_inner(th: &Theme, corner_w: f32) -> f32 {
    corner_w - th.border_width.value() * 2.0 - th.spacing_md.value() * 2.0
}

#[test]
fn the_drawn_screen_shows_every_card_in_both_themes_and_only_the_view_labels() {
    let th = theme();
    // 모서리 틀과 테마 틀의 색이 같으면 아래 판정이 둘을 가르지 못한다.
    for (_, t) in &themes(&th) {
        assert_ne!(t.border_frame().to_egui(), t.border_default().to_egui());
    }
    let drawn = render(1000.0);
    let texts: Vec<String> = drawn.texts().into_iter().map(|(t, _)| t).collect();
    let count = |s: &str| texts.iter().filter(|t| *t == s).count();
    let all: Vec<(String, String)> = (0..VIEWS.len()).flat_map(view_cards).collect();
    assert_eq!(all.len(), 14);
    for (label, text) in &all {
        let in_list = all.iter().filter(|(_, t)| t == text).count();
        assert_eq!(count(text), in_list * 2, "카드 글 {label}: {text}");
        assert!(count(label) >= 2, "카드 라벨 {label}");
    }
    for (name, label) in VIEWS {
        assert_eq!(count(label), 1, "View 라벨 {label}");
        assert!(
            texts.iter().all(|t| !t.contains(name)),
            "View 이름 {name} 이 화면에 나왔다"
        );
    }
    assert_eq!(count("Mocha"), 3);
    assert_eq!(count("Latte"), 3);
    let joined = texts.join("\n");
    assert!(joined.contains("not raised when that window was closed or shows another View"));
    assert!(joined.contains(
        "merges into the earlier card only while that card is new or held under the pointer"
    ));
}

#[test]
fn a_wide_column_puts_the_themes_side_by_side_with_full_corners() {
    let th = theme();
    let drawn = render(1000.0);
    let (pairs, corners, cards) = drawn.frames();
    assert_eq!(pairs.len(), 6, "{pairs:?}");
    for view in pairs.chunks(2) {
        let [a, b] = view else { unreachable!() };
        assert!((a.top() - b.top()).abs() < TOL, "한 줄: {a:?} {b:?}");
        assert!((a.width() - b.width()).abs() < TOL, "같은 폭: {a:?} {b:?}");
    }
    assert_eq!(corners.len(), 28);
    for c in &corners {
        assert!((c.width() - 400.0).abs() < TOL, "모서리 폭 {c:?}");
    }
    assert_eq!(cards.len(), 28);
    let max = th.toast_max_width.value();
    assert!(cards.iter().all(|c| c.width() <= max + TOL), "{cards:?}");
    assert!(
        cards.iter().any(|c| c.width() < max - 1.0),
        "짧은 글의 카드는 상한보다 좁다: {cards:?}"
    );
}

#[test]
fn two_basis_widths_and_the_gap_are_enough_for_two_columns() {
    let th = theme();
    let gap = th.spacing_md.value();
    let edge = (th.spacing_md.value() + th.border_width.value()) * 2.0;
    // 줄 폭 = 기준 폭 둘 + 간격. 모서리 400 둘은 들어가지 않는다.
    let fits = 320.0 * 2.0 + gap + edge;
    let drawn = render(fits);
    let (pairs, corners, _) = drawn.frames();
    let [a, b, ..] = pairs[..] else {
        panic!("{pairs:?}")
    };
    assert!((a.top() - b.top()).abs() < TOL, "두 열: {a:?} {b:?}");
    let frame_inner = 320.0 - edge;
    for c in &corners {
        assert!(
            (c.width() - frame_inner).abs() < TOL,
            "틀 안쪽으로 준 모서리 {c:?}"
        );
    }
    let drawn = render(fits - 1.0);
    let (pairs, ..) = drawn.frames();
    let [a, b, ..] = pairs[..] else {
        panic!("{pairs:?}")
    };
    assert!(
        b.top() > a.bottom(),
        "한 열이면 Latte 가 아래다: {a:?} {b:?}"
    );
}

#[test]
fn a_narrow_column_shrinks_the_corners_and_draws_nothing_outside() {
    let th = theme();
    let body = 310.0;
    let drawn = render(body);
    let (pairs, corners, cards) = drawn.frames();
    let [a, b, ..] = pairs[..] else {
        panic!("{pairs:?}")
    };
    assert!(b.top() > a.bottom(), "Latte 가 아래다");
    assert_eq!(corners.len(), 28);
    for c in &corners {
        assert!(c.width() < 400.0 - TOL, "모서리가 줄었다: {c:?}");
    }
    let inner = corner_inner(&th, corners[0].width());
    for c in &cards {
        assert!(c.width() <= inner + TOL, "카드 {c:?} > 모서리 안쪽 {inner}");
    }
    let right = drawn.left + body + TOL;
    let outside: Vec<String> = drawn
        .in_views()
        .filter_map(|(s, clip)| {
            // 열 왼쪽 밖에서 시작하는 것은 패널 바탕이다.
            let r = s.visual_bounding_rect().intersect(*clip);
            let ours = r.left() >= drawn.left - TOL;
            (ours && r.is_positive() && r.right() > right).then(|| format!("{r:?} {s:?}"))
        })
        .collect();
    assert!(
        outside.is_empty(),
        "열 밖에 그렸다:\n{}",
        outside.join("\n")
    );
}

#[test]
fn a_corner_narrower_than_the_floor_still_holds_its_cards() {
    let th = theme();
    let drawn = render(100.0);
    let (_, corners, cards) = drawn.frames();
    let inner = corner_inner(&th, corners[0].width());
    assert!(inner < 48.0, "안쪽 {inner}");
    assert!(!cards.is_empty());
    for c in &cards {
        assert!(c.width() <= inner + TOL, "카드 {c:?} > 모서리 안쪽 {inner}");
    }
}

#[test]
fn the_view_caption_sits_above_its_frame() {
    let th = theme();
    let drawn = render(1000.0);
    let frames = drawn.rects(th.bg_panel().to_egui(), Some(th.border_default().to_egui()));
    assert_eq!(frames.len(), 3, "{frames:?}");
    let texts = drawn.texts();
    for ((_, label), frame) in VIEWS.iter().zip(&frames) {
        let (_, rect) = texts.iter().find(|(t, _)| t == label).expect("View 라벨");
        assert!(
            rect.bottom() <= frame.top() + TOL,
            "{label}: {rect:?} / {frame:?}"
        );
        assert!(rect.left() >= frame.left() - TOL);
    }
}
