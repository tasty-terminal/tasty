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
    /// 이 surface 의 로컬 본문 입력이 닫혀 있는지(최소화). 닫혀 있으면 키를 보내지도 입력 기록을 남기지도 않는다.
    fn body_input_closed(&self, id: u32) -> bool;
}

/// 이 사건이 본문 입력으로 닿을 surface. 목적지 surface 가 없으면 입력을 기록할 surface 다. 오버레이는 surface 본문이
/// 아니다.
pub fn body_surface(destination: InputDestination, typing: Option<u32>) -> Option<u32> {
    match destination {
        InputDestination::Overlay => None,
        InputDestination::Terminal(id)
        | InputDestination::EguiMesh(id)
        | InputDestination::AttachMesh(id) => Some(id),
        InputDestination::Other(id) => id.or(typing),
    }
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
        // 최종 대상이 정해진 뒤 본다. 수신자를 지정한 경로와 포커스 surface 로 가는 경로가 같은 판정을 거친다.
        if body_surface(destination, typing).is_some_and(|id| port.body_input_closed(id)) {
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_surface_is_the_destination_surface_and_never_an_overlay() {
        assert_eq!(
            body_surface(InputDestination::Terminal(3), Some(9)),
            Some(3)
        );
        assert_eq!(body_surface(InputDestination::EguiMesh(4), None), Some(4));
        assert_eq!(body_surface(InputDestination::AttachMesh(5), None), Some(5));
        assert_eq!(
            body_surface(InputDestination::Other(Some(6)), Some(9)),
            Some(6)
        );
        assert_eq!(
            body_surface(InputDestination::Other(None), Some(9)),
            Some(9)
        );
        assert_eq!(body_surface(InputDestination::Other(None), None), None);
        assert_eq!(body_surface(InputDestination::Overlay, Some(9)), None);
    }
}
