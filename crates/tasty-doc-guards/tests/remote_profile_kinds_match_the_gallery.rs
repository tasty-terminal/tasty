//! 갤러리의 원격 프로필 표본은 본체 Profiles 탭과 같은 종류를 아는 것으로 그려야 한다. 갤러리는
//! `tasty-remote-profiles`에 의존하지 않아 목록을 옮겨 두므로 두 목록을 집합으로 비교한다. `tasty-attach`는
//! Attach 탭이 따로 다뤄 갤러리 사본에 없다.

use std::collections::BTreeSet;
use tasty_doc_guards::local_path::LocalPathExt as _;

const APP_FILE: &str = "crates/tasty-remote-profiles/src/profile.rs";
const GALLERY_FILE: &str = "crates/tasty-gallery/src/catalog/components/remote_views/remote.rs";
const ATTACH_TAB_KIND: &str = "tasty-attach";

/// `const <name>: &[&str] = &[..]` 정의 하나의 문자열 집합.
fn const_set(src: &str, name: &str) -> BTreeSet<String> {
    let head = format!("const {name}: &[&str] = &[");
    assert_eq!(
        src.matches(&head).count(),
        1,
        "{name} 정의가 하나가 아니다. 상수 모양과 파서를 확인한다"
    );
    let (_, rest) = src.split_once(&head).expect("바로 위에서 셌다");
    let (items, _) = rest.split_once(']').expect("상수 배열이 닫힌다");
    items
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            item.strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or_else(|| panic!("{name}의 항목이 문자열 리터럴이 아니다: {item}"))
                .to_string()
        })
        .collect()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(tasty_doc_guards::repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel}를 읽지 못했다: {e}"))
}

#[test]
fn remote_profile_kinds_match_the_gallery() {
    let app = read(APP_FILE);
    let mut known = const_set(&app, "BUILTIN_KINDS");
    known.extend(const_set(&app, "SUGGESTED_KINDS"));
    assert!(
        known.remove(ATTACH_TAB_KIND),
        "{APP_FILE}에 {ATTACH_TAB_KIND}가 없다. 이 시험의 예외를 다시 본다"
    );
    let gallery = const_set(&read(GALLERY_FILE), "KNOWN_PROFILE_TYPES");
    assert_eq!(
        gallery, known,
        "{GALLERY_FILE}의 KNOWN_PROFILE_TYPES가 {APP_FILE}의 아는 종류와 다르다"
    );
}

/// 개수가 같아도 항목이 다르면 다른 집합이고, 이름이 비슷한 옆 상수는 읽지 않는다.
#[test]
fn the_parser_reads_only_the_named_list() {
    let src = r#"
const OTHER_KINDS: &[&str] = &["x"];
pub const KINDS: &[&str] = &[
    "a",
    "b",
];
"#;
    let set =
        |items: &[&str]| -> BTreeSet<String> { items.iter().map(|s| s.to_string()).collect() };
    assert_eq!(const_set(src, "KINDS"), set(&["a", "b"]));
    assert_ne!(const_set(src, "KINDS"), set(&["a", "c"]));
    assert_eq!(const_set(src, "OTHER_KINDS"), set(&["x"]));
}
