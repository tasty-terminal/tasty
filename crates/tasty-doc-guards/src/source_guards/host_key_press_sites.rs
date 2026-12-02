//! host 가 가져간 키의 누름 장부(`src/host_api/webview/press_book.rs`) 호출 자리. 세 OS 페이지 입구는 가져간 키의
//! 일련번호를 그 누름에 묶고(Linux GTK `forward_bound`, Windows·macOS `native_forwarded`), Windows·macOS 는 그 자리에서
//! 정한 첫 누름과 key-up 도 장부에 적고(`native_decided`, `native_released`), 반복과 key-up 은 그 view 의 열린 누름의
//! 결정을 따른다(`native_open`). 다리는 view 철거에서 그 view 의 참조를
//! 지우고(`view_retired`), 문서 교체에서 지운 번호마다 처리된 결과를 먼저 적는다(`forward_settled`). 입구는 GTK·
//! WebView2·WKWebView 콜백이라 lib 시험이 부르지 못한다. 장부가 하는 일은 `press_book`·`forward_press` 시험이 보고, 이
//! 검사는 호출 자리만 본다. 계약: `docs/design/systems/webview.md`.

use super::{fn_body, repo_root, strip_comments};

fn body(rel: &str, signature: &str) -> String {
    let src = std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n");
    let body = fn_body(&src, signature)
        .unwrap_or_else(|| panic!("{rel}에서 `{signature}` 본문을 읽지 못했다"));
    strip_comments(&body).split_whitespace().collect()
}

fn has(body: &str, needle: &str, what: &str) {
    assert_eq!(
        body.matches(needle).count(),
        1,
        "{what}: `{needle}` 가 한 번이 아니다"
    );
}

#[test]
fn every_page_entrance_names_the_press_of_a_forwarded_key() {
    let gtk = body(
        "src/host_api/webview/linux/key_press.rs",
        "pub(super) fn connect(",
    );
    has(
        &gtk,
        "ifletSome(id)=bridge.forward_key(surface_id,key,physical,mods){letfirst=page.is_some_and(|d|d.opened);bridge.forward_bound(id,surface_id,page.and_then(|d|d.press),first);ifletSome(evicted)=key_replay.note_forwarded(id,ev){bridge.copy_evicted(evicted);}",
        "Linux 가져간 키의 누름과 밀려난 사본",
    );
    for (rel, key) in [
        (
            "src/host_api/webview/windows/key_replay.rs",
            "key_id.book_key()",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "u64::from(code)",
        ),
    ] {
        has(
            &body(rel, "pub(super) fn decide("),
            &format!("(self.sink).native_decided(self.surface_id,{key},pass);"),
            "그 자리에서 정한 첫 누름",
        );
        has(
            &body(rel, "pub(super) fn forwarded("),
            &format!("letpress=(self.sink).native_forwarded(id,self.surface_id,{key});"),
            "가져간 첫 누름",
        );
        has(
            &body(rel, "pub(super) fn forwarded("),
            "(self.sink).copy_evicted(evicted);",
            "밀려난 사본",
        );
        has(
            &body(rel, "pub(super) fn repeat("),
            &format!(
                "letopen=(self.sink).native_open(self.surface_id,{key});self.hold.borrow_mut().repeat(open,"
            ),
            "반복",
        );
        has(
            &body(rel, "pub(super) fn release("),
            &format!(
                "letclosed=(self.sink).native_released(self.surface_id,{key});self.hold.borrow_mut().release(closed,"
            ),
            "key-up",
        );
    }
}

#[test]
fn the_bridge_settles_forwards_of_a_retired_view_or_page() {
    let keys = "src/host_api/webview/keys.rs";
    has(
        &body(keys, "pub fn retire_view("),
        "self.book.borrow_mut().view_retired(surface_id);",
        "view 철거",
    );
    has(
        &body(keys, "pub fn retire_page("),
        "for&keyin&retired{book.forward_settled(key,false);}",
        "문서 교체",
    );
}
