//! 한 프레임의 Bay 배치 확정과 기본 격자 갱신 판정. `prepare_redraw`가 렌더 전에 배치를 정하고, PTY 격자·기본 격자·
//! 입력 준비·렌더가 같은 배치를 읽는다.

use super::MainViewState;

impl MainViewState {
    /// 누름을 받는 위젯 위에서는 그 위젯이 고른 커서를 쓴다. 포인터가 멈춘 채 위젯만
    /// 사라질 수도 있으므로 가장자리 방향 자체는 다음 패스에도 남겨 둔다.
    pub(crate) fn resize_cursor_for_frame(&self) -> Option<winit::window::ResizeDirection> {
        self.pending_resize_cursor
            .filter(|_| !self.resize_edge_widget_hovered)
    }

    /// `side` 변의 바를 접거나 다시 연다(`toggle_left_sidebar`·`toggle_right_sidebar`·`toggle_top_bar`·
    /// `toggle_bottom_bar`). 그 바의 Collapse·다시 여는 탭과 같은 보임 값을 뒤집는다. 설정의 `on`은 바꾸지 않고, 꺼진
    /// 바에서는 보임 값도 그대로 두고 거짓을 돌려준다. 키 진입점과 명령 팔레트가 이 함수 하나를 부른다. 두 사이드바를
    /// 함께 다루는 동작은 없다. 배치는 다음 프레임 앞에서 정한다.
    pub(crate) fn toggle_bar(
        &mut self,
        settings: &crate::settings::Settings,
        side: tasty_bay_layout::BaySide,
    ) -> bool {
        let (on, visible) = match side {
            tasty_bay_layout::BaySide::Top => (settings.bars.top.on, &mut self.top_bar_visible),
            tasty_bay_layout::BaySide::Bottom => {
                (settings.bars.bottom.on, &mut self.bottom_bar_visible)
            }
            tasty_bay_layout::BaySide::Left => {
                (settings.bars.left.on, &mut self.sidebar_visible[0])
            }
            tasty_bay_layout::BaySide::Right => {
                (settings.bars.right.on, &mut self.sidebar_visible[1])
            }
        };
        if on {
            *visible = !*visible;
        }
        on
    }

    /// 바마다의 숨김 상태와 설정으로 이번 프레임의 배치를 정해 `bay_layout`에 넣는다. 직전과 달라졌으면
    /// 참이다. PTY 격자와 Geometry 효과는 건드리지 않는다.
    pub(crate) fn settle_bay_layout(&mut self, settings: &crate::settings::Settings) -> bool {
        let layout = if self.display_window {
            Default::default()
        } else {
            crate::adapters::ui::chrome::bay::main_layout_shown(
                crate::adapters::ui::chrome::bay::BarsShown {
                    left: self.sidebar_visible[0],
                    right: self.sidebar_visible[1],
                    top: self.top_bar_visible,
                    bottom: self.bottom_bar_visible,
                },
                settings,
            )
        };
        let changed = layout != self.bay_layout;
        self.bay_layout = layout;
        // 다시 여는 탭은 그 사이드바 접기 버튼의 마지막 높이에 선다. 원천(머리 행 버튼, 첫 Collapse 항목)이 설정으로
        // 바뀌면 그 사이드바의 옛 기록을 버린다. 꺼진 사이드바는 원천이 없다.
        for side in crate::adapters::ui::chrome::bay::SIDEBAR_SIDES {
            let slot = crate::adapters::ui::chrome::bay::sidebar_slot(side);
            let source = self.bay_layout.bay(side).and_then(|_| {
                crate::adapters::ui::chrome::bars::SidebarWidgets::of(settings, side, 0)
                    .collapse_source()
            });
            if source != self.sidebar_collapse_source[slot] {
                self.sidebar_reopen_along[slot] = None;
            }
            self.sidebar_collapse_source[slot] = source;
        }
        changed
    }

    /// 프레임 앞 배치·기본 격자 단계(`MainView::prepare_redraw`). 이번 프레임 배치를 먼저 정하고, OS 배율이나
    /// 표면 크기의 변경(`resized`)이나 배치 변경이 있으면 새 배치의 기본 격자(`grid_of`가 배치에서 낸 cols·rows)를 Geometry 효과로
    /// 한 번 낸다. 무대 중에는 미룬다. 돌려주는 값은 `take_default_grid_resync`의 판정이다.
    pub(crate) fn settle_frame_grid(
        &mut self,
        settings: &crate::settings::Settings,
        resized: bool,
        grid_of: impl FnOnce(&tasty_bay_layout::BayLayout) -> (usize, usize),
    ) -> Option<bool> {
        let relaid = self.settle_bay_layout(settings);
        let resync = self.take_default_grid_resync(resized || relaid);
        if resync.is_some() {
            let (cols, rows) = grid_of(&self.bay_layout);
            self.dispatch_intent(
                crate::intent::Intent::Frame(
                    crate::app::frame::frame_effect::GeometryEffect::DefaultGrid { cols, rows }
                        .into(),
                )
                .from_user_shortcut("grid-resize"),
            );
        }
        resync
    }

    /// 새 터미널의 기본 격자를 이번 프레임에 다시 정할지 판정한다. `fresh`는 이번 프레임의 새 사유(OS 배율이나
    /// 표면 크기의 변경, 배치 변경)다. 무대 중에는 갱신을 미루고 `None`이다. 무대 밖에서는 새 사유나 미룬 갱신 중 하나라도 있으면
    /// 미룬 표시를 비우고 `Some(미룬 갱신이었는지)`를 돌려준다. 한 프레임에 갱신은 많아야 한 번이다.
    pub(crate) fn take_default_grid_resync(&mut self, fresh: bool) -> Option<bool> {
        if self.fullscreen_stage_active() {
            // 무대 중에는 swapchain만 창 크기에 맞추고 기본 grid 갱신은 종료 후로 미룬다.
            if fresh {
                self.stage_deferred_grid_resync = true;
            }
            None
        } else if fresh || self.stage_deferred_grid_resync {
            Some(std::mem::take(&mut self.stage_deferred_grid_resync))
        } else {
            None
        }
    }
}

#[cfg(test)]
#[path = "tests/frame_layout_tests.rs"]
mod tests;
