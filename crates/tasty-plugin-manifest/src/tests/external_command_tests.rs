use crate::{Entry, ExternalCommandDecl, Manifest};
use tasty_utils::local_path::LocalPathExt as _;

const BASE: &str = r#"
manifest_version = 1
id = "com.example.fakecli"
name = "Fake CLI"
version = "0.1.0"
api_version = "1"
homepage = "http://example.org/plugin"

[entry]
type = "process"
command = "tasty-plugin-fakecli"

[[contributes.settings_pages]]
id = "fakecli"
title_key = "fakecli.settings"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "toggle"
id = "enabled"
label_key = "fakecli.enabled"
storage_key = "enabled"
default = false
"#;

fn load(extra: &str) -> anyhow::Result<Manifest> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join_local("tasty-plugin.toml");
    std::fs::write(path, format!("{BASE}\n{extra}"))?;
    Manifest::load(dir.path())
}

fn declaration(command: &str, install_url: &str) -> String {
    format!(
        "[contributes.external_command]\ncommand = {}\ninstall_url = {}\n",
        toml::Value::String(command.into()),
        toml::Value::String(install_url.into())
    )
}

fn assert_plugin_fields(manifest: &Manifest) {
    let Entry::Process { command, .. } = &manifest.entry;
    assert_eq!(command, "tasty-plugin-fakecli");
    assert_eq!(manifest.homepage, "http://example.org/plugin");
    let pages = &manifest.contributes.settings_pages;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].id, "fakecli");
    assert_eq!(pages[0].items.len(), 1);
}

fn assert_rejected(extra: &str, field: &str) {
    let error = load(extra).unwrap_err().to_string();
    assert!(error.contains("contributes.external_command"), "{error}");
    assert!(error.contains(&format!(" {field}")), "{extra}\n{error}");
    assert!(!error.contains(char::is_control), "{error:?}");
}

#[test]
fn omitted_declaration_preserves_plugin_fields() {
    let manifest = load("").unwrap();
    assert_plugin_fields(&manifest);
    assert!(manifest.contributes.external_command.is_none());
}

#[test]
fn loads_command_and_install_url_verbatim() {
    for (command, install_url) in [
        ("claude", "https://code.claude.com/docs/ko/setup"),
        ("codex", "https://learn.chatgpt.com/docs/codex/cli"),
        ("tasty-no-such-cli-7f3a", "https://EXAMPLE.org:443"),
        ("2A.b_c-+", "https://example.org/@cli?q=a@b#setup"),
    ] {
        let manifest = load(&declaration(command, install_url)).unwrap();
        assert_plugin_fields(&manifest);
        assert_eq!(
            manifest.contributes.external_command,
            Some(ExternalCommandDecl {
                command: command.into(),
                install_url: install_url.into(),
            })
        );
    }
}

#[test]
fn rejects_incomplete_declarations() {
    for (fields, missing) in [
        ("", "command"),
        ("command = 'claude'", "install_url"),
        ("install_url = 'https://example.org/'", "command"),
    ] {
        assert_rejected(
            &format!("[contributes.external_command]\n{fields}"),
            missing,
        );
    }
}

#[test]
fn rejects_invalid_command_names() {
    for command in [
        "",
        "./claude",
        "bin/claude",
        "/usr/bin/claude",
        r"C:\x\claude.exe",
        r"bin\claude",
        "C:claude",
        "..",
        "-cli",
        "_cli",
        "+cli",
        "claude --version",
        "claude\targ",
        "claude\narg",
        "claude\0",
        "cli;echo",
        "명령",
    ] {
        assert_rejected(&declaration(command, "https://example.org/"), "command");
    }
}

#[test]
fn rejects_invalid_install_urls() {
    for url in [
        "",
        "http://example.org/",
        "file:///docs/setup",
        "javascript:alert(1)",
        "docs/setup",
        "https:example.org",
        "https://",
        "https:///docs",
        "https://?q=docs",
        "https://#setup",
        "https://user@host/",
        "https://user:pw@host/",
        "https://@host/",
        "HTTPS://host/",
        " https://host/",
        "https://host/ ",
        "https://host/a b",
        "https://exa mple.com/",
        "https://host/\ndocs",
        "https://host/\tdocs",
        "https://host/\0",
        "https://host/\x7f",
        r"https://host\docs",
        "https://host:invalid/",
        "https://[invalid/",
    ] {
        assert_rejected(&declaration("cli", url), "install_url");
    }
}

#[test]
fn enforces_character_limits() {
    let command = "x".repeat(64);
    let prefix = "https://example.org/";
    let url = format!("{prefix}{}", "가".repeat(2048 - prefix.len()));
    load(&declaration(&command, &url)).unwrap();
    assert_rejected(&declaration(&format!("{command}x"), &url), "command");
    assert_rejected(&declaration("x", &format!("{url}x")), "install_url");
}
