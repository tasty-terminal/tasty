//! T13: OS 키 포커스 주기(`key_give::give_webview_key_focus`)의 제품 자리는 프레임 동기화(`sync_webviews`) 한 곳이고,
//! 표시 적용(`apply_reveal`)과 게시(`key_release::publish_key_holder`), 세 회수 자리 뒤다. 표시 적용 앞이면 이번 표시
//! 결정이 아닌 값으로 판정하고, 게시 앞이면 다음 입력이 볼 키 쥘 곳이 아닌 surface 에 주며, 회수 앞이면 같은 동기화의
//! 회수가 준 포커스를 다시 가져간다. backend 호출(`give_keyboard_focus`)도 그 함수 안 한 곳이다. 판정 결과는
//! `popup::route::tests::webview_give` 시험이 보고, 이 검사는 자리와 순서, 거름 표지가 호출을 감싸는지만 본다. 계약:
//! `docs/design/systems/webview.md`.

use super::{fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join_local(rel))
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
    for release in [
        "key_release::note_focus_returned_by_stray_keys(",
        "key_release::release_page_under_band(",
        "key_release::release_hidden_pages(",
    ] {
        assert!(at(release) < give, "회수 `{release}` 가 주기 뒤다");
    }
    assert!(publish < reveal, "게시가 표시 적용 뒤다");
    assert!(reveal < give, "주기가 표시 적용 앞이다");
    assert!(give < settle, "정산이 주기 앞이다");
    assert!(settle < consume, "표시 결정을 넘긴 뒤 주기를 판정한다");

    // 제품에서 주기 판정을 부르는 자리는 위 한 곳, backend 호출은 주기 판정 안 한 곳뿐이다. 이름으로 세므로 가변
    // 참조를 변수에 담아 부르거나 함수를 값으로 넘겨도 센다. 정의는 빼고, trait 위임(`KeyFocusWebView` 의 제품 구현)은
    // 그 impl 블록의 그 메서드 한 곳만 뺀다.
    let (mut callers, mut backend) = (0, 0);
    let mut stack = vec![repo_root().join_local("src")];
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
            callers += src.matches("give_webview_key_focus").count()
                - src.matches("fngive_webview_key_focus<").count();
            backend += src.matches("give_keyboard_focus").count()
                - src.matches("fngive_keyboard_focus(").count()
                - delegations(&path, &src);
        }
    }
    assert_eq!(callers, 1, "주기 판정의 제품 호출 자리가 하나가 아니다");
    assert_eq!(backend, 1, "backend 호출의 제품 자리가 하나가 아니다");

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

/// trait 위임이 있는 파일과 impl 블록, 그 안의 위임 메서드(공백·주석을 뺀 꼴).
const DELEGATION_FILE: &str = "src/app/webview_sync/key_release.rs";
const DELEGATION_IMPL: &str = "implKeyFocusWebViewforcrate::webview::PlatformWebView{";
const DELEGATION_FN: &str = "fngive_keyboard_focus(&self)->crate::webview::GiveOutcome{crate::webview::PlatformWebView::give_keyboard_focus(self)}";

/// 그 파일에서 backend 호출 수에서 뺄 trait 위임 호출 수. 위임 파일의 위임 impl 블록 안에 위임 메서드가 한 번 있으면
/// 1, 다른 파일은 0 이다. 같은 철자의 호출이 다른 자리(다른 impl·다른 파일)에 있으면 빼지 않아 집계에 든다.
fn delegations(path: &std::path::Path, src: &str) -> usize {
    if path != repo_root().join_local(DELEGATION_FILE) {
        return 0;
    }
    let block = impl_block(src, DELEGATION_IMPL).expect("trait 위임 impl 블록");
    assert_eq!(
        block.matches(DELEGATION_FN).count(),
        1,
        "trait 위임 메서드는 위임 impl 블록에 한 번이다"
    );
    1
}

/// `header`(여는 중괄호까지)로 시작하는 블록의 본문. 헤더는 한 번이어야 한다.
fn impl_block<'a>(src: &'a str, header: &str) -> Option<&'a str> {
    assert!(
        src.matches(header).count() <= 1,
        "`{header}` 가 둘 이상이다"
    );
    let start = src.find(header)? + header.len();
    let mut depth = 1usize;
    for (i, c) in src[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&src[start..start + i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// 위임 예외는 위임 impl 블록 안의 그 메서드에만 걸린다: 다른 impl 의 같은 철자 호출은 빼지 않는다.
#[test]
fn the_delegation_exception_covers_only_its_impl_block() {
    let delegation = repo_root().join_local(DELEGATION_FILE);
    let other = repo_root().join_local("src/host_api/webview/windows/key_give.rs");
    let body = format!("{DELEGATION_IMPL}{DELEGATION_FN}}}");
    assert_eq!(delegations(&delegation, &body), 1);
    assert_eq!(delegations(&other, &body), 0, "다른 파일");
    let outside = format!(
        "{body}implFooforcrate::webview::PlatformWebView{{fnf(&self){{crate::webview::PlatformWebView::give_keyboard_focus(self);}}}}"
    );
    assert_eq!(
        delegations(&delegation, &outside),
        1,
        "다른 impl 의 호출은 빼지 않는다"
    );
    assert_eq!(impl_block("a{b{c}d}e", "a{"), Some("b{c}d"));
}
