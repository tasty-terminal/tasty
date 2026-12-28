use super::*;
use crate::BarWidgetSettings;

fn kinds(bars: &BarsSettings, edge: BarEdge) -> Vec<(WidgetKind, WidgetLength, Option<i32>)> {
    bars.resolve()
        .edge(edge)
        .iter()
        .map(|w| (w.kind, w.length, w.n))
        .collect()
}

fn with_top_on() -> BarsSettings {
    let mut bars = BarsSettings::default();
    bars.set_bar_on(BarEdge::Top, true);
    bars.set_bar_on(BarEdge::Right, true);
    bars
}

/// 고정 길이 입력은 1 ~ 8192에 넣는다: 0은 1, 9000은 8192(정본 `clampLength`).
#[test]
fn a_length_is_kept_inside_one_to_8192() {
    assert_eq!(clamp_length(0), 1);
    assert_eq!(clamp_length(-5), 1);
    assert_eq!(clamp_length(120), 120);
    assert_eq!(clamp_length(9000), 8192);
    let mut bars = BarsSettings::default();
    bars.set_widget_length(BarEdge::Left, 0, WidgetLength::Px(9000));
    bars.set_widget_length(BarEdge::Left, 2, WidgetLength::Px(0));
    let left = kinds(&bars, BarEdge::Left);
    assert_eq!(left[0].1, WidgetLength::Px(8192));
    assert_eq!(left[2].1, WidgetLength::Px(1));
}

/// 채우기는 사이드바의 워크스페이스만 받는다. 고정을 고르면 그 축의 고정 시작 길이(워크스페이스 240)다.
#[test]
fn fill_is_for_a_sidebar_workspaces_alone() {
    let mut bars = BarsSettings::default();
    bars.set_widget_length(BarEdge::Left, 0, WidgetLength::Fill);
    assert_eq!(kinds(&bars, BarEdge::Left)[0].1, WidgetLength::Px(40));
    bars.choose_widget_length(BarEdge::Left, 1, LengthChoice::Fixed, &no_content);
    assert_eq!(kinds(&bars, BarEdge::Left)[1].1, WidgetLength::Px(240));
    bars.choose_widget_length(BarEdge::Left, 1, LengthChoice::Fill, &no_content);
    assert_eq!(kinds(&bars, BarEdge::Left)[1].1, WidgetLength::Fill);
}

/// 옮기기: 같은 축이면 길이를 지키고, 다른 축이면 그 축의 시작 길이, 채우기는 다른 사이드바에서도 채우기다.
#[test]
fn moving_keeps_the_length_on_the_same_axis_and_restarts_across() {
    let mut bars = with_top_on();
    bars.set_widget_length(BarEdge::Left, 0, WidgetLength::Px(52));
    // 로고(52)를 오른쪽 사이드바로: 같은 축이라 52.
    assert!(bars.move_widget_to(BarEdge::Left, 0, BarEdge::Right, &no_content));
    assert_eq!(
        kinds(&bars, BarEdge::Right),
        vec![(WidgetKind::Logo, WidgetLength::Px(52), None)]
    );
    // 오른쪽에서 위로: 다른 축이라 가로 시작 길이 100.
    assert!(bars.move_widget_to(BarEdge::Right, 0, BarEdge::Top, &no_content));
    assert_eq!(
        kinds(&bars, BarEdge::Top),
        vec![(WidgetKind::Logo, WidgetLength::Px(100), None)]
    );
    // 위에서 왼쪽으로: 다시 세로 시작 길이 40, 목록 끝에.
    assert!(bars.move_widget_to(BarEdge::Top, 0, BarEdge::Left, &no_content));
    assert_eq!(
        kinds(&bars, BarEdge::Left).last().copied(),
        Some((WidgetKind::Logo, WidgetLength::Px(40), None))
    );
    // 위에서 아래로: 같은 가로 축이어도 짧게 고친 길이(1)를 버리고 가로 시작 길이 100.
    bars.set_bar_on(BarEdge::Bottom, true);
    assert!(bars.move_widget_to(BarEdge::Left, 3, BarEdge::Top, &no_content));
    let top = kinds(&bars, BarEdge::Top).len() - 1;
    bars.set_widget_length(BarEdge::Top, top, WidgetLength::Px(1));
    let wide = |_: WidgetKind, _: &[String]| 130.0;
    assert!(bars.move_widget_to(BarEdge::Top, top, BarEdge::Bottom, &wide));
    assert_eq!(
        kinds(&bars, BarEdge::Bottom).last().map(|w| w.1),
        Some(WidgetLength::Px(132)),
        "the across start takes the longer of the table and the content"
    );
    // 채우기 워크스페이스를 오른쪽 사이드바로: 채우기.
    assert!(bars.move_widget_to(BarEdge::Left, 0, BarEdge::Right, &no_content));
    assert_eq!(
        kinds(&bars, BarEdge::Right),
        vec![(WidgetKind::Workspaces, WidgetLength::Fill, None)]
    );
}

/// 옮길 수 없는 대상: 꺼진 바가 먼저이고, 켜진 상·하 바는 워크스페이스에 "사이드바만"이다. 막히면 그대로다.
#[test]
fn a_move_names_the_bar_off_before_sidebars_only() {
    let mut bars = BarsSettings::default();
    assert_eq!(
        bars.move_refusal(WidgetKind::Workspaces, BarEdge::Top),
        Some(PlaceRefusal::BarOff)
    );
    assert_eq!(
        bars.move_refusal(WidgetKind::Logo, BarEdge::Top),
        Some(PlaceRefusal::BarOff)
    );
    bars.set_bar_on(BarEdge::Top, true);
    assert_eq!(
        bars.move_refusal(WidgetKind::Workspaces, BarEdge::Top),
        Some(PlaceRefusal::SidebarsOnly)
    );
    assert_eq!(bars.move_refusal(WidgetKind::Logo, BarEdge::Top), None);
    let before = bars.clone();
    assert!(!bars.move_widget_to(BarEdge::Left, 1, BarEdge::Top, &no_content));
    assert!(!bars.move_widget_to(BarEdge::Left, 0, BarEdge::Bottom, &no_content));
    assert_eq!(bars, before);
}

/// 가로 시작 길이는 표 길이와 잰 내용 길이(4px로 올림) 중 큰 값이다. 세로는 표 길이다.
#[test]
fn an_across_start_takes_the_longer_of_the_table_and_the_content() {
    let wide = |kind: WidgetKind, items: &[String]| match kind {
        WidgetKind::Toolbar => 380.0 + items.len() as f32,
        _ => 10.0,
    };
    let items = ["tools", "plugins", "accounts", "settings"].map(str::to_string);
    assert_eq!(
        start_length(WidgetKind::Toolbar, BarEdge::Top, &wide, &items),
        WidgetLength::Px(384)
    );
    assert_eq!(
        start_length(WidgetKind::Toolbar, BarEdge::Top, &no_content, &items),
        WidgetLength::Px(376)
    );
    assert_eq!(
        start_length(WidgetKind::Logo, BarEdge::Bottom, &wide, &[]),
        WidgetLength::Px(100)
    );
    assert_eq!(
        start_length(WidgetKind::Toolbar, BarEdge::Left, &wide, &items),
        WidgetLength::Px(120)
    );
    // 도구 모음 1을 위로 옮기면 그 항목으로 잰다.
    let mut bars = with_top_on();
    assert!(bars.move_widget_to(BarEdge::Left, 3, BarEdge::Top, &wide));
    assert_eq!(
        kinds(&bars, BarEdge::Top),
        vec![(WidgetKind::Toolbar, WidgetLength::Px(384), Some(1))]
    );
}

/// 더하기: 도구 모음은 다음 번호와 빈 항목 목록을 받고, 한 번만 놓는 종류는 어디든 놓였으면 막힌다. 워크스페이스는
/// 상·하 바에 막힌다. 꺼진 바에는 아무것도 놓지 않는다.
#[test]
fn adding_numbers_a_toolbar_and_refuses_a_placed_widget() {
    let mut bars = with_top_on();
    assert_eq!(
        bars.add_refusal(BarEdge::Top, WidgetKind::Logo),
        Some(PlaceRefusal::Placed)
    );
    assert_eq!(
        bars.add_refusal(BarEdge::Top, WidgetKind::Workspaces),
        Some(PlaceRefusal::SidebarsOnly)
    );
    assert_eq!(bars.add_refusal(BarEdge::Top, WidgetKind::Toolbar), None);
    let added = bars.add_widget(BarEdge::Top, WidgetKind::Toolbar, &no_content);
    assert_eq!(
        added,
        Some(BarWidget {
            kind: WidgetKind::Toolbar,
            length: WidgetLength::Px(376),
            n: Some(2)
        })
    );
    assert_eq!(bars.next_toolbar, 3);
    assert_eq!(bars.toolbars.get("2"), Some(&Vec::new()));
    assert_eq!(
        bars.add_widget(BarEdge::Top, WidgetKind::Logo, &no_content),
        None
    );
    assert_eq!(
        bars.add_widget(BarEdge::Bottom, WidgetKind::Toolbar, &no_content),
        None
    );
    // 로고를 지우면 다시 놓을 수 있다.
    bars.remove_widget(BarEdge::Left, 0);
    assert_eq!(bars.add_refusal(BarEdge::Top, WidgetKind::Logo), None);
    assert!(
        bars.add_widget(BarEdge::Top, WidgetKind::Logo, &no_content)
            .is_some()
    );
}

/// 도구 모음을 지우면 그 항목도 지운다. 다시 더하면 새 번호, 빈 목록이다.
#[test]
fn removing_a_toolbar_drops_its_items() {
    let mut bars = BarsSettings::default();
    bars.remove_widget(BarEdge::Left, 3);
    assert!(bars.toolbars.is_empty());
    assert_eq!(bars.next_toolbar, 2);
    let added = bars.add_widget(BarEdge::Left, WidgetKind::Toolbar, &no_content);
    assert_eq!(added.and_then(|w| w.n), Some(2));
    assert_eq!(bars.toolbars.get("2"), Some(&Vec::new()));
    assert!(!bars.toolbars.contains_key("1"));
}

/// 맞바꾸기와 범위 밖 위치는 그대로다.
#[test]
fn swapping_two_rows_changes_their_order_alone() {
    let mut bars = BarsSettings::default();
    bars.swap_widgets(BarEdge::Left, 0, 1);
    let left = kinds(&bars, BarEdge::Left);
    assert_eq!(left[0].0, WidgetKind::Workspaces);
    assert_eq!(left[1].0, WidgetKind::Logo);
    let before = bars.clone();
    bars.swap_widgets(BarEdge::Left, 3, 4);
    bars.remove_widget(BarEdge::Left, 9);
    assert_eq!(bars, before);
}

/// 모서리는 그 모서리에서 만나는 변에게만 준다. 기본은 사이드바다.
#[test]
fn a_corner_goes_to_one_of_its_two_bars() {
    let mut bars = BarsSettings::default();
    assert_eq!(bars.corner_owner(BarCorner::TopLeft), BarEdge::Left);
    bars.set_corner(BarCorner::TopLeft, BarEdge::Top);
    assert_eq!(bars.corner_owner(BarCorner::TopLeft), BarEdge::Top);
    assert_eq!(bars.corners.top_left, "top");
    bars.set_corner(BarCorner::BottomRight, BarEdge::Left);
    assert_eq!(bars.corner_owner(BarCorner::BottomRight), BarEdge::Right);
}

/// 조작은 해석한 값을 디스크 꼴로 쓴다: 손으로 쓴 꼴(길이 없음, 모르는 종류)이 조작한 순간에 고쳐진다.
#[test]
fn an_edit_writes_the_resolved_lists() {
    let mut bars = BarsSettings::default();
    bars.top.on = true;
    bars.top.widgets = vec![
        BarWidgetSettings {
            kind: "clock".to_string(),
            length: None,
            n: None,
        },
        BarWidgetSettings {
            kind: "notifications".to_string(),
            length: None,
            n: None,
        },
    ];
    bars.left.widgets.remove(2);
    bars.swap_widgets(BarEdge::Top, 0, 0);
    assert_eq!(bars.top.widgets[0].kind, "clock");
    bars.set_widget_length(BarEdge::Top, 0, WidgetLength::Px(300));
    assert_eq!(
        bars.top.widgets,
        vec![BarWidgetSettings::new(
            WidgetKind::Notifications,
            WidgetLength::Px(300)
        )]
    );
}

/// 켬·폭·모서리도 조작이 성공하면 해석한 목록을 디스크 꼴로 쓴다. 같은 손 쓴 꼴에서 무시된 조작(상·하 바의 폭,
/// 만나지 않는 변의 모서리)은 아무것도 쓰지 않는다.
#[test]
fn on_width_and_corner_edits_write_the_resolved_lists() {
    let hand_written = || {
        let mut bars = BarsSettings::default();
        bars.top.widgets = vec![
            BarWidgetSettings {
                kind: "clock".to_string(),
                length: None,
                n: None,
            },
            BarWidgetSettings {
                kind: "toolbar".to_string(),
                length: None,
                n: None,
            },
        ];
        bars
    };
    let untouched = hand_written();
    let mut ignored = hand_written();
    ignored.set_sidebar_width(BarEdge::Top, "wide");
    ignored.set_corner(BarCorner::TopLeft, BarEdge::Bottom);
    assert_eq!(ignored, untouched, "an ignored edit writes nothing");
    let resolved_top = |bars: &BarsSettings| {
        assert!(
            bars.top
                .widgets
                .iter()
                .all(|w| w.kind != "clock" && w.length.is_some()),
            "{:?}",
            bars.top.widgets
        );
        assert_eq!(
            bars.top
                .widgets
                .iter()
                .find(|w| w.kind == "toolbar")
                .and_then(|w| w.n),
            Some(2),
            "the toolbar without a number takes the next one"
        );
    };
    let mut on = hand_written();
    on.set_bar_on(BarEdge::Top, true);
    assert!(on.top.on);
    resolved_top(&on);
    let mut width = hand_written();
    width.set_sidebar_width(BarEdge::Left, "wide");
    assert_eq!(width.left.width, "wide");
    resolved_top(&width);
    let mut corner = hand_written();
    corner.set_corner(BarCorner::TopLeft, BarEdge::Top);
    assert_eq!(corner.corners.top_left, "top");
    resolved_top(&corner);
}

/// 편집은 그 편집이 건드리지 않은 모르는 폭 단계·모서리 값도 기본으로 고쳐 쓴다(설정 정규화와 같은 꼴). 아는 값은
/// 그대로다.
#[test]
fn an_edit_writes_unknown_widths_and_corners_as_their_defaults() {
    let mut bars = BarsSettings::default();
    bars.left.width = "huge".to_string();
    bars.right.width = "wide".to_string();
    bars.corners.top_left = "bottom".to_string();
    bars.corners.top_right = "top".to_string();
    bars.set_bar_on(BarEdge::Bottom, true);
    assert_eq!(bars.left.width, "medium");
    assert_eq!(bars.right.width, "wide");
    assert_eq!(bars.corners.top_left, "left");
    assert_eq!(bars.corners.top_right, "top");
}

/// 놓인 도구 모음은 번호 순서이고 꺼진 바에 놓인 것도 든다(정본 `toolbarPlaces`).
#[test]
fn placed_toolbars_follow_their_numbers_on_every_bar() {
    let mut bars = BarsSettings::default();
    bars.set_bar_on(BarEdge::Top, true);
    bars.add_widget(BarEdge::Top, WidgetKind::Toolbar, &no_content);
    assert_eq!(
        bars.resolve().placed_toolbars(),
        vec![(1, BarEdge::Left), (2, BarEdge::Top)]
    );
    bars.swap_widgets(BarEdge::Left, 0, 3);
    bars.remove_widget(BarEdge::Left, 0);
    assert_eq!(bars.resolve().placed_toolbars(), vec![(2, BarEdge::Top)]);
}

/// Toolbars 행 조작: 같은 항목은 한 도구 모음 안에서 막고, 놓이지 않은 번호는 건드리지 않으며, 모르는 id는 저장
/// 목록 자리 그대로 옮기고 지운다.
#[test]
fn a_toolbars_items_move_and_go_by_their_stored_place() {
    let mut bars = BarsSettings::default();
    bars.toolbars.insert(
        "1".into(),
        vec!["tools".into(), "git/x".into(), "settings".into()],
    );
    assert!(!bars.add_toolbar_item(1, "tools"));
    assert!(!bars.add_toolbar_item(7, "tools"));
    assert!(!bars.toolbars.contains_key("7"));
    assert!(bars.add_toolbar_item(1, "collapse"));
    bars.swap_toolbar_items(1, 0, 1);
    assert_eq!(
        bars.resolve().items(1),
        ["git/x", "tools", "settings", "collapse"]
    );
    bars.remove_toolbar_item(1, 0);
    assert_eq!(bars.resolve().items(1), ["tools", "settings", "collapse"]);
    let added = bars.add_widget(BarEdge::Left, WidgetKind::Toolbar, &no_content);
    let n = added.and_then(|w| w.n).expect("a new toolbar number");
    assert!(bars.add_toolbar_item(n, "plugins"));
    assert_eq!(bars.resolve().items(n), ["plugins"]);
}
