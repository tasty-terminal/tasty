//! 테두리로 크기를 바꾸는 팝업(`resize_handle: Edges`) 전부에 켠 테두리 띠의 누름 결과. 포트 스캐너와 원격 도구를
//! 제품 본문으로 그려, 띠 위 버튼·스크롤바 손잡이·콘텐츠 없는 자리를 끌었을 때 팝업 사각형이 어떻게 되는지 본다.

use crate::adapters::ui::popup::port_scanner::{
    PORT_SCANNER_POPUP_ID, PortRowView, PortScanState, ScanScope, SourceTag,
};
use crate::adapters::ui::popup::remote_tool::REMOTE_TOOL_POPUP_ID;
use crate::adapters::ui::popup::{PopupId, defs};
use crate::model::popup_kind::PopupScope;

const SCREEN: egui::Vec2 = egui::vec2(1600.0, 900.0);

/// 팝업 층을 한 프레임 그리고 그려진 글자와 그 사각형을 돌려준다.
fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    let term = crate::model::PhysicalRect {
        x: crate::model::PhysicalPx(0.0),
        y: crate::model::PhysicalPx(0.0),
        width: crate::model::PhysicalPx(SCREEN.x),
        height: crate::model::PhysicalPx(SCREEN.y),
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let out = ctx.run(raw, |ctx| {
        crate::adapters::ui::draw_popups(ctx, state, engine, &[], term, 1.0);
    });
    // 앱은 프레임 끝에 누름 스냅샷을 지운다(`egui_bridge`).
    state.press_snapshot = None;
    out.shapes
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
    engine: &crate::runtime::engine_read::EngineRead<'_>,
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
    engine: &crate::runtime::engine_read::EngineRead<'_>,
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
    let ctx = egui::Context::default();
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
    let ctx = egui::Context::default();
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

/// Given 원격 도구, When 왼쪽 띠 가운데와 오른쪽 아래 모서리를 끌면, Then 잡은 변이 놓은 포인터 자리로 온다.
#[test]
fn remote_tool_bands_resize() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = egui::Context::default();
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
