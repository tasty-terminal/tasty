//! Linux 누름 장부의 App 호출 자리. 창 사건 처리(`window_event`)는 맨 앞에서 창 입구 귀속(`App::window_key_arrived`)을
//! 부르고 버린 누름의 사건이면 거기서 끝낸다. GTK 펌프(`App::pump_gtk_events`)는 펌프 앞 표본
//! (`begin_gtk_pump_with_samples`)을 부른 뒤 펌프하고 끝을 알린다. 폴링(`App::pump_webview_key_events`)은 장부의
//! 깨우기를 넣은 폴링 패스(`stray_poll_pass`)를 쓰고, WebView 가 없는 창의 열린 누름을 닫는다(`webviews_gone`). 이
//! 자리들은 메인 창(winit 창과 GTK WebView)이 있어야 도는 App 메서드라 lib 시험이 부르지 못한다. 불린 함수가 하는
//! 일은 `app::webview_keys` 시험(`the_app_pump_samples_a_window_holding_only_a_dropped_press`,
//! `the_app_poll_keeps_the_timer_until_a_dropped_press_is_sampled`, `parent_repeat_of_a_dropped_press_is_swallowed`)이
//! 보고, 이 검사는 호출과 순서만 본다. 계약: `docs/design/systems/webview.md`.

use super::{fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn body(rel: &str, signature: &str) -> String {
    let src = std::fs::read_to_string(repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n");
    let body = fn_body(&src, signature)
        .unwrap_or_else(|| panic!("{rel}에서 `{signature}` 본문을 읽지 못했다"));
    strip_comments(&body).split_whitespace().collect()
}

fn once(body: &str, needle: &str, what: &str) -> usize {
    assert_eq!(
        body.matches(needle).count(),
        1,
        "{what}: `{needle}` 가 한 번이 아니다"
    );
    body.find(needle).unwrap()
}

#[test]
fn a_window_key_of_a_dropped_press_ends_at_the_window_entry() {
    let event = body("src/app/event_handler.rs", "fn window_event(");
    let entry = once(
        &event,
        "ifself.window_key_arrived(id,&event){return;}",
        "창 입구 귀속",
    );
    let gate = once(
        &event,
        "ifis_synthetic_key_event(&event){return;}",
        "합성 키 거름",
    );
    assert!(entry < gate, "창 입구 귀속이 합성 키 거름보다 앞이 아니다");
    let arrived = body(
        "src/app/webview_keys.rs",
        "pub(crate) fn window_key_arrived(",
    );
    assert!(
        arrived.ends_with("arrival.swallowed}"),
        "창 입구 귀속이 삼킴 여부를 돌려주지 않는다: {arrived}"
    );
}

#[test]
fn the_gtk_pump_samples_before_it_runs() {
    let pump = body(
        "src/app/webview_keys.rs",
        "pub(crate) fn pump_gtk_events(&mut self)",
    );
    let begin = once(&pump, "begin_gtk_pump_with_samples(", "펌프 앞 표본");
    let run = once(&pump, "pump_gtk_events_each(", "펌프");
    let end = once(&pump, ".webview_key_bridge.end_gtk_pump();", "펌프 끝");
    assert!(
        begin < run && run < end,
        "펌프 앞 표본·펌프·끝 순서가 아니다"
    );
}

#[test]
fn the_poll_keeps_the_press_book_awake_and_closes_empty_windows() {
    let poll = body(
        "src/app/webview_keys.rs",
        "pub(crate) fn pump_webview_key_events(",
    );
    once(
        &poll,
        "stray_poll_pass(&mutmain.webview_polling,poll,&main.webview_key_bridge)",
        "장부 깨우기를 넣은 폴링 패스",
    );
    once(
        &poll,
        "ifmain.webviews.is_empty(){#[cfg(target_os=\"linux\")]main.webview_key_bridge.webviews_gone();continue;}",
        "WebView 없는 창의 열린 누름 닫기",
    );
}
