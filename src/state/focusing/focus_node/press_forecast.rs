//! native 누름 알림 한 건이 지금 상태에 적용됐을 때의 결과표(`webview::PressForecast`). 결과는 알림 소비의 전이
//! (`MainViewState::press_surface_body`, 포커스 획득은 `focus_surface_by_id` 뒤 `normalize_focus`)와 같은 판정을 읽는다:
//! 창 전체를 막는 노드(무대, 설정 열기 요청, 키를 가진 복원 안내), 표시된 탭, 그 surface 경로를 덮는 덮개
//! (`top_cover_over`), 지금 포커스 노드, WebView binding(`bound`, 실제 소비 입구가 같은 판정으로 알림을 건너뛴다).
//! TODO: S6c 입력 순서 경계 설계가 대체할 임시 장치.

use super::FocusNode;
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::key_input::route::path_of_scope;
use crate::core::CoreState;
use crate::state::MainViewState;
use crate::webview::PressForecast;

impl MainViewState {
    /// 창 전체를 막는 노드(무대, 설정 열기 요청, 키를 가진 복원 안내)가 최상위인지. 그동안 창의 어느 페이지 알림도
    /// 전이를 하지 않는다: 예측(`press_forecast`)과 실제 소비(`webview_keys::apply_native_press`)가 같이 읽는다.
    pub(crate) fn window_blocks_pages(&self) -> bool {
        self.fullscreen_stage_active()
            || self.has_settings_open_request()
            || crate::adapters::ui::notices::restore_notice::has_keyboard_focus(&self.popups)
    }

    /// 지금 상태에서 surface 마다 누름·포커스 획득 알림 한 건의 결과. 게시 자리(`key_release::publish_key_holder`)가
    /// 정규화 뒤에 부른다. `bound` 가 거짓인 surface(WebView binding 이 지금 surface 와 맞지 않음,
    /// `webview_sync::webview_binding_current`)의 알림은 실제 소비가 건너뛰므로 무효다(덮음 여부는 그대로 적는다).
    pub(crate) fn press_forecast(
        &self,
        core: &CoreState,
        bound: &dyn Fn(u32) -> bool,
    ) -> PressForecast {
        let selected = self.focused_surface_id(core);
        let mut forecast = PressForecast {
            selected,
            ..Default::default()
        };
        if core.workspaces().is_empty() {
            return forecast;
        }
        if self.window_blocks_pages() {
            forecast.window_blocked = true;
            return forecast;
        }
        let node = self.focus_node(core);
        forecast.free = matches!(node, FocusNode::Surface(_));
        let ws = self.active_workspace(core);
        for pane_id in ws.pane_layout().all_pane_ids() {
            let Some(pane) = ws.pane_layout().find_pane(pane_id) else {
                continue;
            };
            let Some(tab) = pane.tabs.get(self.navigation.tab_index(pane)) else {
                continue;
            };
            // 아직 만들지 않은 탭(지연 생성)에는 누를 surface 가 없다.
            let sids = tab.layout_opt.as_ref().map(|l| l.all_surface_ids());
            for sid in sids.into_iter().flatten() {
                let path = path_of_scope(core, &PopupScope::Surface(sid));
                let cover = self.top_cover_over(&path, None);
                if cover.is_some() {
                    forecast.covered.insert(sid);
                }
                if !bound(sid) {
                    continue;
                }
                if let Some(cover) = cover {
                    // 누름은 덮개를 누른 것과 같다(`apply_press_target`). 포커스를 받지 않는 덮개면 아무것도 바꾸지 않는다.
                    if self.popups.press_takes_focus(cover) {
                        forecast.click_covered.insert(sid);
                    }
                    continue;
                }
                forecast.click_holds.insert(sid);
                #[cfg(any(windows, target_os = "macos", test))]
                {
                    forecast.focus_valid.insert(sid);
                    // 포커스 획득은 팝업만 놓을 수 있다: 선택이 바뀌고 그 팝업 범위가 새 경로 밖일 때다(`normalize_focus`).
                    // 선택이 바뀌는지는 알림을 차례로 적용하는 걸음이 판정한다.
                    if let FocusNode::Popup(popup) = node
                        && self
                            .node_logical_scope(popup)
                            .is_some_and(|scope| !path.contains(&scope))
                    {
                        forecast.popup_off_path.insert(sid);
                    }
                }
            }
        }
        forecast
    }
}
