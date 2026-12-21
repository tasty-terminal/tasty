//! 가로 바: 위젯 자리·위젯 사이 선·가로 스크롤, 위젯 가로 형태, 항목 상태, 포인터 전용, 바·위치별 앵커.

use super::*;
use tasty_ui_widgets::NotificationSummary;

const ZOOMS: [f32; 3] = [0.85, 1.0, 1.2];

fn theme(zoom: f32) -> Theme {
    let mut theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
    theme.reduced_motion = true;
    theme
}

fn context(theme: &Theme) -> egui::Context {
    let ctx = tasty_egui_theme::new_context();
    tasty_egui_theme::apply_theme_to_egui(theme, &ctx);
    ctx
}

const SUMMARY: NotificationSummary<'static> = NotificationSummary {
    counts: [2, 1, 14],
    label: "Notifications",
    tooltip: "Notifications",
    level_labels: ["Errors", "Warnings", "Info"],
    latest: None,
    open: false,
    hover: false,
};

const ITEMS: [ToolbarItemSpec<'static>; 4] = [
    ToolbarItemSpec {
        action: ItemAction::Tools,
        icon: icons::TOOLS,
        label: "Tools",
        dropdown: true,
        count: 0,
        icon_only: false,
        look: None,
        unknown: false,
    },
    ToolbarItemSpec {
        action: ItemAction::Plugins,
        icon: icons::PLUG,
        label: "Plugins",
        dropdown: false,
        count: 3,
        icon_only: false,
        look: None,
        unknown: false,
    },
    ToolbarItemSpec {
        action: ItemAction::Settings,
        icon: icons::SETTINGS,
        label: "Settings",
        dropdown: false,
        count: 0,
        icon_only: false,
        look: None,
        unknown: false,
    },
    ToolbarItemSpec {
        action: ItemAction::Collapse,
        icon: icons::CHEVRON_UP,
        label: "Collapse",
        dropdown: false,
        count: 0,
        icon_only: true,
        look: None,
        unknown: false,
    },
];

fn widgets(lengths: [f32; 3]) -> [BarWidgetSpec<'static>; 3] {
    [
        BarWidgetSpec {
            kind: BarWidgetKind::Logo,
            length: lengths[0],
            items: &[],
        },
        BarWidgetSpec {
            kind: BarWidgetKind::Notifications,
            length: lengths[1],
            items: &[],
        },
        BarWidgetSpec {
            kind: BarWidgetKind::Toolbar,
            length: lengths[2],
            items: &ITEMS,
        },
    ]
}

fn props<'a>(theme: &'a Theme, widgets: &'a [BarWidgetSpec<'a>]) -> BarProps<'a> {
    BarProps {
        theme,
        scope: SidebarScope::MAIN,
        bar: "top",
        work_area: WorkAreaSide::Below,
        widgets,
        notifications: &SUMMARY,
        open_tools: None,
    }
}

/// `bar` 사각형에 가로 바를 한 패스 그린다.
fn run(
    ctx: &egui::Context,
    bar: egui::Rect,
    props: &BarProps<'_>,
    events: Vec<egui::Event>,
) -> (BarDrawResult, egui::FullOutput) {
    let (result, output, ()) = run_reading(ctx, bar, props, events, |_| ());
    (result, output)
}

/// [`run`]과 같고, 그린 뒤 같은 패스 안에서 `read`로 컨텍스트(앵커 등)를 읽는다. 앵커는 그린 패스에만 유효하다.
fn run_reading<T>(
    ctx: &egui::Context,
    bar: egui::Rect,
    props: &BarProps<'_>,
    events: Vec<egui::Event>,
    read: impl FnOnce(&egui::Context) -> T,
) -> (BarDrawResult, egui::FullOutput, T) {
    let mut result = None;
    let mut read = Some(read);
    let mut seen = None;
    let mut output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(bar)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        child.set_clip_rect(bar);
                        result = Some(draw_bar_view(&mut child, props));
                    })
            });
            if let Some(read) = read.take() {
                seen = Some(read(ctx));
            }
        },
    );
    output.textures_delta.clear();
    (result.expect("ran"), output, seen.expect("ran"))
}

#[test]
fn brand_click_opens_about_on_either_bar_without_taking_focus() {
    for (bar, work_area) in [
        ("top", WorkAreaSide::Below),
        ("bottom", WorkAreaSide::Above),
    ] {
        let th = theme(1.0);
        let ctx = context(&th);
        let list = widgets([100.0, 232.0, 272.0]);
        let props = BarProps {
            bar,
            work_area,
            ..props(&th, &list)
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 32.0));
        let at = egui::pos2(
            th.band_pad_x().value() + th.spacing_sm.value() + th.sidebar_logo_size.value() / 2.0,
            rect.center().y,
        );
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&ctx, rect, &props, Vec::new());
        run(&ctx, rect, &props, vec![egui::Event::PointerMoved(at)]);
        run(&ctx, rect, &props, vec![press(true)]);
        let (result, _) = run(&ctx, rect, &props, vec![press(false)]);
        assert_eq!(result.actions, [BarAction::About]);
        assert!(result.resize_priority_hovered);
        assert_eq!(ctx.memory(|m| m.focused()), None);
    }
}

/// 자리는 양 끝 `band-pad-x`와 위젯 사이 1px 선을 위젯 길이와 따로 차지한다. 선은 위젯 수 − 1이다.
#[test]
fn widgets_stand_from_the_start_with_the_pad_and_the_splits_apart() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let list = widgets([100.0, 232.0, 272.0]);
        let (slots, splits) = bar_slots(&th, &list);
        let pad = th.band_pad_x().value();
        let line = th.border_width.value();
        assert_eq!(slots[0], (pad, pad + 100.0));
        assert_eq!(splits.len(), 2);
        assert_eq!(splits[0], pad + 100.0);
        assert_eq!(slots[1].0, pad + 100.0 + line);
        assert_eq!(slots[2].1, pad + 100.0 + 232.0 + 272.0 + 2.0 * line);
        assert_eq!(bar_content_width(&th, &list), slots[2].1 + pad, "{zoom}");
    }
}

/// 위젯 길이 합은 바보다 짧아도 여백과 선을 더해 바보다 길면 가로 스크롤 영역을 만든다. 짧으면 만들지 않는다.
#[test]
fn the_bar_scrolls_only_when_the_content_with_pad_and_splits_overflows() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = widgets([100.0, 232.0, 272.0]);
    let content = bar_content_width(&th, &list);
    let lengths = 100.0 + 232.0 + 272.0;
    let tight = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(lengths + 4.0, 32.0));
    assert!(lengths < tight.width() && content > tight.width());
    for _ in 0..2 {
        let (result, _) = run(&ctx, tight, &props(&th, &list), Vec::new());
        assert!(result.scrolls);
    }
    let ctx = context(&th);
    let wide = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(content + 40.0, 32.0));
    let (result, _) = run(&ctx, wide, &props(&th, &list), Vec::new());
    assert!(!result.scrolls);
}

/// 위젯 사이 선은 `band-separator-inset`만큼 위아래를 들인 세로 선이다.
#[test]
fn the_splits_stop_short_of_both_ends_of_the_bar() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = widgets([100.0, 232.0, 272.0]);
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1000.0, 32.0));
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let inset = th.band_separator_inset().value();
    let stroke = th.separator.to_egui_premultiplied();
    let lines: Vec<[egui::Pos2; 2]> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke: s }
                if s.color == stroke && points[0].x == points[1].x =>
            {
                Some(*points)
            }
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for line in lines {
        assert_eq!(line[0].y, bar.top() + inset);
        assert_eq!(line[1].y, bar.bottom() - inset);
    }
}

/// 가로 도구 모음은 아이콘과 라벨 폭의 항목을 `toolbar-item-gap-inline` 간격으로 놓고, 바 높이 가운데에 선다.
/// Collapse는 아이콘만 있는 sm 정사각 항목이다.
#[test]
fn toolbar_items_lay_across_as_wide_as_icon_and_label() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = [BarWidgetSpec {
        kind: BarWidgetKind::Toolbar,
        length: 400.0,
        items: &ITEMS,
    }];
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1000.0, 32.0));
    let mut rects = Vec::new();
    for _ in 0..2 {
        rects = run_reading(&ctx, bar, &props(&th, &list), Vec::new(), |ctx| {
            [
                crate::SidebarAnchor::Tools,
                crate::SidebarAnchor::Plugins,
                crate::SidebarAnchor::Settings,
                crate::SidebarAnchor::Collapse,
            ]
            .into_iter()
            .map(|a| a.bar_rect(ctx, SidebarScope::MAIN, "top", 0))
            .collect::<Vec<_>>()
        })
        .2;
    }
    let rects: Vec<egui::Rect> = rects.into_iter().map(|r| r.expect("painted")).collect();
    let gap = th.toolbar_item_gap_inline().value();
    assert_eq!(
        rects[0].left(),
        th.band_pad_x().value() + th.spacing_xs.value()
    );
    for pair in rects.windows(2) {
        assert_eq!(pair[1].left() - pair[0].right(), gap);
    }
    let sm = ControlSize::Sm.height(&th);
    for rect in &rects {
        assert_eq!(rect.height(), sm);
        assert_eq!(rect.center().y, bar.center().y);
    }
    assert_eq!(rects[3].width(), sm);
}

/// 좁은 길이에서는 라벨이 먼저 줄고 아이콘·개수·chevron 부분은 크기를 지킨다.
#[test]
fn a_short_toolbar_shrinks_the_labels_first() {
    let th = theme(1.0);
    let ctx = context(&th);
    let full = {
        let ctx = context(&th);
        let mut out = Vec::new();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    out = ITEMS
                        .iter()
                        .map(|i| item_parts(ui, &th, i))
                        .map(|p| (p.fixed, p.label))
                        .collect();
                })
            });
        })
        .textures_delta
        .clear();
        out
    };
    let natural: f32 = full.iter().map(|(f, l)| f + l).sum::<f32>()
        + th.toolbar_item_gap_inline().value() * 3.0
        + th.spacing_xs.value() * 2.0;
    let short = natural - 40.0;
    let list = [BarWidgetSpec {
        kind: BarWidgetKind::Toolbar,
        length: short,
        items: &ITEMS,
    }];
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 32.0));
    let mut rects = Vec::new();
    for _ in 0..2 {
        rects = run_reading(&ctx, bar, &props(&th, &list), Vec::new(), |ctx| {
            [
                crate::SidebarAnchor::Tools,
                crate::SidebarAnchor::Plugins,
                crate::SidebarAnchor::Collapse,
            ]
            .into_iter()
            .map(|a| {
                a.bar_rect(ctx, SidebarScope::MAIN, "top", 0)
                    .expect("painted")
            })
            .collect::<Vec<_>>()
        })
        .2;
    }
    // 라벨이 있는 항목은 고정 부분보다 넓고 자연 폭보다 좁다. 아이콘만 있는 항목은 그대로다.
    assert!(rects[0].width() < full[0].0 + full[0].1);
    assert!(rects[0].width() >= full[0].0);
    assert!(rects[1].width() >= full[1].0);
    assert_eq!(rects[2].width(), full[3].0);
}

/// 같은 패스에 도구 모음 둘을 그려도 앵커는 위젯 위치마다 따로 남고 연 항목만 열린 모양이다.
#[test]
fn two_toolbars_keep_their_own_anchors_and_open_look() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = [
        BarWidgetSpec {
            kind: BarWidgetKind::Toolbar,
            length: 300.0,
            items: &ITEMS,
        },
        BarWidgetSpec {
            kind: BarWidgetKind::Toolbar,
            length: 300.0,
            items: &ITEMS,
        },
    ];
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 32.0));
    let props = BarProps {
        open_tools: Some(1),
        ..props(&th, &list)
    };
    let mut seen = (None, None, None);
    for _ in 0..2 {
        seen = run_reading(&ctx, bar, &props, Vec::new(), |ctx| {
            (
                crate::SidebarAnchor::Tools.bar_rect(ctx, SidebarScope::MAIN, "top", 0),
                crate::SidebarAnchor::Tools.bar_rect(ctx, SidebarScope::MAIN, "top", 1),
                crate::SidebarAnchor::Tools.bar_rect(ctx, SidebarScope::MAIN, "bottom", 0),
            )
        })
        .2;
    }
    let (first, second) = (seen.0.expect("painted"), seen.1.expect("painted"));
    assert!(second.left() > first.right());
    // 다른 바 이름에는 남지 않는다.
    assert!(seen.2.is_none());

    // 두 번째 도구 모음의 Tools 누름은 그 위젯 위치로 돌아온다.
    let at = second.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run(&ctx, bar, &props, vec![egui::Event::PointerMoved(at)]);
    run(&ctx, bar, &props, vec![press(true)]);
    let (result, _) = run(&ctx, bar, &props, vec![press(false)]);
    assert!(
        result
            .actions
            .iter()
            .any(|a| matches!(a, BarAction::Tools { widget: 1, .. })),
        "{:?}",
        result.actions
    );
}

/// 가로 바의 항목과 알림 요약은 키보드 포커스를 받지 않는다(Tab으로 닿지 않는다).
#[test]
fn the_bar_takes_no_keyboard_focus() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = widgets([100.0, 232.0, 272.0]);
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 32.0));
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..4 {
        run(&ctx, bar, &props(&th, &list), vec![tab.clone()]);
        assert_eq!(ctx.memory(|m| m.focused()), None);
    }
}

/// 가로 알림 요약은 1행이고 자기 가로선을 긋지 않는다. 작업 영역 쪽(상단바 아래)에 툴팁을 띄운다.
#[test]
fn the_notifications_summary_across_is_one_row_without_its_own_rule() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = [BarWidgetSpec {
        kind: BarWidgetKind::Notifications,
        length: 232.0,
        items: &[],
    }];
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 32.0));
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let stroke = th.separator.to_egui_premultiplied();
    let rules = output
        .shapes
        .iter()
        .filter(|clipped| {
            matches!(&clipped.shape, egui::Shape::LineSegment { points, stroke: s }
                if s.color == stroke && points[0].y == points[1].y)
        })
        .count();
    assert_eq!(rules, 0);
}

/// 넘친 바의 첫 위젯 사이 선 x(스크롤하면 왼쪽으로 옮겨 간다).
fn first_split_x(th: &Theme, output: &egui::FullOutput) -> f32 {
    let stroke = th.separator.to_egui_premultiplied();
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke: s }
                if s.color == stroke && points[0].x == points[1].x =>
            {
                Some(points[0].x)
            }
            _ => None,
        })
        .expect("a split line")
}

/// 넘친 가로 바: 아래 끝 트랙은 포인터만 받아 Tab이 닿지 않고, 트랙 위 hover는 창 가장자리 리사이즈에 앞서며,
/// 트랙을 누르면 그 자리로, 손잡이를 끌면 끈 만큼 스크롤한다.
#[test]
fn an_overflowing_bar_scrolls_from_its_track_without_keyboard_focus() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = widgets([100.0, 232.0, 900.0]);
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 32.0));
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..4 {
        let (result, _) = run(&ctx, bar, &props(&th, &list), vec![tab.clone()]);
        assert!(result.scrolls);
        assert_eq!(ctx.memory(|m| m.focused()), None);
    }
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let start = first_split_x(&th, &output);

    // 트랙 오른쪽 끝을 누르면 끝까지 스크롤한다.
    let at = egui::pos2(bar.right() - 2.0, bar.bottom() - 1.0);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (hover, _) = run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(at)],
    );
    assert!(hover.resize_priority_hovered);
    run(&ctx, bar, &props(&th, &list), vec![press(at, true)]);
    run(&ctx, bar, &props(&th, &list), vec![press(at, false)]);
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let end = first_split_x(&th, &output);
    let max = bar_content_width(&th, &list) - bar.width();
    assert!((start - end - max).abs() < 0.5, "{start} {end} {max}");

    // 손잡이(지금 오른쪽 끝)를 왼쪽 끝까지 끌면 처음으로 돌아온다.
    let grab = egui::pos2(bar.right() - 4.0, bar.bottom() - 1.0);
    let to = egui::pos2(bar.left() - 400.0, bar.bottom() - 1.0);
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(grab)],
    );
    run(&ctx, bar, &props(&th, &list), vec![press(grab, true)]);
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(to)],
    );
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(to)],
    );
    run(&ctx, bar, &props(&th, &list), vec![press(to, false)]);
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    assert!((first_split_x(&th, &output) - start).abs() < 0.5);
    assert_eq!(ctx.memory(|m| m.focused()), None);
}

/// 손잡이 끝을 잡고 몇 px만 끌면 끈 만큼만 스크롤한다. 잡았는지는 누른 점으로 판정하고, 잡은 점을 포인터에 붙여
/// 둔다(드래그가 성립한 패스의 포인터가 손잡이 밖이어도 트랙 누름으로 읽지 않는다).
#[test]
fn a_short_drag_from_the_handle_edge_scrolls_by_the_drag() {
    let th = theme(1.0);
    let ctx = context(&th);
    let list = widgets([100.0, 232.0, 900.0]);
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 32.0));
    for _ in 0..2 {
        run(&ctx, bar, &props(&th, &list), Vec::new());
    }
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let start = first_split_x(&th, &output);
    let content = bar_content_width(&th, &list);
    let max = content - bar.width();
    let min_len = ctx.global_style().spacing.scroll.handle_min_length;
    let handle_w = (bar.width() / content * bar.width())
        .max(min_len)
        .min(bar.width());
    let travel = bar.width() - handle_w;

    let y = bar.bottom() - 1.0;
    let grab = egui::pos2(bar.left() + handle_w - 1.0, y);
    let to = egui::pos2(grab.x + 12.0, y);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(grab)],
    );
    run(&ctx, bar, &props(&th, &list), vec![press(grab, true)]);
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(to)],
    );
    run(
        &ctx,
        bar,
        &props(&th, &list),
        vec![egui::Event::PointerMoved(to)],
    );
    run(&ctx, bar, &props(&th, &list), vec![press(to, false)]);
    let (_, output) = run(&ctx, bar, &props(&th, &list), Vec::new());
    let moved = start - first_split_x(&th, &output);
    let expected = 12.0 / travel * max;
    assert!(
        moved > 0.0 && moved < max,
        "a middle offset: {moved} of {max}"
    );
    // egui는 스크롤한 내용을 정수 픽셀에 놓는다. 글자 자리로 잰 이동은 오프셋과 반 픽셀까지 다를 수 있다.
    assert!((moved - expected).abs() <= 0.5, "{moved} {expected}");
}

/// 라벨이 있는 가로 도구 모음 항목(Settings)도 hover하면 작업 영역 쪽에 라벨 툴팁을 띄운다: 상단바는 항목 아래,
/// 하단바는 항목 위. 포인터가 떠나면 툴팁도 사라진다.
#[test]
fn a_labelled_bar_item_shows_its_tooltip_toward_the_work_area() {
    let th = theme(1.0);
    let delay = th.tooltip_delay().to_secs_f64();
    let list = widgets([100.0, 232.0, 272.0]);
    for (work_area, bar_y) in [(WorkAreaSide::Below, 40.0), (WorkAreaSide::Above, 400.0)] {
        let ctx = context(&th);
        let bar = egui::Rect::from_min_size(egui::pos2(0.0, bar_y), egui::vec2(1000.0, 32.0));
        let props = BarProps {
            work_area,
            ..props(&th, &list)
        };
        let mut at: Option<egui::Rect> = None;
        let mut tips = Vec::new();
        for step in 0..8 {
            let events = at
                .map(|r| vec![egui::Event::PointerMoved(r.center())])
                .unwrap_or_default();
            let mut output = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 600.0),
                    )),
                    time: Some(f64::from(step) * delay),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                                child.set_clip_rect(bar);
                                tips = draw_bar_view(&mut child, &props).tooltips;
                            })
                    });
                    at = at.or(crate::SidebarAnchor::Settings.bar_rect(
                        ctx,
                        SidebarScope::MAIN,
                        "top",
                        2,
                    ));
                },
            );
            output.textures_delta.clear();
            drop(output);
        }
        let item = at.expect("painted");
        assert_eq!(tips.len(), 1, "{work_area:?} {tips:?}");
        match work_area {
            WorkAreaSide::Below => assert!(tips[0].top() >= item.bottom(), "{tips:?} {item:?}"),
            _ => assert!(tips[0].bottom() <= item.top(), "{tips:?} {item:?}"),
        }
        let (result, _) = run(
            &ctx,
            bar,
            &props,
            vec![egui::Event::PointerMoved(egui::pos2(1300.0, 300.0))],
        );
        assert!(result.tooltips.is_empty(), "{:?}", result.tooltips);
    }
}

#[test]
fn vertical_items_and_notification_summary_skip_tab_focus() {
    let th = theme(1.0);
    let ctx = context(&th);
    for shift in [false, false, true, true] {
        let modifiers = egui::Modifiers {
            shift,
            ..Default::default()
        };
        ctx.run_pass(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let item = crate::view::draw_ghost_block_item(ui, &th, None, "Tools", None);
                        let summary = tasty_ui_widgets::notification_summary(ui, &th, &SUMMARY);
                        for r in [item, summary] {
                            assert!(r.sense.senses_click());
                            assert!(!r.sense.is_focusable());
                        }
                    })
                });
            },
        )
        .textures_delta
        .clear();
        assert_eq!(ctx.memory(|m| m.focused()), None);
    }
}

/// danger 채움 사각형 — 도구 모음의 개수 배지.
fn count_badges(th: &Theme, output: &egui::FullOutput) -> Vec<egui::Rect> {
    let danger = th.badge_danger_bg().to_egui();
    output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == danger => Some(r.rect),
            _ => None,
        })
        .collect()
}

/// 가로 바와 세로 사이드바의 도구 모음 배지는 공용 Badge 크기이고 항목 세로 가운데에 있다. 좁은 폭의 세로 항목에서도
/// 배지는 라벨과 겹치지 않는다.
#[test]
fn toolbar_counts_use_the_shared_badge_across_and_down() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let ctx = context(&th);
        let height = th.badge_size().value();
        let bar = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 32.0 * zoom));
        let widgets = widgets([200.0, 200.0, 700.0]);
        let (_, output) = run(&ctx, bar, &props(&th, &widgets), Vec::new());
        // 알림 요약의 오류 배지도 같은 색이라 도구 모음 칸의 것만 본다.
        let mut badges = count_badges(&th, &output);
        badges.retain(|b| b.left() > 400.0);
        assert_eq!(badges.len(), 1, "배율 {zoom}: {badges:?}");
        assert!((badges[0].height() - height).abs() < 0.01, "{badges:?}");

        for dropdown in [None, Some(super::super::view::DropdownTail { open: false })] {
            for count in [3, 12, 120] {
                let width = th.sidebar_width_narrow().value();
                let mut row = egui::Rect::NOTHING;
                let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                ui.set_max_width(width);
                                row = super::super::view::draw_ghost_block_item_with(
                                    ui,
                                    &th,
                                    Some(icons::PLUG),
                                    "Plugins",
                                    dropdown,
                                    Some(ItemLook::Rest),
                                    count,
                                )
                                .rect;
                            })
                    });
                });
                output.textures_delta.clear();
                let case = format!("배율 {zoom} 개수 {count} 드롭다운 {}", dropdown.is_some());
                let badges = count_badges(&th, &output);
                assert_eq!(badges.len(), 1, "{case}: {badges:?}");
                let badge = badges[0];
                assert!((badge.height() - height).abs() < 0.01, "{case}: {badge:?}");
                assert!(
                    (badge.center().y - row.center().y).abs() < 0.01,
                    "{case}: {badge:?}"
                );
                let label = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == "Plugins" => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("라벨");
                assert!(
                    label.right() < badge.left() && badge.right() <= row.right(),
                    "{case}: 라벨 {label:?}, 배지 {badge:?}, 행 {row:?}"
                );
            }
        }
    }
}
