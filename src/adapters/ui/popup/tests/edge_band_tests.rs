//! 테두리로 크기를 바꾸는 팝업(`resize_handle: Edges`) 전부에 켠 테두리 띠의 누름 결과. 포트 스캐너와 원격 도구를
//! 제품 본문으로 그려, 띠 위 버튼·스크롤바 손잡이·콘텐츠 없는 자리를 끌었을 때 팝업 사각형이 어떻게 되는지 본다.

use crate::adapters::ui::popup::kinds::port_scanner::{
    PORT_SCANNER_POPUP_ID, PortRowView, PortScanState, ScanScope, SourceTag,
};
use crate::adapters::ui::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID;
use crate::adapters::ui::popup::{PopupId, defs};
use tasty_model::popup_kind::PopupScope;

const SCREEN: egui::Vec2 = egui::vec2(1600.0, 900.0);

/// 팝업 층을 한 프레임 그리고 egui 출력을 돌려준다.
fn pass(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let term = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(0.0),
        y: tasty_model::PhysicalPx(0.0),
        width: tasty_model::PhysicalPx(SCREEN.x),
        height: tasty_model::PhysicalPx(SCREEN.y),
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_popups(ctx, state, engine, &[], term, 1.0);
    });
    out.textures_delta.clear();
    // 앱은 프레임 끝에 누름 스냅샷을 지운다(`egui_bridge`).
    state.press_snapshot = None;
    out
}

/// [`pass`]가 그린 글자와 그 사각형.
fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    pass(ctx, state, engine, events)
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// `from`에서 눌러 `by`만큼 끌고 놓는다.
fn drag(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    from: egui::Pos2,
    by: egui::Vec2,
) {
    frame(ctx, state, engine, vec![egui::Event::PointerMoved(from)]);
    frame(ctx, state, engine, vec![press(from, true)]);
    frame(
        ctx,
        state,
        engine,
        vec![egui::Event::PointerMoved(from + by / 2.0)],
    );
    frame(
        ctx,
        state,
        engine,
        vec![egui::Event::PointerMoved(from + by)],
    );
    frame(ctx, state, engine, vec![press(from + by, false)]);
    frame(ctx, state, engine, Vec::new());
}

fn rows() -> Vec<PortRowView> {
    (0..40)
        .map(|i| PortRowView {
            port: 3000 + i,
            addr_display: "127.0.0.1".to_string(),
            pid: Some(1000 + u32::from(i)),
            process_name: Some(format!("proc{i}")),
            source: SourceTag::External,
            state: tasty_portscan::PortState::Listen,
            favorited: false,
        })
        .collect()
}

/// 창 범위 (300, 120)에 팝업을 키 주인으로 열고 몇 프레임 그린다. 포트 스캐너는 40행 조회 결과를 미리 넣는다.
/// 마지막 프레임의 글자를 돌려준다.
fn open(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    id: PopupId,
) -> Vec<(String, egui::Rect)> {
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state.port_scan = PortScanState::Ready {
        rows: rows(),
        scope: ScanScope::Tasty,
    };
    state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(id, PopupScope::Window)
                .with_payload(if id == PORT_SCANNER_POPUP_ID {
                    crate::adapters::ui::popup::kinds::port_scanner::tasty_payload()
                } else {
                    crate::adapters::ui::popup::PopupPayload::None
                })
                .at(egui::pos2(300.0, 120.0))
                .focused(),
            true,
        )
        .expect("열린다");
    for _ in 0..3 {
        frame(ctx, state, engine, Vec::new());
    }
    frame(ctx, state, engine, Vec::new())
}

fn rect_of(state: &crate::state::MainViewState, id: PopupId) -> egui::Rect {
    state.popups.visible_rect(id).expect("열린 팝업")
}

fn text(texts: &[(String, egui::Rect)], want: &str) -> egui::Rect {
    texts
        .iter()
        .find(|(t, _)| t == want)
        .unwrap_or_else(|| panic!("{want:?} 가 그려지지 않았다"))
        .1
}

/// Given 40행이라 스크롤되는 포트 스캐너, When 행의 왼쪽 즐겨찾기 버튼·오른쪽 끝 칸(둘 다 클릭만 감지)과 띠가
/// 겹친 자리, 오른쪽 스크롤바(누르고 끄는 위젯)를 눌러 끌면, Then 팝업 사각형이 그대로고 스크롤바를 아래로 끈
/// 뒤에는 목록이 스크롤된다. 띠보다 그 위젯이 누름을 가진다.
#[test]
fn port_scanner_row_buttons_and_scrollbar_keep_the_press() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let texts = open(&ctx, &mut state, &read, PORT_SCANNER_POPUP_ID);
    let rect = rect_of(&state, PORT_SCANNER_POPUP_ID);
    let row = text(&texts, "3002").center().y;
    for (what, at, by) in [
        (
            "왼쪽 띠 위 즐겨찾기 버튼",
            egui::pos2(rect.min.x + 4.5, row),
            egui::vec2(-30.0, 0.0),
        ),
        (
            "오른쪽 띠 위 행 끝 칸",
            egui::pos2(rect.max.x - 3.0, row),
            egui::vec2(30.0, 0.0),
        ),
    ] {
        drag(&ctx, &mut state, &read, at, by);
        assert_eq!(
            rect_of(&state, PORT_SCANNER_POPUP_ID),
            rect,
            "{what}를 끌었더니 팝업 크기가 바뀌었다"
        );
    }

    let bar = egui::pos2(rect.max.x - 1.0, row);
    drag(&ctx, &mut state, &read, bar, egui::vec2(0.0, 60.0));
    assert_eq!(
        rect_of(&state, PORT_SCANNER_POPUP_ID),
        rect,
        "오른쪽 띠 위 스크롤바를 끌었더니 팝업 크기가 바뀌었다"
    );
    let scrolled = frame(&ctx, &mut state, &read, Vec::new());
    let row_after = scrolled
        .iter()
        .find(|(t, _)| t == "3002")
        .map(|(_, r)| r.center().y);
    assert!(
        row_after.is_none_or(|y| y < row),
        "스크롤바를 아래로 끌었는데 목록이 스크롤되지 않았다: 3002 행 {row} → {row_after:?}"
    );
}

/// Given 포트 스캐너, When 검색 입력칸 줄 옆 왼쪽 띠와 위쪽 띠를 끌면, Then 잡은 변이 놓은 포인터 자리로 온다.
/// 이 자리는 띠를 직접 덮는 위젯이 없고 입력칸이 egui 근접 판정 거리 안에 있다.
#[test]
fn port_scanner_band_beside_the_filter_resizes() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let texts = open(&ctx, &mut state, &read, PORT_SCANNER_POPUP_ID);
    let rect = rect_of(&state, PORT_SCANNER_POPUP_ID);
    let filter = text(&texts, crate::i18n::t("port_scanner.search_placeholder")).center();

    let left = egui::pos2(rect.min.x + 3.0, filter.y);
    drag(&ctx, &mut state, &read, left, egui::vec2(-30.0, 0.0));
    let after = rect_of(&state, PORT_SCANNER_POPUP_ID);
    assert_eq!(after.min.x, left.x - 30.0, "왼쪽 변이 포인터를 따라온다");
    assert_eq!(after.max, rect.max, "오른쪽 아래는 그대로다");

    let top = egui::pos2(filter.x, after.min.y + 3.0);
    drag(&ctx, &mut state, &read, top, egui::vec2(0.0, -30.0));
    assert_eq!(
        rect_of(&state, PORT_SCANNER_POPUP_ID).min.y,
        top.y - 30.0,
        "위 변이 포인터를 따라온다"
    );
}

/// 포인터를 `at`에 올리고 정착한 커서. 누를 위젯은 직전 패스의 배치로 정하므로 한 번 더 그린다.
fn cursor_at(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    at: egui::Pos2,
) -> egui::CursorIcon {
    pass(ctx, state, engine, vec![egui::Event::PointerMoved(at)]);
    pass(ctx, state, engine, Vec::new())
        .platform_output
        .cursor_icon
}

/// Given 스크롤되는 포트 스캐너, When 띠 위 여러 자리에 포인터를 올리면, Then 크기 조절 커서는 누르면 크기 조절이
/// 시작되는 자리에서만 보인다. 행 버튼과 스크롤바가 누름을 가지는 자리에서는 보이지 않는다.
#[test]
fn the_resize_cursor_shows_only_where_a_press_resizes() {
    use egui::CursorIcon as C;
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let id = PORT_SCANNER_POPUP_ID;
    let texts = open(&ctx, &mut state, &read, id);
    let rect = rect_of(&state, id);
    let row = text(&texts, "3002").center().y;
    let filter = text(&texts, crate::i18n::t("port_scanner.search_placeholder")).center();
    let resize = [
        C::ResizeHorizontal,
        C::ResizeVertical,
        C::ResizeNwSe,
        C::ResizeNeSw,
    ];
    for (what, at, resizes) in [
        ("즐겨찾기 버튼", egui::pos2(rect.min.x + 4.5, row), false),
        ("행 끝 칸", egui::pos2(rect.max.x - 3.0, row), false),
        ("스크롤바", egui::pos2(rect.max.x - 1.0, row), false),
        (
            "검색칸 옆 왼쪽 띠",
            egui::pos2(rect.min.x + 3.0, filter.y),
            true,
        ),
        ("위쪽 띠", egui::pos2(filter.x, rect.min.y + 3.0), true),
        ("왼쪽 위 모서리", rect.min + egui::vec2(2.0, 2.0), true),
    ] {
        let cursor = cursor_at(&ctx, &mut state, &read, at);
        assert_eq!(resize.contains(&cursor), resizes, "{what}: {cursor:?}");
        frame(&ctx, &mut state, &read, vec![press(at, true)]);
        let started = state
            .popups
            .instances_of(id)
            .next()
            .unwrap()
            .resizing
            .is_some();
        frame(&ctx, &mut state, &read, vec![press(at, false)]);
        assert_eq!(started, resizes, "{what}: 누름이 크기 조절을 시작하는지");
    }
}

/// Given 원격 도구의 왼쪽 띠를 잡고 끄는 중, When 포인터가 띠를 벗어나 콘텐츠 위로 가면, Then 크기 조절 커서가
/// 유지된다.
#[test]
fn the_resize_cursor_stays_while_dragging_over_the_content() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    open(&ctx, &mut state, &read, REMOTE_TOOL_POPUP_ID);
    let rect = rect_of(&state, REMOTE_TOOL_POPUP_ID);
    let left = egui::pos2(rect.min.x + 3.0, rect.center().y);
    let resize = egui::CursorIcon::ResizeHorizontal;
    assert_eq!(cursor_at(&ctx, &mut state, &read, left), resize);
    frame(&ctx, &mut state, &read, vec![press(left, true)]);
    for x in [left.x - 30.0, rect.center().x, rect.max.x - 60.0] {
        let at = egui::pos2(x, left.y);
        assert_eq!(cursor_at(&ctx, &mut state, &read, at), resize, "x={x}");
    }
}

/// Given 원격 도구, When 왼쪽 띠 가운데와 오른쪽 아래 모서리를 끌면, Then 잡은 변이 놓은 포인터 자리로 온다.
#[test]
fn remote_tool_bands_resize() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    open(&ctx, &mut state, &read, REMOTE_TOOL_POPUP_ID);
    let rect = rect_of(&state, REMOTE_TOOL_POPUP_ID);

    let left = egui::pos2(rect.min.x + 3.0, rect.center().y);
    drag(&ctx, &mut state, &read, left, egui::vec2(-30.0, 0.0));
    let after = rect_of(&state, REMOTE_TOOL_POPUP_ID);
    assert_eq!(after.min.x, left.x - 30.0, "왼쪽 변이 포인터를 따라온다");
    assert_eq!(after.max, rect.max, "오른쪽 아래는 그대로다");

    let corner = after.max - egui::vec2(3.0, 3.0);
    drag(&ctx, &mut state, &read, corner, egui::vec2(40.0, 30.0));
    assert_eq!(
        rect_of(&state, REMOTE_TOOL_POPUP_ID).max,
        corner + egui::vec2(40.0, 30.0),
        "오른쪽 아래 모서리가 포인터를 따라온다"
    );
}

#[test]
fn the_window_shell_and_input_stay_below_the_titlebar_while_dragging() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let id = PORT_SCANNER_POPUP_ID;
    open(&ctx, &mut state, &read, id);
    let theme = crate::theme::theme();
    let top = theme.titlebar_height.value();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let check = |state: &crate::state::MainViewState| {
        let popup = state.popups.instances_of(id).next().unwrap();
        assert_eq!(popup.popup_rect().top() - theme.border_width.value(), top);
        assert_eq!(popup.input_rect(None, screen).unwrap().top(), top);
    };
    let grab = state
        .popups
        .instances_of(id)
        .next()
        .unwrap()
        .title_rect()
        .center();
    frame(
        &ctx,
        &mut state,
        &read,
        vec![egui::Event::PointerMoved(grab)],
    );
    frame(&ctx, &mut state, &read, vec![press(grab, true)]);
    for y in [60.0, 2.0] {
        frame(
            &ctx,
            &mut state,
            &read,
            vec![egui::Event::PointerMoved(egui::pos2(grab.x, y))],
        );
    }
    assert!(state.popups.instances_of(id).next().unwrap().dragging);
    check(&state);
    frame(
        &ctx,
        &mut state,
        &read,
        vec![press(egui::pos2(grab.x, 2.0), false)],
    );
    state
        .popups
        .popups
        .iter_mut()
        .find(|p| p.id == id)
        .unwrap()
        .pos
        .y = 0.0;
    frame(&ctx, &mut state, &read, vec![]);
    check(&state);
}
