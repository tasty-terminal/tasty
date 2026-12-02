//! host 가 가져간 키의 누름 장부(`src/host_api/webview/press_book.rs`) 호출 자리. 세 OS 페이지 입구는 가져간 키의
//! 일련번호를 그 누름에 묶고(Linux GTK `forward_bound`, Windows·macOS `native_forwarded`), Windows·macOS 는 그 자리에서
//! 정한 첫 누름과 key-up 도 장부에 적고(`native_decided`, `native_released`), 반복과 key-up 은 그 view 의 열린 누름의
//! 결정을 따른다(`native_open`). 다리는 view 철거에서 그 view 의 참조를
//! 지우고(`view_retired`), 문서 교체에서 지운 번호마다 처리된 결과를 먼저 적는다(`forward_settled`). 입구는 GTK·
//! WebView2·WKWebView 콜백이라 lib 시험이 부르지 못한다. 장부가 하는 일은 `press_book`·`forward_press` 시험이 보고, 이
//! 검사는 호출 자리만 본다. Windows 는 메시지 훅과 Accelerator 두 입구가 같은 `KeyReplay::forwarded` 를 부르므로 입구마다
//! 호출을 따로 고정한다. 가져간 첫 누름은 새 누름 ID 를 사본에 넘기고 밀려난 번호를 장부에 알린다. host 가 처리하지 않을
//! 키의 버림은 앱에서 세 백엔드를 거쳐 사본을 실제로 지우는 데까지 이어진다. 계약: `docs/design/systems/webview.md`.

use super::{fn_bodies_of, fn_body, repo_root, strip_comments};

fn source(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n")
}

fn squeeze(body: &str) -> String {
    strip_comments(body).split_whitespace().collect()
}

fn body(rel: &str, signature: &str) -> String {
    let body = fn_body(&source(rel), signature)
        .unwrap_or_else(|| panic!("{rel}에서 `{signature}` 본문을 읽지 못했다"));
    squeeze(&body)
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
    for (rel, key, arg) in [
        (
            "src/host_api/webview/windows/key_replay.rs",
            "key_id.book_key()",
            "key",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "u64::from(code)",
            "held",
        ),
    ] {
        has(
            &body(rel, "pub(super) fn decide("),
            &format!("(self.sink).native_decided(self.surface_id,{key},pass);"),
            "그 자리에서 정한 첫 누름",
        );
        // 새 누름 ID 를 그대로 사본에 넘기고, 사본이 돌려준 밀려난 번호를 그 갈래의 마지막 문장으로 장부에 알린다.
        let forwarded = body(rel, "pub(super) fn forwarded(");
        let head = format!(
            "{{letpress=(self.sink).native_forwarded(id,self.surface_id,{key});letevicted=self.hold.borrow_mut().forwarded(id,press,{arg});ifletSome(evicted)=evicted{{"
        );
        assert!(
            forwarded.starts_with(&head),
            "가져간 첫 누름: `{forwarded}` 가 `{head}` 로 시작하지 않는다"
        );
        assert!(
            forwarded.ends_with("(self.sink).copy_evicted(evicted);}}"),
            "밀려난 사본: `{forwarded}` 가 장부 알림으로 끝나지 않는다"
        );
        has(&forwarded, "copy_evicted(", "밀려난 사본");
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

/// Windows 메시지 훅·Accelerator, macOS keyDown 입구가 가져간 키를 각자 `KeyReplay::forwarded` 로 넘긴다. 한 입구의
/// 호출이 빠져도 다른 입구가 같은 메서드를 써서 컴파일은 통과하므로 입구마다 고정한다.
#[test]
fn every_native_entrance_hands_its_forwarded_key_to_the_replay() {
    for (rel, signature, needle) in [
        (
            "src/host_api/webview/windows/host_input.rs",
            "pub(crate) fn filter_message(",
            "KeyDownRoute::Forwarded(id)=>replay.forwarded(id,key_id,copy),",
        ),
        (
            "src/host_api/webview/windows/key_replay.rs",
            "pub(super) fn accelerator_key_handler(",
            "KeyDownRoute::Forwarded(id)=>replay.forwarded(id,key_id,cdp),",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "pub(super) fn forward_key_to_host(",
            "Some(id)=>{ivars.replay.forwarded(id,code,held);true}",
        ),
    ] {
        has(&body(rel, signature), needle, rel);
    }
}

/// host 가 처리하지 않을 키의 버림(`App::discard_forwarded_webview_key`)이 장부 다리와 세 백엔드를 거쳐 사본을 실제로
/// 지우는 데까지 간다. 위임 본문은 그 호출 하나뿐이라 도달하지 않는 조건으로 감싸거나 지우면 본문이 달라진다.
#[test]
fn a_discarded_forward_reaches_the_copy_on_every_backend() {
    for (rel, signature, expected) in [
        (
            "src/host_api/webview/keys.rs",
            "pub fn forward_discarded(",
            "{self.book.borrow_mut().forward_discarded(id);}",
        ),
        (
            "src/host_api/webview/linux.rs",
            "pub fn discard_forwarded_key(",
            "{self.key_replay.discard(id);}",
        ),
        (
            "src/host_api/webview/windows.rs",
            "pub fn discard_forwarded_key(",
            "{self.key_replay.discard(id);}",
        ),
        (
            "src/host_api/webview/macos.rs",
            "pub fn discard_forwarded_key(",
            "{self.webview.ivars().replay.discard(id);}",
        ),
        (
            "src/host_api/webview/windows/key_replay.rs",
            "pub(super) fn discard(",
            "{self.hold.borrow_mut().discard(id);}",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "pub(super) fn discard(",
            "{self.hold.borrow_mut().discard(id);}",
        ),
        (
            "src/host_api/webview/key_hold.rs",
            "pub(crate) fn discard(",
            "{self.held.retain(|h|h.id!=id);}",
        ),
    ] {
        assert_eq!(body(rel, signature), expected, "{rel} `{signature}`");
    }
    // Linux 는 사본 큐(`ForwardedCopies`)와 그것을 가진 `KeyReplay` 가 같은 이름을 쓴다.
    let rel = "src/host_api/webview/linux/key_replay.rs";
    let bodies: Vec<String> = fn_bodies_of(&source(rel), "pub(super) fn discard(")
        .iter()
        .map(|b| squeeze(b))
        .collect();
    assert_eq!(
        bodies,
        [
            "{self.copies.retain(|(n,_)|*n!=id);}",
            "{self.forwarded.borrow_mut().discard(id);}",
        ],
        "{rel} 의 버림"
    );
}
