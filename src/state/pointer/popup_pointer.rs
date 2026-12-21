//! 창의 포인터 처리(winit)·놓기·배너·커서가 포인터 대상을 묻는다. 직전 프레임에 배치·clamp를 마친 팝업
//! 노드(상자, 자식 드롭다운, 범위로 자른 접힌 버튼, 덮는 범위)를 host·plugin 합친 z 순서로 본다. winit 입력은 그
//! 좌표로 egui 프레임을 돌리기 전에 오므로 egui의 hover 판정이 아니라 사각형을 쓴다. 그래서 판정은 직전 프레임의
//! 배치를 따른다(1프레임 지연).
//!
//! 포인터 사건 하나의 대상 층은 [`MainViewState::pointer_layer`] 하나가 정한다. 창에서 내려가며 처음 만난 층이
//! 대상이다: 모달 → 팝업 노드 → 배너 카드 → egui 크롬 → 아래 내용(surface 트리·분할선). 같은 함수를 세 시점이
//! 부르고, 시점마다 읽는 값이 다르다.
//!
//! - App 시점(winit 창 사건, 그 사건의 egui 패스 전, `view::main::mouse`·`file_drop`): 팝업 사각형·배너 hover는
//!   직전 패스 값이고, egui 크롬은 그 사건을 egui에 넣으며 받은 소비 판정(직전 패스의 위젯 위치)이다.
//! - egui 패스 중(`egui_panels` 놓기 대상, `banner_render`): 패널은 팝업 그리기 전이라 직전 패스 사각형을, plugin
//!   배너는 팝업 그리기 뒤라 이번 패스 사각형을 읽는다.
//! - GPU 시점(패스 뒤 커서 모양, `gfx::gpu`): 이번 패스 사각형과 egui hover 좌표를 읽는다.

use crate::adapters::ui::popup::key_input::occlusion::Occluder;
use crate::input::tree::pointer::PointerHit;

/// 포인터 좌표 하나의 대상 층. 위 층일수록 앞이다. 아래 내용(`Content`) 안에서 어느 surface·분할선·mesh 인지는
/// 내용 쪽 판정(`surface_id_at_position` 등)이 이어서 정한다.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PointerLayer {
    /// 팝업 트리 밖의 모달(설정·전체화면 무대 등). 창 전체가 막힌다.
    Modal,
    /// 팝업 노드(상자, 드롭다운, 덮는 범위). host·plugin 합친 z 순서로 맨 위 노드다.
    Popup(Occluder),
    /// 배너 카드.
    Banner,
    /// egui 크롬(사이드바·탭바·타이틀바 등 egui 위젯)이 받은 자리.
    Chrome,
    /// 아래 내용(surface 트리·분할선).
    Content,
}

impl PointerLayer {
    /// 아래 내용이 대상인지.
    pub(crate) fn is_content(self) -> bool {
        matches!(self, Self::Content)
    }

    /// 팝업 노드가 대상인지.
    pub(crate) fn is_popup(self) -> bool {
        matches!(self, Self::Popup(_))
    }

    /// 모달이나 팝업 노드가 대상이라 아래 surface가 그 포인터를 받지 않는지(surface 전환·놓기). 배너·egui 크롬은
    /// 막지 않는다.
    pub(crate) fn blocks_surfaces(self) -> bool {
        matches!(self, Self::Modal | Self::Popup(_))
    }

    /// 내용이 대상이어도 `chrome`이면 egui 크롬이 대상이다. 위 층은 그대로다. 사건 좌표로 따로 정한 크롬(타이틀바
    /// 누름)을 더한다.
    pub(crate) fn or_chrome(self, chrome: bool) -> Self {
        match self {
            Self::Content if chrome => Self::Chrome,
            other => other,
        }
    }
}

impl super::super::MainViewState {
    /// 논리 좌표 `pos`의 포인터 대상 층. `modal`은 호출 시점의 모달 여부, `chrome`은 egui 크롬이 그 포인터를 받았는지다.
    /// 배너 hover는 마지막 패스가 적은 값(`banner_hovered`)이다. 좌표를 모르면(창 밖) 팝업은 대상이 아니다.
    pub(crate) fn pointer_layer(
        &self,
        pos: Option<egui::Pos2>,
        modal: bool,
        chrome: bool,
    ) -> PointerLayer {
        if modal {
            return PointerLayer::Modal;
        }
        if let Some(node) = pos.and_then(|p| self.popup_pointer_target(p)) {
            return PointerLayer::Popup(node);
        }
        if self.banner_hovered {
            return PointerLayer::Banner;
        }
        PointerLayer::Content.or_chrome(chrome)
    }

    /// 층 `layer`를 정한 그 포인터의 가장 깊은 노드(§2.3 hit). 창에서 내려가는 읽기 하강이고 키만 고른다. 모달이면 창,
    /// 팝업 층이면 그 팝업 노드와 그 키다. 배너·egui 크롬은 창이 그리는 층이라 트리 노드가 아니다. 그 아래 레이아웃
    /// 노드가 hit이고, 창 층이 위에 있다는 표지는 호출자가 함께 넘긴다(`PointerFacts::over_window`). egui로 그리는
    /// surface의 누름도 egui가 소비하므로 그 surface 노드가 hit이어야 첫 누름이 그 surface를 고른다. 레이아웃 안에서는
    /// 분할선 hit 띠(아래 내용 층이고 `dividers`일 때만)가 surface보다 먼저다. 분할선은 누름만 받으므로 휠은
    /// `dividers`를 끈다. `at`은 물리 좌표다. 활성 workspace가 없으면(빈 창) 창이다.
    pub(crate) fn pointer_hit(
        &self,
        core: &crate::core::CoreState,
        layer: PointerLayer,
        at: Option<(f32, f32)>,
        terminal_rect: crate::model::PhysicalRect,
        scale_factor: f32,
        dividers: bool,
    ) -> PointerHit {
        match layer {
            PointerLayer::Modal => PointerHit::Window,
            PointerLayer::Popup(target) => target
                .live_owner(&self.popups)
                .map(|(node, key)| PointerHit::Popup { node, key })
                .unwrap_or(PointerHit::Window),
            PointerLayer::Banner | PointerLayer::Chrome | PointerLayer::Content => {
                let Some((x, y)) = at else {
                    return PointerHit::Window;
                };
                if core
                    .workspace_at(self.active_workspace_index(core))
                    .is_none()
                {
                    return PointerHit::Window;
                }
                if dividers
                    && layer.is_content()
                    && let Some(split) =
                        self.divider_node_at(core, x, y, terminal_rect, scale_factor)
                {
                    return PointerHit::Split(split);
                }
                self.surface_node_at(core, x, y, terminal_rect, scale_factor)
                    .map_or(PointerHit::Window, |(_, key)| PointerHit::Surface(key))
            }
        }
    }

    /// 논리 좌표 `pos`의 포인터 대상인 맨 위 팝업 노드. 팝업이 아니라 아래 내용이 대상이면 `None`이다.
    pub(crate) fn popup_pointer_target(&self, pos: egui::Pos2) -> Option<Occluder> {
        crate::adapters::ui::popup::key_input::occlusion::top_at(self.popup_paint.regions(), pos)
    }

    /// 논리 좌표 `pos`의 포인터 대상이 팝업 노드인지. 참이면 아래 surface·분할선·배너·탐색기는 그 포인터를
    /// 받지 않는다. 제품 호출부는 [`Self::pointer_layer`]를 읽고, 시험이 팝업 사각형만 확인할 때 이것을 쓴다.
    #[cfg(test)]
    pub(crate) fn popup_owns_point(&self, pos: egui::Pos2) -> bool {
        self.popup_pointer_target(pos).is_some()
    }
}

#[cfg(test)]
mod tests {
    use crate::adapters::ui::popup::key_input::occlusion::Occluder;

    fn r(x: f32, w: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(w, 100.0))
    }

    #[test]
    fn plugin_key_cover_follows_its_painted_node_through_raises_and_id_reuse() {
        use crate::adapters::ui::input::key_path::popup_place;
        use crate::adapters::ui::popup::{PopupScope, key_input::focus::PopupNode};

        let (mut state, _session) = crate::state::tests::test_state();
        let id = 42;
        let node = PopupNode::Plugin(id);
        state.popups.mount_plugin_for_test(id, PopupScope::Window);
        let (_, painted_rank) = state.popups.plugin_scope_and_rank(id).unwrap();
        state.popup_paint.plugin.covers.push(Occluder {
            rect: r(0.0, 160.0),
            z_seq: painted_rank,
            owner: Some((node, state.popups.node_key(node).unwrap())),
        });
        // The candidate was raised since paint. Its last painted cover still belongs to it.
        state.popups.note_plugin_placement(id);
        assert!(state.popups.raise_plugin(id));
        assert!(state.node_placement(node).unwrap().1 > painted_rank);
        assert!(popup_place(&state, node).unwrap().covers);

        use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard};
        state
            .popups
            .set_plugin_keys(id, (PopupKeyboard::Keys, PopupEscape::Ignore));
        state.plugin_popup_frame_entries = Some(vec![(id, state.popups.node_key(node).unwrap())]);
        state.popups.close_plugin_branch(id);
        state.popups.mount_plugin_for_test(id, PopupScope::Window);
        state.refresh_plugin_key_candidates(None);
        let replacement = popup_place(&state, node).unwrap();
        assert_eq!(replacement.policy.escape, PopupEscape::Close);
        assert!(!replacement.covers);
        assert!(
            !replacement.placed,
            "a replacement must wait for its own placement"
        );
        assert!(state.node_placement(node).is_none());
    }

    /// 겹친 노드 가운데 z가 가장 큰 것이 대상이다. host·plugin, 상자·덮는 범위를 가리지 않는다. 노드 밖은 아래
    /// 내용이 대상이다.
    #[test]
    fn the_highest_node_under_the_pointer_is_the_target() {
        let (mut state, _session) = crate::state::tests::test_state();
        state.popup_paint.host.boxes = vec![Occluder {
            owner: None,
            rect: r(0.0, 50.0),
            z_seq: 1,
        }];
        state.popup_paint.plugin.covers = vec![Occluder {
            owner: None,
            rect: r(20.0, 100.0),
            z_seq: 2,
        }];
        state.popup_paint.host.covers = vec![Occluder {
            owner: None,
            rect: r(40.0, 20.0),
            z_seq: 3,
        }];
        let at = |x: f32| {
            state
                .popup_pointer_target(egui::pos2(x, 50.0))
                .map(|o| o.z_seq)
        };
        assert_eq!(at(10.0), Some(1));
        assert_eq!(at(30.0), Some(2));
        assert_eq!(at(45.0), Some(3));
        assert_eq!(at(110.0), Some(2));
        assert_eq!(at(130.0), None);
        assert!(!state.popup_owns_point(egui::pos2(130.0, 50.0)));
    }
}

/// 포인터 사건의 층 판정을 하나로 모으기 전(기점 `aa2d3b0a55`) 호출부마다 따로 묶던 가드와, 그 호출부가 지금
/// 읽는 [`PointerLayer`] 결과가 모든 입력 조합에서 같은지 비교한다. 옛 가드 식은 기점 소스를 그대로 옮겼다.
#[cfg(test)]
mod layer_before_after_tests {
    use super::PointerLayer;
    use crate::adapters::ui::popup::key_input::occlusion::Occluder;

    /// 옛 호출부 가드. 인자는 (egui 소비, 모달, 팝업 노드 위, 배너 hover, 타이틀바 누름, 분할선 끌기 중).
    mod before {
        /// `handle_cursor_moved` 의 `cursor_moved_should_short_circuit`.
        pub(super) fn move_short_circuits(
            egui: bool,
            modal: bool,
            popup: bool,
            banner: bool,
            drag: bool,
        ) -> bool {
            !drag && (egui || modal || popup || banner)
        }
        /// `handle_mouse_wheel` 의 가드(참이면 아래로 간다).
        pub(super) fn wheel_goes_below(egui: bool, modal: bool, popup: bool, banner: bool) -> bool {
            !egui && !modal && !popup && !banner
        }
        /// `update_hovered_link` 의 가드(참이면 링크를 찾지 않는다).
        pub(super) fn link_hidden(modal: bool, popup: bool, banner: bool) -> bool {
            modal || popup || banner
        }
        /// `try_press_divider_first` 의 가드(참이면 분할선을 보지 않는다).
        pub(super) fn divider_skipped(egui: bool, modal: bool, popup: bool, banner: bool) -> bool {
            egui || modal || popup || banner
        }
        /// `try_click_to_activate` 의 가드(참이면 전환하지 않는다).
        pub(super) fn activation_blocked(modal: bool, popup: bool) -> bool {
            modal || popup
        }
        /// `button_stays_above` 누름 쪽: `overlay_open || over_above(egui, titlebar, popup, banner)`.
        pub(super) fn press_stays_above(
            egui: bool,
            modal: bool,
            popup: bool,
            banner: bool,
            titlebar: bool,
        ) -> bool {
            modal || egui || titlebar || popup || banner
        }
        /// `resolve_cursor_icon` 의 가드(참이면 surface 커서를 고른다). 모달은 보지 않았다.
        pub(super) fn cursor_reads_surface(over_area: bool, popup: bool, banner: bool) -> bool {
            !over_area && !banner && !popup
        }
        /// `egui_panels` 놓기 막음: `modal_open || popup_owns_point`.
        pub(super) fn panel_drop_blocked(modal: bool, popup: bool) -> bool {
            modal || popup
        }
    }

    const ALL: [bool; 2] = [false, true];

    /// 좌표 하나에 팝업 노드 하나를 둔 상태와 그 좌표. `popup`이 거짓이면 노드를 좌표 밖에 둔다.
    fn scene(popup: bool, banner: bool) -> (crate::state::MainViewState, egui::Pos2) {
        let (mut state, _session) = crate::state::tests::test_state();
        let at = egui::pos2(10.0, 10.0);
        let rect = if popup {
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(20.0, 20.0))
        } else {
            egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(20.0, 20.0))
        };
        state.popup_paint.host.boxes = vec![Occluder {
            rect,
            z_seq: 7,
            owner: None,
        }];
        state.banner_hovered = banner;
        (state, at)
    }

    /// App 시점 호출부(이동·휠·링크·분할선·전환·누름 위 층)가 층 결과로 고른 갈래가 옛 가드와 같다.
    #[test]
    fn the_window_pointer_guards_read_the_same_answer_from_the_layer() {
        let mut cases = 0;
        for (egui, modal, popup, banner, titlebar, drag) in six_flags() {
            let (state, at) = scene(popup, banner);
            let layer = state.pointer_layer(Some(at), modal, egui);
            let link_layer = state.pointer_layer(Some(at), modal, false);
            let ctx = format!(
                "egui={egui} modal={modal} popup={popup} banner={banner} titlebar={titlebar} drag={drag} layer={layer:?}"
            );
            assert_eq!(
                !drag && !layer.is_content(),
                before::move_short_circuits(egui, modal, popup, banner, drag),
                "move {ctx}"
            );
            assert_eq!(
                layer.is_content(),
                before::wheel_goes_below(egui, modal, popup, banner),
                "wheel {ctx}"
            );
            assert_eq!(
                !link_layer.is_content(),
                before::link_hidden(modal, popup, banner),
                "link {ctx}"
            );
            assert_eq!(
                !layer.is_content(),
                before::divider_skipped(egui, modal, popup, banner),
                "divider {ctx}"
            );
            assert_eq!(
                layer.blocks_surfaces(),
                before::activation_blocked(modal, popup),
                "activate {ctx}"
            );
            assert_eq!(
                !layer.or_chrome(titlebar).is_content(),
                before::press_stays_above(egui, modal, popup, banner, titlebar),
                "press {ctx}"
            );
            cases += 1;
        }
        assert_eq!(cases, 64);
    }

    /// egui·GPU 시점 호출부(커서 모양, 패널 놓기, 배너·놓기의 팝업 판정)도 옛 가드와 같다. 이 호출부들은 모달 칸을
    /// 넣지 않거나(커서·배너·창 놓기) 자기 모달 정의를 넣는다(패널 놓기).
    #[test]
    fn the_frame_and_gpu_readers_get_the_same_answer_from_the_layer() {
        for popup in ALL {
            for banner in ALL {
                for flag in ALL {
                    let (state, at) = scene(popup, banner);
                    let ctx = format!("popup={popup} banner={banner} flag={flag}");
                    assert_eq!(
                        state.pointer_layer(Some(at), false, flag).is_content(),
                        before::cursor_reads_surface(flag, popup, banner),
                        "cursor {ctx}"
                    );
                    assert_eq!(
                        state.pointer_layer(Some(at), flag, false).blocks_surfaces(),
                        before::panel_drop_blocked(flag, popup),
                        "panel drop {ctx}"
                    );
                    assert_eq!(
                        state.pointer_layer(Some(at), false, flag).is_popup(),
                        state.popup_owns_point(at),
                        "popup {ctx}"
                    );
                }
            }
        }
    }

    /// 좌표를 모르면(창 밖) 팝업은 대상이 아니다. 옛 `pointer_on_popup`도 좌표가 없으면 거짓이었다. 모달·배너·크롬은
    /// 좌표 없이도 그대로다.
    #[test]
    fn without_a_position_no_popup_is_the_target() {
        let (state, _) = scene(true, false);
        assert!(state.pointer_layer(None, false, false).is_content());
        assert!(matches!(
            state.pointer_layer(None, true, false),
            PointerLayer::Modal
        ));
        assert!(matches!(
            state.pointer_layer(None, false, true),
            PointerLayer::Chrome
        ));
        let (state, _) = scene(true, true);
        assert!(matches!(
            state.pointer_layer(None, false, true),
            PointerLayer::Banner
        ));
    }

    fn six_flags() -> impl Iterator<Item = (bool, bool, bool, bool, bool, bool)> {
        (0u8..64).map(|m| {
            let b = |i: u8| m & (1 << i) != 0;
            (b(0), b(1), b(2), b(3), b(4), b(5))
        })
    }
}
