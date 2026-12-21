//! surface에서 일어난 조합의 `ime.composition_start`·`ime.composition_end`. 조합 하나에 시작과 끝을 한 번씩 낸다.
//! 이벤트에 확정 문자를 싣지 않으므로 확정과 취소를 가리지 않는다.
use super::super::keys::ime::ImeRoute;
use crate::core::host_event::PendingHostEvent;
use crate::runtime::engine::engine_read::EngineRead;
use crate::runtime::surfaces::input_target_changes::InputTargetChanges;
use crate::state::focusing::input_destination::InputDestination;
use crate::state::focusing::key_focus_exits::is_plugin_surface;
use winit::event::Ime;

/// 시작을 낸 조합.
#[derive(Clone, Copy)]
struct Composition {
    surface: u32,
    /// 시작한 때의 `InputTargetChanges::mark`. 그 뒤 surface의 종류가 바뀌었으면 앞 대상의 조합이다.
    began: u64,
}

impl Composition {
    fn outlived_its_target(&self, changes: &InputTargetChanges) -> bool {
        changes.since(self.surface, self.began)
    }
}

#[derive(Default)]
pub(crate) struct CompositionEvents {
    active: Option<Composition>,
    /// 마지막으로 낸 프레임에서 본문에 키 포커스가 있던 surface.
    focus: Option<u32>,
}

impl CompositionEvents {
    /// 창이 갈래를 정한 IME 사건 하나를 반영한다. X11과 Windows의 입력기는 조합을 유지한 채 표시만 비울 때 커서가
    /// 있는 빈 Preedit을, 끝날 때 커서 없는 빈 Preedit이나 Disabled를 보낸다. Windows에서는 조합을 유지한 채 비우면서
    /// 커서 위치를 주지 않는 입력기도 커서 없는 빈 Preedit으로 오며, 이것도 끝으로 본다. Wayland에는
    /// 조합의 끝을 따로 알리는 사건이 없어 빈 Preedit이 곧 끝이다.
    pub(crate) fn observe(
        &mut self,
        engine: &EngineRead<'_>,
        route: ImeRoute,
        event: &Ime,
        wayland: bool,
        out: &mut Vec<PendingHostEvent>,
    ) {
        let (text, cursor) = match event {
            Ime::Enabled => return,
            // 꺼진 뒤에 앞 조합의 확정이 늦게 올 수 있는 입력기도 있지만, 끝은 문자를 싣지 않으므로 기다리지 않는다.
            Ime::Disabled | Ime::Commit(_) => return self.finish(out),
            Ime::Preedit(text, cursor) => (text, cursor),
        };
        let blank = text.is_empty();
        if blank && (cursor.is_none() || wayland) {
            return self.finish(out);
        }
        let surface = composing_surface(engine, route);
        let changes = engine.input_target_changes;
        let outlived = self.active.is_some_and(|c| c.outlived_its_target(changes));
        if self.surface() != surface || outlived {
            self.finish(out);
            if let Some(surface_id) = surface.filter(|_| !blank) {
                self.active = Some(Composition {
                    surface: surface_id,
                    began: changes.mark(),
                });
                out.push(PendingHostEvent::ImeCompositionStart { surface_id });
            }
        }
    }

    /// 낸 프레임의 본문 키 포커스를 적는다. 그 값이 바뀌어 조합 중인 surface에 포커스가 없으면 끝낸다. 바뀌지 않았으면
    /// 조합을 받는 surface가 포커스와 달라도 두고, 다음 IME 사건의 갈래에 맡긴다.
    pub(crate) fn note_body_focus(&mut self, focus: Option<u32>, out: &mut Vec<PendingHostEvent>) {
        if std::mem::replace(&mut self.focus, focus) != focus && self.surface() != focus {
            self.finish(out);
        }
    }

    /// 조합 중인 surface가 이 창의 engine에 더는 없거나 조합이 시작한 뒤 종류가 바뀌었으면 끝낸다.
    pub(crate) fn leave_missing(
        &mut self,
        exists: impl Fn(u32) -> bool,
        changes: &InputTargetChanges,
        out: &mut Vec<PendingHostEvent>,
    ) {
        if self
            .active
            .is_some_and(|c| !exists(c.surface) || c.outlived_its_target(changes))
        {
            self.finish(out);
        }
    }

    /// 조합을 끝낸다. 조합이 없으면 아무것도 내지 않는다.
    pub(crate) fn finish(&mut self, out: &mut Vec<PendingHostEvent>) {
        if let Some(Composition { surface, .. }) = self.active.take() {
            out.push(PendingHostEvent::ImeCompositionEnd {
                surface_id: surface,
            });
        }
    }

    fn surface(&self) -> Option<u32> {
        self.active.map(|composition| composition.surface)
    }
}

/// 조합을 알릴 surface. 터미널과 플러그인 surface만이다. egui 입력칸과 팝업, 탐색기 같은 호스트 surface가 받는
/// 조합은 아니다. WebView surface는 네이티브 뷰가 키를 갖지 않은 동안 `Other`로 온다.
fn composing_surface(engine: &EngineRead<'_>, route: ImeRoute) -> Option<u32> {
    let ImeRoute::To(destination) = route else {
        return None;
    };
    match destination {
        InputDestination::Terminal(sid)
        | InputDestination::EguiMesh(sid)
        | InputDestination::AttachMesh(sid) => Some(sid),
        InputDestination::Other(sid) => sid.filter(|&sid| is_plugin_surface(engine, sid)),
        InputDestination::Overlay => None,
    }
}

impl super::super::MainView {
    /// 창이 조합을 보내거나 버려서 끝낸다.
    pub(crate) fn end_composition_event(&mut self) {
        self.state
            .ime_composition
            .finish(&mut self.state.pending_host_events);
    }
}

#[cfg(test)]
#[path = "tests/ime_events_tests.rs"]
pub(crate) mod tests;
