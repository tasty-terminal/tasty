use super::*;

const ROOM: egui::Vec2 = egui::vec2(800.0, 600.0);
const LONG: &str = "A menu label that is far too long for any menu to show on a single line";

fn theme() -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
}

fn next(repeat: bool) -> MenuPress {
    MenuPress {
        step: MenuStep::Next,
        repeat,
    }
}

const PREVIOUS: MenuPress = MenuPress {
    step: MenuStep::Previous,
    repeat: false,
};

fn run(repeat: bool) -> MenuPress {
    MenuPress {
        step: MenuStep::Run,
        repeat,
    }
}

/// 글꼴이 준비된 문맥.
fn context() -> egui::Context {
    let ctx = tasty_egui_theme::new_context();
    ctx.run_pass(egui::RawInput::default(), |_| {})
        .textures_delta
        .clear();
    ctx
}

/// 본문을 `size` 안에 한 번 그리고 고른 행과 그린 도형을 돌려준다.
fn frame(
    ctx: &egui::Context,
    body: &MenuBody<'_>,
    mark: &mut MenuMark,
    size: egui::Vec2,
    events: Vec<egui::Event>,
    presses: &[MenuPress],
) -> (Option<usize>, Vec<egui::epaint::ClippedShape>) {
    let th = theme();
    let mut chosen = None;
    let mut out = ctx.run_pass(
        egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        let room = MenuRoom {
                            rect: ctx.viewport_rect(),
                            clip: ctx.viewport_rect(),
                        };
                        chosen = body.show(ui, &th, room, mark, presses);
                    })
            });
        },
    );
    out.textures_delta.clear();
    let chosen = chosen.map(|path| {
        assert_eq!(path.len(), 1, "a row of the first box");
        path[0]
    });
    (chosen, out.shapes)
}

/// 활성인 최상위 행의 번호.
fn marked(body: &MenuBody<'_>, mark: &MenuMark) -> Option<usize> {
    let path = body.marked(mark);
    assert!(path.len() <= 1, "{path:?}");
    path.first().copied()
}

fn labels(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect, usize)> {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((
                t.galley
                    .rows
                    .iter()
                    .flat_map(|r| r.glyphs.iter().map(|g| g.chr))
                    .collect(),
                t.visual_bounding_rect(),
                t.galley.rows.len(),
            )),
            _ => None,
        })
        .collect()
}

fn fills(shapes: &[egui::epaint::ClippedShape], color: egui::Color32) -> usize {
    shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == color))
        .count()
}

/// 본체 세 행 가운데 가운데가 비활성이고 끝 앞에 구분선이 있다.
fn mixed() -> Vec<MenuBodyItem<'static>> {
    vec![
        MenuBodyItem::row("off", false),
        MenuBodyItem::row("first", true),
        MenuBodyItem::row("also off", false),
        MenuBodyItem::Separator,
        MenuBodyItem::row("last", true),
    ]
}

#[test]
fn the_keys_skip_rows_that_cannot_run_and_wrap_at_both_ends() {
    let (ctx, th, items) = (context(), theme(), mixed());
    for body in [MenuBody::tools(&th, &items), MenuBody::context(&th, &items)] {
        let mut mark = MenuMark::default();
        for (press, row) in [
            (PREVIOUS, 4),
            (next(false), 1),
            (next(true), 4),
            (PREVIOUS, 1),
            (PREVIOUS, 4),
        ] {
            let (chosen, _) = frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[press]);
            assert_eq!((marked(&body, &mark), chosen), (Some(row), None));
        }
    }
    let items = [MenuBodyItem::row("off", false), MenuBodyItem::Separator];
    let body = MenuBody::tools(&th, &items);
    let mut mark = MenuMark::default();
    frame(
        &ctx,
        &body,
        &mut mark,
        ROOM,
        Vec::new(),
        &[next(false), run(false)],
    );
    assert_eq!(marked(&body, &mark), None, "no row can run");
}

#[test]
fn only_a_fresh_press_runs_the_marked_row() {
    let (ctx, th, items) = (context(), theme(), mixed());
    let body = MenuBody::tools(&th, &items);
    let mut mark = MenuMark::default();
    let mut press =
        |presses: &[MenuPress]| frame(&ctx, &body, &mut mark, ROOM, Vec::new(), presses).0;
    assert_eq!(press(&[run(false)]), None, "no marked row");
    assert_eq!(press(&[next(false)]), None);
    assert_eq!(press(&[run(true)]), None, "a held key");
    assert_eq!(press(&[run(false)]), Some(1));
    assert_eq!(press(&[next(false), run(false), next(false)]), Some(4));
}

/// 활성이던 행이 비활성이 되면 활성 행이 없어진다.
#[test]
fn a_row_that_can_no_longer_run_loses_the_mark() {
    let (ctx, th) = (context(), theme());
    let mut mark = MenuMark::at(&ctx, &[1], 0);
    let items = mixed();
    let body = MenuBody::tools(&th, &items);
    frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[]);
    assert_eq!(marked(&body, &mark), Some(1));
    let items = [MenuBodyItem::row("a", true), MenuBodyItem::row("b", false)];
    let body = MenuBody::tools(&th, &items);
    let (chosen, _) = frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[run(false)]);
    assert_eq!((marked(&body, &mark), chosen), (None, None));
}

/// 움직인 포인터만 행을 활성으로 만들고, 행에는 활성 채움 하나만 그린다. 비활성 행과 구분선은 활성 행을 바꾸지 않는다.
#[test]
fn a_moved_pointer_takes_the_mark_and_no_row_is_tinted_on_hover() {
    let (ctx, th, items) = (context(), theme(), mixed());
    let body = MenuBody::tools(&th, &items);
    let at = |row: f32| egui::pos2(30.0, th.menu_item_height().value() * (row + 0.5));
    let moved = |pos| vec![egui::Event::PointerMoved(pos)];
    ctx.run_pass(
        egui::RawInput {
            events: moved(at(1.0)),
            ..Default::default()
        },
        |_| {},
    )
    .textures_delta
    .clear();
    let mut mark = MenuMark::new(&ctx);
    for _ in 0..3 {
        let (_, shapes) = frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[]);
        assert_eq!(marked(&body, &mark), None, "a still pointer marks nothing");
        let hover = th.menu_item_bg_hover().to_egui_premultiplied();
        assert_eq!(fills(&shapes, hover), 0);
        assert_eq!(fills(&shapes, th.surface_active().to_egui()), 0);
    }
    frame(
        &ctx,
        &body,
        &mut mark,
        ROOM,
        moved(at(1.0) + egui::vec2(1.0, 0.0)),
        &[],
    );
    assert_eq!(marked(&body, &mark), Some(1));
    frame(&ctx, &body, &mut mark, ROOM, moved(at(2.0)), &[]);
    assert_eq!(
        marked(&body, &mark),
        Some(1),
        "a disabled row takes no mark"
    );
    frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[next(false)]);
    let (_, shapes) = frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[]);
    assert_eq!(
        marked(&body, &mark),
        Some(4),
        "the keys go on from the marked row"
    );
    assert_eq!(fills(&shapes, th.surface_active().to_egui()), 1);
}

#[test]
fn the_width_is_the_widest_row_between_the_menus_limits() {
    let (ctx, th) = (context(), theme());
    let border = th.border_width.value() * 2.0;
    let outer = |make: fn(&Theme, &'static [MenuBodyItem<'static>]) -> MenuBody<'static>,
                 label: &'static str| {
        let items: &'static [MenuBodyItem<'static>] =
            Box::leak(Box::new([MenuBodyItem::row(label, true)]));
        make(&th, items).size(&ctx, &th, ROOM).x + border
    };
    let middle = "Remote connections… extra";
    let label = ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            middle.to_owned(),
            egui::FontId::proportional(th.font_size_body.value()),
            egui::Color32::PLACEHOLDER,
        )
        .rect
        .width()
        .ceil()
    });
    let fitted = label
        + th.menu_item_padding_x().value() * 2.0
        + th.popup_content_margin().value() * 2.0
        + border;
    for (make, min, max) in [
        (
            MenuBody::tools as fn(&Theme, &'static [MenuBodyItem<'static>]) -> MenuBody<'static>,
            th.tools_menu_min_width(),
            th.tools_menu_max_width(),
        ),
        (
            MenuBody::context,
            th.fallback_menu_min_width(),
            th.fallback_menu_max_width(),
        ),
    ] {
        assert_eq!(outer(make, "Git"), min.value());
        assert_eq!(outer(make, LONG), max.value());
        assert!(fitted > min.value() && fitted < max.value(), "{fitted}");
        assert_eq!(outer(make, middle), fitted);
    }
}

/// 상한을 넘는 라벨은 도구 메뉴에서 한 줄로 줄고 우클릭 메뉴에서 줄을 바꾼다. 잰 높이에 행이 모두 들어간다.
#[test]
fn a_long_label_ellipsizes_in_the_tools_menu_and_wraps_in_a_context_menu() {
    let (ctx, th) = (context(), theme());
    let items = [
        MenuBodyItem::row(LONG, true),
        MenuBodyItem::row("Git", true),
    ];
    let ring = th.popup_content_margin().value() * 2.0;
    let row = th.menu_item_height().value();
    for (body, wraps) in [
        (MenuBody::tools(&th, &items), false),
        (MenuBody::context(&th, &items), true),
    ] {
        let size = body.size(&ctx, &th, ROOM);
        let inner = size - egui::vec2(ring, ring);
        let mut mark = MenuMark::default();
        let (_, shapes) = frame(&ctx, &body, &mut mark, inner, Vec::new(), &[]);
        let drawn = labels(&shapes);
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0].0.ends_with('…'), !wraps, "{drawn:?}");
        assert_eq!(drawn[0].2 > 1, wraps, "{drawn:?}");
        assert_eq!(inner.y > row * 2.0, wraps, "{inner:?}");
        assert!(drawn[1].1.bottom() <= inner.y, "{drawn:?} in {inner:?}");
    }
}

/// 자리보다 큰 메뉴는 자리에 맞춰 줄고 스크롤바 폭을 더한다. 키로 가려진 행에 닿으면 그 행이 다 보인다.
#[test]
fn a_menu_taller_than_the_room_is_cut_to_it_and_scrolls_to_the_marked_row() {
    const BAR: f32 = 10.0;
    let (ctx, th) = (context(), theme());
    ctx.global_style_mut(|s| {
        s.spacing.scroll.floating = false;
        s.spacing.scroll.bar_width = BAR;
        s.spacing.scroll.bar_inner_margin = 0.0;
        s.spacing.scroll.bar_outer_margin = 0.0;
        s.scroll_animation = egui::style::ScrollAnimation::none();
    });
    let items: Vec<_> = (0..20)
        .map(|_| MenuBodyItem::row("Remote connections…", true))
        .collect();
    let border = th.border_width.value() * 2.0;
    let ring = th.popup_content_margin().value() * 2.0;
    let low = egui::vec2(800.0, 200.0);
    for body in [MenuBody::tools(&th, &items), MenuBody::context(&th, &items)] {
        let natural = body.size(&ctx, &th, ROOM);
        let cut = body.size(&ctx, &th, low);
        assert_eq!(natural.y, th.menu_item_height().value() * 20.0 + ring);
        assert_eq!(cut.y, low.y - border);
        assert_eq!(cut.x, natural.x + BAR);
        assert_eq!(
            body.size(&ctx, &th, egui::vec2(100.0, 600.0)).x,
            100.0 - border
        );

        let inner = cut - egui::vec2(ring, ring);
        let mut mark = MenuMark::default();
        frame(&ctx, &body, &mut mark, inner, Vec::new(), &[]);
        frame(&ctx, &body, &mut mark, inner, Vec::new(), &[PREVIOUS]);
        for _ in 0..3 {
            frame(&ctx, &body, &mut mark, inner, Vec::new(), &[]);
        }
        let (_, shapes) = frame(&ctx, &body, &mut mark, inner, Vec::new(), &[]);
        assert_eq!(marked(&body, &mark), Some(19));
        let last = labels(&shapes).pop().expect("rows drawn").1;
        assert!(last.bottom() <= inner.y + 0.5, "{last:?} in {inner:?}");
        let (chosen, _) = frame(&ctx, &body, &mut mark, inner, Vec::new(), &[run(false)]);
        assert_eq!(chosen, Some(19));
    }
}

/// 활성 행이 보이지 않으면 실행 누름은 행을 보여 주기만 하고, 다음 누름이 실행한다.
#[test]
fn a_run_press_shows_a_hidden_marked_row_before_running_it() {
    let (ctx, th) = (context(), theme());
    ctx.global_style_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    let items: Vec<_> = (0..20).map(|_| MenuBodyItem::row("row", true)).collect();
    let body = MenuBody::context(&th, &items);
    let size = egui::vec2(200.0, 120.0);
    let mut mark = MenuMark::at(&ctx, &[19], 0);
    let mut press =
        |presses: &[MenuPress]| frame(&ctx, &body, &mut mark, size, Vec::new(), presses).0;
    assert_eq!(press(&[]), None);
    assert_eq!(press(&[run(false)]), None);
    assert_eq!(press(&[]), None);
    assert_eq!(press(&[run(false)]), Some(19));
}

/// 아이콘이 있는 행이 하나라도 있으면 아이콘 없는 행의 라벨도 같은 자리에서 시작한다.
#[test]
fn one_icon_aligns_every_label() {
    let (ctx, th) = (context(), theme());
    let lefts = |icon: bool| {
        let items = [
            MenuBodyItem::row("plain", true),
            MenuBodyItem::Row(MenuBodyRow {
                id: None,
                label: "with icon",
                keys: Vec::new(),
                icon: icon.then(|| -> MenuIconPainter<'static> { Box::new(|_, _, _| {}) }),
                enabled: true,
                tooltip: None,
                submenu: None,
            }),
        ];
        let body = MenuBody::context(&th, &items);
        let mut mark = MenuMark::default();
        let (_, shapes) = frame(&ctx, &body, &mut mark, ROOM, Vec::new(), &[]);
        shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.pos.x),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let (without, with) = (lefts(false), lefts(true));
    let slot = th.icon_glyph_size_md.value() + th.spacing_sm.value();
    assert_eq!(without.len(), 2);
    assert_eq!(with, without.iter().map(|x| x + slot).collect::<Vec<_>>());
}

/// 식별자가 있는 행 목록.
fn named(names: &[&'static str]) -> Vec<MenuBodyItem<'static>> {
    names
        .iter()
        .map(|name| {
            MenuBodyItem::Row(MenuBodyRow {
                id: Some(egui::Id::unique(name)),
                label: name,
                keys: Vec::new(),
                icon: None,
                enabled: true,
                tooltip: None,
                submenu: None,
            })
        })
        .collect()
}

/// 식별자가 있는 행은 목록에서 자리가 바뀌어도 활성으로 남고, 사라지면 활성 행이 없어진다.
#[test]
fn a_named_row_keeps_the_mark_where_it_moves_to() {
    let (ctx, th) = (context(), theme());
    let shown = |mark: &mut MenuMark, names: &[&'static str], presses: &[MenuPress]| {
        let items = named(names);
        let body = MenuBody::tools(&th, &items);
        let (chosen, _) = frame(&ctx, &body, mark, ROOM, Vec::new(), presses);
        (marked(&body, mark), chosen)
    };
    let mut mark = MenuMark::default();
    let steps = [next(false), next(false)];
    assert_eq!(shown(&mut mark, &["a", "b", "c"], &steps), (Some(1), None));
    assert_eq!(shown(&mut mark, &["n", "a", "b"], &[]), (Some(2), None));
    let ran = shown(&mut mark, &["b", "a"], &[run(false)]);
    assert_eq!(ran, (Some(0), Some(0)));
    let gone = shown(&mut mark, &["x", "a"], &[run(false)]);
    assert_eq!(gone, (None, None), "another row is in its place");
    assert_eq!(shown(&mut mark, &["b", "a"], &[]), (None, None));
    assert_eq!(shown(&mut mark, &["b", "a"], &[PREVIOUS]), (Some(1), None));
}

/// 도구 메뉴의 높이. 행을 쌓고 안쪽 여백을 더하며, 구분선은 두 묶음이 다 있을 때만 있다. 배율을 따른다.
#[test]
fn the_height_is_the_rows_and_separators_inside_the_ring() {
    let ctx = context();
    for zoom in [1.0, 1.2] {
        let th = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
        // 배율을 곱한 토큰은 정수로 맞춘 값이다.
        let (row, gap) = ((28.0 * zoom).round(), (4.0 * zoom).round());
        assert_eq!(th.menu_item_height().value(), row);
        let size = |builtin: usize, plugin: usize| {
            let rows = |n| std::iter::repeat_with(|| MenuBodyItem::row("Git", true)).take(n);
            let mut items: Vec<_> = rows(builtin).collect();
            if builtin > 0 && plugin > 0 {
                items.push(MenuBodyItem::Separator);
            }
            items.extend(rows(plugin));
            MenuBody::tools(&th, &items).size(&ctx, &th, ROOM * zoom)
        };
        let width = 160.0 * zoom - th.border_width.value() * 2.0;
        for (builtin, plugin, height) in [
            (4, 0, 4.0 * row),
            (4, 3, 7.0 * row + 2.0 * gap),
            (0, 5, 5.0 * row),
            (0, 0, row),
        ] {
            let expected = egui::vec2(width, height + 2.0 * gap);
            let got = size(builtin, plugin);
            assert!(
                (got - expected).length() < 0.01,
                "zoom {zoom} {builtin}+{plugin}: {got:?} != {expected:?}"
            );
        }
    }
}

/// 구분선이 섞인 목록도 활성 행이 다 보이게 스크롤하고, 구분선 아래의 행을 누르면 그 행이 골라진다.
#[test]
fn a_list_with_separators_scrolls_to_the_marked_row_and_takes_a_click_below_them() {
    let (ctx, th) = (context(), theme());
    ctx.global_style_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    let mut items = Vec::new();
    for i in 0..18 {
        if i > 0 && i % 6 == 0 {
            items.push(MenuBodyItem::Separator);
        }
        items.push(MenuBodyItem::row("row", true));
    }
    let size = egui::vec2(160.0, 150.0);
    for body in [MenuBody::tools(&th, &items), MenuBody::context(&th, &items)] {
        let mut mark = MenuMark::default();
        let mut shown = |presses: &[MenuPress], events: Vec<egui::Event>| {
            let (chosen, shapes) = frame(&ctx, &body, &mut mark, size, events, presses);
            let fill = th.surface_active().to_egui();
            let rect = shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            });
            (chosen, marked(&body, &mark), rect)
        };
        let mut order: Vec<usize> = (0..items.len()).filter(|i| *i != 6 && *i != 13).collect();
        order.push(0);
        for expected in order {
            shown(&[next(false)], Vec::new());
            shown(&[], Vec::new());
            let (_, marked, rect) = shown(&[], Vec::new());
            assert_eq!(marked, Some(expected));
            let rect = rect.expect("the marked row is drawn");
            assert!(
                rect.top() >= -0.5 && rect.bottom() <= size.y + 0.5,
                "row {expected} is cut off at {rect:?}"
            );
        }
        shown(&[PREVIOUS], Vec::new());
        shown(&[], Vec::new());
        let pos = shown(&[], Vec::new()).2.expect("the last row").center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        shown(&[], vec![egui::Event::PointerMoved(pos)]);
        shown(&[], vec![button(true)]);
        assert_eq!(shown(&[], vec![button(false)]).0, Some(19));
    }
}

/// 이동 키가 활성 행을 바꾸지 않으면 사용자가 휠로 옮긴 자리도 그대로다.
#[test]
fn a_step_that_keeps_the_mark_keeps_the_scroll() {
    let (ctx, th) = (context(), theme());
    ctx.global_style_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
    let items: Vec<_> = (0..20).map(|i| MenuBodyItem::row("row", i == 0)).collect();
    let body = MenuBody::context(&th, &items);
    let size = egui::vec2(200.0, 120.0);
    let mut mark = MenuMark::default();
    let mut show = |events, presses: &[MenuPress]| {
        let (chosen, shapes) = frame(&ctx, &body, &mut mark, size, events, presses);
        assert_eq!(chosen, None);
        labels(&shapes).first().expect("a row is drawn").1.top()
    };
    show(Vec::new(), &[next(false)]);
    let start = show(
        vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))],
        &[],
    );
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -200.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    show(vec![wheel], &[]);
    for _ in 0..60 {
        show(Vec::new(), &[]);
    }
    let scrolled = show(Vec::new(), &[]);
    assert!(scrolled < start, "the wheel scrolls: {scrolled} < {start}");
    for press in [next(false), next(true), PREVIOUS] {
        show(Vec::new(), &[press]);
        show(Vec::new(), &[]);
        assert_eq!(show(Vec::new(), &[]), scrolled, "{press:?}");
    }
    // 보이지 않는 행의 실행 누름은 그 행을 보인다.
    show(Vec::new(), &[run(false)]);
    show(Vec::new(), &[]);
    assert_eq!(show(Vec::new(), &[]), start);
}

/// 행을 누르면 egui가 접근성 사건에 라벨을 싣는다. 선택 목록의 행은 선택됐는지도 싣는다.
#[test]
fn a_clicked_row_reports_its_label_and_selection() {
    let (ctx, th) = (context(), theme());
    let click = |draw: &dyn Fn(&mut egui::Ui) -> egui::Response| {
        let run = |events| {
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_pass(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, ROOM)),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| rect = draw(ui).rect);
                    });
                },
            );
            out.textures_delta.clear();
            (rect, out.platform_output.events)
        };
        let at = run(vec![]).0.center();
        run(vec![egui::Event::PointerMoved(at)]);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut events = run(vec![press(true)]).1;
        events.extend(run(vec![press(false)]).1);
        events
            .into_iter()
            .find_map(|event| match event {
                egui::output::OutputEvent::Clicked(info) => Some((info.label, info.selected)),
                _ => None,
            })
            .expect("a click")
    };
    let item = click(&|ui| {
        super::super::menu_item::menu_item(
            ui,
            &th,
            None,
            "Close",
            None,
            super::super::menu_item::MenuItemVariant::Normal,
            false,
            true,
        )
    });
    assert_eq!(item, (Some("Close".to_owned()), None));
    let option = click(&|ui| super::super::menu_item::menu_option(ui, &th, "Dark", true));
    assert_eq!(option, (Some("Dark".to_owned()), Some(true)));
}
