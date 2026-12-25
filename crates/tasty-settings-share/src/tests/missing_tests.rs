//! 섹션에 없어서 바뀌는 값의 수.

use super::*;

/// (`reset`, `default_taken`, 화면에 말하는 바뀌는 값의 수).
type Counts = (usize, usize, usize);

fn counts(device: &Device, kind: SectionKind, document: &Document) -> Counts {
    let section = &device.plan(document, &[kind]).sections[0];
    assert!(section.reset + section.default_taken <= section.changes);
    (section.reset, section.default_taken, section.changes)
}

/// `body`만 든 섹션을 `device`가 가져올 때의 수.
fn body_counts(device: &Device, kind: SectionKind, body: &str) -> Counts {
    counts(device, kind, &document_of(kind.name(), body))
}

fn device(change: impl FnOnce(&mut Settings)) -> Device {
    let mut settings = booted();
    change(&mut settings);
    Device::new(settings)
}

fn with_keys(change: impl FnOnce(&mut KeybindingSettings)) -> Device {
    device(|s| change(&mut s.keybindings))
}

const NO_ACTIONS: &str = "[keybindings.actions]\n";

#[test]
fn only_missing_values_that_differ_from_their_defaults_are_counted() {
    // 섹션에는 `sound`만 있다. 없는 둘 가운데 하나만 기본값과 다르다.
    let body = "[notification]\nsound = true\n";
    let one = device(|s| s.notification.coalesce_ms = 5);
    assert_eq!(
        body_counts(&one, SectionKind::Notification, body),
        (1, 0, 2)
    );
    let none = device(|_| {});
    assert_eq!(
        body_counts(&none, SectionKind::Notification, body),
        (0, 0, 1)
    );
    // 셋이 모두 없고 하나만 다르다.
    let empty = "[notification]\n";
    assert_eq!(
        body_counts(&one, SectionKind::Notification, empty),
        (1, 0, 1)
    );
    assert_eq!(
        body_counts(&none, SectionKind::Notification, empty),
        (0, 0, 0)
    );
}

/// 누가 저장했는지가 아니라 섹션에 값이 있는지로 센다.
#[test]
fn the_platform_of_the_section_does_not_matter() {
    let changed = device(|s| s.notification.coalesce_ms = 5);
    let same = device(|_| {});
    for platform in ["linux", "macos", "android"] {
        let text = document_of("notification", "[notification]\n")
            .as_str()
            .replace(
                "platform = \"linux\"",
                &format!("platform = \"{platform}\""),
            );
        let document = parse(&text);
        let of = |device| counts(device, SectionKind::Notification, &document);
        assert_eq!(of(&changed), (1, 0, 1), "{platform}");
        assert_eq!(of(&same), (0, 0, 0), "{platform}");
    }
}

/// 모든 값이 든 섹션은 모두 바뀌어도 세지 않는다. 받는 쪽의 값이 기본값과 다를 때도 같다.
#[test]
fn a_whole_section_counts_nothing() {
    let all = desktop_sections();
    let full = Device::new(booted()).document(&all);
    let mut receiver = customized();
    receiver.shortcuts.clear();
    receiver.settings.plugin_settings.clear();
    for section in receiver.plan(&full, &all).sections {
        let has_values = section.kind != SectionKind::PluginSettings;
        assert_eq!(section.changes > 0, has_values, "{:?}", section.kind);
        assert_eq!(
            (section.reset, section.default_taken),
            (0, 0),
            "{:?}",
            section.kind
        );
    }
}

/// 빈 섹션이면 바뀌는 값이 모두 기본값이 된다. 문서와 설정의 자리가 다른 값도 빠지지 않는다.
#[test]
fn an_empty_section_resets_every_value_it_changes() {
    for kind in desktop_sections() {
        // 언어 코드가 없으면 지금 언어가 남고, 플러그인의 값은 선언의 기본값으로 돌아간다. 둘은 따로 본다.
        if matches!(
            kind,
            SectionKind::Theme | SectionKind::PluginSettings | SectionKind::Language
        ) {
            continue;
        }
        let mut receiver = customized();
        // 따로 정한 글꼴은 기본값으로 돌아가는 것이 아니라 기본 글꼴을 따르게 된다.
        receiver.settings.appearance.plugin_font_overrides.clear();
        receiver.settings.appearance.terminal_font = FontOverride::default();
        receiver.settings.appearance.default_font.font_size = 20.0;
        receiver.settings.keybindings.explorer_drag_flip_modifier = "ctrl+shift".into();
        SwitchAxis::Workspace.set_slot(&mut receiver.settings.keybindings, 3, "x");
        // 새 배치에 없는 도구 모음은 따로 본다.
        receiver.settings.bars.toolbars.remove("4");
        receiver.settings.bars.top.widgets.clear();
        let body = format!("[{}]\n", kind.name());
        let (reset, taken, changes) = body_counts(&receiver, kind, &body);
        assert!(changes > 0, "{kind:?}");
        assert_eq!((reset, taken), (changes, 0), "{kind:?}");
    }
}

#[test]
fn a_missing_table_counts_the_values_under_it() {
    let own = with_keys(|keys| {
        keys.tab_switch_modifier = "alt".into();
        keys.workspace_switch_next_key = "n".into();
        keys.explorer_drag_flip_modifier = "alt".into();
    });
    let whole = "[keybindings]\n";
    assert_eq!(
        body_counts(&own, SectionKind::Keybindings, whole),
        (3, 0, 3)
    );
    // 표는 있고 값 하나만 없으면 그 하나다.
    let part = "[keybindings.number_switch]\nworkspace_switch_next_key = \"m\"\n\
                [keybindings.modifiers]\nexplorer_drag_flip = \"shift\"\n";
    assert_eq!(body_counts(&own, SectionKind::Keybindings, part), (1, 0, 3));

    let own = device(|s| {
        s.appearance.default_font.font_size = 20.0;
        s.appearance.default_font.line_height = 2.0;
    });
    let of = |body| body_counts(&own, SectionKind::Appearance, body);
    assert_eq!(of("[appearance]\n"), (2, 0, 2));
    assert_eq!(
        of("[appearance.default_font]\nline_height = 1.5\n"),
        (1, 0, 2)
    );

    let own = device(|s| {
        s.bars.corners.top_left = "top".into();
        s.bars.corners.bottom_right = "bottom".into();
    });
    assert_eq!(body_counts(&own, SectionKind::Bars, "[bars]\n"), (2, 0, 2));
}

/// 터미널 글꼴을 따로 정하지 않으면 기본 글꼴을 따른다. 새 배치에 없는 도구 모음은 없어진다.
#[test]
fn values_that_do_not_go_to_a_default_are_not_resets() {
    let own = device(|s| s.appearance.terminal_font.font_size = Some(15.5));
    assert_eq!(
        body_counts(&own, SectionKind::Appearance, "[appearance]\n"),
        (0, 0, 1)
    );
    let own = device(|s| {
        s.bars.next_toolbar = 5;
        s.bars.top.widgets = vec![BarWidgetSettings::toolbar(4, WidgetLength::Px(200))];
        s.bars.toolbars.insert("4".into(), vec!["tools".into()]);
    });
    // 바뀌는 값은 다음 번호, 상단바의 위젯, 없어지는 도구 모음이다.
    assert_eq!(body_counts(&own, SectionKind::Bars, "[bars]\n"), (2, 0, 3));
}

#[test]
fn a_value_the_reader_does_not_note_as_missing_is_counted() {
    let own = customized();
    let rules = |body| body_counts(&own, SectionKind::TerminalInput, body);
    assert_eq!(rules("[terminal_input]\n"), (1, 0, 1));
    assert_eq!(rules("[terminal_input]\nrules = []\n"), (0, 0, 1));
}

/// 섹션에 있지만 쓸 수 없는 값은 버린 값으로 이미 센다.
#[test]
fn a_dropped_value_is_not_counted_again() {
    let mut own = device(|s| s.general.link_click_modifier = "alt".into());
    own.platform = Platform::Linux;
    let document = document_of("general", "[general]\nlink_click_modifier = \"super\"\n");
    let section = &own.plan(&document, &[SectionKind::General]).sections[0];
    assert_eq!(
        section
            .defaulted
            .iter()
            .filter(|p| p.contains("link"))
            .count(),
        1
    );
    assert_eq!(
        (section.reset, section.unusable, section.changes),
        (0, 1, 1)
    );

    let own = with_keys(|keys| keys.new_tab = vec!["ctrl+q".into()]);
    let unknown = "[keybindings.actions]\nnew_tab = [\"hyper+x\"]\n";
    let document = document_of("keybindings", unknown);
    let section = &own.plan(&document, &[SectionKind::Keybindings]).sections[0];
    assert_eq!(
        (section.reset, section.default_taken, section.unusable),
        (0, 0, 1)
    );
    assert_eq!(section.changes, 1);
}

// 단축키

/// "새 탭"이 "새 워크스페이스"의 기본 키를 쓴다.
const NEW_TAB_TAKES_ALT_N: &str = "[keybindings.actions]\nnew_tab = [\"alt+n\"]\n";

#[test]
fn a_missing_action_whose_default_key_is_taken_is_not_a_reset() {
    let of = |device: &Device, body| body_counts(device, SectionKind::Keybindings, body);
    let own = with_keys(|keys| keys.new_workspace = vec!["alt+q".into()]);
    // 새 탭도 바뀌므로 바뀌는 값은 둘이다.
    assert_eq!(of(&own, NEW_TAB_TAKES_ALT_N), (0, 1, 2));
    assert_eq!(of(&own, NO_ACTIONS), (1, 0, 1));

    // 지금 키가 기본값이어도 그 키가 빠진다.
    let default = with_keys(|_| {});
    assert_eq!(of(&default, NEW_TAB_TAKES_ALT_N), (0, 1, 2));
    assert_eq!(of(&default, NO_ACTIONS), (0, 0, 0));

    // 이미 비어 있으면 바뀌는 것이 없다. 빈 글자는 단축키가 아니다.
    for empty in [Vec::new(), vec![String::new()]] {
        let cleared = with_keys(|keys| keys.new_workspace = empty.clone());
        let (reset, taken, _) = of(&cleared, NEW_TAB_TAKES_ALT_N);
        assert_eq!((reset, taken), (0, 0), "{empty:?}");
    }
}

#[test]
fn losing_one_of_two_default_keys_counts() {
    // 찾기의 기본 키는 ctrl+f와 alt+f다.
    let own = with_keys(|_| {});
    let body = "[keybindings.actions]\nnew_tab = [\"ctrl+f\"]\n";
    let document = document_of("keybindings", body);
    let plan = own.plan(&document, &[SectionKind::Keybindings]);
    assert_eq!(plan.settings.keybindings.find, ["alt+f"]);
    let section = &plan.sections[0];
    assert_eq!((section.reset, section.default_taken), (0, 1));
}

/// `ctrl+minus`와 `ctrl+-`는 같은 키다.
#[test]
fn shortcuts_are_compared_by_key() {
    let own = with_keys(|keys| {
        keys.zoom_out = vec!["ctrl+minus".into(), "alt+minus".into()];
    });
    let (reset, taken, _) = body_counts(&own, SectionKind::Keybindings, NO_ACTIONS);
    assert_eq!((reset, taken), (0, 0));
    // 다른 이름으로 적은 기본 키를 섹션의 동작이 쓴다. 지금 키는 이미 남은 하나다.
    let own = with_keys(|keys| keys.zoom_out = vec!["alt+minus".into()]);
    let body = "[keybindings.actions]\nnew_tab = [\"ctrl+minus\"]\n";
    let (reset, taken, _) = body_counts(&own, SectionKind::Keybindings, body);
    assert_eq!((reset, taken), (0, 0));
    let own = with_keys(|_| {});
    let (reset, taken, _) = body_counts(&own, SectionKind::Keybindings, body);
    assert_eq!((reset, taken), (0, 1));
}

/// 하위 단축키의 배열은 저장하는 자리가 하나다. 칸에 없는 값 때문에 바뀌면 몇 칸이든 1로 센다.
#[test]
fn values_missing_in_a_list_item_are_counted_once() {
    let of = |device: &Device, first: &str, rest: &str| {
        let mut items = [rest; 10];
        items[0] = first;
        let body = format!("[keybindings]\nsub_events = [{}]\n", items.join(", "));
        let body = format!("{body}{}", actions_of(device));
        body_counts(device, SectionKind::Keybindings, &body)
    };
    let own = with_keys(|keys| {
        for event in &mut keys.sub_events[..2] {
            event.combo = vec!["ctrl+f9".into()];
            event.action = SubEventAction::NextTab;
        }
    });
    let (lacks, says) = ("{}", "{ combo = [], action = \"send_key\", key = \"\" }");
    assert_eq!(of(&own, lacks, lacks), (1, 0, 1));
    // 같은 결과를 값으로 적었다.
    assert_eq!(of(&own, says, says), (0, 0, 1));
    // 이미 기본값이다.
    let default = with_keys(|_| {});
    assert_eq!(of(&default, lacks, lacks), (0, 0, 0));
    // 처음 빠진 값은 그대로이고 뒤의 빠진 값이 바뀐다.
    let own = with_keys(|keys| keys.sub_events[0].action = SubEventAction::NextTab);
    assert_eq!(of(&own, lacks, lacks), (1, 0, 1));
    // 바뀌는 값은 섹션에 있고, 빠진 값은 바뀌지 않는다.
    let part = "{ action = \"send_key\" }";
    assert_eq!(of(&own, part, lacks), (0, 0, 1));
}

/// `device`의 동작을 모두 적은 표. 동작은 바뀌지 않는다.
fn actions_of(device: &Device) -> String {
    let document = device.document(&[SectionKind::Keybindings]);
    let table: toml::Table = document.as_str().parse().expect("toml");
    let actions = table["keybindings"]["actions"].clone();
    let body = toml::Table::from_iter([(
        "keybindings".to_owned(),
        toml::Value::Table(toml::Table::from_iter([("actions".to_owned(), actions)])),
    )]);
    toml::to_string(&body)
        .expect("toml")
        .replace("[keybindings]\n", "")
}

// 플러그인

fn key(key: &str) -> ShortcutOverride {
    ShortcutOverride::Key {
        value: vec![key.to_owned()],
    }
}

fn inherit(source: &str) -> ShortcutOverride {
    ShortcutOverride::Inherit {
        source: source.to_owned(),
    }
}

impl Device {
    fn set_command(&mut self, command: &str, shortcut: ShortcutOverride) {
        let commands = self.shortcuts.entry(PLUGIN.to_owned()).or_default();
        commands.insert(command.to_owned(), shortcut);
    }
}

fn with_plugin_values(values: &[(&str, PluginSettingValue)]) -> Device {
    let mut device = Device::new(booted()).with_plugin(PLUGIN);
    for (key, value) in values {
        device
            .settings
            .set_plugin_setting(PLUGIN, key, value.clone());
    }
    device
}

#[test]
fn values_of_an_installed_plugin_the_section_lacks_are_resets() {
    let integer = PluginSettingValue::Integer;
    let mut own = with_plugin_values(&[("count", integer(3)), ("limit", integer(8))]);
    own.plugins.defaults = PluginValues::from([
        ("count".to_owned(), integer(1)),
        ("limit".to_owned(), integer(8)),
    ]);
    let of = |device: &Device, body| body_counts(device, SectionKind::PluginSettings, body);
    // `limit`은 이미 선언의 기본값이다.
    let none = "[plugin_settings]\n";
    assert_eq!(of(&own, none), (1, 0, 1));
    own.plugins.defaults.insert("count".to_owned(), integer(3));
    assert_eq!(of(&own, none), (0, 0, 0));
    // 저장하는 값은 바뀐다.
    let document = document_of("plugin_settings", none);
    let section = &own.plan(&document, &[SectionKind::PluginSettings]).sections[0];
    assert_eq!(section.changed.len(), 2);
    own.plugins.defaults.insert("count".to_owned(), integer(1));
    // 플러그인은 있고 값 하나만 없다.
    let part = "[plugin_settings.\"com.example.viewer\"]\nlimit = 9\n";
    assert_eq!(of(&own, part), (1, 0, 2));
    // 설치되지 않은 플러그인의 값은 남는다.
    own.plugins.installed.clear();
    own.plugins.defaults.clear();
    assert_eq!(of(&own, none), (0, 0, 0));
    // 그 플러그인의 값을 저장하기로 하면 섹션에 없는 값은 지워지지만 선언의 기본값은 알 수 없다.
    own.policy.missing_plugin = MissingPlugin::Keep;
    let (reset, _, changes) = of(&own, part);
    assert_eq!((reset, changes), (0, 2));
}

#[test]
fn a_plugin_command_counts_once() {
    let mut own = Device::new(booted()).with_plugin(PLUGIN);
    own.shortcuts = customized().shortcuts;
    own.plugins.commands = ["reload", "close", "open"]
        .map(|command| (command.to_owned(), key("f5")))
        .into();
    let whole = Device::new(booted()).document(&[SectionKind::Keybindings]);
    let plan = own.plan(&whole, &[SectionKind::Keybindings]);
    let section = &plan.sections[0];
    // 키와 물려받기는 두 자리로, 쓰지 않게 한 것은 한 자리로 저장한다.
    assert_eq!(section.changed.len(), 5);
    assert_eq!((section.reset, section.changes), (3, 3));

    // 문서에 있는 명령의 키가 바뀌는 것은 1이고 빠진 값이 아니다.
    let mut sender = Device::new(booted()).with_plugin(PLUGIN);
    sender.shortcuts = own.shortcuts.clone();
    let commands = sender.shortcuts.get_mut(PLUGIN).expect("commands");
    commands.insert("reload".to_owned(), ShortcutOverride::None);
    let document = sender.document(&[SectionKind::Keybindings]);
    let section = &own.plan(&document, &[SectionKind::Keybindings]).sections[0];
    assert_eq!(section.changed.len(), 2);
    assert_eq!((section.reset, section.changes), (0, 1));

    own.plugins.installed.clear();
    own.plugins.commands.clear();
    assert_eq!(counts(&own, SectionKind::Keybindings, &whole), (0, 0, 0));
}

/// 쓸 수 없는 키뿐이라 지워지는 명령은 버린 값으로 이미 센다.
#[test]
fn a_plugin_command_with_an_unknown_key_is_not_counted_again() {
    let mut own = Device::new(booted()).with_plugin(PLUGIN);
    own.shortcuts = customized().shortcuts;
    own.plugins.commands = ["reload", "close", "open"]
        .map(|command| (command.to_owned(), key("f5")))
        .into();
    let body = "[keybindings.plugin_commands.\"com.example.viewer\".reload]\n\
                mode = \"key\"\nvalue = [\"hyper+x\"]\n";
    let document = document_of("keybindings", body);
    let section = &own.plan(&document, &[SectionKind::Keybindings]).sections[0];
    assert_eq!((section.reset, section.unusable), (2, 1));
}

/// 플러그인이 더는 선언하지 않는 값은 지워지면 바뀌는 값이지만 돌아갈 기본값이 없다.
#[test]
fn a_value_that_is_no_longer_declared_is_a_change_but_not_a_reset() {
    let integer = PluginSettingValue::Integer;
    let mut own = with_plugin_values(&[("count", integer(3))]);
    own.set_command("reload", key("f7"));
    let of = |own: &Device| {
        [
            (SectionKind::PluginSettings, "[plugin_settings]\n"),
            (SectionKind::Keybindings, NO_ACTIONS),
        ]
        .map(|(kind, body)| body_counts(own, kind, body))
    };
    assert_eq!(of(&own), [(0, 0, 1); 2]);
    own.plugins.defaults = PluginValues::from([("count".to_owned(), integer(1))]);
    own.plugins.commands = [("reload".to_owned(), key("f5"))].into();
    assert_eq!(of(&own), [(1, 0, 1); 2]);
}

/// 저장된 값이 없으면 선언의 기본값이다. 섹션이 기본값을 적었어도 바뀌는 것이 없다.
#[test]
fn storing_the_declared_default_is_no_change() {
    let integer = PluginSettingValue::Integer;
    let mut sender = with_plugin_values(&[("count", integer(3))]);
    sender.set_command("reload", key("ctrl+minus"));
    let mut own = with_plugin_values(&[]);
    let kinds = [SectionKind::PluginSettings, SectionKind::Keybindings];
    let document = sender.document(&kinds);
    let of = |own: &Device| {
        let sections = own.plan(&document, &kinds).sections;
        assert!(sections.iter().all(|section| !section.changed.is_empty()));
        let mut counts: Vec<_> = sections.iter().map(|s| (s.reset, s.changes)).collect();
        counts.sort_unstable();
        counts
    };
    own.plugins.defaults = PluginValues::from([("count".to_owned(), integer(3))]);
    own.plugins.commands = [("reload".to_owned(), key("ctrl+-"))].into();
    assert_eq!(of(&own), [(0, 0); 2]);
    own.plugins.defaults = PluginValues::from([("count".to_owned(), integer(4))]);
    own.plugins.commands = [("reload".to_owned(), key("ctrl+="))].into();
    assert_eq!(of(&own), [(0, 1); 2]);
}

/// 실수로 저장한 정수도 선언의 기본값이다. 크기가 `i64`를 넘는 실수는 어느 정수와도 같지 않다.
#[test]
fn numbers_are_compared_by_value() {
    use PluginSettingValue::{Integer, Number, Text};
    for (stored, default, is_same) in [
        (Number(3.0), Integer(3), true),
        (Integer(3), Number(3.0), true),
        (Number(3.5), Integer(3), false),
        (Number(4.0), Integer(3), false),
        (
            Number(9_223_372_036_854_775_808.0),
            Integer(i64::MAX),
            false,
        ),
        (Text("3".into()), Integer(3), false),
    ] {
        let mut own = with_plugin_values(&[("count", stored.clone())]);
        own.plugins.defaults = PluginValues::from([("count".to_owned(), default.clone())]);
        let count = usize::from(!is_same);
        assert_eq!(
            body_counts(&own, SectionKind::PluginSettings, "[plugin_settings]\n"),
            (count, 0, count),
            "{stored:?} {default:?}"
        );
    }
}

/// 명령은 정한 방식과 키를 함께 견준다.
#[test]
fn a_plugin_command_is_compared_by_mode_and_key() {
    let none = ShortcutOverride::None;
    let keys = |keys: &[&str]| ShortcutOverride::Key {
        value: keys.iter().map(|key| (*key).to_owned()).collect(),
    };
    for (stored, default, is_same) in [
        // 앱 동작을 따르는 명령에 같은 키를 직접 정해 두면 앱 동작을 바꿔도 따라가지 않는다.
        (inherit("clipboard.copy"), inherit("clipboard.copy"), true),
        (key("ctrl+c"), inherit("clipboard.copy"), false),
        (inherit("clipboard.paste"), inherit("clipboard.copy"), false),
        (key("ctrl+minus"), key("ctrl+-"), true),
        (key("f6"), key("f5"), false),
        (none.clone(), none.clone(), true),
        (keys(&[]), none.clone(), true),
        (keys(&[""]), none.clone(), true),
        (none.clone(), key("f5"), false),
        // 따를 수 없는 동작이면 이미 기본값으로 동작한다.
        (inherit("tab.new"), key("f5"), true),
        (inherit("tab.new"), none.clone(), true),
    ] {
        let mut own = Device::new(booted()).with_plugin(PLUGIN);
        own.set_command("reload", stored.clone());
        own.plugins.commands = [("reload".to_owned(), default.clone())].into();
        let count = usize::from(!is_same);
        assert_eq!(
            body_counts(&own, SectionKind::Keybindings, NO_ACTIONS),
            (count, 0, count),
            "{stored:?} {default:?}"
        );
    }
}

/// 앱 동작을 따르는 것이 기본값인 명령은 문서에 그 동작의 이름으로 적혀 있어도 기본값과 같다.
#[test]
fn a_followed_action_in_the_document_is_compared_with_the_default() {
    let (copy, paste) = (|| inherit("clipboard.copy"), || inherit("clipboard.paste"));
    // (저장된 것, 문서에 있는 것, reset, 바뀌는 값의 수)
    for (stored, sent, reset, changes) in [
        (None, Some(copy()), 0, 0),
        (None, Some(paste()), 0, 1),
        (Some(paste()), Some(copy()), 0, 1),
        (Some(copy()), None, 0, 0),
        (Some(paste()), None, 1, 1),
    ] {
        let device = |shortcut: &Option<ShortcutOverride>| {
            let mut device = Device::new(booted()).with_plugin(PLUGIN);
            if let Some(shortcut) = shortcut {
                device.set_command("run", shortcut.clone());
            }
            device
        };
        let mut own = device(&stored);
        own.plugins.commands = [("run".to_owned(), copy())].into();
        let document = device(&sent).document(&[SectionKind::Keybindings]);
        assert_eq!(
            counts(&own, SectionKind::Keybindings, &document),
            (reset, 0, changes),
            "{stored:?} {sent:?}"
        );
    }
}
