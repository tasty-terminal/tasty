//! 그림 사각형, 길이 입력 해석, 메뉴의 키 계약, 섹션의 조작과 창 상태를 검사한다.

use super::*;
use tasty_settings::{BarsSettings, WidgetLength};
use tasty_type_appearance::theme::Theme;

fn theme() -> Theme {
    let mut theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
    theme.reduced_motion = true;
    theme
}

fn copy(key: &str) -> String {
    key.to_string()
}

fn view_with(on: [bool; 4], corners: [BarEdge; 4]) -> BarsView {
    let mut view = BarsView::from_settings(&BarsSettings::default());
    for (edge, on) in view.edges.iter_mut().zip(on) {
        edge.on = on;
    }
    view.corners = corners;
    view
}

const SIDES: [BarEdge; 4] = [BarEdge::Left, BarEdge::Right, BarEdge::Left, BarEdge::Right];
const BANDS: [BarEdge; 4] = [BarEdge::Top, BarEdge::Top, BarEdge::Bottom, BarEdge::Bottom];

fn outer() -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 240.0))
}

/// 모서리는 그 모서리를 가진 바가 차지한다. 한쪽 바가 꺼졌으면 켜진 바가 차지하고, 꺼진 슬롯은 차지하지 않는다(정본
/// `takes`). 네 모서리 × 켜짐 조합 전부를 본다.
#[test]
fn a_corner_goes_to_its_owner_or_to_the_bar_that_is_on() {
    let th = theme();
    for bits in 0..16u8 {
        let on = [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0];
        for owners in [SIDES, BANDS] {
            let view = view_with(on, owners);
            let layout = picture_layout(&th, outer(), &view);
            for corner in BarCorner::ORDER {
                let (band, side) = corner.edges();
                let rect = |e: BarEdge| layout.edges[edge_index(e)];
                let corner_x = if side == BarEdge::Left {
                    rect(BarEdge::Left).left()
                } else {
                    rect(BarEdge::Right).right()
                };
                let corner_y = if band == BarEdge::Top {
                    rect(BarEdge::Top).top()
                } else {
                    rect(BarEdge::Bottom).bottom()
                };
                let band_on = view.edge(band).on;
                let side_on = view.edge(side).on;
                let owner = view.corner_owner(corner);
                // 상·하 바가 모서리 칸까지 닿는지.
                let band_reaches = if side == BarEdge::Left {
                    (rect(band).left() - corner_x).abs() < 0.5
                } else {
                    (rect(band).right() - corner_x).abs() < 0.5
                };
                let side_reaches = if band == BarEdge::Top {
                    (rect(side).top() - corner_y).abs() < 0.5
                } else {
                    (rect(side).bottom() - corner_y).abs() < 0.5
                };
                let band_takes = band_on && (owner == band || !side_on);
                let side_takes = side_on && (owner == side || !band_on);
                assert_eq!(
                    band_reaches, band_takes,
                    "{on:?} {owners:?} {corner:?} band"
                );
                assert_eq!(
                    side_reaches, side_takes,
                    "{on:?} {owners:?} {corner:?} side"
                );
                // 모서리 버튼은 두 바가 모두 켜졌을 때만.
                assert_eq!(
                    layout.corners[corner_index(corner)].is_some(),
                    band_on && side_on,
                    "{on:?} {corner:?} button"
                );
            }
        }
    }
}

/// 꺼진 변은 `bars-picture-off` 두께의 슬롯이고, 켜진 사이드바는 폭 단계, 켜진 상·하 바는 band 두께다.
#[test]
fn an_off_edge_is_a_thin_slot() {
    let th = theme();
    let mut view = view_with([true, false, true, true], SIDES);
    view.edges[2].width = "wide".to_string();
    let layout = picture_layout(&th, outer(), &view);
    assert_eq!(
        layout.edges[edge_index(BarEdge::Top)].height(),
        th.bars_picture_off().value()
    );
    assert_eq!(
        layout.edges[edge_index(BarEdge::Bottom)].height(),
        th.bars_picture_band().value()
    );
    assert_eq!(
        layout.edges[edge_index(BarEdge::Left)].width(),
        th.bars_picture_sidebar_medium().value()
    );
    assert_eq!(
        layout.edges[edge_index(BarEdge::Right)].width(),
        th.bars_picture_sidebar_wide().value()
    );
    assert_eq!(
        layout.titlebar.height(),
        th.bars_picture_titlebar_height().value()
    );
}

/// 길이 입력: 숫자만 범위에 넣어 쓰고, 나머지는 초안을 바꾸지 않는다(정본 보고 14절 표).
#[test]
fn the_length_field_takes_whole_digits_alone() {
    assert_eq!(parse_length("0"), Some(1));
    assert_eq!(parse_length(""), None);
    assert_eq!(parse_length("12a"), None);
    assert_eq!(parse_length("-3"), None);
    assert_eq!(parse_length("120"), Some(120));
    assert_eq!(parse_length("007"), Some(7));
    assert_eq!(parse_length("9000"), Some(8192));
    assert_eq!(parse_length("99999999999999999999999"), Some(8192));
}

fn entry(key: &str, enabled: bool) -> MenuEntry {
    MenuEntry {
        key: key.to_string(),
        label: key.to_string(),
        icon: None,
        dot: false,
        reason: (!enabled).then(|| "no".to_string()),
    }
}

fn press(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn keys_once(
    events: Vec<egui::Event>,
    entries: &[MenuEntry],
    active: &mut Option<usize>,
) -> Option<MenuOutcome> {
    let ctx = tasty_egui_theme::new_context();
    let mut out = None;
    // 출력 도형은 읽지 않는다. 시험은 함수가 돌려준 값과 창 상태만 본다.
    ctx.run_pass(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    out = menu_keys(ui, entries, active);
                })
            });
        },
    )
    .textures_delta
    .clear();
    out
}

/// 메뉴 키: 처음 활성은 첫 사용 가능 항목, Up·Down은 비활성을 건너뛰고 끝에서 멈춘다. Enter·Space는 고르고 Escape는
/// 버튼에 포커스를 돌려주며 닫는다. Tab은 닫기만 한다.
#[test]
fn the_menu_keys_move_over_enabled_items() {
    let entries = [
        entry("a", false),
        entry("b", true),
        entry("c", false),
        entry("d", true),
    ];
    let mut active = None;
    assert_eq!(keys_once(vec![], &entries, &mut active), None);
    assert_eq!(active, Some(1));
    keys_once(vec![press(egui::Key::ArrowDown)], &entries, &mut active);
    assert_eq!(active, Some(3));
    keys_once(vec![press(egui::Key::ArrowDown)], &entries, &mut active);
    assert_eq!(active, Some(3));
    keys_once(vec![press(egui::Key::ArrowUp)], &entries, &mut active);
    assert_eq!(active, Some(1));
    keys_once(vec![press(egui::Key::ArrowUp)], &entries, &mut active);
    assert_eq!(active, Some(1));
    assert_eq!(
        keys_once(vec![press(egui::Key::Enter)], &entries, &mut active),
        Some(MenuOutcome::Pick(1))
    );
    assert_eq!(
        keys_once(vec![press(egui::Key::Space)], &entries, &mut active),
        Some(MenuOutcome::Pick(1))
    );
    assert_eq!(
        keys_once(vec![press(egui::Key::Escape)], &entries, &mut active),
        Some(MenuOutcome::Close { refocus: true })
    );
    assert_eq!(
        keys_once(vec![press(egui::Key::Tab)], &entries, &mut active),
        Some(MenuOutcome::Close { refocus: false })
    );
    // 사용 가능한 항목이 없으면 Enter가 아무것도 고르지 않는다.
    let none = [entry("a", false), entry("b", false)];
    let mut active = None;
    assert_eq!(
        keys_once(vec![press(egui::Key::Enter)], &none, &mut active),
        None
    );
}

fn pane_once(
    view: &BarsView,
    state: &mut BarsPaneState,
    frame: BarsFrame<'_>,
    events: Vec<egui::Event>,
) -> Vec<BarsAction> {
    let ctx = tasty_egui_theme::new_context();
    pane_on(&ctx, view, state, frame, events)
}

/// `pane_once`와 같되 주어진 컨텍스트에서 한 패스를 돈다. 여러 패스에 걸친 포인터·키 시험이 쓴다.
fn pane_on(
    ctx: &egui::Context,
    view: &BarsView,
    state: &mut BarsPaneState,
    frame: BarsFrame<'_>,
    events: Vec<egui::Event>,
) -> Vec<BarsAction> {
    let th = theme();
    tasty_egui_theme::apply_theme_to_egui(&th, ctx);
    let mut actions = Vec::new();
    let props = BarsPaneProps {
        view,
        copy: &copy,
        lang: "en",
        plugin_widgets: &[],
        frame,
    };
    // 출력 도형은 읽지 않는다. 시험은 함수가 돌려준 값과 창 상태만 본다.
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 900.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    actions = draw_bars_pane(ui, &th, &props, state);
                })
            });
        },
    )
    .textures_delta
    .clear();
    actions
}

/// Add widget 메뉴가 열린 기본 배치: 로고·워크스페이스·알림이 이미 놓여 비활성이고, 첫 사용 가능 항목인 도구 모음을
/// Enter로 고르면 도구 모음을 놓고 포커스를 Add widget으로 돌려준다.
#[test]
fn enter_in_add_widget_places_the_first_enabled_item() {
    let view = BarsView::from_settings(&BarsSettings::default());
    let mut state = BarsPaneState {
        menu: Some((OpenMenu::AddWidget, None)),
        ..Default::default()
    };
    let actions = pane_once(
        &view,
        &mut state,
        BarsFrame::default(),
        vec![press(egui::Key::Enter)],
    );
    assert_eq!(actions, vec![BarsAction::Add(Some(WidgetKind::Toolbar))]);
    assert_eq!(state.menu, None);
    assert_eq!(state.focus, Some(FocusTarget::AddWidget));
}

/// Move to의 대상: 위·아래 바가 켜졌어도 워크스페이스는 "사이드바만", 꺼진 오른쪽 사이드바는 "바 꺼짐"이 먼저다. 로고는
/// 켜진 위 바로 간다. Escape는 메뉴만 닫고 그 행의 Move to로 포커스를 돌려준다.
#[test]
fn move_to_names_why_a_bar_cannot_take_the_widget() {
    let mut settings = BarsSettings::default();
    settings.top.on = true;
    let view = BarsView::from_settings(&settings);
    let props = BarsPaneProps {
        view: &view,
        copy: &copy,
        lang: "en",
        plugin_widgets: &[],
        frame: BarsFrame::default(),
    };
    let workspaces =
        super::pane::move_entries(&props, BarEdge::Left, &view.edges[0].widgets[1].widget);
    let reasons: Vec<Option<String>> = workspaces.iter().map(|(e, _)| e.reason.clone()).collect();
    assert_eq!(
        reasons,
        vec![
            Some("settings.bars.reason_sidebars_only".to_string()),
            Some("settings.bars.reason_bar_off".to_string()),
            Some("settings.bars.reason_bar_off".to_string()),
        ]
    );
    let mut state = BarsPaneState {
        menu: Some((OpenMenu::MoveTo("logo".to_string()), None)),
        ..Default::default()
    };
    let actions = pane_once(
        &view,
        &mut state,
        BarsFrame::default(),
        vec![press(egui::Key::Enter)],
    );
    assert_eq!(
        actions,
        vec![BarsAction::MoveTo {
            row: 0,
            to: BarEdge::Top
        }]
    );
    assert_eq!(state.focus, Some(FocusTarget::MoveTo(0)));
    let mut state = BarsPaneState {
        menu: Some((OpenMenu::MoveTo("workspaces".to_string()), None)),
        ..Default::default()
    };
    let actions = pane_once(
        &view,
        &mut state,
        BarsFrame::default(),
        vec![press(egui::Key::Escape)],
    );
    assert!(actions.is_empty());
    assert_eq!(state.menu, None);
    assert_eq!(state.focus, Some(FocusTarget::MoveTo(1)));
}

/// 마지막 위젯을 Move to로 옮기면 같은 자리를 이어받는 행이 없으니 포커스는 앞 행이 아니라 Add widget으로 간다.
#[test]
fn moving_the_last_widget_sends_the_focus_to_add_widget() {
    let mut settings = BarsSettings::default();
    settings.top.on = true;
    let view = BarsView::from_settings(&settings);
    let last = view.edges[0].widgets.len() - 1;
    assert!(
        last > 0,
        "the default left sidebar holds more than one widget"
    );
    let mut state = BarsPaneState {
        menu: Some((
            OpenMenu::MoveTo(view.edges[0].widgets[last].widget.identity()),
            None,
        )),
        ..Default::default()
    };
    let actions = pane_once(
        &view,
        &mut state,
        BarsFrame::default(),
        vec![press(egui::Key::Enter)],
    );
    assert_eq!(
        actions,
        vec![BarsAction::MoveTo {
            row: last,
            to: BarEdge::Top
        }]
    );
    assert_eq!(state.focus, Some(FocusTarget::AddWidget));
}

/// 포인터가 메뉴 행 위에 머무는 동안 방향키로 바꾼 활성은 hover가 덮지 않는다. 포인터가 둘째 행(Right)에 들어가
/// 활성이 된 뒤 포인터를 고정한 채 ↑·Enter를 넣으면 첫 항목(Top)이 골라진다.
#[test]
fn a_resting_pointer_does_not_undo_the_arrow_keys() {
    let mut settings = BarsSettings::default();
    settings.top.on = true;
    settings.right.on = true;
    settings.bottom.on = true;
    let view = BarsView::from_settings(&settings);
    let last = view.edges[0].widgets.len() - 1;
    let mut state = BarsPaneState {
        menu: Some((
            OpenMenu::MoveTo(view.edges[0].widgets[last].widget.identity()),
            None,
        )),
        ..Default::default()
    };
    let ctx = tasty_egui_theme::new_context();
    let run = |state: &mut BarsPaneState, events| {
        pane_on(&ctx, &view, state, BarsFrame::default(), events)
    };
    run(
        &mut state,
        vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))],
    );
    // 영역은 처음 나타난 패스에 크기만 재고 누름을 받지 않는다. 한 패스 더 그려 행이 hover를 받게 한다.
    run(&mut state, vec![]);
    assert_eq!(state.menu.as_ref().map(|m| m.1), Some(Some(0)));
    let panel = ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Foreground)
            .find_map(|l| m.area_rect(l.id))
    });
    let panel = panel.expect("the Move to panel is open");
    // 세 항목(Top·Right·Bottom)이 패널 안 여백과 테두리 안쪽을 같은 높이로 나눈다. 둘째 행의 가운데.
    let th = theme();
    let inset = th.spacing_xs.value() + th.border_width.value();
    let row_h = (panel.height() - inset * 2.0) / 3.0;
    let at = egui::pos2(panel.center().x, panel.top() + inset + row_h * 1.5);
    run(&mut state, vec![egui::Event::PointerMoved(at)]);
    run(&mut state, vec![]);
    assert_eq!(state.menu.as_ref().map(|m| m.1), Some(Some(1)));
    run(&mut state, vec![press(egui::Key::ArrowUp)]);
    assert_eq!(state.menu.as_ref().map(|m| m.1), Some(Some(0)));
    let actions = run(&mut state, vec![press(egui::Key::Enter)]);
    assert_eq!(
        actions,
        vec![BarsAction::MoveTo {
            row: last,
            to: BarEdge::Top
        }]
    );
}

/// 메뉴를 어떻게 열었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    No,
    ByPointer,
    ByKeys,
}

fn key_with(key: egui::Key, shift: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        },
    }
}

fn click(at: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(at), button(true), button(false)]
}

/// `target` 버튼의 메뉴를 `opened`대로 연 뒤(포인터로 열 때는 버튼의 포커스를 먼저 놓는다) ↓·↑·↓를 넣고 Tab(`shift`면
/// Shift+Tab) 한 번과 빈 패스 하나를 그린다. (버튼 id, 그 뒤 egui 포커스)를 돌려준다. 메뉴를 열지 않으면 버튼에서 바로
/// Tab을 넣는 대조다.
fn tab_around_menu(
    target: FocusTarget,
    opened: Opened,
    shift: bool,
) -> (egui::Id, Option<egui::Id>) {
    let mut settings = BarsSettings::default();
    settings.top.on = true;
    let view = BarsView::from_settings(&settings);
    let mut state = BarsPaneState {
        focus: Some(target),
        ..Default::default()
    };
    let ctx = tasty_egui_theme::new_context();
    let run = |state: &mut BarsPaneState, events: Vec<egui::Event>| {
        pane_on(&ctx, &view, state, BarsFrame::default(), events);
    };
    let focused = || ctx.memory(|m| m.focused());
    run(&mut state, vec![]);
    run(&mut state, vec![]);
    let button = focused().expect("the button takes the focus");
    match opened {
        Opened::No => {}
        Opened::ByKeys => run(&mut state, vec![press(egui::Key::Enter)]),
        Opened::ByPointer => {
            ctx.memory_mut(|m| m.surrender_focus(button));
            run(&mut state, vec![]);
            assert_eq!(focused(), None);
            let at = ctx
                .read_response(button)
                .expect("the button is drawn")
                .rect
                .center();
            run(&mut state, click(at));
        }
    }
    if opened != Opened::No {
        assert!(state.menu.is_some(), "{opened:?} opens the menu");
        // 새 패널 영역의 크기 재기 패스를 지난다.
        run(&mut state, vec![]);
        for key in [
            egui::Key::ArrowDown,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
        ] {
            run(&mut state, vec![press(key)]);
            assert_eq!(
                focused(),
                Some(button),
                "{opened:?} {key:?} stays on the button"
            );
        }
        assert!(state.menu.is_some(), "the arrow keys keep the menu open");
    }
    run(&mut state, vec![key_with(egui::Key::Tab, shift)]);
    run(&mut state, vec![]);
    assert_eq!(state.menu, None, "Tab closes the menu");
    (button, focused())
}

/// Add widget·Move to 메뉴를 포인터로 열었든 키보드로 열었든, 메뉴 안에서 ↑·↓를 쓴 뒤의 Tab·Shift+Tab은 메뉴를 닫고 메뉴를
/// 연 버튼 바로 옆 컨트롤(메뉴를 열지 않은 버튼에서 같은 키를 넣은 자리)에 닿는다.
#[test]
fn tab_after_a_bars_menu_moves_from_its_button() {
    for target in [FocusTarget::AddWidget, FocusTarget::MoveTo(1)] {
        for shift in [false, true] {
            let (button, plain) = tab_around_menu(target, Opened::No, shift);
            assert!(
                plain.is_some() && plain != Some(button),
                "Tab leaves the button"
            );
            for opened in [Opened::ByPointer, Opened::ByKeys] {
                let (again, after) = tab_around_menu(target, opened, shift);
                assert_eq!(again, button);
                assert_eq!(after, plain, "{target:?} {opened:?} shift={shift}");
            }
        }
    }
}

/// 메뉴는 행 위치가 아니라 위젯 정체에 열린다: 그 위젯이 이 변에서 사라지면(다른 변으로 옮겨지거나 지워짐) 메뉴는
/// 다른 행에 열리지 않고 닫힌다.
#[test]
fn a_menu_on_a_widget_that_left_the_bar_closes() {
    let mut settings = BarsSettings::default();
    settings.remove_widget(BarEdge::Left, 0);
    let view = BarsView::from_settings(&settings);
    let mut state = BarsPaneState {
        menu: Some((OpenMenu::MoveTo("logo".to_string()), Some(0))),
        typed: Some(("logo".to_string(), "12".to_string())),
        ..Default::default()
    };
    let actions = pane_once(&view, &mut state, BarsFrame::default(), vec![]);
    assert!(actions.is_empty());
    assert_eq!(state.menu, None);
    // 편집 글자는 그 위젯의 것이라 다른 행에 보이지 않는다(포커스가 없으니 다음 패스에 버려진다).
    assert_eq!(state.typed, None);
}

/// Add widget 항목: 위 바에서 워크스페이스는 "사이드바만", 로고는 "이미 놓임", 도구 모음은 다음 번호로 언제나 놓인다.
#[test]
fn add_widget_on_the_top_bar_keeps_the_refused_items() {
    let view = BarsView::from_settings(&BarsSettings::default());
    let props = BarsPaneProps {
        view: &view,
        copy: &copy,
        lang: "en",
        plugin_widgets: &["k8s-lens"],
        frame: BarsFrame::default(),
    };
    let entries = super::pane::add_entries(&props, BarEdge::Top);
    let rows: Vec<(String, Option<String>)> = entries
        .iter()
        .map(|(e, _)| (e.key.clone(), e.reason.clone()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                "logo".to_string(),
                Some("settings.bars.reason_placed".to_string())
            ),
            (
                "workspaces".to_string(),
                Some("settings.bars.reason_sidebars_only".to_string())
            ),
            (
                "notifications".to_string(),
                Some("settings.bars.reason_placed".to_string())
            ),
            ("k8s-lens".to_string(), None),
            ("toolbar".to_string(), None),
        ]
    );
    assert_eq!(entries[4].0.label, "settings.bars.widget_toolbar");
}

/// 고정 프레임은 창 상태를 읽지도 쓰지도 않는다.
#[test]
fn a_pinned_frame_leaves_the_window_state_alone() {
    let view = BarsView::from_settings(&BarsSettings::default());
    let mut state = BarsPaneState::default();
    let actions = pane_once(
        &view,
        &mut state,
        BarsFrame {
            add_open: true,
            tip: Some("logo"),
            ..Default::default()
        },
        vec![press(egui::Key::Enter)],
    );
    assert!(actions.is_empty());
    assert_eq!(state, BarsPaneState::default());
}

/// 그림 값은 해석 함수로 읽는다: 기본 배치의 왼쪽 사이드바 네 위젯과 길이.
#[test]
fn the_view_reads_the_resolved_settings() {
    let view = BarsView::from_settings(&BarsSettings::default());
    let left: Vec<(String, WidgetLength)> = view.edges[0]
        .widgets
        .iter()
        .map(|w| (w.widget.identity(), w.length))
        .collect();
    assert_eq!(
        left,
        vec![
            ("logo".to_string(), WidgetLength::Px(40)),
            ("workspaces".to_string(), WidgetLength::Fill),
            ("notifications".to_string(), WidgetLength::Px(60)),
            ("toolbar:1".to_string(), WidgetLength::Px(120)),
        ]
    );
    assert!(!view.edges[2].on);
    assert_eq!(view.next_toolbar, 2);
}

/// 도구 모음 번호는 마지막 유효 번호(`i32::MAX`)까지 Add widget에 나오고 놓을 수 있다. 그 번호를 쓰면 다음 번호는 소진
/// 값이라 Add widget에 새 도구 모음이 나오지 않는다.
#[test]
fn add_widget_offers_a_toolbar_up_to_the_last_number() {
    let mut settings = BarsSettings::default();
    settings.top.on = true;
    settings.next_toolbar = tasty_settings::TOOLBAR_NUMBER_MAX;
    let toolbar_entry = |settings: &BarsSettings| {
        let view = BarsView::from_settings(settings);
        let props = BarsPaneProps {
            view: &view,
            copy: &copy,
            lang: "en",
            plugin_widgets: &[],
            frame: BarsFrame::default(),
        };
        super::pane::add_entries(&props, BarEdge::Top)
            .into_iter()
            .find(|(_, kind)| *kind == Some(WidgetKind::Toolbar))
            .map(|(e, _)| e)
    };
    let last = toolbar_entry(&settings).expect("the last number is offered");
    assert!(last.reason.is_none());
    let placed = settings
        .add_widget(
            BarEdge::Top,
            WidgetKind::Toolbar,
            &tasty_settings::no_content,
        )
        .expect("the last number is placed");
    assert_eq!(placed.n, Some(i32::MAX));
    assert!(
        toolbar_entry(&settings).is_none(),
        "no toolbar is offered once the numbers run out"
    );
}
