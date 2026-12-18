//! Escape 적용(단계 11)에서 설정 열기 요청 래치 수신자와 사건 시점 수신자(단계 4) 분기의 순서를 확인한다.
//! plugin 팝업 수신자의 Esc는 펼쳤든 아니든 그 렌더에 넘긴다(렌더가 선언과 표시 상태로 닫기·다시 접기를 정한다).
//! 설정 열기 요청 래치 분기는 단계 4 수신자가 래치 노드일 때 처리하므로 수신자 분기보다 먼저 있어야 한다. 알림 목록은
//! 특례 갈래가 없다. 범위 노드에 붙은 비덮음 팝업으로 사건 시점 수신자가 된다(`key_route::route_escape`).
//! settings_open_requested는 열기 요청 상태다. 이미 열린 설정 모달을 Escape로 닫는 경로를 뜻하지 않는다.
//! 팝업이 키 입력을 막기 전에 Escape를 처리하도록 오버레이 검사보다 앞에 있어야 한다.
//! 여기서는 호출 위치·순서만 확인하며 대상 선택 동작은 adapters::ui::popup의 단위 테스트가 확인한다.

use tasty_doc_guards::local_path::LocalPathExt as _;
fn read(rel: &str) -> String {
    let p = tasty_doc_guards::repo_root().join_local(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn only_at(hay: &str, needle: &str, what: &str) -> usize {
    let n = hay.matches(needle).count();
    assert_eq!(n, 1, "{what}: `{needle}` 이 {n} 곳이다 (1 곳이어야 한다)");
    hay.find(needle).unwrap()
}

fn between<'a>(hay: &'a str, start: &str, end: &str) -> &'a str {
    let a = only_at(hay, start, "범위 시작 표지");
    let b = only_at(hay, end, "범위 끝 표지");
    assert!(
        b > a,
        "범위 끝 표지가 시작보다 앞에 있다 — 함수 순서가 바뀌었다"
    );
    &hay[a..b]
}

const KEYBOARD: &str = "src/view/main/keyboard.rs";
/// 창의 Esc 적용(`MainViewState::apply_escape_decision` → `escape_outcome`, 단계 11). keyboard.rs 의 Escape 처리가 이 적용만 부른다.
const ESCAPE_GATE: &str = "src/state/escape_gate.rs";

#[test]
fn the_escape_consumers_keep_their_order() {
    let keyboard = read(KEYBOARD);
    let escape_key = between(
        &keyboard,
        "fn apply_escape_key_event(",
        "fn dispatch_settled_bindings(",
    );
    only_at(
        escape_key,
        ".apply_escape_key(",
        "Escape 처리의 단계 11 적용 호출",
    );
    let src = read(ESCAPE_GATE);
    let window = between(&src, "fn apply_escape_decision(", "fn escape_outcome(");
    only_at(
        window,
        "self.escape_outcome(decision)",
        "창 Esc 처리의 판정 호출",
    );
    let start = only_at(&src, "fn escape_outcome(", "창 Esc 적용");
    let body = &src[start..];
    only_at(body, "match routed.port {", "이미 정한 수신 포트");
    only_at(body, "InputPort::SettingsLatch =>", "설정 열기 래치");
    only_at(body, "escape_popup(self, node)", "수신 팝업 문맥만 실행");
    assert!(!body.contains("notifications"));
}

#[test]
fn the_escape_path_runs_before_the_overlay_gate() {
    let src = read(KEYBOARD);
    let escape_call = only_at(
        &src,
        "if self.apply_escape_key_event(event) {",
        "Escape 소비 호출",
    );
    let gate = only_at(
        &src,
        "let overlay_open = self.state.window_key_holds_terminal(self.key_decision);",
        "오버레이 게이트",
    );
    assert!(
        escape_call < gate,
        "Escape 처리가 오버레이 검사 뒤에 있어 팝업의 키 입력 차단에 걸릴 수 있다."
    );
}

/// host 팝업 수신자의 Esc 는 바깥 누름 정책이 아니라 선언 `escape` 를 따른다. Ignore 팝업은 사건 시점 수신자가 되지
/// 않고(`route_escape` 가 펼치지 않은 Ignore 팝업을 건너뛰어 부모 경로로 올린다), Close·Unfocus 는 사건 시점에 포커스를
/// 풀고 그 Esc 를 넘긴다(닫기는 팝업 층 중앙 단계가 내용 결과를 본 뒤 정한다).
#[test]
fn escape_follows_the_declaration() {
    let src = read(ESCAPE_GATE);
    let start = only_at(&src, "fn escape_outcome(", "창 Esc 판정 함수");
    let gate = &src[start..];
    for gone in [
        "close_on_outside_click",
        "focused_dismissal_target",
        "PopupEscape::Ignore",
    ] {
        assert!(
            !gate.contains(gone),
            "창 Esc 판정이 `{gone}` 를 읽는다. 수신자는 단계 4 가 정하고 닫기는 선언 escape 를 따른다."
        );
    }
    let dispatch = read("src/input/tree/dispatch.rs");
    only_at(
        &dispatch,
        "at_popup(state, node, |cx| cx.receive_escape())",
        "수신 팝업 재진입",
    );
    only_at(
        &dispatch,
        "popups.receive_host_escape(id)",
        "자기 host 선언에 따른 포커스 해제",
    );
    let focus = read("src/adapters/ui/popup/focus.rs");
    let release = between(&focus, "fn receive_host_escape(", "fn give_focus(");
    let check = only_at(release, "popup.receive_escape()", "펼침/자식/선언 검사");
    let blur = only_at(
        release,
        "self.unfocus_node(PopupNode::Host(iid))",
        "선언 적용",
    );
    assert!(check < blur);
    let route = read("src/input/tree/handlers.rs");
    only_at(
        &route,
        "if p.escape != PopupEscape::Ignore || p.fold == PopupFold::Expanded {",
        "Esc 경로가 펼치지 않은 Ignore 팝업을 건너뛰는 조건",
    );
}
