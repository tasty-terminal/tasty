//! P5: native 입력 대기열의 정리·재판정·binding 검사 자리. 판정 결과는 `host_api::webview::stale_press_tests` 와
//! `popup::route::tests::webview_release` 시험이 보고, 이 검사는 제품이 그 자리를 건너뛰는 우회를 잡는다.

use super::{fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn body_of(rel: &str, signature: &str) -> String {
    let src = std::fs::read_to_string(repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n");
    let body = fn_body(&src, signature)
        .unwrap_or_else(|| panic!("{rel}에서 `{signature}` 본문을 읽지 못했다"));
    strip_comments(&body)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn pos(body: &str, needle: &str, what: &str) -> usize {
    body.find(needle)
        .unwrap_or_else(|| panic!("{what}: `{needle}` 이 없다"))
}

/// WebView 를 지우는 자리(binding 이 맞지 않은 view, 닫힌 surface 의 view)는 그 surface 의 대기열 항목을 지우고
/// (`retire_view`), 유지한 HTTP 세션이 새 문서로 바뀐 자리는 새 binding 을 적기 전에 옛 문서 항목을 지운다
/// (`retire_page`). 세 자리 모두 그 surface 의 OS 키 포커스 주기 기록을 다시 연다(`KeyFocusGive::forget`). 제품에서
/// `view.webviews` 를 지우는 자리는 이 두 곳뿐이다(맞지 않은 view 는 `key_release::drop_stale_views`, 닫힌 surface 의 view 는
/// `key_release::retain_webview_state` 가 `key_release::retire_rejected_webviews` 로 지운다).
/// 명시적 새로고침으로 다시 만들 view 는 맞지 않은 view 로 보내 같은 자리에서 지운다.
#[test]
fn every_webview_removal_and_page_swap_retires_its_queue_entries() {
    let rel = "src/app/webview_sync.rs";
    let sync = body_of(rel, "pub(crate) fn synchronize(");
    let swap = pos(
        &sync,
        "view.webview_key_bridge.retire_page(sid);view.state.webview_key_give.forget(sid);",
        "문서 교체",
    );
    let capture = pos(&sync, "NativeWebviewBinding::capture(", "새 binding");
    assert!(swap < capture, "새 binding 을 적은 뒤에 옛 항목을 지운다");
    pos(
        &sync,
        "key_release::drop_stale_views(state,engine.core,bridge,&bound,wvs,&stale);",
        "맞지 않은 view 지움",
    );
    // 명시적 새로고침으로 다시 만들 view 도 binding 판정에서 빼 같은 자리에서 버린다(대상을 뺀 게시 → Drop → 정리).
    let rebuild = pos(
        &sync,
        "letrebuild=explicit_rebuild::take_rebuild_targets(view,&engine.as_ref());letmutbound=view.current_bindings(&engine.as_ref());forsidin&rebuild{bound.remove(sid);}",
        "다시 만들 view",
    );
    let stale_at = pos(&sync, "letstale:Vec<_>=", "맞지 않은 view 모음");
    assert!(
        rebuild < stale_at,
        "다시 만들 view 를 뺀 뒤에 맞지 않은 view 를 모은다"
    );
    pos(
        &sync,
        "view.webview_reveal_pending.remove(&sid);",
        "다시 만들 view 의 숨김 보류 기록",
    );
    // view 마다 그 Drop(펌프) 뒤에 그 surface 항목을 지운다. 먼저 모두 지우면 앞 view 의 Drop 펌프 동안 남은 view 가
    // 넣은 항목이 같은 surface 의 새 view 로 간다.
    let release = "src/app/webview_sync/key_release.rs";
    let stale = body_of(release, "pub(crate) fn drop_stale_views<");
    pos(
        &stale,
        "for&sidinstale{letview=webviews.remove(&sid);publish_before_gtk_pump(state,core,bridge,bound,||drop(view));bridge.retire_view(sid);state.webview_key_give.forget(sid);}",
        "view 마다 Drop 뒤 지움",
    );
    let webviews = body_of(rel, "fn sync_webviews(");
    pos(
        &webviews,
        "key_release::retain_webview_state(view,|sid|all_html_ids.contains(&sid));",
        "닫힌 surface 지움",
    );
    let retain = body_of(release, "pub(super) fn retain_webview_state(");
    pos(
        &retain,
        "retire_rejected_webviews(&mutview.webviews,&view.webview_key_bridge,&mutview.state.webview_key_give,&keep,);",
        "닫힌 surface 의 view 지움",
    );
    let rejected = body_of(release, "pub(crate) fn retire_rejected_webviews<");
    pos(
        &rejected,
        "webviews.retain(|&sid,_|keep(sid));for&sidin&dropped{bridge.retire_view(sid);give.forget(sid);}",
        "지운 view 의 항목 지움",
    );
    // 옮긴 헬퍼 안에서도 WebView 를 실제로 지우는 곳은 위 정리를 거치는 retain 하나다.
    assert_eq!(
        rejected.matches("webviews.retain(").count() + rejected.matches("webviews.remove(").count(),
        1,
        "닫힌 surface 의 view 를 정리 없이 지우는 새 자리가 생겼다"
    );
    let removals: usize = [rel, release]
        .iter()
        .map(|file| {
            let src: String =
                strip_comments(&std::fs::read_to_string(repo_root().join_local(file)).expect(file))
                    .split_whitespace()
                    .collect();
            src.matches("view.webviews.remove(").count()
                + src.matches("view.webviews.retain(").count()
                + src
                    .matches("retire_rejected_webviews(&mutview.webviews,")
                    .count()
        })
        .sum();
    assert_eq!(removals, 1, "WebView 를 지우는 새 자리가 생겼다");
}

/// view 가 없는 surface 의 명시적 새로고침 표지는 생성 시도 전에 쓴다. 재시도 상한·준비 대기로 건너뛰는 프레임에도
/// 먼저 써야, 나중에 만든 view 의 첫 문서를 다음 판정이 같은 본문으로 보고 한 번 더 만들지 않는다. 쓰는 효과는
/// `explicit_rebuild::tests` 가 본다.
#[test]
fn a_surface_without_a_view_spends_its_explicit_reload_before_creation() {
    let make = body_of(
        "src/app/webview_sync/construction.rs",
        "pub(super) fn create_missing_webviews(",
    );
    pos(
        &make,
        "if!view.webviews.contains_key(&sid){super::explicit_rebuild::discard_rebuild_request(find_remote_surface(view,engine,sid",
        "view 없는 surface 의 표지 쓰기",
    );
}

/// 미룬 회수의 재판정(`key_focus_retry_due`)은 창마다 대기열 소비 여부와 관계없이 본다. 대기열이 이미 비었다는 조기
/// 반환 뒤에 두면 retire 나 동기화의 선두 소비가 비운 대기열의 의무가 남는다. 참이면 그 창을 dirty 로 해 동기화를
/// 한 번 예약한다(외부 다시 그리기를 기다리지 않는다).
#[test]
fn the_key_focus_retry_runs_even_when_the_queue_is_already_empty() {
    let drain = body_of(
        "src/app/webview_keys.rs",
        "pub(crate) fn consume_webview_focus_requests(",
    );
    assert!(
        !drain.contains("return;"),
        "소비 함수에 조기 반환이 있다: {drain}"
    );
    let consume = pos(
        &drain,
        "ifmain.webview_key_bridge.has_focus_requests(){consume_native_inputs(self,id);}",
        "소비는 대기열이 있을 때만",
    );
    let retry = pos(
        &drain,
        "ifletSome(main)=self.view.views.get_mut(&id).and_then(|w|w.as_main_mut())&&crate::app::webview_sync::key_release::key_focus_retry_due(&mutmain.state,&main.webview_key_bridge,){main.mark_dirty();}",
        "재판정과 그 동기화 예약",
    );
    assert!(consume < retry, "재판정이 소비보다 앞이다");
}

/// native 누름 알림의 두 소비 입구(동기화의 선두 소비, 창 소비 루프의 누름)는 전이와 게시(`press_and_publish`) 전에
/// 그 surface 의 binding 을 본다(`webview_binding_current`). 동기화는 그 판정을 `bound` 로 넘긴다. 창 소비 루프의
/// 누름은 `press_needs_sync` 를 거치고, 그 함수는 먼저 전이와 게시를 적용한다.
#[test]
fn both_press_entrances_check_the_binding_before_the_press_and_its_publish() {
    let keys = "src/app/webview_keys.rs";
    let leading = body_of(keys, "pub(crate) fn consume_native_focus_requests(");
    pos(
        &leading,
        "ifbound(surface_id){changed|=press_and_publish(",
        "선두 소비",
    );
    let src = std::fs::read_to_string(repo_root().join_local(keys)).expect("webview_keys.rs");
    let app = src
        .find("impl NativeInputConsumer for App {")
        .expect("App 소비자");
    // 같은 파일의 시험 대역도 `native_press` 를 정의하므로 App 소비자 impl 만 잘라 읽는다.
    let end = app + src[app..].find("\n}\n").expect("App 소비자 끝");
    let native: String =
        strip_comments(&fn_body(&src[app..end], "fn native_press(").expect("App::native_press"))
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
    let bound = pos(
        &native,
        "if!crate::app::webview_sync::webview_binding_current(",
        "창 소비 루프의 누름",
    );
    let press = pos(&native, "press_needs_sync(", "전이와 게시");
    assert!(bound < press, "binding 검사가 전이 뒤다");
    let needs = body_of(keys, "pub(crate) fn press_needs_sync(");
    assert!(
        needs.starts_with(
            "{ifpress_and_publish(state,core,bridge,surface_id,kind,bound){returntrue;}"
        ),
        "창 소비 루프의 누름이 먼저 전이와 게시를 적용하지 않는다: {needs}"
    );
    let sync = body_of("src/app/webview_sync.rs", "fn sync_webviews(");
    let closure = pos(
        &sync,
        "letbound=|sid|webview_binding_current(&view.webviews,runtime,engine,sid);",
        "동기화의 binding 판정",
    );
    let release = pos(
        &sync,
        "key_release::release_after_native_focus_notices(&mutview.state,engine.core,&view.webview_key_bridge,&bound,",
        "동기화의 선두 소비",
    );
    assert!(closure < release);
}
