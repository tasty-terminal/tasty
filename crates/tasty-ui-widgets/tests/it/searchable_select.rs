//! SearchableSelect 를 실제 egui 프레임으로 구동한다. 트리거 높이, 검색칸 포커스와 클릭, 필터와 고정 행,
//! 결과 없음 행, 키보드 확정, 닫을 때 검색어 초기화, 숨은 값과 목록에 없는 값의 트리거 문구를 확인한다.

// 이유: 테스트에서는 사용하지 않는 반환값을 버리는 것을 허용한다.
#![allow(clippy::let_underscore_must_use)]
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    SearchableSelect, SearchableSelectLabels, SearchableSelectOption, SearchableSelectSpecimen,
    searchable_select_filter, searchable_select_popup_id, searchable_select_search_id,
};

const SALT: &str = "t_search_select";
const WIDTH: f32 = 200.0;
/// 포인터를 둘 빈 자리. 트리거와 팝업 어디에도 걸리지 않는다.
const AWAY: Pos2 = pos2(560.0, 580.0);

const OPTIONS: [SearchableSelectOption<'static>; 5] = [
    SearchableSelectOption::new("JetBrains Mono"),
    SearchableSelectOption::new("Fira Code"),
    SearchableSelectOption::new("D2Coding"),
    SearchableSelectOption::new("Ubuntu Mono"),
    SearchableSelectOption::new("Menlo"),
];
const PINNED: [SearchableSelectOption<'static>; 1] = [SearchableSelectOption::with_value(
    "",
    "Default (monospace)",
)];
const LABELS: SearchableSelectLabels<'static> = SearchableSelectLabels {
    placeholder: "Choose a font",
    search_placeholder: "Search fonts",
    empty: "No matching fonts",
    loading: "Loading fonts",
};

fn theme() -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
}

fn key(k: Key) -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: k,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        })
        .collect()
}

fn click(at: Pos2) -> Vec<Event> {
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    vec![Event::PointerMoved(at), press(true), press(false)]
}

/// 한 프레임 관측치.
struct Frame {
    changed: bool,
    open: bool,
    search_focused: bool,
    trigger: Rect,
    /// 그려진 글자와 그 왼쪽 위 위치.
    texts: Vec<(String, Pos2)>,
    /// 트리거 안에 그려진 화살표 선의 색.
    chevron: Option<egui::Color32>,
}

impl Frame {
    fn has(&self, s: &str) -> bool {
        self.texts.iter().any(|(t, _)| t == s)
    }

    /// 글자 한 줄의 가운데쯤. 그 행을 누를 때 쓴다.
    fn at(&self, s: &str) -> Pos2 {
        let (_, p) = self
            .texts
            .iter()
            .find(|(t, _)| t == s)
            .unwrap_or_else(|| panic!("{s:?} 를 그리지 않았다: {:?}", self.texts));
        *p + vec2(4.0, 6.0)
    }

    /// 열린 목록에 보이는 옵션 문구(고정 행 포함). 트리거 문구는 트리거 rect 안이라 뺀다.
    fn listed(&self, all: &[&str]) -> Vec<String> {
        self.texts
            .iter()
            .filter(|(t, p)| all.contains(&t.as_str()) && !self.trigger.contains(*p))
            .map(|(t, _)| t.clone())
            .collect()
    }
}

struct Rig {
    ctx: egui::Context,
    theme: Theme,
    value: Option<String>,
    enabled: bool,
    /// 위젯을 감싼 `add_enabled_ui` 의 값. 부모 Ui 가 비활성인 경우를 흉내 낸다.
    outer_enabled: bool,
}

impl Rig {
    fn new(value: Option<&str>) -> Self {
        let ctx = tasty_egui_theme::new_context();
        let mut rig = Self {
            ctx,
            theme: theme(),
            value: value.map(str::to_owned),
            enabled: true,
            outer_enabled: true,
        };
        // 첫 프레임은 폰트 준비용이다.
        rig.frame(vec![]);
        rig
    }

    fn frame(&mut self, events: Vec<Event>) -> Frame {
        let mut changed = false;
        let mut open = false;
        let mut search_focused = false;
        let mut trigger = Rect::NOTHING;
        let (theme, value, enabled, outer) = (
            &self.theme,
            &mut self.value,
            self.enabled,
            self.outer_enabled,
        );
        let mut out = self.ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        // 감싸는 Ui 는 늘 같은 자리에 두어 위젯 ID 가 outer 값과 무관하게 같다.
                        ui.add_enabled_ui(outer, |ui| {
                            let origin = ui.cursor().min;
                            changed = SearchableSelect::new(SALT, &OPTIONS, LABELS)
                                .pinned(&PINNED)
                                .width(LogicalPx(WIDTH))
                                .enabled(enabled)
                                .show(ui, theme, value);
                            trigger = Rect::from_min_size(
                                origin,
                                vec2(WIDTH, theme.select_height().value()),
                            );
                            let id = searchable_select_popup_id(ui, SALT);
                            open = egui::Popup::is_id_open(ui.ctx(), id);
                            search_focused =
                                ui.memory(|m| m.has_focus(searchable_select_search_id(id)));
                        });
                    })
                });
            },
        );
        out.textures_delta.clear();
        let texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                _ => None,
            })
            .collect();
        let chevron = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Path(p)
                if !p.closed && p.points.len() == 3 && trigger.contains(p.points[1]) =>
            {
                match p.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => Some(c),
                    egui::epaint::ColorMode::UV(_) => None,
                }
            }
            _ => None,
        });
        Frame {
            changed,
            open,
            search_focused,
            trigger,
            texts,
            chevron,
        }
    }

    /// 트리거를 눌러 연다. 포인터는 다음 프레임에 빈 자리로 뺀다.
    fn open(&mut self) -> Frame {
        let f = self.frame(click(pos2(60.0, 20.0)));
        assert!(f.open, "트리거를 눌렀는데 열리지 않았다");
        self.frame(vec![Event::PointerMoved(AWAY)])
    }
}

fn all_labels() -> Vec<&'static str> {
    PINNED.iter().chain(&OPTIONS).map(|o| o.label).collect()
}

#[test]
fn the_trigger_is_select_height_and_caller_width() {
    let ctx = tasty_egui_theme::new_context();
    let mut rect = Rect::NOTHING;
    let th = theme();
    // 프레임 출력은 쓰지 않고 트리거가 차지한 rect 만 읽는다.
    ctx.run_pass(RawInput::default(), |c| {
        c.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let mut v = Some("Fira Code".to_owned());
                rect = ui
                    .scope(|ui| {
                        SearchableSelect::new("h", &OPTIONS, LABELS)
                            .width(LogicalPx(WIDTH))
                            .show(ui, &th, &mut v)
                    })
                    .response
                    .rect;
            })
        });
    })
    .textures_delta
    .clear();
    assert_eq!(rect.height(), th.select_height().value());
    assert_eq!(rect.width(), WIDTH);
}

#[test]
fn opening_focuses_the_search_field_and_clicking_it_keeps_the_list_open() {
    let mut rig = Rig::new(Some("Fira Code"));
    let f = rig.open();
    assert!(f.search_focused, "열린 직후 검색칸이 포커스를 가져야 한다");
    let field = f.at("Search fonts");
    let f = rig.frame(click(field));
    assert!(f.open, "검색칸 클릭으로 목록이 닫혔다");
    let f = rig.frame(vec![Event::PointerMoved(AWAY)]);
    assert!(f.open && f.search_focused);
}

#[test]
fn typing_filters_case_insensitively_and_keeps_the_pinned_row() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.open();
    let f = rig.frame(vec![Event::Text("mon".into())]);
    let f2 = rig.frame(vec![]);
    let listed = f2.listed(&all_labels());
    assert_eq!(
        listed,
        vec!["Default (monospace)", "JetBrains Mono", "Ubuntu Mono"],
        "첫 프레임: {:?}",
        f.texts
    );
    // 숨은 현재 값의 문구는 트리거에 그대로 있다.
    assert!(
        f2.texts
            .iter()
            .any(|(t, p)| t == "Fira Code" && f2.trigger.contains(*p))
    );
    assert!(!f2.changed);
}

#[test]
fn the_empty_row_shows_on_no_match_and_clicking_it_changes_nothing() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.open();
    rig.frame(vec![Event::Text("zzz".into())]);
    let f = rig.frame(vec![]);
    assert!(f.has("No matching fonts"));
    assert_eq!(f.listed(&all_labels()), vec!["Default (monospace)"]);
    let empty = f.at("No matching fonts");
    let f = rig.frame(click(empty));
    assert!(!f.changed);
    assert!(f.open, "결과 없음 행을 눌러 목록이 닫혔다");
    assert_eq!(rig.value.as_deref(), Some("Fira Code"));
}

#[test]
fn down_then_enter_commits_closes_and_the_next_open_has_an_empty_query() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.open();
    rig.frame(vec![Event::Text("CO".into())]);
    // 입력 직후 활성 행은 첫 일치 행(Fira Code), ↓ 로 다음 일치 행(D2Coding).
    let f = rig.frame(key(Key::ArrowDown));
    assert!(f.open);
    let f = rig.frame(key(Key::Enter));
    assert!(f.changed, "Enter 확정이 true 를 돌려야 한다");
    assert!(!f.open, "Enter 뒤 목록이 닫혀야 한다");
    assert_eq!(rig.value.as_deref(), Some("D2Coding"));

    let f = rig.open();
    assert!(
        f.has("Search fonts"),
        "다시 열면 검색어가 비어 placeholder 가 보여야 한다"
    );
    assert!(!f.has("CO"));
    assert_eq!(f.listed(&all_labels()).len(), all_labels().len());
}

#[test]
fn opening_starts_the_cursor_on_the_current_value() {
    let mut rig = Rig::new(Some("D2Coding"));
    rig.open();
    // 활성 행이 D2Coding 이므로 ↓ 한 번이면 Ubuntu Mono 다.
    rig.frame(key(Key::ArrowDown));
    let f = rig.frame(key(Key::Enter));
    assert!(f.changed);
    assert_eq!(rig.value.as_deref(), Some("Ubuntu Mono"));
}

#[test]
fn the_cursor_stops_at_the_list_ends() {
    let mut rig = Rig::new(Some("Menlo"));
    rig.open();
    rig.frame(key(Key::ArrowDown));
    let f = rig.frame(key(Key::Enter));
    assert!(!f.changed, "끝에서 ↓ 는 순환하지 않고 Menlo 에 머문다");
    assert_eq!(rig.value.as_deref(), Some("Menlo"));
    assert!(!f.open, "같은 값이라도 Enter 는 닫는다");

    let mut rig = Rig::new(Some("JetBrains Mono"));
    rig.open();
    for _ in 0..3 {
        rig.frame(key(Key::ArrowUp));
    }
    let f = rig.frame(key(Key::Enter));
    assert!(f.changed);
    assert_eq!(
        rig.value.as_deref(),
        Some(""),
        "↑ 는 고정 행까지 가고 멈춘다"
    );
}

#[test]
fn esc_closes_and_returns_focus_to_the_trigger() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.open();
    rig.frame(vec![Event::Text("x".into())]);
    let f = rig.frame(key(Key::Escape));
    assert!(!f.open);
    assert!(!f.changed);
    // 트리거가 포커스를 가지면 ↓ 로 다시 열 수 있다.
    let f = rig.frame(key(Key::ArrowDown));
    assert!(f.open, "Esc 뒤 트리거로 포커스가 돌아오지 않았다");
    let f = rig.frame(vec![]);
    assert!(
        f.has("Search fonts"),
        "Esc 로 닫으면 검색어가 지워져야 한다"
    );
}

#[test]
fn tab_closes_the_list() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.open();
    let f = rig.frame(key(Key::Tab));
    assert!(!f.open);
}

#[test]
fn clicking_an_option_commits_and_closes() {
    let mut rig = Rig::new(None);
    let f = rig.open();
    let row = f.at("Menlo");
    let f = rig.frame(click(row));
    assert!(f.changed);
    assert!(!f.open);
    assert_eq!(rig.value.as_deref(), Some("Menlo"));
}

#[test]
fn the_trigger_shows_placeholder_pinned_label_and_unknown_values() {
    let f = Rig::new(None).frame(vec![]);
    assert!(f.has("Choose a font"));
    let f = Rig::new(Some("")).frame(vec![]);
    assert!(f.has("Default (monospace)"));
    let mut rig = Rig::new(Some("Not Installed Font"));
    let f = rig.frame(vec![]);
    assert!(
        f.has("Not Installed Font"),
        "목록에 없는 값도 트리거에 보여야 한다"
    );
    assert_eq!(rig.value.as_deref(), Some("Not Installed Font"));
}

#[test]
fn a_disabled_select_does_not_open() {
    let mut rig = Rig::new(Some("Fira Code"));
    rig.enabled = false;
    let f = rig.frame(click(pos2(60.0, 20.0)));
    assert!(!f.open);
    let f = rig.frame(vec![]);
    assert!(!f.open);
}

/// 화살표는 트리거의 일부라 비활성이면 글자와 같은 비활성 잉크로 그린다.
#[test]
fn the_chevron_takes_the_disabled_ink_with_the_select() {
    let mut rig = Rig::new(Some("Fira Code"));
    let (idle, disabled) = (
        rig.theme.select_chevron_fg().to_egui(),
        rig.theme.state_disabled_fg().to_egui(),
    );
    assert_ne!(idle, disabled);
    assert_eq!(rig.frame(vec![]).chevron, Some(idle));
    rig.enabled = false;
    assert_eq!(rig.frame(vec![]).chevron, Some(disabled));
}

#[test]
fn the_filter_trims_and_ignores_case() {
    assert_eq!(searchable_select_filter(&OPTIONS, "  MONO "), vec![0, 3]);
    assert_eq!(searchable_select_filter(&OPTIONS, ""), vec![0, 1, 2, 3, 4]);
    assert!(searchable_select_filter(&OPTIONS, "zzz").is_empty());
}

/// 열린 채로 비활성이 되면 목록이 닫히고, 비활성인 동안 옵션 클릭·키로 값이 바뀌지 않는다.
fn disabling_an_open_select_closes_it_and_blocks_input(disable: impl Fn(&mut Rig)) {
    let mut rig = Rig::new(Some("Fira Code"));
    let f = rig.open();
    // 열린 목록에서 누를 옵션의 자리를 미리 잰다.
    let menlo = f.at("Menlo");
    disable(&mut rig);
    let settled = rig.frame(vec![Event::PointerMoved(AWAY)]);
    let clicked = rig.frame(click(menlo));
    let down = rig.frame(key(Key::ArrowDown));
    let enter = rig.frame(key(Key::Enter));
    assert_eq!(
        rig.value.as_deref(),
        Some("Fira Code"),
        "비활성인 동안 옵션 클릭·키로 값이 바뀌었다"
    );
    assert!(!clicked.changed && !down.changed && !enter.changed);
    assert!(!settled.open, "비활성이 된 위젯의 목록이 열려 있다");
    assert!(
        !settled.has("Search fonts"),
        "비활성이 된 위젯의 목록을 아직 그린다"
    );
    assert!(!enter.open);
}

#[test]
fn disabling_the_widget_while_open_closes_the_list() {
    disabling_an_open_select_closes_it_and_blocks_input(|rig| rig.enabled = false);
}

#[test]
fn a_disabled_parent_ui_closes_the_open_list() {
    disabling_an_open_select_closes_it_and_blocks_input(|rig| rig.outer_enabled = false);
}

/// 비활성 위젯은 자기 목록만 닫는다. 같은 화면의 다른 위젯 목록은 열린 채로 둔다.
#[test]
fn a_disabled_select_leaves_another_open_popup_alone() {
    let ctx = tasty_egui_theme::new_context();
    let th = theme();
    let mut a = Some("Fira Code".to_owned());
    let mut b = Some("Menlo".to_owned());
    let mut b_open = false;
    let b_click = pos2(60.0, 80.0);
    for events in [vec![], click(b_click), vec![Event::PointerMoved(AWAY)]] {
        // 프레임 출력은 쓰지 않고 b 의 열림 상태만 읽는다.
        ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        SearchableSelect::new("a", &OPTIONS, LABELS)
                            .width(LogicalPx(WIDTH))
                            .enabled(false)
                            .show(ui, &th, &mut a);
                        ui.add_space(30.0);
                        SearchableSelect::new("b", &OPTIONS, LABELS)
                            .width(LogicalPx(WIDTH))
                            .show(ui, &th, &mut b);
                        let id = searchable_select_popup_id(ui, "b");
                        b_open = egui::Popup::is_id_open(ui.ctx(), id);
                    })
                });
            },
        )
        .textures_delta
        .clear();
    }
    assert!(b_open, "비활성 위젯이 다른 위젯의 목록을 닫았다");
}

/// 그린 도형에서 트리거 상자(select-bg 채움, 폭 WIDTH)와 팝업 첫 줄인 검색칸의 rect 를 찾는다. 팝업 틀 자체는 egui 가 Area 의 첫 프레임에 그리지 않을 수 있어 그 안의
/// 검색칸으로 위치를 잰다.
fn trigger_and_search_field(th: &Theme, out: &egui::FullOutput) -> (Rect, Rect) {
    // egui Frame 은 그림자와 상자를 Shape::Vec 하나로 묶을 수 있으므로 펼쳐서 본다.
    fn collect(shape: &egui::Shape, out: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut rects = Vec::new();
    out.shapes
        .iter()
        .for_each(|s| collect(&s.shape, &mut rects));
    let select_bg: egui::Color32 = th.select_bg().to_egui();
    // 팝업 Area 는 열릴 때 서서히 나타나 채움색이 불투명도에 곱해진다. 색 대신 크기로 찾는다:
    // 높이 select-search-field-height, 폭 = 팝업 안쪽 폭(트리거 − 틀 테두리·안쪽 여백 양쪽).
    let chrome = (th.select_search_inset() + th.border_width) * 2.0;
    let field_w = WIDTH - chrome.value();
    let field_h = th.select_search_field_height().value();
    let trigger = rects
        .iter()
        .find(|(r, f)| *f == select_bg && r.width() == WIDTH)
        .map(|(r, _)| *r)
        .expect("트리거 상자를 찾지 못했다");
    let field = rects
        .iter()
        .find(|(r, _)| r.width() == field_w && r.height() == field_h && r.top() > trigger.top())
        .map(|(r, _)| *r)
        .expect("검색칸을 찾지 못했다");
    (trigger, field)
}

/// 정적 견본의 팝업은 실제 위젯과 같은 자리(트리거 아래 select-search-menu-gap)에 놓인다.
/// 부모 Ui 의 세로 item_spacing 이 그 간격에 더해지면 안 된다.
#[test]
fn the_specimen_popup_sits_where_the_live_popup_does() {
    let th = theme();
    // 갤러리 칸처럼 세로 간격이 있는 부모.
    const PARENT_SPACING: f32 = 8.0;
    let run = |ctx: &egui::Context, events: Vec<Event>, specimen: bool| {
        let mut output = ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.spacing_mut().item_spacing.y = PARENT_SPACING;
                        let w =
                            SearchableSelect::new("gap", &OPTIONS, LABELS).width(LogicalPx(WIDTH));
                        if specimen {
                            let spec = SearchableSelectSpecimen {
                                open: true,
                                ..Default::default()
                            };
                            w.show_specimen(ui, &th, Some("Menlo"), &spec);
                        } else {
                            let mut v = Some("Menlo".to_owned());
                            w.show(ui, &th, &mut v);
                        }
                    })
                });
            },
        );
        output.textures_delta.clear();
        output
    };

    let live_ctx = tasty_egui_theme::new_context();
    run(&live_ctx, vec![], false);
    run(&live_ctx, click(pos2(60.0, 20.0)), false);
    let live = run(&live_ctx, vec![Event::PointerMoved(AWAY)], false);
    let (lt, lp) = trigger_and_search_field(&th, &live);

    let spec_ctx = tasty_egui_theme::new_context();
    run(&spec_ctx, vec![], true);
    let spec = run(&spec_ctx, vec![], true);
    let (st, sp) = trigger_and_search_field(&th, &spec);

    let live_gap = lp.top() - lt.bottom();
    let spec_gap = sp.top() - st.bottom();
    assert_eq!(
        spec_gap, live_gap,
        "견본 팝업 간격 {spec_gap} 이 실제 팝업 간격 {live_gap} 과 다르다"
    );
    // 트리거 → 팝업 틀(select-search-menu-gap) → 틀 테두리 → 안쪽 여백(select-search-inset) → 검색칸.
    let expected = th.select_search_menu_gap() + th.border_width + th.select_search_inset();
    assert_eq!(live_gap, expected.value());
}

/// `show_response` 는 트리거 상자의 응답을 돌려준다. 열린 팝업은 rect 에 들어가지 않고, 값이 바뀐
/// 프레임에는 `changed` 와 응답의 changed 가 함께 선다.
#[test]
fn show_response_returns_the_trigger_response() {
    let ctx = tasty_egui_theme::new_context();
    let th = theme();
    let mut value = Some("Fira Code".to_owned());
    let mut last = None;
    let mut run = |events: Vec<Event>, value: &mut Option<String>| {
        // 프레임 출력은 쓰지 않고 위젯 결과만 읽는다.
        ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let origin = ui.cursor().min;
                        let out = SearchableSelect::new(SALT, &OPTIONS, LABELS)
                            .width(LogicalPx(WIDTH))
                            .show_response(ui, &th, value);
                        last = Some((
                            origin,
                            out.response.rect,
                            out.changed,
                            out.response.changed(),
                        ));
                    })
                });
            },
        )
        .textures_delta
        .clear();
        last.expect("위젯을 그렸다")
    };
    run(vec![], &mut value);
    run(click(pos2(60.0, 20.0)), &mut value);
    let (origin, rect, changed, resp_changed) = run(vec![Event::PointerMoved(AWAY)], &mut value);
    let expected = Rect::from_min_size(origin, vec2(WIDTH, th.select_height().value()));
    assert_eq!(rect, expected, "열린 동안에도 응답 rect 는 트리거 상자다");
    assert!(!changed && !resp_changed);
    run(key(Key::ArrowDown), &mut value);
    let (_, _, changed, resp_changed) = run(key(Key::Enter), &mut value);
    assert_eq!(value.as_deref(), Some("D2Coding"));
    assert!(changed && resp_changed);
}
