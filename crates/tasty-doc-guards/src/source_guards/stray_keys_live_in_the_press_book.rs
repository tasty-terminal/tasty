//! Linux X11 엇나간 키의 결정·표본·운반은 창의 누름 장부(`src/host_api/webview/press_book.rs`)가 누름 ID 로 적는다.
//! X keycode 를 열쇠로 결정을 적는 표가 장부 밖에 다시 생기면 같은 키의 앞 누름의 늦은 사건이 뒤 누름의 기록을 덮거나
//! 지운다(keycode 행 하나에 누름 하나). 장부 안의 keycode 색인은 키마다 열린 누름 ID 하나만 가리킨다. Windows·macOS 가
//! host 로 가져간 키의 결과도 장부가 view 마다의 누름에 적는다. 붙잡은 사본(`key_hold::KeyHold`)이 물리 키별 결정
//! 목록을 다시 가지면 상한에 밀린 옛 결정이 잊히거나 앞 누름의 결과가 새 누름의 반복을 정한다. 장면은 `press_book`·
//! `key_hold` 시험이 보고, 이 검사는 표의 자리만 본다. 계약: `docs/design/systems/webview.md`.

use super::{repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;
use crate::source_text::repo_relative;

/// 엇나간 키가 지나는 경로.
const KEY_PATHS: &[&str] = &[
    "src/host_api/webview",
    "src/host_api/webview.rs",
    "src/app/webview_keys.rs",
    "src/app/webview_sync",
];

const BOOK: &str = "src/host_api/webview/press_book.rs";
const HOLD: &str = "src/host_api/webview/key_hold.rs";

fn squeeze(s: &str) -> String {
    strip_comments(s)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn sources() -> Vec<(String, String)> {
    let root = repo_root();
    let mut out = Vec::new();
    let mut stack: Vec<_> = KEY_PATHS.iter().map(|rel| root.join_local(rel)).collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).expect("경로를 읽는다") {
                stack.push(entry.expect("항목").path());
            }
            continue;
        }
        let rel = repo_relative(path.strip_prefix(&root).expect("저장소 안"))
            .to_string_lossy()
            .into_owned();
        if !rel.ends_with(".rs") || rel.ends_with("tests.rs") || rel.contains("/tests/") {
            continue;
        }
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
            .replace("\r\n", "\n");
        out.push((rel, squeeze(&text)));
    }
    out
}

#[test]
fn keycode_tables_live_only_in_the_press_book() {
    let sources = sources();
    let book = sources
        .iter()
        .find(|(rel, _)| rel == BOOK)
        .unwrap_or_else(|| panic!("{BOOK} 이 없다"));
    assert_eq!(
        book.1.matches("HashMap<u16,").count(),
        1,
        "장부의 keycode 표는 색인 하나다"
    );
    assert!(
        book.1.contains("open:HashMap<u16,PressId>"),
        "장부의 keycode 색인은 열린 누름 ID 만 가리킨다"
    );
    let outside: Vec<&str> = sources
        .iter()
        .filter(|(rel, text)| {
            rel != BOOK
                && (text.contains("HashMap<u16,")
                    || text.contains("BTreeMap<u16,")
                    || text.contains("enumOwner{"))
        })
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert!(
        outside.is_empty(),
        "keycode 를 열쇠로 한 표가 누름 장부 밖에 있다: {outside:?}"
    );
    assert!(
        sources.len() > 10,
        "엇나간 키 경로를 훑지 못했다: {} 개",
        sources.len()
    );
}

#[test]
fn host_key_results_live_only_in_the_press_book() {
    let sources = sources();
    let text = |rel: &str| {
        sources
            .iter()
            .find(|(r, _)| r == rel)
            .map(|(_, t)| t.as_str())
            .unwrap_or_else(|| panic!("{rel} 이 없다"))
    };
    assert!(
        text(BOOK).contains("views:HashMap<(u32,u64),PressId>"),
        "장부의 view 색인은 열린 누름 ID 만 가리킨다"
    );
    let hold = text(HOLD);
    assert!(
        hold.contains("pub(crate)structKeyHold<E>{held:VecDeque<Held<E>>,limit:usize,}"),
        "붙잡은 사본은 사본만 가진다"
    );
    assert!(hold.contains("press:PressId,"), "사본은 누름 ID 로 찾는다");
    let outside: Vec<&str> = sources
        .iter()
        .filter(|(rel, text)| {
            rel != BOOK
                && (text.contains("decided:Vec<(")
                    || text.contains("decided:HashMap<")
                    || text.contains("Vec<(K,bool)>")
                    || text.contains("superseded:bool"))
        })
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert!(
        outside.is_empty(),
        "물리 키별 결정 목록이 누름 장부 밖에 있다: {outside:?}"
    );
}
