//! The settled receiver determines which surface receives this press and which ID
//! records typing. Host methods implement terminal and plugin delivery for that fixed ID.
use crate::main_view::MainView;
use winit::event::KeyEvent;

/// 키·IME 사건이 가는 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputDestination {
    /// 키 오버레이(팝업·무대·대화상자)가 받는다. 창은 배경으로 보내지 않는다.
    Overlay,
    /// 이 터미널 surface(PTY)가 받는다.
    Terminal(u32),
    /// 이 egui-mesh surface 의 plugin 이 받는다.
    EguiMesh(u32),
    /// 이 attach mesh mirror surface 의 원격 plugin 이 받는다.
    AttachMesh(u32),
    /// 받는 surface 가 없거나 입력을 받지 않는 surface 다. IME 조합은 이 surface 로 그린다.
    Other(Option<u32>),
}

pub enum KeyTarget {
    Surface(u32),
    Focused,
    Other,
}

pub trait SurfaceKeyPort {
    fn surface_destination(&self, id: u32) -> InputDestination;
    fn focused_destination(&self, overlay: bool) -> (InputDestination, Option<u32>);
    fn note_press(&mut self, id: u32, event: &KeyEvent);
    fn terminal(&mut self, id: u32, event: &KeyEvent);
    fn local_mesh(&mut self, id: u32, event: &KeyEvent);
    fn remote_mesh(&mut self, id: u32, event: &KeyEvent);
    fn record_typing(&mut self, id: u32);
}

impl MainView {
    pub fn deliver_key(
        port: &mut impl SurfaceKeyPort,
        target: KeyTarget,
        overlay: bool,
        event: &KeyEvent,
    ) {
        let (destination, typing) = match target {
            KeyTarget::Surface(id) => (port.surface_destination(id), Some(id)),
            KeyTarget::Other => return,
            KeyTarget::Focused => port.focused_destination(overlay),
        };
        if let InputDestination::Terminal(id)
        | InputDestination::EguiMesh(id)
        | InputDestination::AttachMesh(id) = destination
        {
            port.note_press(id, event);
        }
        match destination {
            InputDestination::Overlay => return,
            InputDestination::Terminal(id) => port.terminal(id, event),
            InputDestination::EguiMesh(id) => port.local_mesh(id, event),
            InputDestination::AttachMesh(id) => port.remote_mesh(id, event),
            InputDestination::Other(_) => {}
        }
        if let Some(id) = typing {
            port.record_typing(id);
        }
    }
}
