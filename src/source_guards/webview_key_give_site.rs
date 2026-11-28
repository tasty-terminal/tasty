//! T13: OS 키 포커스 주기(`key_give::give_webview_key_focus`)의 제품 자리는 프레임 동기화(`sync_webviews`) 한 곳이고,
//! 표시 적용(`apply_reveal`)과 게시(`key_release::publish_key_holder`) 뒤다. 표시 적용 앞이면 이번 표시 결정이 아닌 값으로
//! 판정하고, 게시 앞이면 다음 입력이 볼 키 쥘 곳이 아닌 surface 에 준다. 판정 결과는 `popup::route::tests::webview_give`
//! 시험이 보고, 이 검사는 자리와 순서, 거름 표지가 호출을 감싸는지만 본다. 계약: `docs/design/systems/webview.md`.

use super::{fn_body, repo_root, strip_comments};

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n")
}

fn squeeze(s: &str) -> String {
    strip_comments(s)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

#[test]
fn the_holder_give_runs_once_after_the_reveal() {
    let sync = squeeze(
        &fn_body(&read("src/app/webview_sync.rs"), "fn sync_webviews(").expect("sync_webviews"),
    );
    let at = |needle: &str| {
        assert_eq!(
            sync.matches(needle).count(),
            1,
            "`{needle}` 는 동기화에 한 번이다"
        );
        sync.find(needle).unwrap()
    };
    let publish =
        at("letpublished=key_release::publish_key_holder(state,engine.core,bridge,&bound);");
    let reveal = at("letrevealed=apply_reveal(");
    let give = at(
        "key_give::give_webview_key_focus(&mutview.state.webview_key_give,&view.webview_key_bridge,published,&revealed,&webviews,);",
    );
    let settle = at("key_give::settle_key_focus_due(&mutview.state,held_release,held_give);");
    let consume = at("publish_native_content_rects(view,&active_physical,revealed);");
    assert!(publish < reveal, "게시가 표시 적용 뒤다");
    assert!(reveal < give, "주기가 표시 적용 앞이다");
    assert!(give < settle, "정산이 주기 앞이다");
    assert!(settle < consume, "표시 결정을 넘긴 뒤 주기를 판정한다");

    // 제품에서 주기 판정과 backend 호출을 부르는 자리는 위 한 곳뿐이다.
    let mut callers = 0;
    let mut stack = vec![repo_root().join("src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("src 를 읽는다") {
            let path = entry.expect("항목").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.to_string_lossy();
            // 시험 파일과 원본 가드(바늘 문자열을 가진다)는 제품 자리가 아니다.
            if !name.ends_with(".rs")
                || name.ends_with("_tests.rs")
                || name.contains("source_guards")
            {
                continue;
            }
            let src = squeeze(&std::fs::read_to_string(&path).expect("소스"));
            callers += src.matches("give_webview_key_focus(&mut").count();
        }
    }
    assert_eq!(callers, 1, "주기 판정의 제품 호출 자리가 하나가 아니다");

    // 거름 표지(Windows·macOS·test)가 backend 호출 하나를 감싼다. 표지 사이에 다른 호출이 없다.
    let give_body = squeeze(
        &fn_body(
            &read("src/app/webview_sync/key_give.rs"),
            "pub(crate) fn give_webview_key_focus<",
        )
        .expect("give_webview_key_focus"),
    );
    let cfg = "#[cfg(any(windows,target_os=\"macos\",test))]";
    let wrapped = format!(
        "{cfg}bridge.begin_give(sid);letoutcome=wv.give_keyboard_focus();{cfg}bridge.end_give();"
    );
    assert_eq!(
        give_body.matches(&wrapped).count(),
        1,
        "거름 표지가 backend 호출을 감싸지 않는다: {give_body}"
    );
    assert_eq!(
        give_body.matches("give_keyboard_focus()").count(),
        1,
        "backend 호출은 한 번이다"
    );
    let queue = give_body
        .find("ifbridge.has_focus_requests(){returntrue;}")
        .expect("대기열 확인");
    assert!(
        queue < give_body.find(&wrapped).unwrap(),
        "대기열 확인이 호출 뒤다"
    );
}
