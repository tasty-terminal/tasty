//! Visibility, bounds and scrim coverage for a layout scope.

use super::{LayoutContext, PopupManager, PopupScope};

impl PopupManager {
    pub(crate) fn is_scope_visible(scope: &PopupScope, ctx: Option<&LayoutContext>) -> bool {
        let Some(ctx) = ctx else { return true };
        match scope {
            PopupScope::Window => true,
            PopupScope::Workspace(ws_id) => {
                *ws_id == ctx.active_workspace_id && ctx.workspace_rect.is_some()
            }
            PopupScope::Pane(pane_id) => ctx.pane_rects.iter().any(|(id, _)| *id == *pane_id),
            PopupScope::Tab(tab_id) => ctx.active_tab_ids.iter().any(|(_, tid)| *tid == *tab_id),
            PopupScope::Surface(surface_id) => {
                ctx.surface_rects.iter().any(|(id, _)| *id == *surface_id)
            }
        }
    }

    /// Get the bounding rect for a popup's scope.
    pub(crate) fn scope_rect(
        scope: &PopupScope,
        ctx: Option<&LayoutContext>,
    ) -> Option<egui::Rect> {
        let ctx = ctx?;
        match scope {
            // 창 범위는 호출자가 화면 사각형을 쓴다.
            PopupScope::Window => None,
            // 활성 workspace 의 콘텐츠 영역(탭 바와 pane). 사이드바·상단바·하단바·상태바는 범위 밖이다.
            PopupScope::Workspace(ws_id) => ctx
                .workspace_rect
                .filter(|_| *ws_id == ctx.active_workspace_id),
            PopupScope::Pane(pane_id) => ctx
                .pane_rects
                .iter()
                .find(|(id, _)| *id == *pane_id)
                .map(|(_, r)| *r),
            // 탭 범위는 탭 바 아래 콘텐츠 영역이다. 탭 바는 pane 범위에 들어간다.
            PopupScope::Tab(tab_id) => {
                let (pane_id, _) = ctx.active_tab_ids.iter().find(|(_, tid)| *tid == *tab_id)?;
                ctx.tab_content_rects
                    .iter()
                    .find(|(id, _)| *id == *pane_id)
                    .map(|(_, r)| *r)
            }
            PopupScope::Surface(surface_id) => ctx
                .surface_rects
                .iter()
                .find(|(id, _)| *id == *surface_id)
                .map(|(_, r)| *r),
        }
    }

    /// surface 팝업만 보더에서 inset만큼 안쪽에 둔다. 좁은 영역은 여백을 줄여 경계 역전을 막는다.
    /// 창·워크스페이스·pane·tab 범위에는 이 여백을 적용하지 않는다.
    pub(crate) fn scope_bounds(
        scope: &PopupScope,
        ctx: Option<&LayoutContext>,
        screen_rect: egui::Rect,
        inset: f32,
    ) -> egui::Rect {
        // 소속 영역이 없으면 화면을 경계로 쓰며 inset은 적용하지 않는다.
        let Some(rect) = Self::scope_rect(scope, ctx) else {
            return screen_rect;
        };
        if !matches!(scope, PopupScope::Surface(_)) {
            return rect;
        }
        let inset = inset
            .min(rect.width() / 2.0)
            .min(rect.height() / 2.0)
            .max(0.0);
        rect.shrink(inset)
    }

    /// z 오름차순의 팝업 영역을 받아 scrim을 그릴 위치를 고른다.
    /// 같은 범위에는 한 번만 그리며 넓은 영역이 포함하는 좁은 영역은 제외해 중복으로 어두워지지 않게 한다.
    pub(crate) fn pick_scrim_layers(rects: &[egui::Rect]) -> Vec<bool> {
        let mut paints = vec![false; rects.len()];
        let mut chosen: Vec<usize> = Vec::new();
        for (i, rect) in rects.iter().enumerate() {
            if chosen.iter().any(|&c| rects[c].contains_rect(*rect)) {
                continue;
            }
            chosen.retain(|&c| {
                let covered = rect.contains_rect(rects[c]);
                if covered {
                    paints[c] = false;
                }
                !covered
            });
            chosen.push(i);
            paints[i] = true;
        }
        paints
    }
}
