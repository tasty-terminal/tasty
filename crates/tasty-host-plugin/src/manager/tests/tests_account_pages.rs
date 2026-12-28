//! 계정 페이지 선언의 수집: 비활성 제외, 제거, 일반 도구만 선언한 플러그인.

use std::sync::Arc;

use tasty_terminal::waker_factory::NoopWakerFactory;
use tasty_utils::local_path::LocalPathExt as _;

use super::PluginManager;

const PAGE: &str = r#"
[[contributes.account_pages]]
id = "main"
title_key = "accounts.page_title"
popup_id = "accounts_page"
"#;
const TOOL: &str = r#"
[[contributes.tool]]
id = "hello"
label_i18n_key = "tool.hello"
action = { kind = "open_popup", popup_id = "hello" }
"#;

fn package(id: &str, contributes: &str) -> crate::PluginPackage {
    let manifest = toml::from_str(&format!(
        r#"
manifest_version = 1
id = "{id}"
name = "Name of {id}"
version = "0.0.1"
api_version = "1.2"

[entry]
type = "process"
command = "echo"
args = []
{contributes}
"#
    ))
    .expect("manifest parses");
    crate::PluginPackage {
        dir: std::path::Path::new("/nonexistent").join_local(id),
        manifest,
    }
}

fn packages() -> Vec<crate::PluginPackage> {
    vec![
        package("com.example.one", PAGE),
        package("com.example.two", &format!("{PAGE}{TOOL}")),
        package("com.example.tool", TOOL),
    ]
}

fn page_owners(mgr: &PluginManager) -> Vec<String> {
    mgr.plugin_account_pages()
        .into_iter()
        .map(|page| page.plugin_id)
        .collect()
}

#[test]
fn only_plugins_that_declare_a_page_are_listed() {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(packages());
    assert_eq!(page_owners(&mgr), ["com.example.one", "com.example.two"]);
    let page = mgr.plugin_account_pages().remove(0);
    assert_eq!(page.plugin_name, "Name of com.example.one");
    assert_eq!(page.page_id, "main");
    assert_eq!(page.title_key, "accounts.page_title");
    assert_eq!(page.popup_id, "accounts_page");
}

#[test]
fn a_page_does_not_change_the_tools_menu() {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(packages());
    let keys: Vec<String> = mgr.plugin_tool_items().into_iter().map(|t| t.key).collect();
    assert_eq!(keys, ["com.example.two/hello", "com.example.tool/hello"]);
}

#[test]
fn a_disabled_or_removed_plugin_leaves_the_list_and_a_stopped_one_stays() {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(packages());
    // 띄운 프로세스가 없으므로 둘 다 멈춘 상태다.
    assert_eq!(page_owners(&mgr).len(), 2);
    mgr.config.disable("com.example.one");
    assert_eq!(page_owners(&mgr), ["com.example.two"]);
    mgr.config.enable("com.example.one");
    assert_eq!(page_owners(&mgr).len(), 2);
    let mut left = packages();
    left.remove(1);
    mgr.set_packages_for_tests(left);
    assert_eq!(page_owners(&mgr), ["com.example.one"]);
}
