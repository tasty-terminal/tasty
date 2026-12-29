//! Local presentation of clap help. Argument syntax remains clap's responsibility.
use clap::{ArgAction, Command};
use tasty_i18n::t;

pub(crate) fn localize(mut cmd: Command) -> Command {
    if tasty_i18n::current_language() == "en" {
        // clap adds the help commands while building, so build before renaming them.
        cmd.build();
        return describe_help_commands(cmd);
    }
    // Build first so clap's generated help/version arguments can be translated too.
    cmd.build();
    cmd = cmd.mut_args(|arg| match *arg.get_action() {
        ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong => arg
            .help(t("cli.help_frame.help").to_owned())
            .long_help(None::<&str>),
        ArgAction::Version => arg.help(t("cli.help_frame.version").to_owned()),
        _ => localize_annotations(arg),
    });
    let mut template = format!(
        "{{before-help}}{{about-with-newline}}\n{} {{usage}}\n",
        t("cli.help_frame.usage")
    );
    if cmd.get_subcommands().any(|s| !s.is_hide_set()) {
        template.push_str(&format!(
            "\n{}\n{{subcommands}}",
            t("cli.help_frame.commands")
        ));
    }
    if cmd.get_positionals().any(|a| !a.is_hide_set()) {
        template.push_str(&format!(
            "\n{}\n{{positionals}}",
            t("cli.help_frame.arguments")
        ));
    }
    if cmd
        .get_arguments()
        .any(|a| !a.is_positional() && !a.is_hide_set())
    {
        template.push_str(&format!("\n{}\n{{options}}", t("cli.help_frame.options")));
    }
    template.push_str("{after-help}");
    cmd = cmd.help_template(template);
    let names: Vec<_> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_owned())
        .collect();
    for name in names {
        cmd = cmd.mut_subcommand(&name, |sub| {
            // build() materializes clap's finite help subtree, including help/help.
            // Its copied commands need the same frame as ordinary command nodes.
            let sub = if name == "help" {
                sub.about(t("cli.help_frame.help_command").to_owned())
            } else {
                localize_command_aliases(sub)
            };
            localize(sub)
        });
    }
    cmd
}

/// 영어 도움말은 clap의 틀을 그대로 쓰고, 생성된 `help` 명령의 설명만 카탈로그 값으로 바꾼다.
fn describe_help_commands(mut cmd: Command) -> Command {
    let names: Vec<_> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_owned())
        .collect();
    for name in names {
        cmd = cmd.mut_subcommand(&name, |sub| {
            let sub = if name == "help" {
                sub.about(t("cli.help_frame.help_command").to_owned())
            } else {
                sub
            };
            describe_help_commands(sub)
        });
    }
    cmd
}

/// 하위 명령 목록의 영어 `[aliases: ...]` 대신 번역된 안내를 설명 끝에 붙인다.
/// 별칭은 숨김 별칭으로 남아 계속 받는다.
fn localize_command_aliases(mut cmd: Command) -> Command {
    let visible: Vec<String> = cmd.get_visible_aliases().map(str::to_owned).collect();
    if visible.is_empty() {
        return cmd;
    }
    let hidden: Vec<String> = cmd.get_aliases().map(str::to_owned).collect();
    cmd = cmd.visible_alias(None::<&str>);
    for alias in hidden.iter().chain(&visible) {
        // clap은 static 문자열을 요구한다. 도움말 트리는 프로세스당 한 번 만든다.
        let alias: &'static str = Box::leak(alias.clone().into_boxed_str());
        cmd = cmd.alias(alias);
    }
    let note = tasty_i18n::t_fmt("cli.help_frame.aliases", &visible.join(", "));
    let about = cmd.get_about().map(ToString::to_string).unwrap_or_default();
    cmd.about(format!("{about} [{note}]"))
}

fn localize_annotations(mut arg: clap::Arg) -> clap::Arg {
    let mut notes = Vec::new();
    // clap의 영어 `[aliases: ...]` 대신 번역된 안내를 붙인다. 별칭은 숨김 별칭으로 남아 계속 받는다.
    let aliases: Vec<String> = arg
        .get_visible_aliases()
        .unwrap_or_default()
        .into_iter()
        .map(str::to_owned)
        .collect();
    if !aliases.is_empty() {
        let hidden: Vec<String> = arg
            .get_aliases()
            .unwrap_or_default()
            .into_iter()
            .map(str::to_owned)
            .collect();
        arg = arg.visible_alias(None::<&str>);
        for alias in hidden.iter().chain(&aliases) {
            // clap은 static 문자열을 요구한다. 도움말 트리는 프로세스당 한 번 만든다.
            let alias: &'static str = Box::leak(alias.clone().into_boxed_str());
            arg = arg.alias(alias);
        }
        let shown = aliases
            .iter()
            .map(|a| format!("--{a}"))
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(tasty_i18n::t_fmt("cli.help_frame.aliases", &shown));
    }
    if !arg.get_action().takes_values() {
        return with_notes(arg, notes);
    }
    if !arg.is_hide_default_value_set() && !arg.get_default_values().is_empty() {
        let values = arg
            .get_default_values()
            .iter()
            .map(|v| v.to_string_lossy())
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(tasty_i18n::t_fmt("cli.help_frame.default", &values));
        arg = arg.hide_default_value(true);
    }
    if !arg.is_hide_possible_values_set() {
        let values = arg
            .get_possible_values()
            .into_iter()
            .filter(|v| !v.is_hide_set())
            .map(|v| v.get_name().to_owned())
            .collect::<Vec<_>>();
        if !values.is_empty() {
            notes.push(tasty_i18n::t_fmt(
                "cli.parse.valid_values",
                &values.join(", "),
            ));
            arg = arg.hide_possible_values(true);
        }
    }
    with_notes(arg, notes)
}

fn with_notes(mut arg: clap::Arg, notes: Vec<String>) -> clap::Arg {
    if !notes.is_empty() {
        let notes = notes.join("; ");
        let help = arg.get_help().map(ToString::to_string).unwrap_or_default();
        let help = if help.is_empty() {
            format!("[{notes}]")
        } else {
            format!("{help} [{notes}]")
        };
        arg = arg.help(help);
        if let Some(help) = arg.get_long_help() {
            let help = format!("{help} [{notes}]");
            arg = arg.long_help(help);
        }
    }
    arg
}
