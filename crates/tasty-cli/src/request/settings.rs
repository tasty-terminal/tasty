//! `tasty settings` CLI → JsonRpcRequest mapping.

use crate::commands::SettingsCommands;

pub(super) fn settings_command_to_method_params(
    command: &SettingsCommands,
) -> (&'static str, serde_json::Value) {
    match command {
        SettingsCommands::GetInputRules => ("settings.get_input_rules", serde_json::json!({})),
        SettingsCommands::SetInputRule {
            app,
            shift_enter_newline,
        } => (
            "settings.set_input_rule",
            serde_json::json!({ "app": app, "shift_enter_newline": shift_enter_newline }),
        ),
        SettingsCommands::InitializeInputRule {
            app,
            shift_enter_newline,
        } => (
            "settings.initialize_input_rule",
            serde_json::json!({ "app": app, "shift_enter_newline": shift_enter_newline }),
        ),
        SettingsCommands::RemoveInputRule { app } => (
            "settings.remove_input_rule",
            serde_json::json!({ "app": app }),
        ),
        SettingsCommands::GetRemoteTransfer => {
            ("settings.get_remote_transfer", serde_json::json!({}))
        }
        SettingsCommands::SetRemoteTransfer { dir, max_mb } => {
            let mut params = serde_json::Map::new();
            if let Some(dir) = dir {
                params.insert("dir".to_string(), serde_json::json!(dir));
            }
            if let Some(max_mb) = max_mb {
                params.insert("max_mb".to_string(), serde_json::json!(max_mb));
            }
            (
                "settings.set_remote_transfer",
                serde_json::Value::Object(params),
            )
        }
        SettingsCommands::Export {
            path,
            sections,
            device_name,
            overwrite,
        } => {
            let mut params = serde_json::json!({
                "path": document_path_or_exit(path),
                "overwrite": overwrite,
            });
            put_sections(&mut params, sections);
            if let Some(name) = device_name {
                params["device_name"] = serde_json::json!(name);
            }
            ("settings.export_document", params)
        }
        SettingsCommands::Import {
            path,
            sections,
            dry_run,
        } => {
            let mut params = serde_json::json!({
                "path": document_path_or_exit(path),
                "dry_run": dry_run,
            });
            put_sections(&mut params, sections);
            ("settings.import_document", params)
        }
        SettingsCommands::ImportRecovery => ("settings.get_import_recovery", serde_json::json!({})),
    }
}

/// 고른 섹션이 없으면 싣지 않는다. 그때는 호스트가 전부로 본다.
fn put_sections(params: &mut serde_json::Value, sections: &[String]) {
    if !sections.is_empty() {
        params["sections"] = serde_json::json!(sections);
    }
}

/// 문서 경로를 호출자 폴더 기준 절대 경로로 바꾼다. 파일이 있는지는 읽고 쓰는 호스트가 판정한다.
fn document_path_or_exit(raw: &str) -> String {
    crate::cwd_resolve::absolute_path_arg(raw).unwrap_or_else(|e| {
        crate::out::errln!("{e}");
        std::process::exit(1);
    })
}

#[cfg(test)]
mod tests {
    use crate::{Cli, Commands};
    use clap::Parser;

    #[test]
    fn input_rule_cli_keeps_false_as_a_value() {
        let cli = Cli::try_parse_from([
            "tasty",
            "settings",
            "set-input-rule",
            "--app",
            "claude",
            "--shift-enter-newline",
            "false",
        ])
        .unwrap();
        let Commands::Settings { command } = cli.command.unwrap() else {
            panic!("settings command");
        };
        let (method, params) = super::settings_command_to_method_params(&command);
        assert_eq!(method, "settings.set_input_rule");
        assert_eq!(params["app"], "claude");
        assert_eq!(params["shift_enter_newline"], false);
    }

    fn request(args: &[&str]) -> (&'static str, serde_json::Value) {
        let cli = Cli::try_parse_from([&["tasty", "settings"], args].concat()).unwrap();
        let Commands::Settings { command } = cli.command.unwrap() else {
            panic!("settings command");
        };
        super::settings_command_to_method_params(&command)
    }

    /// 호스트의 폴더는 호출자와 다르므로 상대 경로를 그대로 보내지 않는다. 내보낼 파일은 아직 없어도 된다.
    #[test]
    fn document_commands_send_an_absolute_path() {
        for command in ["export", "import"] {
            let (_, params) = request(&[command, "no-such-folder/settings.toml"]);
            let path = std::path::Path::new(params["path"].as_str().unwrap());
            assert!(path.is_absolute(), "{command}: {path:?}");
            assert!(path.ends_with("no-such-folder/settings.toml"), "{path:?}");
            assert!(params.get("sections").is_none());
        }
    }

    #[test]
    fn document_options_reach_the_request() {
        let (method, params) = request(&[
            "export",
            "a.toml",
            "--section",
            "general",
            "--section",
            "theme",
            "--device-name",
            "desk",
            "--overwrite",
        ]);
        assert_eq!(method, "settings.export_document");
        assert_eq!(params["sections"], serde_json::json!(["general", "theme"]));
        assert_eq!(params["device_name"], "desk");
        assert_eq!(params["overwrite"], true);
        let (method, params) = request(&["import", "a.toml", "--dry-run"]);
        assert_eq!(method, "settings.import_document");
        assert_eq!(params["dry_run"], true);
        assert_eq!(
            request(&["import-recovery"]).0,
            "settings.get_import_recovery"
        );
    }
}
