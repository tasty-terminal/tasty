//! 긴 목록의 높이 제한·스크롤과 긴 라벨의 메뉴 폭 제한을 검사한다.
//! 짧은 목록은 트리거 폭을 유지하는지도 확인한다.

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{MultiSelectLabels, multi_select, multi_select_popup_id};

/// 트리거 폭 — max-width(320) 보다 좁아야 "내용이 밀어 올린 폭" 을 관측할 수 있다.
const WIDTH: f32 = 160.0;

const LABELS: MultiSelectLabels<'static> = MultiSelectLabels {
    none: "No status",
    some: "{} selected",
    some_one: "{} selected",
    all: "All statuses",
};

/// 한 줄이 320px 을 확실히 넘는 라벨 20 종 — max-height·max-width 를 동시에 자극한다.
const LONG_OPTIONS: &[&str] = &[
    "Very long option label number 01 that overflows the menu max width",
    "Very long option label number 02 that overflows the menu max width",
    "Very long option label number 03 that overflows the menu max width",
    "Very long option label number 04 that overflows the menu max width",
    "Very long option label number 05 that overflows the menu max width",
    "Very long option label number 06 that overflows the menu max width",
    "Very long option label number 07 that overflows the menu max width",
    "Very long option label number 08 that overflows the menu max width",
    "Very long option label number 09 that overflows the menu max width",
    "Very long option label number 10 that overflows the menu max width",
    "Very long option label number 11 that overflows the menu max width",
    "Very long option label number 12 that overflows the menu max width",
    "Very long option label number 13 that overflows the menu max width",
    "Very long option label number 14 that overflows the menu max width",
    "Very long option label number 15 that overflows the menu max width",
    "Very long option label number 16 that overflows the menu max width",
    "Very long option label number 17 that overflows the menu max width",
    "Very long option label number 18 that overflows the menu max width",
    "Very long option label number 19 that overflows the menu max width",
    "Very long option label number 20 that overflows the menu max width",
];

/// 기존 소비자(workflow 상태 필터) 모양 — 짧은 라벨 6 종.
const SHORT_OPTIONS: &[&str] = &["Waiting", "Ready", "Running", "Done", "Failed", "Canceled"];

fn raw(events: Vec<Event>) -> RawInput {
    RawInput {
        // 메뉴가 화면에 눌려 좁아지지 않도록 넉넉한 화면.
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 1200.0))),
        focused: true,
        events,
        ..Default::default()
    }
}

fn click(p: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(p),
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::default(),
        },
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::default(),
        },
    ]
}

/// 팝업을 연 뒤 안정된 프레임에서 메뉴(Area) rect 를 돌려준다.
fn open_and_measure(theme: &Theme, salt: &str, options: &[&str]) -> Rect {
    open_and_measure_with_trigger(theme, salt, options).1
}

/// [`open_and_measure`] 와 같되 트리거 rect 도 함께 돌려준다.
fn open_and_measure_with_trigger(theme: &Theme, salt: &str, options: &[&str]) -> (Rect, Rect) {
    let ctx = tasty_egui_theme::new_context();
    let mut selected = vec![false; options.len()];
    let mut popup_id = None;
    let mut trigger = Rect::NOTHING;

    let frame = |events: Vec<Event>,
                 selected: &mut Vec<bool>,
                 trigger: &mut Rect,
                 popup_id: &mut Option<egui::Id>| {
        ctx.run_pass(raw(events), |c| {
            c.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let before = ui.cursor().min;
                    multi_select(
                        ui, theme, salt, selected, options, None, &LABELS, None, WIDTH, true,
                    );
                    *trigger =
                        Rect::from_min_size(before, vec2(WIDTH, theme.select_height().value()));
                    *popup_id = Some(multi_select_popup_id(ui, salt));
                })
            });
        })
        .textures_delta
        .clear();
    };

    frame(Vec::new(), &mut selected, &mut trigger, &mut popup_id);
    let center = trigger.center();
    frame(click(center), &mut selected, &mut trigger, &mut popup_id);
    // 팝업이 실제로 배치·측정되도록 두 프레임 더 (첫 프레임의 크기는 추정치다).
    frame(Vec::new(), &mut selected, &mut trigger, &mut popup_id);
    frame(Vec::new(), &mut selected, &mut trigger, &mut popup_id);

    let id = popup_id.expect("팝업 id 가 관측되지 않았다");
    let menu = ctx
        .memory(|m| m.area_rect(id))
        .expect("팝업 Area 가 배치되지 않았다 — 열리지 않았을 가능성");
    (trigger, menu)
}

/// 실제 위젯과 같은 토큰·함수로 프레임 여유를 계산한다.
/// 아래 높이 상한에는 여유가 있어 프레임 계산의 작은 오류까지 검출하지는 못한다.
fn chrome(theme: &Theme) -> f32 {
    tasty_ui_widgets::popup_chrome_width(theme)
}

#[test]
fn long_labels_clamp_the_menu_width() {
    let theme = tasty_themes::mocha_fallback();
    let rect = open_and_measure(&theme, "bounds_long", LONG_OPTIONS);

    // max-width 는 메뉴 **상자 전체**의 상한이다 — 프레임 여유까지 포함해 320 이하.
    let limit = theme.multiselect_menu_max_width().value();
    assert!(
        rect.width() <= limit,
        "긴 라벨이 메뉴 폭을 max-width 밖으로 밀었다: {} > {limit}",
        rect.width()
    );
    // 반대 방향도 고정 — 클램프가 트리거 폭까지 쪼그라뜨리면 라벨이 전부 "…" 가 된다.
    assert!(
        rect.width() > WIDTH,
        "메뉴가 내용에 맞춰 넓어지지 않았다: {} <= {WIDTH}",
        rect.width()
    );
}

#[test]
fn many_options_clamp_the_menu_height() {
    let theme = tasty_themes::mocha_fallback();
    let rect = open_and_measure(&theme, "bounds_many", LONG_OPTIONS);

    // 세로는 ScrollArea 의 max_height 가 **본문** 상한이라 프레임 여유가 더 붙는다.
    let limit = theme.multiselect_menu_max_height().value() + chrome(&theme);
    assert!(
        rect.height() <= limit,
        "옵션 {}개가 메뉴 높이를 max-height 밖으로 밀었다: {} > {limit}",
        LONG_OPTIONS.len(),
        rect.height()
    );
}

#[test]
fn short_option_lists_are_untouched_by_the_clamps() {
    let theme = tasty_themes::mocha_fallback();
    let rect = open_and_measure(&theme, "bounds_short", SHORT_OPTIONS);

    // 폭은 트리거 폭(min-width) 그대로 — 짧은 라벨은 이보다 좁다.
    assert!(
        rect.width() <= WIDTH + chrome(&theme),
        "짧은 라벨 목록의 메뉴가 트리거보다 넓어졌다: {}",
        rect.width()
    );
    // 높이는 max-height 근처에도 못 간다(6행 × ~20px).
    assert!(
        rect.height() < theme.multiselect_menu_max_height().value(),
        "6행짜리 메뉴가 max-height 에 닿았다: {}",
        rect.height()
    );
}

/// 다중 선택과 자동 완성 목록이 같은 높이 상한을 사용하는지 확인한다.
#[test]
fn menu_max_height_reuses_the_autocomplete_value() {
    let theme = tasty_themes::mocha_fallback();
    assert_eq!(
        theme.multiselect_menu_max_height(),
        theme.autocomplete_max_height()
    );
}

/// 메뉴는 트리거 아래 `multiselect-menu-gap` 만큼 떨어져 열린다(시안 top: 100% + gap).
#[test]
fn the_menu_opens_one_gap_below_the_trigger() {
    let theme = tasty_themes::mocha_fallback();
    let (trigger, menu) = open_and_measure_with_trigger(&theme, "bounds_gap", SHORT_OPTIONS);
    let gap = menu.top() - trigger.bottom();
    assert!(
        (gap - theme.multiselect_menu_gap().value()).abs() < 0.5,
        "트리거와 메뉴 사이가 menu-gap 이 아니다: {gap}"
    );
}
