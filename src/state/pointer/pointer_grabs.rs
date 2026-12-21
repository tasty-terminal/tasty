//! 창 하나의 포인터 잡기 표. 버튼마다 그 누름을 받은 곳(누름 노드)을 하나 적는다. 그 버튼의 뗌과 누른 채 이동은
//! 포인터가 지금 어디 있든 이 표가 정한 곳으로 간다. 창 테두리 리사이즈·위 층(egui 크롬·팝업·배너·모달)·mesh
//! leaf·아래 내용(앱에 보고한 터미널 포함)이 같은 표를 쓴다.
//!
//! 한 버튼의 새 누름은 그 버튼의 지난 기록을 지운다. 뗌이 오지 않은 누름(OS가 리사이즈 중 삼킨 뗌, 메뉴 닫기로
//! 삼킨 뗌)의 기록이 다음 누름의 뗌을 잘못 가져가지 않는다.

use winit::event::MouseButton;

use super::super::mesh_frames::MeshPress;
use crate::input::tree::pointer::PointerHit;

/// 버튼 하나의 누름을 받은 곳.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grab {
    /// OS 창 테두리 리사이즈. 뗌도 egui·팝업·surface 어디에도 가지 않는다.
    // 이유: macOS 는 native 장식이 테두리를 처리해 이 갈래를 만들지 않는다(`MainView::begin_os_resize_press`).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    OsResize,
    /// 위 층(egui 크롬·팝업·배너·모달). 뗌도 위에 남는다.
    Above,
    /// plugin mesh leaf(로컬·attach). 뗌과 누른 채 이동이 그 leaf로 간다.
    Mesh(MeshPress),
    /// 아래 내용(surface·분할선). `report`는 누름을 앱에 보고한 터미널 surface다. 누른 채 이동과 뗌을 그 surface에
    /// 보고한다.
    Content { report: Option<u32> },
}

/// 버튼마다 누름을 받은 곳과, 누른 mesh leaf에 마지막으로 보낸 논리 좌표.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PointerGrabs {
    /// 누른 순서다. 마지막 항목이 가장 최근 누름이다.
    held: Vec<(MouseButton, Grab)>,
    /// 누른 채인 mesh leaf마다 마지막으로 보낸 사건(이동·누름·뗌)의 논리 좌표. 포인터가 창 밖으로 나가 좌표가 없을
    /// 때 온 뗌을 그 좌표 그대로 보낸다. 창 원점·배율이 그 사이 바뀌어도 plugin이 받은 좌표와 같다.
    sent: Vec<(MeshPress, (f32, f32))>,
    /// 누른 채인 mesh leaf 중 마지막 누름 뒤에 다른 버튼을 뗀 것. 그 plugin의 egui에는 누른 자리가 없다.
    origin_gone: Vec<MeshPress>,
    /// 버튼마다 그 누름의 hit 노드(누름 노드). 뗌 사건은 이 노드에서 시작해 버블한다(§2.3 잡기).
    nodes: Vec<(MouseButton, PointerHit)>,
}

/// [`PointerGrabs::end_all`]이 끝낸 누름 하나.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EndedPress {
    pub(crate) button: MouseButton,
    pub(crate) grab: Grab,
    /// mesh leaf에 마지막으로 보낸 논리 좌표.
    pub(crate) sent: Option<(f32, f32)>,
    /// 그 leaf의 마지막 누름 뒤에 다른 버튼을 떼어, plugin의 egui에 누른 자리가 없다.
    pub(crate) origin_gone: bool,
}

impl PointerGrabs {
    /// `button`의 누름을 받은 곳.
    pub(crate) fn of(&self, button: MouseButton) -> Option<Grab> {
        self.held
            .iter()
            .find(|(b, _)| *b == button)
            .map(|(_, g)| *g)
    }

    /// `button`을 눌렀고 `grab`이 받았다. 그 버튼의 지난 기록은 지우고 가장 최근 누름으로 적는다.
    pub(crate) fn press(&mut self, button: MouseButton, grab: Grab) {
        self.forget(button);
        if let Grab::Mesh(press) = grab {
            self.origin_gone.retain(|p| *p != press);
        }
        self.held.push((button, grab));
    }

    /// `button`의 누름 노드를 `hit`으로 적는다. 그 버튼의 지난 누름 노드는 지운다.
    pub(crate) fn hold_node(&mut self, button: MouseButton, hit: PointerHit) {
        self.nodes.retain(|(b, _)| *b != button);
        self.nodes.push((button, hit));
    }

    /// `button`의 누름 노드.
    pub(crate) fn node_of(&self, button: MouseButton) -> Option<PointerHit> {
        self.nodes
            .iter()
            .find(|(b, _)| *b == button)
            .map(|(_, hit)| *hit)
    }

    /// `button`을 뗐다. 그 누름을 받은 곳을 돌려주고 기록(누름 노드 포함)을 지운다.
    pub(crate) fn release(&mut self, button: MouseButton) -> Option<Grab> {
        let grab = self.of(button);
        if let Some(Grab::Mesh(press)) = grab
            && !self.origin_gone.contains(&press)
        {
            self.origin_gone.push(press);
        }
        self.forget(button);
        self.nodes.retain(|(b, _)| *b != button);
        grab
    }

    /// `button`의 기록을 지운다. 그 버튼으로 누른 mesh leaf가 더 없으면 그 leaf의 기록도 지운다.
    pub(crate) fn forget(&mut self, button: MouseButton) {
        self.held.retain(|(b, _)| *b != button);
        self.drop_unheld_leaves();
    }

    /// 누른 버튼이 없는 mesh leaf의 기록을 지운다.
    fn drop_unheld_leaves(&mut self) {
        let held = &self.held;
        let pressed = |leaf: &MeshPress| held.iter().any(|(_, g)| *g == Grab::Mesh(*leaf));
        self.sent.retain(|(leaf, _)| pressed(leaf));
        self.origin_gone.retain(pressed);
    }

    /// `button`으로 누른 mesh leaf.
    pub(crate) fn mesh_of(&self, button: MouseButton) -> Option<MeshPress> {
        match self.of(button)? {
            Grab::Mesh(p) => Some(p),
            _ => None,
        }
    }

    /// 이동을 소유한 마지막 버튼. 플러그인에 전달할 수 없는 추가 버튼은 드래그를 가로채지 않는다.
    pub(crate) fn motion_grab(&self) -> Option<(MouseButton, Grab)> {
        self.held.iter().rev().copied().find(|(button, grab)| {
            // 네이티브 리사이즈는 뗌을 삼킬 수 있다. 창으로 돌아온 이동은 새 hover다.
            !matches!(grab, Grab::OsResize) && super::super::mesh_frames::wire_button(*button)
        })
    }

    /// 숨은 수신자에 잡힌 누름을 뗌까지 소비한다. 다른 버튼과의 누름 순서를 보존한다.
    pub(crate) fn cancel(&mut self, button: MouseButton) {
        if let Some((_, grab)) = self.held.iter_mut().find(|(b, _)| *b == button) {
            *grab = Grab::Above;
        }
        self.drop_unheld_leaves();
        self.hold_node(button, PointerHit::Window);
    }

    /// 창 테두리 리사이즈를 뺀 모든 누름의 기록을 누름 노드까지 지우고, 누른 순서대로 (버튼, 받은 곳, mesh leaf에
    /// 마지막으로 보낸 좌표)를 돌려준다. 모달이 열려 뗌이 오지 않을 때 쓴다. 누름을 아는 앱과 plugin에는 부른 쪽이
    /// 뗌을 대신 보낸다. 모달이 먼저 닫혀 뗌이 오면 기록이 없어 받는 곳도 없다.
    pub(crate) fn end_all(&mut self) -> Vec<EndedPress> {
        let ended: Vec<EndedPress> = self
            .held
            .iter()
            .filter(|(_, grab)| *grab != Grab::OsResize)
            .map(|(button, grab)| EndedPress {
                button: *button,
                grab: *grab,
                sent: match grab {
                    Grab::Mesh(press) => self.sent_at(*press),
                    _ => None,
                },
                origin_gone: matches!(grab, Grab::Mesh(p) if self.origin_gone.contains(p)),
            })
            .collect();
        for press in &ended {
            self.release(press.button);
        }
        ended
    }

    /// 마지막으로 누른 채인 mesh leaf(로컬·attach 가리지 않는다). 누른 동안의 포인터 이동·휠이 이 leaf로 간다.
    #[cfg(test)]
    pub(crate) fn last_mesh(&self) -> Option<MeshPress> {
        self.held.iter().rev().find_map(|(_, g)| match g {
            Grab::Mesh(p) => Some(*p),
            _ => None,
        })
    }

    /// 누른 채인 `press` leaf에 논리 좌표 `at`을 실은 사건을 보냈다. 누른 leaf가 아니면 아무것도 하지 않는다.
    pub(crate) fn sent(&mut self, press: MeshPress, at: (f32, f32)) {
        if !self.held.iter().any(|(_, g)| *g == Grab::Mesh(press)) {
            return;
        }
        self.sent.retain(|(p, _)| *p != press);
        self.sent.push((press, at));
    }

    /// `press` leaf에 마지막으로 보낸 논리 좌표.
    pub(crate) fn sent_at(&self, press: MeshPress) -> Option<(f32, f32)> {
        self.sent
            .iter()
            .find(|(p, _)| *p == press)
            .map(|(_, at)| *at)
    }

    /// 아래 내용이 받은 `button` 누름을 `surface_id` 앱에 보고했다. 그 버튼이 가장 최근 보고 누름이 된다.
    pub(crate) fn reported(&mut self, button: MouseButton, surface_id: u32) {
        self.press(
            button,
            Grab::Content {
                report: Some(surface_id),
            },
        );
    }

    /// 누른 채 이동을 보고할 대상: 가장 최근에 앱에 보고한 누름의 버튼 코드(0=왼쪽, 1=가운데, 2=오른쪽)와 surface.
    /// motion `cb`는 가장 최근에 누른 버튼을 싣는다(xterm 관례). 그 버튼을 떼면 그다음 최근 보고 누름이 대상이다.
    #[cfg(test)]
    pub(crate) fn report_motion(&self) -> Option<(u8, u32)> {
        self.held.iter().rev().find_map(|(b, g)| match g {
            Grab::Content { report: Some(sid) } => report_button_code(*b).map(|code| (code, *sid)),
            _ => None,
        })
    }

    /// 앱 보고를 모두 끊는다. 누름을 받은 곳(아래 내용)은 그대로 두어 뗌은 아래로 가지만 앱에 보고하지 않는다.
    pub(crate) fn stop_reports(&mut self) {
        for (_, g) in &mut self.held {
            if let Grab::Content { report } = g {
                *report = None;
            }
        }
    }
}

/// winit 버튼 → 마우스 보고 버튼 코드(0=왼쪽, 1=가운데, 2=오른쪽). 그 밖의 버튼은 보고하지 않는다.
pub(crate) fn report_button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        _ => None,
    }
}

/// 창 테두리 리사이즈의 버튼 기록으로 쓴다(`view::os_resize_press::os_resize_owns`). 누름은 그 버튼의 지난 기록을
/// 모두 지우고, 뗌은 리사이즈 기록일 때만 꺼낸다.
#[cfg(not(target_os = "macos"))]
impl crate::view::os_resize_press::ResizeButtons for PointerGrabs {
    fn forget_button(&mut self, button: MouseButton) {
        self.release(button);
    }

    fn record_resize(&mut self, button: MouseButton) {
        self.press(button, Grab::OsResize);
    }

    fn take_resize(&mut self, button: MouseButton) -> bool {
        if self.of(button) != Some(Grab::OsResize) {
            return false;
        }
        self.forget(button);
        true
    }
}

#[cfg(test)]
mod end_all_tests {
    use super::{EndedPress, Grab, PointerGrabs};
    use crate::input::tree::pointer::PointerHit;
    use crate::state::mesh_frames::{MeshPress, MeshSide};
    use winit::event::MouseButton::{Back, Left, Middle, Right};

    /// Given 위 층, 터미널 본문, 터미널 앱, mesh leaf가 받은 누름, When 모달이 열려 모두 끝내면, Then 누른 순서대로
    /// 나오고 다음 이동은 잡은 이동이 아니며 늦게 온 뗌을 받는 곳도 누름 노드도 없다.
    #[test]
    fn an_ended_press_holds_neither_the_motion_nor_a_late_release() {
        let press = MeshPress {
            id: 1,
            side: MeshSide::Local,
        };
        let presses = [
            (Left, Grab::Content { report: Some(5) }, None),
            (Middle, Grab::Mesh(press), Some((3.0, 4.0))),
            (Right, Grab::Content { report: None }, None),
            (Back, Grab::Above, None),
        ];
        let mut grabs = PointerGrabs::default();
        for (button, grab, _) in presses {
            grabs.press(button, grab);
            grabs.hold_node(button, PointerHit::Window);
        }
        grabs.sent(press, (3.0, 4.0));
        assert!(grabs.motion_grab().is_some());

        let want = presses.map(|(button, grab, sent)| EndedPress {
            button,
            grab,
            sent,
            origin_gone: false,
        });
        assert_eq!(grabs.end_all(), want);
        assert_eq!(grabs.motion_grab(), None);
        for (button, ..) in presses {
            assert_eq!(grabs.node_of(button), None, "{button:?}");
            assert_eq!(grabs.release(button), None, "{button:?}");
        }
    }

    /// Given 창 테두리 리사이즈의 누름, When 모두 끝내면, Then 그 기록은 남아 뗌을 삼킨다.
    #[test]
    fn a_window_resize_keeps_its_record() {
        let mut grabs = PointerGrabs::default();
        grabs.press(Left, Grab::OsResize);
        assert_eq!(grabs.end_all(), []);
        assert_eq!(grabs.release(Left), Some(Grab::OsResize));
    }
}

/// 잡기 표 하나로 모으기 전(기점 `aa2d3b0a55`)의 버튼 기록 넷(`os_resize_buttons`·`blocked_press_buttons`·
/// `report_buttons_down`·`MeshPresses`)과 이 표가 같은 버튼 사건 열에서 같은 곳으로 뗌을 보내고 같은 대상으로 누른 채
/// 이동을 보내는지 비교한다. 옛 기록의 갱신은 기점 `src/view/main/pointer/mouse.rs`·`src/view/os_resize_press.rs`·
/// `src/state/mesh_frames.rs`의 순서를 그대로 옮겼다. 창 테두리 리사이즈가 없는 macOS는 뺀다.
#[cfg(all(test, not(target_os = "macos")))]
mod before_after_tests {
    use super::{Grab, PointerGrabs, report_button_code};
    use crate::state::mesh_frames::{MeshPress, MeshSide};
    use winit::event::MouseButton::{self, Left, Middle, Right};

    /// 누름이 간 곳.
    #[derive(Clone, Copy, Debug)]
    enum Dest {
        /// 창 테두리(리사이즈 시작).
        Border,
        /// 메뉴 닫기 클릭으로 삼킴(누름·뗌 모두).
        Swallowed,
        /// 위 층.
        Above,
        /// mesh leaf.
        Mesh(MeshPress),
        /// 아래 내용, 앱에 보고하지 않음.
        Below,
        /// 아래 내용, 그 surface 앱에 보고.
        Report(u32),
    }

    #[derive(Clone, Copy, Debug)]
    enum Ev {
        Press(MouseButton, Dest),
        Release(MouseButton),
    }

    /// 뗌이 간 곳.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Route {
        Resize,
        Swallowed,
        Mesh(MeshPress),
        Above,
        Below,
    }

    /// 기점의 기록 넷.
    #[derive(Clone, Default)]
    struct Before {
        os: Vec<MouseButton>,
        blocked: Vec<MouseButton>,
        report: Vec<(u8, u32)>,
        mesh: Vec<(MouseButton, MeshPress)>,
        swallowed: Vec<MouseButton>,
    }

    fn take(list: &mut Vec<MouseButton>, b: MouseButton) -> bool {
        let Some(i) = list.iter().position(|x| *x == b) else {
            return false;
        };
        list.swap_remove(i);
        true
    }

    impl Before {
        fn press(&mut self, b: MouseButton, dest: Dest) {
            // begin_os_resize_press(os_resize_owns): 그 버튼의 리사이즈 기록만 지운다.
            take(&mut self.os, b);
            match dest {
                Dest::Border => self.os.push(b),
                Dest::Swallowed => self.swallowed.push(b),
                Dest::Above => self.blocked.push(b),
                Dest::Mesh(p) => {
                    self.mesh.retain(|(x, _)| *x != b);
                    self.mesh.push((b, p));
                }
                Dest::Below => {}
                Dest::Report(sid) => {
                    let code = report_button_code(b).expect("보고 버튼");
                    self.report.retain(|(c, _)| *c != code);
                    self.report.push((code, sid));
                }
            }
        }

        fn release(&mut self, b: MouseButton) -> Route {
            let swallowed = take(&mut self.swallowed, b);
            if take(&mut self.os, b) && !swallowed {
                return Route::Resize;
            }
            if let Some(code) = report_button_code(b) {
                self.report.retain(|(c, _)| *c != code);
            }
            if let Some(i) = self.mesh.iter().position(|(x, _)| *x == b) {
                return Route::Mesh(self.mesh.remove(i).1);
            }
            if swallowed {
                return Route::Swallowed;
            }
            if take(&mut self.blocked, b) {
                return Route::Above;
            }
            Route::Below
        }

        fn motion(&self) -> (Option<(u8, u32)>, Option<MeshPress>) {
            (
                self.report.last().copied(),
                self.mesh.last().map(|(_, p)| *p),
            )
        }
    }

    /// 지금 표. 창 경로의 호출 순서(`begin_os_resize_press` → `handle_mouse_input`)대로 부른다.
    #[derive(Clone, Default)]
    struct After {
        grabs: PointerGrabs,
        swallowed: Vec<MouseButton>,
    }

    impl After {
        fn press(&mut self, b: MouseButton, dest: Dest) {
            use crate::view::os_resize_press::os_resize_owns;
            let swallow = matches!(dest, Dest::Swallowed);
            if swallow {
                self.swallowed.push(b);
            }
            let border = matches!(dest, Dest::Border);
            if os_resize_owns(
                &mut self.grabs,
                winit::event::ElementState::Pressed,
                b,
                swallow,
                || border,
            ) || swallow
            {
                return;
            }
            self.grabs.press(b, Grab::Content { report: None });
            match dest {
                Dest::Above => self.grabs.press(b, Grab::Above),
                Dest::Mesh(p) => self.grabs.press(b, Grab::Mesh(p)),
                Dest::Report(sid) => self.grabs.reported(b, sid),
                Dest::Below | Dest::Border | Dest::Swallowed => {}
            }
        }

        fn release(&mut self, b: MouseButton) -> Route {
            use crate::view::os_resize_press::os_resize_owns;
            let swallowed = take(&mut self.swallowed, b);
            if os_resize_owns(
                &mut self.grabs,
                winit::event::ElementState::Released,
                b,
                swallowed,
                || unreachable!("뗌은 리사이즈를 시작하지 않는다"),
            ) {
                return Route::Resize;
            }
            if let Some(p) = self.grabs.mesh_of(b) {
                self.grabs.forget(b);
                return Route::Mesh(p);
            }
            let grab = self.grabs.release(b);
            if swallowed {
                return Route::Swallowed;
            }
            match grab {
                Some(Grab::Above) => Route::Above,
                _ => Route::Below,
            }
        }

        fn motion(&self) -> (Option<(u8, u32)>, Option<MeshPress>) {
            (self.grabs.report_motion(), self.grabs.last_mesh())
        }
    }

    const BUTTONS: [MouseButton; 3] = [Left, Right, Middle];

    fn dests() -> [Dest; 7] {
        [
            Dest::Border,
            Dest::Swallowed,
            Dest::Above,
            Dest::Mesh(MeshPress {
                id: 1,
                side: MeshSide::Local,
            }),
            Dest::Mesh(MeshPress {
                id: 2,
                side: MeshSide::Attach,
            }),
            Dest::Below,
            Dest::Report(5),
        ]
    }

    /// 사건 열 전부를 깊이 우선으로 걸으며 두 기록에 같은 사건을 넣고 비교한다.
    struct Walk {
        seqs: usize,
        releases: usize,
    }

    impl Walk {
        fn step(
            &mut self,
            prefix: &mut Vec<Ev>,
            down: &mut Vec<MouseButton>,
            (before, after): (&Before, &After),
            left: usize,
        ) {
            self.seqs += 1;
            if left == 0 {
                return;
            }
            for b in BUTTONS {
                let evs: Vec<Ev> = if down.contains(&b) {
                    vec![Ev::Release(b)]
                } else {
                    dests().into_iter().map(|d| Ev::Press(b, d)).collect()
                };
                for ev in evs {
                    let (mut nb, mut na) = (before.clone(), after.clone());
                    prefix.push(ev);
                    match ev {
                        Ev::Press(b, d) => {
                            nb.press(b, d);
                            na.press(b, d);
                            down.push(b);
                        }
                        Ev::Release(b) => {
                            self.releases += 1;
                            assert_eq!(nb.release(b), na.release(b), "{prefix:?} 의 끝 뗌");
                            down.retain(|x| *x != b);
                        }
                    }
                    assert_eq!(nb.motion(), na.motion(), "{prefix:?} 뒤 이동 대상");
                    self.step(prefix, down, (&nb, &na), left - 1);
                    match ev {
                        Ev::Press(b, _) => down.retain(|x| *x != b),
                        Ev::Release(b) => down.push(b),
                    }
                    prefix.pop();
                }
            }
        }
    }

    /// Given 손으로 할 수 있는 버튼 사건 열 전부(세 버튼, 일곱 갈래, 누른 버튼만 떼고 누른 버튼을 다시 누르지 않음,
    /// 길이 6까지), When 옛 기록 넷과 지금 표에 같은 순서로 넣으면, Then 뗌마다 같은 곳으로 가고 사건마다 누른 채
    /// 이동의 보고 대상·mesh 대상이 같다.
    #[test]
    fn every_physical_button_sequence_routes_the_same_as_the_four_records() {
        let mut walk = Walk {
            seqs: 0,
            releases: 0,
        };
        walk.step(
            &mut Vec::new(),
            &mut Vec::new(),
            (&Before::default(), &After::default()),
            6,
        );
        // 대조값: 비교한 사건 열과 뗌 수가 0이 아니다(길이 6까지 1,605,577열).
        assert_eq!(walk.seqs, 1_605_577);
        assert!(walk.releases > 100_000, "뗌 {}", walk.releases);
    }

    /// 옛 기록과 달라지는 곳은 뗌이 오지 않은 누름(OS가 리사이즈 중 삼킨 뗌, 위 층 누름의 뗌을 메뉴 닫기가 삼킨 경우)
    /// 뒤뿐이다. Given 위 층이 왼쪽 누름을 받고 그 뗌이 오지 않았을 때, When 아래 내용에서 왼쪽을 다시 누르고 떼면,
    /// Then 옛 기록은 지난 위 층 기록이 그 뗌을 가져갔지만(아래 선택·드래그가 끝나지 않음) 지금 표는 아래로 보낸다.
    #[test]
    fn a_new_press_clears_the_record_of_a_press_whose_release_never_came() {
        let (mut before, mut after) = (Before::default(), After::default());
        for ev in [Ev::Press(Left, Dest::Above), Ev::Press(Left, Dest::Below)] {
            if let Ev::Press(b, d) = ev {
                before.press(b, d);
                after.press(b, d);
            }
        }
        assert_eq!(before.release(Left), Route::Above);
        assert_eq!(after.release(Left), Route::Below);
    }

    /// Given 터미널 앱에 보고한 왼쪽 누름의 뗌이 오지 않았을 때(OS가 삼킴), When 창 테두리에서 왼쪽을 눌러 리사이즈를
    /// 시작하면, Then 옛 기록은 보고 기록이 남아 뒤 이동을 드래그로 보고했지만 지금 표는 보고 대상이 없다.
    #[test]
    fn a_border_press_ends_a_stale_app_report() {
        let (mut before, mut after) = (Before::default(), After::default());
        for (b, d) in [(Left, Dest::Report(5)), (Left, Dest::Border)] {
            before.press(b, d);
            after.press(b, d);
        }
        assert_eq!(before.motion().0, Some((0, 5)));
        assert_eq!(after.motion().0, None);
        assert_eq!(after.release(Left), Route::Resize);
    }

    /// 보고를 끊어도(발행 관찰 정지) 누름을 받은 곳은 아래 내용으로 남아 뗌은 아래로 가고, 누른 채 이동은 보고하지
    /// 않는다. 위 층·mesh 기록은 그대로다.
    #[test]
    fn stopping_reports_keeps_the_grab_below() {
        let mut g = PointerGrabs::default();
        g.reported(Left, 5);
        g.press(Right, Grab::Above);
        g.stop_reports();
        assert_eq!(g.report_motion(), None);
        assert_eq!(g.release(Left), Some(Grab::Content { report: None }));
        assert_eq!(g.release(Right), Some(Grab::Above));
    }

    /// 여러 버튼을 겹쳐 누르면 가장 최근 보고 누름이 이동 보고 대상이고, 그 버튼을 떼면 그다음 최근 보고 누름이다.
    /// 위 층·mesh 누름은 보고 순서에 끼지 않는다.
    #[test]
    fn the_most_recent_reported_press_owns_the_motion_report() {
        let mut g = PointerGrabs::default();
        g.reported(Left, 1);
        g.press(
            Middle,
            Grab::Mesh(MeshPress {
                id: 9,
                side: MeshSide::Local,
            }),
        );
        g.reported(Right, 2);
        assert_eq!(g.report_motion(), Some((2, 2)));
        g.release(Right);
        assert_eq!(g.report_motion(), Some((0, 1)));
        assert_eq!(g.last_mesh().map(|p| p.id), Some(9));
    }

    /// 누른 mesh leaf에 보낸 좌표는 그 leaf를 누른 버튼이 다 떨어지면 지운다. 누르지 않은 leaf에는 적지 않는다.
    #[test]
    fn the_sent_position_lives_as_long_as_the_mesh_press() {
        let p = MeshPress {
            id: 3,
            side: MeshSide::Attach,
        };
        let mut g = PointerGrabs::default();
        g.sent(p, (1.0, 2.0));
        assert_eq!(g.sent_at(p), None);
        g.press(Left, Grab::Mesh(p));
        g.sent(p, (1.0, 2.0));
        assert_eq!(g.sent_at(p), Some((1.0, 2.0)));
        g.press(Left, Grab::Above);
        assert_eq!(g.sent_at(p), None);
    }
}
