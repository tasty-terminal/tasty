//! 본체와 plugin-protocol CHANGELOG에 Unreleased 헤더 문자열이 있는지 확인한다. 절의 내용이 비었는지는 검사하지 않는다.

use std::path::Path;
use tasty_doc_guards::local_path::LocalPathExt as _;

const ROOT_CHANGELOG: &str = "CHANGELOG.md";
const PLUGIN_PROTOCOL_CHANGELOG: &str = "crates/tasty-plugin-protocol/CHANGELOG.md";

#[test]
fn root_changelog_has_unreleased_section() {
    let changelog = read(ROOT_CHANGELOG);
    assert!(
        changelog.contains("## [Unreleased]"),
        "{ROOT_CHANGELOG} must contain a `## [Unreleased]` section"
    );
}

#[test]
fn plugin_protocol_changelog_has_unreleased_section() {
    let changelog = read(PLUGIN_PROTOCOL_CHANGELOG);
    assert!(
        changelog.contains("## [Unreleased]"),
        "{PLUGIN_PROTOCOL_CHANGELOG} must contain a `## [Unreleased]` section"
    );
}

fn read(path: &str) -> String {
    // 공용 repo_root()는 루트 CHANGELOG를 표지로 읽는다. 두 입력의 파일 누락은 독립적으로 판정한다.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join_local("../..");
    std::fs::read_to_string(root.join_local(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
}
