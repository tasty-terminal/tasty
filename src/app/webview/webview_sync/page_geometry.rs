//! 띠 kind WebView의 native 페이지 위치. 포커스 띠 행과 주소 띠 아래에서 시작한다.

use crate::plugin_bridge::remote_surface::RemoteSurface;

/// 띠 kind WebView가 leaf 위에 비워 두는 높이(물리 px). 바탕 kind와 WebView가 아닌 surface는 0이다.
pub(super) fn edge_reserved(
    surface: &dyn crate::model::Surface,
    leaf: crate::model::PhysicalRect,
    scale_factor: f32,
) -> f64 {
    let reserves = surface
        .as_any()
        .downcast_ref::<RemoteSurface>()
        .is_some_and(|remote| {
            crate::state::focusing::surface_focus::webview_reserves_edge(
                remote.kind_static,
                remote.capabilities,
            )
        });
    if !reserves {
        return 0.0;
    }
    let below = crate::state::focusing::surface_focus::below_edge(
        &crate::theme::theme(),
        leaf,
        scale_factor,
    );
    f64::from((below.y - leaf.y).value())
}

/// leaf 안 native 페이지의 물리 사각형. `insets`는 좌·우·아래 여백, `edge`는 포커스 띠 행 높이,
/// `content_top`은 주소 띠 높이다. 페이지는 `edge + content_top` 아래에서 시작한다.
/// 띠를 빼기 전 본문이 양수였는데 띠 행 예약으로 1px 미만이 되면 `None`이다. 그 창은 드러내지 않는다.
/// 띠를 빼기 전 본문이 이미 0 이하이면(주소 띠·여백이 본문을 다 썼다) 띠가 없을 때와 같은 자리
/// (`leaf.y + content_top`)에 1px 창을 둔다(띠 예약과 무관한 기존 동작). 띠 예약이 0이면 본문이 1px 미만의
/// 양수여도 1px 창이다.
pub(super) fn page_bounds(
    leaf: crate::model::PhysicalRect,
    [left, right, bottom]: [f64; 3],
    edge: f64,
    content_top: f64,
) -> Option<crate::webview::PhysicalWebViewBounds> {
    let body = f64::from(leaf.height.value()) - bottom - content_top;
    let height = body - edge;
    if edge > 0.0 && height < 1.0 && body > 0.0 {
        return None;
    }
    let top = if body > 0.0 {
        edge + content_top
    } else {
        content_top
    };
    Some(crate::webview::PhysicalWebViewBounds {
        x: f64::from(leaf.x.value()) + left,
        y: f64::from(leaf.y.value()) + top,
        width: (f64::from(leaf.width.value()) - left - right).max(1.0),
        height: height.max(1.0),
    })
}

/// native WebView에서 구멍을 뺀다. `input`은 host 입력 영역(분할선 hit 띠·창 리사이즈 밴드)으로
/// 포인터만 빼고, `clip`은 복원 안내 카드로 그림과 포인터를 함께 뺀다. bounds·표시·포커스는
/// 바꾸지 않는다. 둘 다 비면 원래 영역으로 돌아간다. Linux는 X 창의 input shape에서, macOS는
/// `hitTest:` 제외로 `input`을 뺀다. Windows는 빼지 못해 `webview_edge_inset` 여백으로 피한다.
pub(super) fn apply_native_holes(
    wv: &crate::webview::PlatformWebView,
    input: &[crate::model::PhysicalRect],
    clip: &[crate::model::PhysicalRect],
    scale_factor: f64,
) {
    // 구멍은 이미 정수 픽셀 경계다(`webview_edges`). 반올림은 부동소수 오차만 없앤다.
    let ints = |rects: &[crate::model::PhysicalRect]| -> Vec<[i32; 4]> {
        rects
            .iter()
            .map(|r| [r.x, r.y, r.width, r.height].map(|v| v.value().round() as i32))
            .collect()
    };
    wv.set_native_holes(&ints(input), &ints(clip), scale_factor);
}
