//! 창이 egui 로 보내지 않은 키·IME 사건이 가는 곳. 창의 키 처리(`view::main::keyboard`)와 IME 처리
//! (`view::main::ime::handle_event`)가 이 판정 하나로 갈래를 고른다. 판정은 GPU 없이 시험이 직접 부른다.

use crate::runtime::engine::engine_read::EngineRead;
use crate::state::FocusedSurfaceType;

pub(crate) use tasty_view::surface_key::InputDestination;

impl super::super::MainViewState {
    /// `overlay_open`(키는 `window_holds_terminal_keys`, IME 는 `window_keys_to_overlay`)이 거짓일 때 지금 포커스
    /// surface 가 그 사건을 받는 갈래.
    pub(crate) fn input_destination(
        &self,
        engine: &EngineRead<'_>,
        overlay_open: bool,
    ) -> InputDestination {
        if overlay_open {
            return InputDestination::Overlay;
        }
        match self.focused_surface_id(engine) {
            Some(sid) => self.surface_input_destination(engine, sid),
            None => InputDestination::Other(None),
        }
    }

    /// surface `sid` 가 키 사건을 받는 갈래. 경로 키는 단계 4 수신자의 surface 로 이 값을 고른다.
    pub(crate) fn surface_input_destination(
        &self,
        engine: &EngineRead<'_>,
        sid: u32,
    ) -> InputDestination {
        let Some(surface) = engine.find_surface_by_id(sid) else {
            return InputDestination::Other(Some(sid));
        };
        if self.surface_type_of(engine, sid) == FocusedSurfaceType::Terminal {
            InputDestination::Terminal(sid)
        } else if surface.mesh().is_some() {
            InputDestination::EguiMesh(sid)
        } else if surface.attach_mesh().is_some() {
            InputDestination::AttachMesh(sid)
        } else {
            InputDestination::Other(Some(sid))
        }
    }
}
