//! 팝업 테두리와 제목 줄에서 X 서버가 실제로 보이는 커서. egui가 고른 값만 보면 그 뒤 창에 직접 설정한 커서가
//! 덮는 것을 놓치므로 XFixes로 화면의 커서 이름을 읽는다.

use crate::gui_common::{GuiTestInstance, shared};
use enigo::{Button, Direction, Key, Keyboard as _, Mouse as _};
use serde_json::json;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
};
use x11rb::rust_connection::RustConnection;

/// 커서가 이 시간 동안 그대로여야 정착한 것으로 본다. 잠깐 보였다가 덮이는 커서를 가른다.
const HOLD: Duration = Duration::from_millis(250);

/// 화면 상태가 바뀌기를 기다리는 기한.
const WAIT: Duration = Duration::from_secs(3);

/// 방향마다 커서 테마가 쓰는 이름. 테마에 따라 CSS 이름이나 옛 X 이름이 온다.
const HORIZONTAL: &[&str] = &["ew-resize", "h_double_arrow", "sb_h_double_arrow"];
const VERTICAL: &[&str] = &["ns-resize", "v_double_arrow", "sb_v_double_arrow"];
const NW_SE: &[&str] = &["nwse-resize", "bd_double_arrow", "size_fdiag"];
const NE_SW: &[&str] = &["nesw-resize", "fd_double_arrow", "size_bdiag"];
const TEXT: &[&str] = &["text", "xterm", "ibeam"];
const DEFAULT: &[&str] = &["default", "left_ptr", "arrow"];
const GRABBING: &[&str] = &["grabbing", "closedhand"];
/// 끌어 낸 파일을 받을 창이 없는 자리.
const OUTSIDE: &[&str] = &["no-drop", "not-allowed", "circle", "crossed_circle"];
/// 창 오른쪽 끝의 창 크기 조절.
const WINDOW_RIGHT: &[&str] = &["e-resize", "right_side", "ew-resize", "h_double_arrow"];
const GRAB: &[&str] = &["grab", "openhand", "fleur", "hand1"];

struct Screen {
    conn: RustConnection,
    window: u32,
    scale: f32,
}

impl Screen {
    fn of(inst: &GuiTestInstance) -> Self {
        let (conn, _) = x11rb::connect(None).expect("x11rb connect");
        conn.xfixes_query_version(5, 0)
            .expect("XFixes version send")
            .reply()
            .expect("XFixes version");
        let windows = inst.call("debug.window.list", json!({}));
        let window = windows["windows"]
            .as_array()
            .and_then(|all| all.iter().find(|w| w["kind"] == "main"))
            .and_then(|w| w["id"].as_u64().or_else(|| w["window_id"].as_u64()))
            .unwrap_or_else(|| panic!("main window id: {windows}"));
        let surface = inst.debug_focused_surface().expect("focused surface");
        let scale =
            inst.call("debug.surface_rect", json!({ "surface_id": surface }))["scale_factor"]
                .as_f64()
                .expect("scale factor") as f32;
        Self {
            conn,
            window: u32::try_from(window).expect("X11 window id"),
            scale,
        }
    }

    /// 창 안 논리 좌표로 포인터를 옮긴다. 서버가 실제 motion을 낸다.
    fn move_to(&self, (x, y): (f32, f32)) {
        let at = |v: f32| (v * self.scale).round() as i16;
        self.conn
            .warp_pointer(x11rb::NONE, self.window, 0, 0, 0, 0, at(x), at(y))
            .expect("warp send")
            .check()
            .expect("warp");
    }

    /// 모달 창을 화면 끝으로 치운다. X 서버는 포인터 아래 창의 커서를 보이므로, 본창의 커서를 읽으려면 모달이
    /// 포인터를 덮지 않아야 한다.
    fn move_modal_away(&self, modal: u64) {
        let modal = u32::try_from(modal).expect("X11 modal id");
        let root = self.root();
        let width = self
            .conn
            .get_geometry(root)
            .expect("geometry send")
            .reply()
            .expect("geometry")
            .width;
        self.conn
            .configure_window(
                modal,
                &ConfigureWindowAux::new().x(i32::from(width) - 1).y(0),
            )
            .expect("move send")
            .check()
            .expect("move the modal");
        assert!(
            holds_by(Instant::now() + WAIT, || self.over_main_window()),
            "포인터가 본창 위에 있어야 한다"
        );
    }

    /// 창 닫기 버튼처럼 본창에 닫기를 요청한다(`WM_DELETE_WINDOW`). 기본 설정에서는 종료 확인 창이 열린다.
    fn ask_to_close(&self) {
        let atom = |name: &[u8]| {
            self.conn
                .intern_atom(false, name)
                .expect("atom send")
                .reply()
                .expect("atom")
                .atom
        };
        let event = ClientMessageEvent::new(
            32,
            self.window,
            atom(b"WM_PROTOCOLS"),
            [atom(b"WM_DELETE_WINDOW"), x11rb::CURRENT_TIME, 0, 0, 0],
        );
        self.conn
            .send_event(false, self.window, EventMask::NO_EVENT, event)
            .expect("close send")
            .check()
            .expect("close request");
    }

    fn root(&self) -> u32 {
        self.conn
            .query_tree(self.window)
            .expect("tree send")
            .reply()
            .expect("tree")
            .root
    }

    /// 포인터 아래 창들(맨 위부터 안쪽으로) 가운데 본창이 있는지.
    fn over_main_window(&self) -> bool {
        let mut at = self.root();
        while at != x11rb::NONE {
            if at == self.window {
                return true;
            }
            at = self
                .conn
                .query_pointer(at)
                .expect("pointer send")
                .reply()
                .expect("pointer")
                .child;
        }
        false
    }

    fn cursor(&self) -> String {
        let image = self
            .conn
            .xfixes_get_cursor_image_and_name()
            .expect("cursor send")
            .reply()
            .expect("cursor");
        String::from_utf8_lossy(&image.name).into_owned()
    }

    /// `want` 가운데 하나가 [`HOLD`] 동안 이어지는지 본다. 아니면 본 커서를 차례대로 돌려준다.
    fn holds(&self, want: &[&str]) -> Result<(), Vec<String>> {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut seen: Vec<String> = Vec::new();
        let mut since: Option<Instant> = None;
        while Instant::now() < deadline {
            let now = self.cursor();
            if seen.last() != Some(&now) {
                seen.push(now.clone());
            }
            if !want.contains(&now.as_str()) {
                since = None;
            } else if since.get_or_insert_with(Instant::now).elapsed() >= HOLD {
                return Ok(());
            }
            tasty_utils::time::sleep(Duration::from_millis(3));
        }
        Err(seen)
    }
}

/// 열린 팝업의 논리 사각형(x, y, w, h).
fn popup_rect(inst: &GuiTestInstance, id: &str) -> Option<[f32; 4]> {
    let list = inst.call("debug.host_popup.list", json!({}));
    let all = list
        .as_array()
        .or_else(|| list["popups"].as_array())
        .expect("popup list");
    let rect = &all.iter().find(|p| p["id"] == id)?["rect"];
    let part = |key: &str| rect[key].as_f64().map(|v| v as f32);
    Some([part("x")?, part("y")?, part("w")?, part("h")?])
}

/// `id` 팝업의 사각형이 `want`를 만족할 때까지 기다린다.
fn wait_rect(
    inst: &GuiTestInstance,
    id: &str,
    what: &str,
    want: impl Fn([f32; 4]) -> bool,
) -> [f32; 4] {
    let mut seen = None;
    let held = holds_by(Instant::now() + WAIT, || {
        seen = popup_rect(inst, id);
        seen.is_some_and(&want)
    });
    assert!(held, "{id} {what}: {seen:?}");
    seen.expect("a rect that satisfied the wait")
}

fn press(inst: &mut GuiTestInstance) {
    inst.enigo
        .button(Button::Left, Direction::Press)
        .expect("press");
}

fn release(inst: &mut GuiTestInstance) {
    inst.enigo
        .button(Button::Left, Direction::Release)
        .expect("release");
}

fn open_popup(inst: &mut GuiTestInstance, id: &str, shortcut: char) -> [f32; 4] {
    inst.press_alt(Key::Unicode(shortcut));
    inst.wait_for_ui("popup has the focus", WAIT, |s| {
        s.gate_terms.host_popup_focused
    });
    wait_rect(inst, id, "open", |_| true)
}

fn close_popup(inst: &GuiTestInstance, id: &str) {
    inst.call("debug.host_popup.close", json!({ "popup_id": id }));
    inst.wait_for_ui("popup is gone", WAIT, |s| !s.gate_terms.host_popup_focused);
}

fn open_settings(inst: &mut GuiTestInstance, screen: &Screen) {
    inst.press_ctrl(Key::Unicode(','));
    let modal = inst
        .wait_for_ui("settings modal is up", WAIT, |s| s.settings_modal_is_up())
        .active_modal_id
        .expect("modal window id");
    screen.move_modal_away(modal);
}

fn close_settings(inst: &GuiTestInstance) {
    inst.close_active_modal();
    inst.wait_for_ui("settings modal is gone", WAIT, |s| {
        !s.settings_modal_is_up()
    });
}

/// 새 워크스페이스를 만들어 고르고 그 pane의 id를 돌려준다.
fn open_workspace(inst: &GuiTestInstance) -> u64 {
    let index = inst.create_workspace("popup cursor");
    inst.call("debug.switch_workspace", json!({ "index": index }));
    inst.wait_for_ui("new workspace", WAIT, |s| s.active_workspace == index);
    let workspace = inst.active_workspace_id();
    let panes = inst.call("pane.list", json!({}));
    panes
        .as_array()
        .and_then(|all| all.iter().find(|p| p["workspace_id"] == workspace))
        .and_then(|p| p["id"].as_u64())
        .unwrap_or_else(|| panic!("pane of workspace {workspace}: {panes}"))
}

/// `pane`을 좌우로 나눈다. 포커스는 원래 pane에 남는다.
fn split(inst: &GuiTestInstance, pane: u64) {
    inst.call(
        "split",
        json!({ "level": "pane", "target_pane": pane, "direction": "vertical" }),
    );
    inst.wait_for_ui("second pane", WAIT, |s| s.pane_count == 2);
}

/// 활성 워크스페이스의 셸이 모두 첫 출력을 낼 때까지 기다린다. 셸이 뜨는 중에 잡은 분할선은 끄는 도중에 원래 비율로
/// 돌아간다.
fn wait_for_shells(inst: &GuiTestInstance) {
    for id in inst.surface_ids_in_workspace(inst.active_workspace_id()) {
        let printed = holds_by(Instant::now() + WAIT, || {
            inst.call("surface.screen_text", json!({ "surface_id": id }))["text"]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        });
        assert!(printed, "shell of surface {id} printed nothing");
    }
}

/// surface의 논리 사각형(x, y, w, h).
fn surface_rect(inst: &GuiTestInstance, screen: &Screen, surface: u64) -> [f32; 4] {
    let rect = inst.call("debug.surface_rect", json!({ "surface_id": surface }))["rect"].clone();
    ["x", "y", "width", "height"]
        .map(|key| rect[key].as_f64().expect("surface rect") as f32 / screen.scale)
}

/// `first`가 아닌 워크스페이스를 지운다. workflow workspace는 닫을 수 없으므로 건너뛴다.
fn close_other_workspaces(inst: &GuiTestInstance, first: u64) {
    let all = inst.call("workspace.list", json!({}));
    let closable = all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|ws| ws["workflow"] != true);
    for id in closable.map(|ws| &ws["id"]) {
        if id.as_u64() != Some(first) {
            inst.call("workspace.close", json!({ "id": id }));
        }
    }
    inst.wait_for_ui("one workspace", WAIT, |s| s.workspace_count == 1);
}

/// 시험 본문을 돌리고, 중간에 실패해도 버튼을 떼고 모달과 팝업을 닫아 같은 인스턴스를 쓰는 뒤 시험에 남기지 않는다.
fn with_cleanup(body: impl FnOnce(&mut GuiTestInstance, &Screen)) {
    let mut inst = shared();
    let screen = Screen::of(&inst);
    let workspace = inst.active_workspace_id();
    let ran = catch_unwind(AssertUnwindSafe(|| body(&mut inst, &screen)));
    let Err(failure) = ran else {
        return;
    };
    // 정리도 실패하면 그 내용은 panic 훅이 찍는다. 시험의 결과는 처음 실패로 낸다.
    drop(catch_unwind(AssertUnwindSafe(|| {
        // 모달이 열려 있으면 본창이 뗌을 받지 못하므로 모달을 먼저 닫는다.
        if inst.ui_state().modal_open {
            inst.close_active_modal();
        }
        release(&mut inst);
        for id in ["child_graph", "workflow_list"] {
            if popup_rect(&inst, id).is_some() {
                inst.call("debug.host_popup.close", json!({ "popup_id": id }));
            }
        }
        close_other_workspaces(&inst, workspace);
    })));
    resume_unwind(failure);
}

/// 네 변과 네 모서리: 이름, 사각형 안 비율, 기대 커서.
const EDGES: [(&str, (f32, f32), &[&str]); 8] = [
    ("right", (1.0, 0.5), HORIZONTAL),
    ("left", (0.0, 0.5), HORIZONTAL),
    ("bottom", (0.5, 1.0), VERTICAL),
    ("top", (0.5, 0.0), VERTICAL),
    ("bottom right", (1.0, 1.0), NW_SE),
    ("top left", (0.0, 0.0), NW_SE),
    ("bottom left", (0.0, 1.0), NE_SW),
    ("top right", (1.0, 0.0), NE_SW),
];

/// Given 포커스를 가진 자식 그래프·workflow 목록 팝업, When 포인터를 네 변과 네 모서리의 테두리 띠 안에 올리고 그
/// 자리를 눌러 끌면, Then X 서버가 그 방향의 크기 조절 커서를 올린 동안과 끄는 동안 계속 보이고, 제목 줄에서는 이동
/// 손잡이 커서를 계속 보인다.
#[test]
#[ignore]
fn the_x_server_keeps_showing_the_popup_resize_cursor() {
    with_cleanup(|inst, screen| {
        let mut wrong = Vec::new();
        for (id, shortcut) in [("child_graph", 'g'), ("workflow_list", 'y')] {
            open_popup(inst, id, shortcut);
            for (edge, (fx, fy), want) in EDGES {
                let [x, y, w, h] = popup_rect(inst, id).expect("open popup");
                screen.move_to((x + w / 2.0, y + h / 2.0));
                // 띠 안쪽 2px. 끌 때는 바깥으로 간다.
                let out = |f: f32| if f == 0.5 { 0.0 } else { f * 2.0 - 1.0 };
                let at = (x + w * fx - 2.0 * out(fx), y + h * fy - 2.0 * out(fy));
                screen.move_to(at);
                if let Err(seen) = screen.holds(want) {
                    wrong.push(format!("{id} {edge} hover: {seen:?}"));
                }
                press(inst);
                screen.move_to((at.0 + 8.0 * out(fx), at.1 + 8.0 * out(fy)));
                // 잡은 변이 포인터 자리(6px 바깥)로 온다. 크기가 바뀐 뒤의 커서를 봐야 누르기 전의 커서로 통과하지 않는다.
                let grown = |r: [f32; 4]| {
                    (r[2] - w - 6.0 * out(fx).abs()).abs() <= 1.0
                        && (r[3] - h - 6.0 * out(fy).abs()).abs() <= 1.0
                };
                wait_rect(
                    inst,
                    id,
                    &format!("{edge} grows from {w}x{h} while held"),
                    grown,
                );
                if let Err(seen) = screen.holds(want) {
                    wrong.push(format!("{id} {edge} drag: {seen:?}"));
                }
                let held = popup_rect(inst, id).expect("open popup");
                release(inst);
                // 뗌을 처리하지 않았으면 잡은 변이 이 이동을 따라오고 크기 조절 커서가 남는다.
                screen.move_to((held[0] + 60.0, held[1] + 14.0));
                if let Err(seen) = screen.holds(GRAB) {
                    wrong.push(format!("{id} {edge}, title after release: {seen:?}"));
                }
                let ended = popup_rect(inst, id);
                if ended != Some(held) {
                    wrong.push(format!("{id} {edge} after release: {held:?} -> {ended:?}"));
                }
            }
            close_popup(inst, id);
        }
        assert!(wrong.is_empty(), "기대와 다른 커서:\n{}", wrong.join("\n"));
    });
}

/// Given 옆 pane에 터미널이 있는 자식 그래프 팝업, When 왼쪽 변을 잡고 최소 폭을 지나 그 터미널 위까지 끌거나 제목
/// 줄을 잡고 범위 끝을 지나 그 위까지 끌면, Then 끄는 동안 X 서버가 터미널 커서 대신 크기 조절·이동 커서를 보인다.
#[test]
#[ignore]
fn the_popup_drag_cursor_stays_over_a_neighboring_terminal() {
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        let pane = open_workspace(inst);
        // 나눈 pane보다 좁아야 네 변이 모두 그 안에 들어가므로, 나누기 전에 폭을 줄인다.
        let [x, y, w, h] = open_popup(inst, "child_graph", 'g');
        screen.move_to((x + w - 2.0, y + h / 2.0));
        assert_eq!(screen.holds(HORIZONTAL), Ok(()), "right edge");
        press(inst);
        screen.move_to((x + w - 182.0, y + h / 2.0));
        wait_rect(inst, "child_graph", "gets narrower", |r| r[2] < w - 170.0);
        release(inst);
        // 나누어도 포커스는 원래 pane에 남아, 팝업은 왼쪽 pane에 뜨고 오른쪽 pane에는 새 터미널이 있다.
        split(inst, pane);
        let surface = inst.debug_focused_surface().expect("focused surface");
        let scope = surface_rect(inst, screen, surface);
        let [x, y, w, h] = wait_rect(inst, "child_graph", "fits in the left pane", |r| {
            r[0] >= scope[0] && r[0] + r[2] <= scope[0] + scope[2] + 1.0
        });
        let neighbor = (
            inst.client_size().0 as f32 / screen.scale - 60.0,
            y + h / 2.0,
        );
        screen.move_to(neighbor);
        let mut wrong = Vec::new();
        let mut check = |at: &str, want: &[&str]| {
            if let Err(seen) = screen.holds(want) {
                wrong.push(format!("{at}: {seen:?}"));
            }
        };
        check("neighbor", TEXT);

        screen.move_to((x + 2.0, y + h / 2.0));
        check("left edge", HORIZONTAL);
        press(inst);
        screen.move_to(neighbor);
        // 왼쪽 변은 최소 폭에서 멈추고 오른쪽 변은 그대로다.
        let narrow = wait_rect(inst, "child_graph", "stops at the minimum width", |r| {
            r[2] < w && (r[0] + r[2] - x - w).abs() <= 1.0 && r[0] + r[2] < neighbor.0
        });
        check("resize over the neighbor", HORIZONTAL);
        release(inst);
        check("released over the neighbor", TEXT);

        screen.move_to((narrow[0] + 60.0, y + 14.0));
        check("title", GRAB);
        press(inst);
        screen.move_to(neighbor);
        // 가로로는 범위 끝에서 멈추고, 이웃 자리의 높이만큼 아래로 간다.
        wait_rect(inst, "child_graph", "stops inside its pane", |r| {
            r[1] > narrow[1] && r[0] + r[2] < neighbor.0
        });
        check("move over the neighbor", GRABBING);
        release(inst);
        check("released over the neighbor after a move", TEXT);

        close_popup(inst, "child_graph");
        close_other_workspaces(inst, first);
        assert!(wrong.is_empty(), "기대와 다른 커서:\n{}", wrong.join("\n"));
    });
}

/// Given 팝업 테두리나 터미널 위의 포인터, When 설정 모달을 열면, Then 본창의 X 커서가 직전 모양으로 남지 않고 기본
/// 커서가 되고, 모달을 닫고 포인터를 움직이면 그 자리의 커서가 다시 보인다.
#[test]
#[ignore]
fn a_modal_returns_the_main_window_cursor_to_the_default() {
    with_cleanup(|inst, screen| {
        let mut wrong = Vec::new();
        let mut check = |at: &str, want: &[&str]| {
            if let Err(seen) = screen.holds(want) {
                wrong.push(format!("{at}: {seen:?}"));
            }
        };
        let [x, y, w, h] = open_popup(inst, "child_graph", 'g');
        let edge = (x + 2.0, y + h / 2.0);
        screen.move_to(edge);
        check("edge", HORIZONTAL);
        open_settings(inst, screen);
        check("edge, modal open", DEFAULT);
        screen.move_to((edge.0 + 1.0, edge.1 + 3.0));
        check("moved along the edge, modal open", DEFAULT);
        close_settings(inst);
        screen.move_to(edge);
        check("edge, modal closed", HORIZONTAL);
        close_popup(inst, "child_graph");

        let terminal = (x + w / 2.0, y + h / 2.0);
        screen.move_to(terminal);
        check("terminal", TEXT);
        open_settings(inst, screen);
        check("terminal, modal open", DEFAULT);
        close_settings(inst);
        screen.move_to((terminal.0 + 3.0, terminal.1));
        check("terminal, modal closed", TEXT);
        assert!(wrong.is_empty(), "기대와 다른 커서:\n{}", wrong.join("\n"));
    });
}

/// Given 크기를 조절하거나 옮기는 중인 팝업, When 버튼을 누른 채 모달을 열고 모달이 열린 동안 버튼을 떼면, Then 그
/// 동작이 모달을 열 때 끝나, 모달을 닫고 포인터를 움직여도 팝업이 따라오지 않고 커서도 그 자리의 것이다.
#[test]
#[ignore]
fn a_modal_ends_a_held_popup_resize_and_move() {
    with_cleanup(|inst, screen| {
        for (what, grab) in [("resize", (2.0, 0.5)), ("move", (80.0, 0.0))] {
            let [x, y, w, h] = open_popup(inst, "child_graph", 'g');
            let at = (
                x + grab.0,
                if grab.1 == 0.0 {
                    y + 14.0
                } else {
                    y + h * grab.1
                },
            );
            screen.move_to(at);
            press(inst);
            screen.move_to((at.0 - 20.0, at.1));
            let held = wait_rect(inst, "child_graph", &format!("{what} while held"), |r| {
                (r[0] - x).abs() >= 10.0
            });
            open_settings(inst, screen);
            release(inst);
            close_settings(inst);
            for (dx, dy) in [(w / 2.0, h / 2.0), (w / 2.0 + 40.0, h / 2.0 + 30.0)] {
                screen.move_to((held[0] + dx, held[1] + dy));
                assert!(
                    screen.holds(GRABBING).is_err() && screen.holds(HORIZONTAL).is_err(),
                    "{what}: 끝난 동작의 커서가 남았다"
                );
            }
            assert_eq!(popup_rect(inst, "child_graph"), Some(held), "{what}");
            // 그 자리를 다시 올리면 새 동작을 시작할 수 있는 커서가 보인다.
            screen.move_to((held[0] + 2.0, held[1] + held[3] / 2.0));
            if let Err(seen) = screen.holds(HORIZONTAL) {
                panic!("{what}: 모달을 닫은 뒤 테두리 커서: {seen:?}");
            }
            close_popup(inst, "child_graph");
        }
    });
}

/// 탐색기와 터미널이 나란한 워크스페이스를 만들고 탐색기의 파일을 터미널을 지나 창 밖으로 끌어 낸다. 버튼은 누른
/// 채다. 터미널 위의 자리를 돌려준다.
fn drag_a_file_out(
    inst: &mut GuiTestInstance,
    screen: &Screen,
    folder: &std::path::Path,
) -> (f32, f32) {
    // 칸이 파일로 차서 고른 자리에 항상 파일이 있다.
    for n in 0..200 {
        std::fs::write(folder.join_local(format!("f{n:03}.txt")), "x").expect("file");
    }
    let pane = open_workspace(inst);
    split(inst, pane);
    let created = inst.call(
        "tab.create",
        json!({ "pane_id": pane, "type": "explorer", "view_mode": "list", "path": folder }),
    );
    let surface = created["surface_id"].as_u64().expect("explorer surface");
    inst.call("debug.switch_tab", json!({ "index": 1 }));
    inst.wait_for_ui("explorer tab", WAIT, |s| s.active_tab == 1);
    let [x, y, w, h] = surface_rect(inst, screen, surface);
    let file = (x + w * 0.7, y + h * 0.5);
    let width = inst.client_size().0 as f32 / screen.scale;
    let terminal = (width - 60.0, file.1);

    screen.move_to(terminal);
    assert_eq!(screen.holds(TEXT), Ok(()), "terminal");
    // 파일 목록을 읽기 전의 누름은 끌기가 되지 않으므로, 끌기가 시작될 때까지 다시 잡는다.
    let dragging = holds_by(Instant::now() + WAIT, || {
        release(inst);
        screen.move_to(file);
        press(inst);
        screen.move_to((file.0 - 20.0, file.1 + 4.0));
        screen.holds(GRABBING).is_ok()
    });
    assert!(dragging, "파일 끌기가 시작되지 않았다: {}", screen.cursor());
    screen.move_to(terminal);
    assert_eq!(screen.holds(TEXT), Ok(()), "dragging over the terminal");
    screen.move_to((width + 20.0, file.1));
    assert_eq!(screen.holds(OUTSIDE), Ok(()), "outside the window");
    terminal
}

/// Given 탐색기와 터미널이 나란한 창, When 탐색기의 파일을 터미널을 지나 창 밖으로 끌어 냈다가 놓고 같은 터미널로
/// 돌아오면, Then 끄는 동안의 커서도 화살표도 남지 않고 텍스트 커서가 다시 보인다.
#[test]
#[ignore]
fn the_terminal_cursor_returns_after_a_file_drag_out_of_the_window() {
    let folder = tempfile::tempdir().expect("file folder");
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        let terminal = drag_a_file_out(inst, screen, folder.path());
        release(inst);
        // 놓은 뒤의 끝은 비동기라 그 전의 이동은 끌기가 가져간다. 사용자가 포인터를 계속 움직이듯 옮기며 기다린다.
        let mut step = 0.0;
        let back = holds_by(Instant::now() + WAIT, || {
            step = 3.0 - step;
            screen.move_to((terminal.0 + step, terminal.1));
            screen.holds(TEXT).is_ok()
        });
        assert!(back, "back over the terminal: {}", screen.cursor());
        close_other_workspaces(inst, first);
    });
}

/// 시험 인스턴스를 멈춘 동안 `input`이 만든 사건은 다시 움직일 때 한꺼번에 처리된다. 그 사이에 프레임이 끼지 않는다.
fn in_one_batch(inst: &mut GuiTestInstance, input: impl FnOnce(&mut GuiTestInstance)) {
    /// 중간에 실패해도 인스턴스를 멈춘 채로 두지 않는다.
    struct Stopped(u32);
    impl Drop for Stopped {
        fn drop(&mut self) {
            drop(signal(self.0, "-CONT"));
        }
    }
    fn signal(pid: u32, name: &str) -> std::io::Result<std::process::ExitStatus> {
        std::process::Command::new("kill")
            .args([name, &pid.to_string()])
            .status()
    }
    let pid = inst.process_id();
    let stopped = Stopped(pid);
    assert!(signal(pid, "-STOP").expect("kill").success());
    let halted = holds_by(Instant::now() + WAIT, || {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|s| s.rsplit(')').next().is_some_and(|s| s.starts_with(" T")))
    });
    assert!(halted, "the instance did not stop");
    input(inst);
    drop(stopped);
}

/// Given 창 밖으로 끌어 낸 파일, When Escape로 끌기를 그만두고 버튼을 떼고 같은 터미널로 돌아오는 사건이 한 프레임
/// 안에 모이면, Then 화살표가 남지 않고 텍스트 커서가 보인다.
#[test]
#[ignore]
fn the_terminal_cursor_returns_when_a_cancelled_file_drag_comes_back_within_a_frame() {
    let folder = tempfile::tempdir().expect("file folder");
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        let terminal = drag_a_file_out(inst, screen, folder.path());
        inst.focus();
        in_one_batch(inst, |inst| {
            inst.enigo
                .key(Key::Escape, Direction::Click)
                .expect("escape");
            release(inst);
            screen.move_to(terminal);
            screen.move_to((terminal.0 + 3.0, terminal.1));
        });
        assert_eq!(screen.holds(TEXT), Ok(()), "back over the terminal");
        close_other_workspaces(inst, first);
    });
}

/// Given 창 밖으로 끌어 냈다가 사이드바 위로 되돌린 파일, When Escape로 끌기를 그만두고 포인터를 움직이지 않으면,
/// Then 끌기 전에 있던 터미널의 커서가 아니라 기본 커서를 보인다.
#[test]
#[ignore]
fn a_file_drag_that_ends_over_the_window_shows_the_default_cursor() {
    let folder = tempfile::tempdir().expect("file folder");
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        let terminal = drag_a_file_out(inst, screen, folder.path());
        inst.focus();
        screen.move_to((40.0, terminal.1));
        inst.enigo
            .key(Key::Escape, Direction::Click)
            .expect("escape");
        assert_eq!(screen.holds(DEFAULT), Ok(()), "over the sidebar");
        release(inst);
        close_other_workspaces(inst, first);
    });
}

/// Given 끄는 중인 분할선, When 버튼을 누른 채 종료 확인 창이 열리고 버튼을 확인 창이 열린 동안이나 닫은 뒤에 떼면,
/// Then 분할선은 그 자리에 남고 확인 창을 닫은 뒤의 이동을 따라가지 않으며 창 끝에서는 창 크기 조절 커서가 보인다.
#[test]
#[ignore]
fn a_modal_ends_a_held_divider_drag() {
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        let pane = open_workspace(inst);
        split(inst, pane);
        wait_for_shells(inst);
        let surface = inst.debug_focused_surface().expect("focused surface");
        let width = |inst: &GuiTestInstance| surface_rect(inst, screen, surface)[2];
        for during in [true, false] {
            let [x, y, w, h] = surface_rect(inst, screen, surface);
            let at = (x + w + 1.0, y + h / 2.0);
            screen.move_to(at);
            assert_eq!(screen.holds(HORIZONTAL), Ok(()), "divider");
            press(inst);
            screen.move_to((at.0 - 60.0, at.1));
            assert!(
                holds_by(Instant::now() + WAIT, || width(inst) < w - 40.0),
                "분할선이 포인터를 따라와야 한다: {w} -> {}",
                width(inst)
            );
            screen.ask_to_close();
            let modal = inst
                .wait_for_ui("quit modal is up", WAIT, |s| s.modal_open)
                .active_modal_id
                .expect("modal window id");
            screen.move_modal_away(modal);
            if during {
                release(inst);
            }
            inst.close_active_modal();
            inst.wait_for_ui("quit modal is gone", WAIT, |s| !s.modal_open);
            let ended = width(inst);
            assert!(ended < w - 40.0, "끌던 자리에 남아야 한다: {w} -> {ended}");
            for dx in [120.0, 160.0] {
                screen.move_to((at.0 + dx, at.1));
                assert_eq!(screen.holds(TEXT), Ok(()), "terminal after the modal");
            }
            assert_eq!(width(inst), ended, "모달을 닫은 뒤의 이동을 따라갔다");
            if !during {
                release(inst);
            }
            // 끝난 누름이 이동을 계속 가져가면 창 끝의 커서가 보이지 않는다.
            let window = inst.client_size().0 as f32 / screen.scale;
            screen.move_to((window - 2.0, at.1));
            assert_eq!(screen.holds(WINDOW_RIGHT), Ok(()), "during={during}");
            assert_eq!(width(inst), ended, "늦은 뗌이 분할선을 옮겼다");
        }
        close_other_workspaces(inst, first);
    });
}

/// Given 끌기 보고를 켠 터미널 앱 안에서 누른 버튼, When 종료 확인 창이 열리고 버튼을 확인 창이 열린 동안이나 닫은
/// 뒤에 떼면, Then 앱은 뗌을 한 번만 받고, 확인 창을 닫은 뒤의 이동을 누른 채 움직인 것으로 받지 않으며, 창
/// 끝에서는 창 크기 조절 커서가 보인다.
#[test]
#[ignore]
fn a_modal_ends_a_press_reported_to_a_terminal_app() {
    with_cleanup(|inst, screen| {
        let first = inst.active_workspace_id();
        open_workspace(inst);
        wait_for_shells(inst);
        let surface = inst.debug_focused_surface().expect("focused surface");
        let text = |inst: &GuiTestInstance| {
            inst.call("surface.screen_text", json!({ "surface_id": surface }))["text"]
                .as_str()
                .expect("screen text")
                .to_owned()
        };
        inst.call(
            "surface.send",
            json!({
                "surface_id": surface,
                "text": "stty -icanon -echo; printf '\\033[?1002h\\033[?1006h%s%s\\n' DRAG_ READY; cat -v\n",
            }),
        );
        let wait_text = |inst: &GuiTestInstance, what: &str, want: &dyn Fn(&str) -> bool| {
            let mut seen = String::new();
            let held = holds_by(Instant::now() + WAIT, || {
                seen = text(inst);
                want(&seen)
            });
            assert!(held, "{what}: {seen}");
        };
        wait_text(inst, "reports are on", &|t| t.contains("DRAG_READY"));
        let count = |t: &str, report: &str| t.replace('\n', "").matches(report).count();
        let released = |t: &str| {
            t.replace('\n', "")
                .split("^[[<0;")
                .skip(1)
                .filter(|r| {
                    r.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';')
                        .starts_with('m')
                })
                .count()
        };
        let [x, y, w, h] = surface_rect(inst, screen, surface);
        let at = (x + w / 2.0, y + h / 2.0);
        let mut wrong = Vec::new();
        for (n, during) in [true, false].into_iter().enumerate() {
            screen.move_to(at);
            press(inst);
            screen.move_to((at.0 - 60.0, at.1));
            wait_text(inst, "the app hears the drag", &|t| count(t, "^[[<32;") > n);
            screen.ask_to_close();
            let modal = inst
                .wait_for_ui("quit modal is up", WAIT, |s| s.modal_open)
                .active_modal_id
                .expect("modal window id");
            screen.move_modal_away(modal);
            if during {
                release(inst);
            }
            inst.close_active_modal();
            inst.wait_for_ui("quit modal is gone", WAIT, |s| !s.modal_open);
            let drags = count(&text(inst), "^[[<32;");
            for dx in [60.0, 120.0] {
                screen.move_to((at.0 + dx, at.1));
                if let Err(seen) = screen.holds(TEXT) {
                    wrong.push(format!("during={during} terminal: {seen:?}"));
                }
            }
            let window = inst.client_size().0 as f32 / screen.scale;
            screen.move_to((window - 2.0, at.1));
            if let Err(seen) = screen.holds(WINDOW_RIGHT) {
                wrong.push(format!("during={during} window edge: {seen:?}"));
            }
            if !during {
                release(inst);
            }
            // 새 누름과 뗌이 앱에 닿은 뒤에 세야 늦게 온 보고를 놓치지 않는다.
            screen.move_to(at);
            press(inst);
            release(inst);
            let ended = holds_by(Instant::now() + WAIT, || {
                released(&text(inst)) >= 2 * (n + 1)
            });
            let now = text(inst);
            if !ended || released(&now) != 2 * (n + 1) {
                wrong.push(format!("during={during} releases: {}", released(&now)));
            }
            if count(&now, "^[[<32;") != drags {
                wrong.push(format!(
                    "during={during} drags after the modal: {drags} -> {}",
                    count(&now, "^[[<32;")
                ));
            }
        }
        close_other_workspaces(inst, first);
        assert!(wrong.is_empty(), "기대와 다르다:\n{}", wrong.join("\n"));
    });
}

/// Given 터미널 위의 포인터, When 창을 나갔다가 같은 터미널로 돌아오는 사건이 한 프레임 안에 모이면, Then 화살표가
/// 남지 않고 텍스트 커서가 보인다.
#[test]
#[ignore]
fn the_terminal_cursor_returns_when_the_pointer_leaves_and_comes_back_within_a_frame() {
    with_cleanup(|inst, screen| {
        let surface = inst.debug_focused_surface().expect("focused surface");
        let [x, y, w, h] = surface_rect(inst, screen, surface);
        let terminal = (x + w / 2.0, y + h / 2.0);
        let width = inst.client_size().0 as f32 / screen.scale;
        screen.move_to(terminal);
        assert_eq!(screen.holds(TEXT), Ok(()), "terminal");
        in_one_batch(inst, |_| {
            screen.move_to((width + 20.0, terminal.1));
            screen.move_to(terminal);
            screen.move_to((terminal.0 + 3.0, terminal.1));
        });
        assert_eq!(screen.holds(TEXT), Ok(()), "back over the terminal");
    });
}
