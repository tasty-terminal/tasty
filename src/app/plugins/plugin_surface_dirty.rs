//! 플러그인 surface의 화면 갱신 요청을 창의 다시 그리기로 옮긴다.

use super::super::App;
use crate::view::ui::View;

impl App {
    /// 무입력 변경 요청(SurfaceInvalidated)을 한 회차에 한 번만 꺼낸다. 꺼내면 목록이 비므로
    /// 창 없는 엔진의 미러와 창 있는 엔진의 로컬 표시가 이 목록 하나를 나눠 쓴다.
    /// 창 없는 엔진은 표시한 뒤 바로 context를 보내고, 창 있는 엔진은 다음 렌더에서 보낸다.
    pub(in super::super) fn route_plugin_surface_invalidations(&mut self) {
        let invalidated = self
            .plugin_manager
            .as_mut()
            .map(|mgr| mgr.take_invalidated_surfaces())
            .unwrap_or_default();
        self.forward_mesh_frames_for_parked(&invalidated);
        self.mark_plugin_surfaces_dirty(&invalidated);
    }

    /// 무입력 변경 요청(SurfaceInvalidated)은 다음 렌더에서 다시 전달하도록 표시하고,
    /// 새로 받은 frame은 그 surface가 보이는 창을 다시 그린다.
    fn mark_plugin_surfaces_dirty(&mut self, invalidated: &[u32]) {
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        let fresh = mgr.take_fresh_frame_surfaces();
        let popup_frames = mgr.take_fresh_frame_popups();
        if invalidated.is_empty() && fresh.is_empty() && popup_frames.is_empty() {
            return;
        }
        for (_, main, engine) in self.engines_mut().window_pairs() {
            let engine = engine.read();
            // any는 첫 true에서 멈추므로 모든 surface를 표시할 수 없다.
            let mut touched = main
                .state
                .plugin_mesh_popup_regions
                .iter()
                .any(|(id, _)| popup_frames.contains(id));
            for &sid in invalidated {
                if main.mark_surface_invalidated(&engine, sid) {
                    touched = true;
                }
            }
            // 창은 plugin의 frame이 도착하기 전에 그렸을 수 있다. 새 frame은 다시 그려야 보인다.
            if fresh
                .iter()
                .any(|&sid| main.is_surface_visible(&engine, sid))
            {
                touched = true;
            }
            if touched {
                main.mark_dirty();
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/plugin_surface_dirty_tests.rs"]
mod tests;
