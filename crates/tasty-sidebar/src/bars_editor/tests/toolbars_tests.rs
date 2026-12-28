//! Toolbars 섹션: 고른 도구 모음, Add item의 이유, 메뉴 키와 포커스, 미리보기의 크기와 입력 없음.

use super::*;
use tasty_settings::WidgetKind;

fn theme() -> Theme {
    let mut theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
    theme.reduced_motion = true;
    theme
}

fn copy(key: &str) -> String {
    key.to_string()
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

const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(640.0, 900.0),
};

/// 섹션을 한 패스 그린다. 같은 `ctx`로 여러 패스를 이어 그릴 수 있다.
fn pass(
    ctx: &egui::Context,
    view: &ToolbarsView,
    state: &mut ToolbarsPaneState,
    frame: ToolbarsFrame<'_>,
    events: Vec<egui::Event>,
) -> (Vec<ToolbarsAction>, egui::FullOutput) {
    let th = theme();
    tasty_egui_theme::apply_theme_to_egui(&th, ctx);
    let mut actions = Vec::new();
    let props = ToolbarsPaneProps {
        view,
        copy: &copy,
        lang: "en",
        frame,
    };
    let mut out = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    actions = draw_toolbars_pane(ui, &th, &props, state);
                })
            });
        },
    );
    out.textures_delta.clear();
    (actions, out)
}

fn with_top_toolbar() -> BarsSettings {
    let mut bars = BarsSettings::default();
    bars.set_bar_on(BarEdge::Top, true);
    bars.add_widget(
        BarEdge::Top,
        WidgetKind::Toolbar,
        &tasty_settings::no_content,
    );
    bars
}

/// 놓인 도구 모음은 번호 순서로 "Toolbar N · 바 이름"이고, 고른 번호가 사라지면 첫 번호다. 놓인 것이 없으면 없다.
#[test]
fn the_chosen_toolbar_falls_back_to_the_first_number() {
    let view = ToolbarsView::from_settings(&with_top_toolbar());
    assert_eq!(
        toolbar_options(&copy, &view),
        [
            "settings.bars.widget_toolbar · settings.bars.edge_left",
            "settings.bars.widget_toolbar · settings.bars.edge_top",
        ]
    );
    assert_eq!(view.chosen(Some(2)), Some((2, BarEdge::Top)));
    assert_eq!(view.chosen(Some(9)), Some((1, BarEdge::Left)));
    let mut bars = BarsSettings::default();
    bars.remove_widget(BarEdge::Left, 3);
    assert_eq!(ToolbarsView::from_settings(&bars).chosen(None), None);
}

/// Add item은 앱 항목 다섯이고, 이 도구 모음에 이미 있는 항목은 이유와 함께 비활성이다(다른 도구 모음에 있는 것은 막지
/// 않는다). Collapse 글리프는 도구 모음이 선 변을 따른다.
#[test]
fn add_item_refuses_an_item_already_in_this_toolbar() {
    let entries = add_entries(&copy, BarEdge::Left, &["tools".to_string()]);
    let keys: Vec<&str> = entries.iter().map(|(e, _)| e.key.as_str()).collect();
    assert_eq!(
        keys,
        ["tools", "plugins", "accounts", "settings", "collapse"]
    );
    let reasons: Vec<Option<&str>> = entries.iter().map(|(e, _)| e.reason.as_deref()).collect();
    assert_eq!(
        reasons,
        [
            Some("settings.toolbars.reason_in_toolbar"),
            None,
            None,
            None,
            None
        ]
    );
    let glyph = |side| add_entries(&copy, side, &[])[4].0.icon.map(|i| i.uri);
    assert_eq!(glyph(BarEdge::Left), Some(tasty_icons::CHEVRONS_LEFT.uri));
    assert_eq!(glyph(BarEdge::Top), Some(tasty_icons::CHEVRON_UP.uri));
}

/// 열린 Add item에서 Enter는 첫 사용 가능 항목(기본 도구 모음 1에서는 Collapse)을 더하고 포커스를 Add item으로 돌려준다.
/// Escape는 메뉴만 닫고 포커스를 돌려준다.
#[test]
fn enter_in_add_item_adds_the_first_free_item() {
    let view = ToolbarsView::from_settings(&BarsSettings::default());
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState {
        menu: Some(None),
        ..Default::default()
    };
    let (actions, _) = pass(
        &ctx,
        &view,
        &mut state,
        ToolbarsFrame::default(),
        vec![press(egui::Key::Enter)],
    );
    assert_eq!(
        actions,
        [ToolbarsAction::Add {
            n: 1,
            id: "collapse"
        }]
    );
    assert_eq!(state.menu, None);
    assert!(state.focus_add);
    let mut state = ToolbarsPaneState {
        menu: Some(None),
        ..Default::default()
    };
    let (actions, _) = pass(
        &ctx,
        &view,
        &mut state,
        ToolbarsFrame::default(),
        vec![press(egui::Key::Escape)],
    );
    assert!(actions.is_empty());
    assert_eq!(state.menu, None);
    assert!(state.focus_add);
}

/// 메뉴를 어떻게 열었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    No,
    ByPointer,
    ByKeys,
}

/// Add item 메뉴를 `opened`대로 연 뒤(포인터로 열 때는 버튼의 포커스를 먼저 놓는다) ↓·↑·↓를 넣고 Tab(`shift`면
/// Shift+Tab) 한 번과 빈 패스 하나를 그린다. (Add item id, 그 뒤 egui 포커스)를 돌려준다. 메뉴를 열지 않으면 버튼에서
/// 바로 Tab을 넣는 대조다.
fn tab_around_add_item(opened: Opened, shift: bool) -> (egui::Id, Option<egui::Id>) {
    let view = ToolbarsView::from_settings(&BarsSettings::default());
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState {
        focus_add: true,
        ..Default::default()
    };
    let run = |state: &mut ToolbarsPaneState, events: Vec<egui::Event>| {
        drop(pass(&ctx, &view, state, ToolbarsFrame::default(), events));
    };
    let focused = || ctx.memory(|m| m.focused());
    run(&mut state, vec![]);
    run(&mut state, vec![]);
    let button = focused().expect("Add item takes the focus");
    match opened {
        Opened::No => {}
        Opened::ByKeys => run(&mut state, vec![press(egui::Key::Enter)]),
        Opened::ByPointer => {
            ctx.memory_mut(|m| m.surrender_focus(button));
            run(&mut state, vec![]);
            assert_eq!(focused(), None);
            let at = ctx
                .read_response(button)
                .expect("Add item is drawn")
                .rect
                .center();
            let pointer = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(
                &mut state,
                vec![egui::Event::PointerMoved(at), pointer(true), pointer(false)],
            );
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
                "{opened:?} {key:?} stays on Add item"
            );
        }
        assert!(state.menu.is_some(), "the arrow keys keep the menu open");
    }
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        },
    };
    run(&mut state, vec![tab]);
    run(&mut state, vec![]);
    assert_eq!(state.menu, None, "Tab closes the menu");
    (button, focused())
}

/// Add item 메뉴를 포인터로 열었든 키보드로 열었든, 메뉴 안에서 ↑·↓를 쓴 뒤의 Tab·Shift+Tab은 메뉴를 닫고 Add item 바로
/// 옆 컨트롤(메뉴를 열지 않은 Add item에서 같은 키를 넣은 자리)에 닿는다.
#[test]
fn tab_after_the_add_item_menu_moves_from_its_button() {
    for shift in [false, true] {
        let (button, plain) = tab_around_add_item(Opened::No, shift);
        assert!(
            plain.is_some() && plain != Some(button),
            "Tab leaves Add item"
        );
        for opened in [Opened::ByPointer, Opened::ByKeys] {
            let (again, after) = tab_around_add_item(opened, shift);
            assert_eq!(again, button);
            assert_eq!(after, plain, "{opened:?} shift={shift}");
        }
    }
}

/// 갤러리 프레임은 창 상태를 읽지도 쓰지도 않는다.
#[test]
fn a_pinned_frame_leaves_the_toolbars_state_alone() {
    let view = ToolbarsView::from_settings(&with_top_toolbar());
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState {
        toolbar: Some(1),
        menu: Some(Some(2)),
        focus_add: false,
    };
    let before = state.clone();
    let frame = ToolbarsFrame {
        toolbar: Some(2),
        add_open: true,
        ..Default::default()
    };
    let (actions, _) = pass(
        &ctx,
        &view,
        &mut state,
        frame,
        vec![press(egui::Key::Enter)],
    );
    assert!(actions.is_empty());
    assert_eq!(state, before);
}

/// 미리보기 크기(UI 배율 1): 사이드바면 그 폭 단계 × 항목 길이, 상·하 바면 바 높이 × 최소 폭 이상.
#[test]
fn the_preview_takes_its_bars_shape() {
    let th = theme();
    let ctx = tasty_egui_theme::new_context();
    let names = Names::new(&copy);
    let labels = names.labels();
    let ids = ["tools".to_string(), "settings".to_string()];
    let items = crate::toolbar_item_specs(&ids, WorkAreaSide::Right, 0, &labels);
    let mut sizes = Vec::new();
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                sizes.push(preview_size(ui, &th, BarEdge::Left, "narrow", &items));
                sizes.push(preview_size(ui, &th, BarEdge::Right, "wide", &items));
                sizes.push(preview_size(ui, &th, BarEdge::Top, "", &items));
                sizes.push(preview_size(ui, &th, BarEdge::Bottom, "", &[]));
            })
        });
    })
    .textures_delta
    .clear();
    let length = crate::widgets::toolbar::spec_length(&th, &items).value();
    assert_eq!(
        sizes[0],
        egui::vec2(th.sidebar_width_narrow().value(), length)
    );
    assert_eq!(
        sizes[1],
        egui::vec2(th.sidebar_width_wide().value(), length)
    );
    assert_eq!(sizes[2].y, th.band_height().value());
    assert!(sizes[2].x >= th.bars_toolbar_preview_min_width().value());
    assert_eq!(
        sizes[3],
        egui::vec2(
            th.bars_toolbar_preview_min_width().value(),
            th.band_height().value()
        )
    );
}

/// 미리보기는 그림이다: 포인터를 올리고 눌러도 모양(hover 바탕, 툴팁)이 바뀌지 않고, 조작이 없으며, 앵커를 적지 않는다.
#[test]
fn the_preview_takes_no_pointer() {
    let view = ToolbarsView::from_settings(&BarsSettings::default());
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState::default();
    // 미리보기 층의 모양만 센다. 창 바탕은 hover에 스크롤 막대를 그리므로 세지 않는다.
    let shapes = |out: &egui::FullOutput, preview: egui::Rect| {
        out.shapes
            .iter()
            .filter(|s| s.clip_rect.is_positive() && preview.contains_rect(s.clip_rect))
            .count()
    };
    pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
    let (_, rest) = pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
    let preview = ctx
        .memory(|m| {
            m.layer_ids()
                .find(|l| l.order == egui::Order::Middle)
                .and_then(|l| m.area_rect(l.id))
        })
        .expect("the preview is drawn on its own layer");
    // 세로 도구 모음의 첫 항목(Tools) 자리.
    let at = preview.left_top() + egui::vec2(preview.width() / 2.0, 20.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (actions, _) = pass(
        &ctx,
        &view,
        &mut state,
        ToolbarsFrame::default(),
        vec![egui::Event::PointerMoved(at), click(true), click(false)],
    );
    assert!(actions.is_empty());
    let mut last = None;
    for _ in 0..3 {
        last = Some(pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]).1);
    }
    let hovered = last.expect("passes ran");
    assert!(shapes(&rest, preview) > 0, "the preview draws its items");
    assert_eq!(
        shapes(&hovered, preview),
        shapes(&rest, preview),
        "hover changes nothing"
    );
    assert!(
        !ctx.memory(|m| m.layer_ids().any(|l| l.order == egui::Order::Tooltip)),
        "no tooltip opens over the preview"
    );
    assert_eq!(state, ToolbarsPaneState::default());
    assert!(
        crate::SidebarAnchor::Tools
            .rect_in(&ctx, crate::SidebarScope::PREVIEW)
            .is_none()
    );
}

/// 그린 글자와 말줄임 여부.
fn texts(out: &egui::FullOutput) -> Vec<(String, bool)> {
    fn walk(shape: &egui::Shape, into: &mut Vec<(String, bool)>) {
        match shape {
            egui::Shape::Text(text) => {
                into.push((text.galley.text().to_string(), text.galley.elided));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, into)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for clipped in &out.shapes {
        walk(&clipped.shape, &mut all);
    }
    all
}

/// 모르는 id는 행에 적힌 그대로(mono, 길면 말줄임) 서고, 고정 프레임의 `id_tip`이 그 행의 툴팁(id 전체)을 연다. 행
/// 조작은 저장 목록 위치다.
#[test]
fn an_unknown_id_row_shows_the_id_and_its_tooltip() {
    let long = "acme-cloud-dashboard-plugin/open-deployments-panel-for-the-current-cluster";
    let mut view = ToolbarsView::from_settings(&BarsSettings::default());
    view.items.insert(
        1,
        vec!["tools".into(), "git-helper/git".into(), long.into()],
    );
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState::default();
    let frame = || ToolbarsFrame {
        toolbar: Some(1),
        id_tip: Some(long),
        ..Default::default()
    };
    pass(&ctx, &view, &mut state, frame(), vec![]);
    let (_, out) = pass(&ctx, &view, &mut state, frame(), vec![]);
    let drawn = texts(&out);
    assert!(
        drawn.iter().any(|(t, _)| t == "git-helper/git"),
        "{drawn:?}"
    );
    let long_ones: Vec<bool> = drawn
        .iter()
        .filter(|(t, _)| t == long)
        .map(|(_, elided)| *elided)
        .collect();
    assert!(
        long_ones.contains(&true),
        "the row cuts the long id: {drawn:?}"
    );
    assert!(
        long_ones.contains(&false),
        "the tooltip holds the whole id: {drawn:?}"
    );
}

/// 미리보기에서도 모르는 항목은 hover에 id 툴팁을 띄운다. 누름은 조작을 내지 않고 앵커도 적지 않는다.
#[test]
fn the_preview_shows_an_unknown_items_id_on_hover() {
    let mut view = ToolbarsView::from_settings(&with_top_toolbar());
    view.items.insert(2, vec!["git-helper/git".into()]);
    let ctx = tasty_egui_theme::new_context();
    let mut state = ToolbarsPaneState {
        toolbar: Some(2),
        ..Default::default()
    };
    let before = state.clone();
    pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
    pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
    let preview = ctx
        .memory(|m| {
            m.layer_ids()
                .find(|l| l.order == egui::Order::Middle)
                .and_then(|l| m.area_rect(l.id))
        })
        .expect("the preview is drawn on its own layer");
    let (_, rest) = pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
    let rows = texts(&rest)
        .iter()
        .filter(|(t, _)| t == "git-helper/git")
        .count();
    assert_eq!(rows, 1, "the row writes the id once");
    // 가로 도구 모음의 유일한 항목은 왼쪽 끝 가까이에 선다. 가운데 줄을 따라 포인터를 옮기며 툴팁을 찾는다.
    let mut tip = None;
    let mut x = preview.left() + 1.0;
    while tip.is_none() && x < preview.right() {
        let at = egui::pos2(x, preview.center().y);
        pass(
            &ctx,
            &view,
            &mut state,
            ToolbarsFrame::default(),
            vec![egui::Event::PointerMoved(at)],
        );
        // 포인터가 멈춘 뒤 egui 툴팁 대기(0.5초)가 지날 만큼 그린다. 시각을 주지 않은 패스는 1/60초씩 간다.
        for _ in 0..40 {
            let (_, out) = pass(&ctx, &view, &mut state, ToolbarsFrame::default(), vec![]);
            // 행에도 id가 한 번 적힌다. 툴팁이 서면 둘이다.
            let ids = texts(&out)
                .iter()
                .filter(|(t, _)| t == "git-helper/git")
                .count();
            if ids >= 2 {
                tip = Some(at);
            }
        }
        x += 4.0;
    }
    let at = tip.expect("the unknown item's id shows on hover over the preview");
    assert!(ctx.memory(|m| m.layer_ids().any(|l| l.order == egui::Order::Tooltip)));
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (actions, _) = pass(
        &ctx,
        &view,
        &mut state,
        ToolbarsFrame::default(),
        vec![click(true), click(false)],
    );
    assert!(actions.is_empty(), "a press on the preview does nothing");
    assert_eq!(state, before);
    assert!(
        crate::SidebarAnchor::Tools
            .rect_in(&ctx, crate::SidebarScope::PREVIEW)
            .is_none()
    );
}
