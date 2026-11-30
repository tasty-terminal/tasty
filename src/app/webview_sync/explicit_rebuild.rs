//! 명시적 새로고침이 지금 실린 본문을 그대로 다시 보내면 native WebView 를 버리고 새로 만든다.
//! 살아 있는 채 그리기만 멈춘 web content process 는 공개 API 로 감지되지 않아, 사용자가 새로고침으로 벗어날
//! 수단이 이것뿐이다. 계약은 docs/design/systems/webview.md "탐색 상태와 실행 소유"에 있다.
use super::*;

/// 이 프레임에 다시 만들 surface. 버리기는 binding 이 맞지 않은 view 와 같은 경로(`synchronize`)가 하고, 생성은
/// `create_missing_webviews` 가 한다.
pub(super) fn take_rebuild_targets(view: &MainView, engine: &EngineRef<'_>) -> Vec<u32> {
    pick_rebuild_targets(
        view.webviews.keys().copied(),
        &view.webview_loaded_urls,
        |sid| {
            find_remote_surface(view, engine, sid)
                .and_then(RemoteSurface::take_explicit_reload_request)
        },
    )
}

/// view 가 있는 surface(`live`)마다 최신 요청의 출처를 한 번 꺼내(`take_request`) 그 view 에 마지막으로 실은 본문
/// (`loaded`)과 견준다. 꺼내기는 다시 만들지 않는 surface 에서도 하므로 표지는 한 번만 쓰인다.
pub(super) fn pick_rebuild_targets(
    live: impl IntoIterator<Item = u32>,
    loaded: &std::collections::HashMap<u32, String>,
    mut take_request: impl FnMut(u32) -> Option<String>,
) -> Vec<u32> {
    let mut targets: Vec<u32> = (live.into_iter())
        .filter(|&sid| {
            let request = take_request(sid);
            rebuild_wanted(request.as_deref(), loaded.get(&sid).map(String::as_str))
        })
        .collect();
    targets.sort_unstable();
    targets
}

/// view 가 없는 surface 의 명시적 요청을 버린다. 새로 만드는 view 가 첫 문서로 그 본문을 싣는데, 표지를 남기면
/// 다음 판정이 그 첫 문서를 같은 본문으로 보고 한 번 더 만든다.
pub(super) fn discard_rebuild_request(remote: Option<&RemoteSurface>) {
    if let Some(remote) = remote {
        drop(remote.take_explicit_reload_request());
    }
}

/// 명시적 요청의 URL 이 호스트가 마지막으로 실은 본문과 같을 때만 다시 만든다. 호스트가 주소로 보낸 요청은
/// 사용자가 그 문서에서 이동한 위치를 지우지 않도록 제외한다. 사용자가 본문 문서에서 이동한 native 위치는
/// 보지 않는다.
fn rebuild_wanted(request: Option<&str>, loaded: Option<&str>) -> bool {
    request.is_some_and(|url| !crate::webview::is_navigable_url(url) && loaded == Some(url))
}

#[cfg(test)]
mod tests;
