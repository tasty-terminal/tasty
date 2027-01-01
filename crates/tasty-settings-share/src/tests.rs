use std::collections::{BTreeMap, BTreeSet};

use tasty_account_doc::{
    Document, DropReason, ImportError, Platform, Problem, SaveInfo, SectionKind, Target, Timestamp,
    actions,
};
use tasty_host_plugin::host_actions::{INHERITABLE_HOST_ACTIONS, host_action_for};
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::keybindings::SubEventAction;
use tasty_settings::terminal_input::TerminalInputRule;
use tasty_settings::{
    ActiveTabIndicator, BarWidgetSettings, FontOverride, KeybindingSettings, PluginSettingValue,
    Settings, SwitchAxis, WidgetKind, WidgetLength,
};
use tasty_themes::{LATTE_TOML_TEXT, MOCHA_TOML_TEXT, PartialSurfaceTheme, ThemeEntry, ThemeFile};
use tasty_type_appearance::color::HexColor;

use crate::sections::keybindings::NOT_IN_DOCUMENT;
use crate::*;

mod missing_tests;

const PLUGIN: &str = "com.example.viewer";

fn desktop_sections() -> Vec<SectionKind> {
    let desktop = |kind: &SectionKind| kind.readers().includes(Platform::Linux);
    SectionKind::ALL.iter().copied().filter(desktop).collect()
}

fn info(platform: Platform) -> SaveInfo {
    SaveInfo {
        platform,
        app_version: "0.1.0".to_owned(),
        time: Timestamp::from_unix_seconds(1_800_000_000).expect("a time"),
        device_name: None,
        slot_name: None,
    }
}

/// 앱과 같은 순서로 만든 기본 설정: 테마 파일의 색을 합친 뒤다.
fn booted() -> Settings {
    booted_with("mocha", MOCHA_TOML_TEXT)
}

/// 이 컴퓨터의 테마 폴더를 읽지 않도록 전역 테마 목록 대신 내장 테마의 텍스트를 합친다.
fn booted_with(id: &str, toml: &str) -> Settings {
    let mut settings = Settings::default();
    let appearance = &mut settings.appearance;
    let (colors, is_light) = ThemeFile::parse(toml).expect("a theme file").to_partial();
    appearance.theme = id.to_owned();
    appearance.theme_base.apply_partial(&colors);
    appearance.theme_is_light = is_light.expect("a built-in theme says it");
    appearance.theme_file_surfaces = Some(colors.surface_themes);
    settings
}

#[derive(Default)]
struct Plugins {
    installed: BTreeSet<String>,
    conformed: PluginValues,
    /// 관계 규칙에 어긋난 항목.
    broken: Vec<String>,
    /// 그 항목을 돌릴 값.
    reset: PluginValues,
    /// 선언한 설정과 그 기본값.
    defaults: PluginValues,
    /// 선언한 명령과 그 기본 단축키.
    commands: BTreeMap<String, ShortcutOverride>,
}

impl InstalledPlugins for Plugins {
    fn is_installed(&self, plugin_id: &str) -> bool {
        self.installed.contains(plugin_id)
    }
    fn conform(&self, _: &str, values: &PluginValues) -> PluginValues {
        let mut out = self.conformed.clone();
        out.retain(|key, value| values.get(key).is_some_and(|v| v != value));
        out
    }
    fn broken_relations(&self, _: &str, _: &PluginValues) -> Vec<String> {
        self.broken.clone()
    }
    fn reset_broken_relations(&self, _: &str, _: &PluginValues) -> PluginValues {
        self.reset.clone()
    }
    fn setting_default(&self, _: &str, key: &str) -> Option<PluginSettingValue> {
        self.defaults.get(key).cloned()
    }
    fn command_default(&self, _: &str, command: &str) -> Option<ShortcutOverride> {
        self.commands.get(command).cloned()
    }
}

/// 만든 섹션을 새 문서에 쓴 결과.
#[derive(Debug)]
struct Exported {
    /// 만든 섹션이 없으면 `None`이다.
    document: Option<Document>,
    sections: Vec<SectionKind>,
    repaired: Vec<String>,
    skipped: Vec<SkippedSection>,
}

/// 한 기기의 상태.
struct Device {
    platform: Platform,
    settings: Settings,
    shortcuts: PluginShortcuts,
    themes: Vec<ThemeEntry>,
    plugins: Plugins,
    policy: Policy,
}

impl Device {
    fn new(settings: Settings) -> Self {
        Self {
            platform: current_platform(),
            settings,
            shortcuts: PluginShortcuts::new(),
            themes: Vec::new(),
            plugins: Plugins::default(),
            policy: Policy::APP,
        }
    }

    fn with_plugin(mut self, id: &str) -> Self {
        self.plugins.installed.insert(id.to_owned());
        self
    }

    fn source(&self) -> Source<'_> {
        Source {
            platform: self.platform,
            settings: &self.settings,
            shortcuts: &self.shortcuts,
            themes: &self.themes,
        }
    }

    fn export(&self, chosen: &[SectionKind]) -> Exported {
        let made = make_sections(&self.source(), chosen);
        let write = || Document::create(&info(self.platform), &made.sections).expect("write");
        Exported {
            document: (!made.sections.is_empty()).then(write),
            sections: made.sections.iter().map(|section| section.kind()).collect(),
            repaired: made.repaired,
            skipped: made.skipped,
        }
    }

    fn document(&self, chosen: &[SectionKind]) -> Document {
        let out = self.export(chosen);
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        out.document.expect("a document")
    }

    fn plan(&self, document: &Document, chosen: &[SectionKind]) -> ImportPlan {
        self.try_plan(document, chosen).expect("a plan")
    }

    fn try_plan(
        &self,
        document: &Document,
        chosen: &[SectionKind],
    ) -> Result<ImportPlan, PlanError> {
        let files = self.themes.iter().map(|theme| theme.id.clone()).collect();
        import(&ImportRequest {
            document,
            chosen,
            source: self.source(),
            theme_files: &files,
            plugins: &self.plugins,
            policy: self.policy,
        })
    }

    /// 계획을 저장하고 다시 읽은 기기.
    fn applied(mut self, plan: ImportPlan) -> Self {
        assert_eq!(plan.settings.validate_runtime(), Ok(()));
        assert!(!plan.settings.clone().normalize().changed);
        self.settings = plan.settings;
        self.shortcuts = plan.shortcuts;
        if let Some(theme) = plan.new_theme {
            self.themes.push(entry(&theme.id, &theme.toml));
        }
        self
    }
}

fn entry(id: &str, toml: &str) -> ThemeEntry {
    let file = ThemeFile::parse(toml).expect("a theme file");
    ThemeEntry {
        id: id.to_owned(),
        label: file.label.clone().unwrap_or_else(|| id.to_owned()),
        file,
    }
}

fn parse(text: &str) -> Document {
    Document::parse(text.as_bytes()).expect("a document")
}

/// 섹션 하나만 든 문서.
fn document_of(section: &str, body: &str) -> Document {
    parse(&format!(
        "[tasty_export]\nformat = \"tasty-settings\"\nversion = 1\n\
         created_at = \"2026-12-23T00:00:00Z\"\napp_version = \"0.1.0\"\nplatform = \"linux\"\n\n\
         [tasty_export.sections.{section}]\nplatform = \"linux\"\napp_version = \"0.1.0\"\n\
         saved_at = \"2026-12-23T00:00:00Z\"\nschema = 1\n\n{body}"
    ))
}

/// 모든 섹션의 값을 기본값과 다르게 바꾼 기기.
fn customized() -> Device {
    let mut s = booted();
    s.general.language = "ko".into();
    s.general.scrollback_lines = 777;
    s.general.close_behavior = "quit".into();
    s.general.wheel_line_scroll = 33.3;
    s.general.link_click_modifier = "alt".into();
    s.general.explorer_props_time_format = "a format of a later version".into();
    s.general.mouse_capture_blacklist = vec!["vim".into(), "*top".into()];
    s.general.mac_alt_key = "option".into();
    s.terminal_input.rules = vec![TerminalInputRule {
        app: "claude".into(),
        shift_enter_newline: true,
    }];
    s.appearance.background_opacity = 0.7;
    s.appearance.ui_scale = "large".into();
    s.appearance.active_tab_indicator = ActiveTabIndicator::Dot;
    s.appearance.terminal_font.font_size = Some(15.5);
    s.appearance.plugin_font_overrides.insert(
        "markdown".into(),
        FontOverride {
            font_family: Some("Serif".into()),
            font_scale_mode: Some("fixed".into()),
            ..FontOverride::default()
        },
    );
    s.appearance.theme_overrides.blue = HexColor::from_hex("#12345678");
    s.notification.coalesce_ms = 5;
    s.accessibility.reduced_motion = true;
    s.overlay.toast_duration_ms = 4500;
    s.modifier_hint.enabled = false;
    s.remote_attach.heartbeat_timeout_secs = 60;
    s.bars.top.on = true;
    s.bars.top.widgets = vec![BarWidgetSettings::toolbar(4, WidgetLength::Px(200))];
    s.bars
        .toolbars
        .insert("4".into(), vec!["unknown-item".into()]);
    s.bars.next_toolbar = 9;
    s.bars.corners.top_left = "top".into();
    s.task_pipeline.report_append_bytes = 2048;
    s.anomaly_detection.slow_loop_notify = true;
    s.child_graph.show_full_tree = true;
    s.performance.targeted_pty_polling = false;
    s.keybindings.set_field("new_tab", "ctrl+alt+t");
    s.keybindings.clear_field("find");
    s.keybindings.tab_switch_modifier = "individual".into();
    SwitchAxis::Tab.set_slot(&mut s.keybindings, 0, "ctrl+f1");
    SwitchAxis::Tab.set_slot(&mut s.keybindings, 1, "");
    s.keybindings.sub_events[2].combo = vec!["ctrl+f9".into()];
    s.keybindings.sub_events[2].action = SubEventAction::NextTab;
    s.set_plugin_setting(PLUGIN, "count", PluginSettingValue::Integer(3));
    s.set_plugin_setting(PLUGIN, "ratio", PluginSettingValue::Number(3.0));
    s.set_plugin_setting(PLUGIN, "name", PluginSettingValue::Text("x".into()));
    let mut device = Device::new(s);
    device.shortcuts = BTreeMap::from([(
        PLUGIN.to_owned(),
        BTreeMap::from([
            (
                "reload".to_owned(),
                ShortcutOverride::Key {
                    value: vec!["ctrl+r".into()],
                },
            ),
            (
                "close".to_owned(),
                ShortcutOverride::Inherit {
                    source: "clipboard.copy".into(),
                },
            ),
            ("open".to_owned(), ShortcutOverride::None),
        ]),
    )]);
    device
}

#[test]
fn every_section_survives_a_round_trip() {
    let all = desktop_sections();
    let sender = customized();
    let out = sender.export(&all);
    assert_eq!((out.repaired.len(), out.skipped.len()), (0, 0), "{out:?}");
    let first = out.document.expect("a document");
    let receiver = Device::new(booted()).with_plugin(PLUGIN);
    let plan = receiver.plan(&first, &all);
    assert_eq!(plan.sections.len(), 17);
    for section in &plan.sections {
        assert!(!section.changed.is_empty(), "{:?}", section.kind);
        assert!(section.defaulted.is_empty(), "{section:?}");
    }
    let receiver = receiver.applied(plan);
    assert_eq!(receiver.document(&all).as_str(), first.as_str());
    // 같은 문서를 다시 가져오면 바뀌는 것이 없다.
    let again = receiver.plan(&first, &all);
    assert!(again.sections.iter().all(|s| s.changed.is_empty()));
    assert_eq!(again.new_theme, None);
}

/// 플러그인 명령이 따를 수 있는 동작은 모두 문서에서 같은 단축키의 이름으로 적히고, 가져오면 앱의 이름으로 돌아온다.
#[test]
fn every_action_a_plugin_command_can_follow_survives_a_round_trip() {
    let kinds = [SectionKind::Keybindings];
    let keys = &booted().keybindings;
    for source in INHERITABLE_HOST_ACTIONS {
        let mut sender = Device::new(booted()).with_plugin(PLUGIN);
        let shortcut = ShortcutOverride::Inherit {
            source: (*source).to_owned(),
        };
        let commands = BTreeMap::from([("run".to_owned(), shortcut)]);
        sender.shortcuts.insert(PLUGIN.to_owned(), commands);
        let document = sender.document(&kinds);

        let table: toml::Table = document.as_str().parse().expect("toml");
        let written = &table["keybindings"]["plugin_commands"][PLUGIN]["run"];
        let name = written["source"].as_str().expect("a name");
        assert_eq!(
            keys.get_bindings(name),
            host_action_for(keys, source).map(Vec::as_slice),
            "{source} {name}"
        );

        let receiver = Device::new(booted()).with_plugin(PLUGIN);
        let plan = receiver.plan(&document, &kinds);
        assert_eq!(plan.dropped, [], "{source}");
        assert_eq!(plan.shortcuts, sender.shortcuts, "{source}");
    }
}

#[test]
fn sections_that_are_not_chosen_and_values_that_are_not_shared_stay() {
    let all = desktop_sections();
    let document = customized().document(&all);
    let mut own = booted();
    own.general.shell = "/own/shell".into();
    own.general.startup_command = "own".into();
    own.general.allow_clipboard_read = true;
    own.general.explorer_view_mode = "grid".into();
    own.remote_attach.yield_first = true;
    own.remote_attach.allow_local_layout = true;
    own.terminal_input.initialized_defaults = BTreeSet::from(["p/app".to_owned()]);
    own.appearance.default_font.custom_font_path = "/own/font".into();
    own.appearance.plugin_font_overrides.insert(
        "explorer".into(),
        FontOverride {
            custom_font_path: Some("/own/explorer".into()),
            font_size: Some(9.0),
            ..FontOverride::default()
        },
    );
    own.performance.scrollback_disk_swap = true;
    own.performance.output_redraw_fps = 30;
    own.memory.entry_max_mb = 42;
    own.keybindings
        .set_script_binding("script", "ctrl+alt+t".into());
    let receiver = Device::new(own.clone());

    let one = receiver.plan(&document, &[SectionKind::Overlay]);
    assert_eq!(one.sections[0].changed, ["overlay.toast_duration_ms"]);
    let mut expected = own.clone();
    expected.overlay.toast_duration_ms = 4500;
    let stored = |s: &Settings| toml::to_string(s).expect("toml");
    assert_eq!(stored(&one.settings), stored(&expected));

    let s = receiver.plan(&document, &all).settings;
    assert_eq!(s.general.shell, "/own/shell");
    assert_eq!(s.general.startup_command, "own");
    assert!(s.general.allow_clipboard_read);
    assert_eq!(s.general.explorer_view_mode, "grid");
    assert!(s.remote_attach.yield_first && s.remote_attach.allow_local_layout);
    assert_eq!(s.terminal_input.initialized_defaults.len(), 1);
    assert_eq!(s.appearance.default_font.custom_font_path, "/own/font");
    let explorer = &s.appearance.plugin_font_overrides["explorer"];
    assert_eq!(explorer.custom_font_path.as_deref(), Some("/own/explorer"));
    assert_eq!(explorer.font_size, None);
    assert!(s.performance.scrollback_disk_swap && !s.performance.targeted_pty_polling);
    assert_eq!(s.performance.output_redraw_fps, 30);
    assert_eq!(s.memory.entry_max_mb, 42);
    assert_eq!(
        s.keybindings.script_binding_combo("script"),
        Some("ctrl+alt+t")
    );
}

/// 윈도우 전환 키는 문서에 자리가 없다. 내보내지 않고, 가져와도 이 기기의 값이 남으며 바뀐 값으로 세지 않는다.
#[test]
fn window_switch_keys_stay_on_this_device() {
    let kinds = [SectionKind::Keybindings];
    let change = |keys: &mut KeybindingSettings, modifier: &str, key: &str| {
        keys.window_switch_modifier = modifier.into();
        keys.set_window_slot_key(6, key);
        keys.set_window_next_key("");
        keys.set_window_prev_key(key);
    };
    let mut sender = customized();
    let plain = sender.document(&kinds);
    change(&mut sender.settings.keybindings, "ctrl+extra", "x");
    let document = sender.document(&kinds);
    assert_eq!(document.as_str(), plain.as_str());
    assert!(!document.as_str().contains("window_switch"));

    let mut own = booted();
    change(&mut own.keybindings, "alt+extra", "y");
    let receiver = Device::new(own.clone()).with_plugin(PLUGIN);
    for document in [document, document_of("keybindings", "[keybindings]\n")] {
        let plan = receiver.plan(&document, &kinds);
        let keys = &plan.settings.keybindings;
        assert_eq!(keys.window_switch_modifier, "alt+extra");
        assert_eq!(
            keys.window_switch_slot_keys,
            own.keybindings.window_switch_slot_keys
        );
        assert_eq!((keys.window_next_key(), keys.window_prev_key()), ("", "y"));
        let changed = &plan.sections[0].changed;
        assert!(
            !changed.iter().any(|path| path.contains("window_switch")),
            "{changed:?}"
        );
    }
}

/// 새 문서의 바이트. 섹션의 순서와 문서에 적는 정보까지 본다.
#[test]
fn a_new_document_has_these_bytes() {
    let mut settings = Settings::default();
    settings.general.language = "ko".to_owned();
    let mut device = Device::new(settings);
    device.platform = Platform::Linux;
    let document = device.document(&[SectionKind::Overlay, SectionKind::Language]);
    assert_eq!(
        document.as_str(),
        r#"[tasty_export]
format = "tasty-settings"
version = 1
created_at = "2027-01-15T08:00:00Z"

[tasty_export.sections.overlay]
platform = "linux"
app_version = "0.1.0"
saved_at = "2027-01-15T08:00:00Z"
schema = 1

[tasty_export.sections.language]
platform = "linux"
app_version = "0.1.0"
saved_at = "2027-01-15T08:00:00Z"
schema = 1

[overlay]
toast_duration_ms = 2000

[language]
code = "ko"
"#
    );
}

#[test]
fn values_out_of_range_are_exported_by_the_rules_of_the_document() {
    let mut s = booted();
    s.general.screenshot_history = 5000;
    s.general.wheel_line_scroll = f32::NAN;
    s.general.close_behavior = "explode".into();
    s.appearance.background_opacity = 7.0;
    s.appearance.terminal_font.font_size = Some(-1.0);
    s.appearance.terminal_font.font_scale_mode = Some("huge".into());
    s.remote_attach.heartbeat_timeout_secs = 1;
    s.remote_attach.reconnect_timeout_secs = 7;
    s.anomaly_detection.call_burst_threshold = u64::MAX;
    let sender = Device::new(s);
    let out = sender.export(&desktop_sections());
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
    for path in [
        "general.screenshot_history",
        "general.wheel_line_scroll",
        "general.close_behavior",
        "appearance.background_opacity",
        "appearance.terminal_font.font_size",
        "appearance.terminal_font.font_scale_mode",
        "remote_attach.heartbeat_timeout_secs",
        "remote_attach.reconnect_timeout_secs",
        "anomaly_detection.call_burst_threshold",
    ] {
        assert!(out.repaired.iter().any(|p| p == path), "{path}: {out:?}");
    }
    let document = out.document.expect("a document");
    let s = Device::new(booted())
        .plan(&document, &desktop_sections())
        .settings;
    assert_eq!(s.general.screenshot_history, 100);
    assert_eq!(s.general.wheel_line_scroll, 50.0);
    assert_eq!(s.general.close_behavior, "ask");
    assert_eq!(s.appearance.background_opacity, 1.0);
    assert_eq!(s.appearance.terminal_font.font_size, None);
    assert_eq!(s.remote_attach.reconnect_timeout_secs, 300);
    // 보내는 쪽의 설정은 그대로다.
    assert_eq!(sender.settings.general.screenshot_history, 5000);
}

#[test]
fn values_of_macos_are_read_on_macos_only() {
    let body = "[general]\nlink_click_modifier = \"super\"\noption_as_meta = true\n";
    let document = document_of("general", body);
    let mut device = Device::new(booted());
    device.platform = Platform::Macos;
    let plan = device.plan(&document, &[SectionKind::General]);
    assert!(plan.dropped.is_empty());
    assert_eq!(plan.settings.general.link_click_modifier, "super");
    #[cfg(target_os = "macos")]
    assert!(plan.settings.general.option_as_meta);

    for platform in [Platform::Linux, Platform::Windows] {
        device.platform = platform;
        let plan = device.plan(&document, &[SectionKind::General]);
        let paths: Vec<_> = plan.dropped.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(
            paths,
            ["general.option_as_meta", "general.link_click_modifier"]
        );
        assert_eq!(plan.settings.general.link_click_modifier, "ctrl");
    }
    // macOS 밖에서 이 값이 설정에 남아 있으면 앱이 실제로 쓰는 ctrl 로 내보낸다.
    device.platform = Platform::Linux;
    device.settings.general.link_click_modifier = "super".into();
    let out = device.export(&[SectionKind::General]);
    assert_eq!(out.repaired, ["general.link_click_modifier"]);
}

#[test]
fn bars_are_exported_as_the_app_places_them() {
    let mut s = booted();
    // 두 번째 로고와 상단바의 워크스페이스는 놓이지 않고, 번호 없는 도구 모음은 새 번호를 받는다.
    s.bars.top.widgets = vec![
        BarWidgetSettings::new(WidgetKind::Logo, WidgetLength::Px(10)),
        BarWidgetSettings::new(WidgetKind::Workspaces, WidgetLength::Px(10)),
        BarWidgetSettings::new(WidgetKind::Toolbar, WidgetLength::Px(99_999)),
    ];
    s.bars.toolbars.insert("7".into(), vec!["tools".into()]);
    s.bars.left.width = "gigantic".into();
    let placed = s.bars.resolve();
    let out = Device::new(s).export(&[SectionKind::Bars]);
    assert_eq!(out.repaired, ["bars"]);
    let document = out.document.expect("a document");
    let plan = Device::new(booted()).plan(&document, &[SectionKind::Bars]);
    assert_eq!(plan.settings.bars.resolve(), placed);
    assert_eq!(plan.settings.bars.left.width, "medium");
    assert_eq!(plan.settings.bars.top.widgets.len(), 1);
    assert_eq!(plan.settings.bars.toolbars.len(), 1);
}

#[test]
fn a_toolbar_that_no_bar_holds_is_dropped_and_reported() {
    let body = "[bars]\nnext_toolbar = 9\n[bars.toolbars]\n1 = [\"tools\"]\n8 = [\"plugins\"]\n";
    let plan = Device::new(booted()).plan(&document_of("bars", body), &[SectionKind::Bars]);
    assert_eq!(plan.dropped.len(), 1);
    assert_eq!(plan.dropped[0].path, "bars.toolbars.8");
    assert_eq!(plan.dropped[0].cause, DropCause::NotPlaced);
    assert_eq!(plan.sections[0].unusable, 1);
    assert!(plan.sections[0].not_installed.is_empty());
    assert!(!plan.settings.clone().normalize().changed);
}

#[test]
fn one_unreadable_section_fails_the_whole_import() {
    let document = document_of("overlay", "[overlay]\ntoast_duration_ms = -1\n");
    let device = Device::new(booted());
    let refused = device.try_plan(&document, &[SectionKind::Overlay]);
    assert!(matches!(
        refused,
        Err(PlanError::Document(doc::ImportError::Unreadable(_)))
    ));
    let absent = device.try_plan(&document, &[SectionKind::General]);
    assert!(matches!(
        absent,
        Err(PlanError::Document(doc::ImportError::NotInDocument(_)))
    ));
}

#[test]
fn a_language_that_follows_the_device_leaves_the_one_here() {
    for (body, language, changed) in [
        ("[language]\n", "ko", 0),
        ("[language]\ncode = \"en\"\n", "en", 1),
    ] {
        let document = document_of("language", body);
        let plan = customized().plan(&document, &[SectionKind::Language]);
        assert_eq!(plan.settings.general.language, language);
        let section = &plan.sections[0];
        assert_eq!((section.changed.len(), section.changes), (changed, changed));
        assert_eq!(section.reset, 0);
    }
}

// 단축키

#[test]
fn the_desktop_actions_are_those_of_the_registry() {
    let mut app: BTreeSet<&str> = KeybindingSettings::binding_fields().map(|f| f.0).collect();
    let registry: BTreeSet<&str> = actions::ACTIONS
        .iter()
        .filter(|a| a.takes_keys(Platform::Linux))
        .map(|a| a.name)
        .collect();
    assert_eq!(app.len(), 109);
    for id in NOT_IN_DOCUMENT {
        assert!(app.remove(id), "{id} is an action of the app");
    }
    assert_eq!(app, registry);
}

/// 문서에 없는 동작은 내보내기를 막지 않고, 가져와도 이 기기의 키가 남는다.
#[test]
fn an_action_the_registry_lacks_stays_on_this_device() {
    let mut device = Device::new(booted());
    let keys = &mut device.settings.keybindings;
    keys.set_field("open_accounts", "ctrl+alt+u");
    let document = device.document(&[SectionKind::Keybindings]);
    assert!(!document.as_str().contains("open_accounts"));
    let plan = device.plan(&document, &[SectionKind::Keybindings]);
    let after = plan.settings.keybindings.get_bindings("open_accounts");
    assert_eq!(after.expect("an action"), ["ctrl+alt+u"]);
}

#[test]
fn an_action_the_document_lacks_gets_the_keys_that_are_free() {
    // alt+n 은 new_workspace 의 기본 키이고, up 은 탐색기 목록 범위의 기본 키다.
    let body =
        "[keybindings.actions]\nnew_tab = [\"alt+n\"]\nrefresh = [\"f5\"]\nfind = [\"up\"]\n";
    let document = document_of("keybindings", body);
    let mut device = Device::new(booted());
    device.settings.keybindings.set_field("quit", "ctrl+q");
    let keys = device
        .plan(&document, &[SectionKind::Keybindings])
        .settings
        .keybindings;
    let bindings = |id| keys.get_bindings(id).expect("an action");
    assert_eq!(bindings("new_tab"), ["alt+n"]);
    assert!(bindings("new_workspace").is_empty());
    assert_eq!(bindings("quit"), KeybindingSettings::default().quit);
    // 함께 써도 되는 쌍과 범위가 다른 동작은 기본 키를 지킨다.
    assert_eq!(bindings("explorer_refresh"), ["f5"]);
    assert_eq!(bindings("explorer_cursor_up"), ["up"]);
}

#[test]
fn a_key_name_the_document_does_not_have_keeps_the_section_out() {
    for (set, path) in [
        ("plus", "keybindings.actions.zoom_in[0]"),
        ("esc", "keybindings.actions.zoom_in[0]"),
    ] {
        let mut device = Device::new(booted());
        device.settings.keybindings.set_field("zoom_in", set);
        let out = device.export(&[SectionKind::Keybindings, SectionKind::Overlay]);
        assert_eq!(out.sections, [SectionKind::Overlay]);
        assert_eq!(out.skipped.len(), 1);
        assert_eq!(out.skipped[0].kind, SectionKind::Keybindings);
        assert_eq!(out.skipped[0].error.path, path);
        assert_eq!(out.skipped[0].error.problem, Problem::NotAllowed);
    }
}

#[test]
fn nothing_is_written_when_no_section_can_be() {
    let mut device = Device::new(booted());
    device.settings.keybindings.set_field("zoom_in", "plus");
    let out = device.export(&[SectionKind::Keybindings]);
    assert!(out.document.is_none());
    assert_eq!(out.skipped.len(), 1);
}

// 플러그인

#[test]
fn values_of_a_plugin_that_is_not_installed_are_dropped_and_counted() {
    let chosen = [SectionKind::Keybindings, SectionKind::PluginSettings];
    let document = customized().document(&chosen);
    let mut device = Device::new(booted());
    let plan = device.plan(&document, &chosen);
    assert!(plan.settings.plugin_settings.is_empty() && plan.shortcuts.is_empty());
    let counted = [NotInstalledPlugin {
        id: PLUGIN.to_owned(),
        values: 6,
    }];
    assert_eq!(plan.not_installed, counted);
    for section in &plan.sections {
        assert_eq!(section.not_installed[0].values, 3, "{:?}", section.kind);
        assert_eq!(section.unusable, 0, "{:?}", section.kind);
    }
    let paths: Vec<&str> = plan.dropped.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "keybindings.plugin_commands.\"com.example.viewer\"",
            "plugin_settings.\"com.example.viewer\""
        ]
    );
    let missing = |d: &DroppedValue| d.cause == DropCause::PluginNotInstalled;
    assert!(plan.dropped.iter().all(missing));

    device.policy.missing_plugin = MissingPlugin::Keep;
    let kept = device.plan(&document, &chosen);
    assert_eq!(kept.settings.plugin_settings[PLUGIN].len(), 3);
    assert_eq!(kept.shortcuts[PLUGIN].len(), 3);
    assert_eq!(kept.not_installed, counted);
    assert!(kept.dropped.is_empty());

    let installed = Device::new(booted()).with_plugin(PLUGIN);
    let plan = installed.plan(&document, &chosen);
    assert_eq!(plan.settings.plugin_settings[PLUGIN].len(), 3);
    assert!(plan.not_installed.is_empty() && plan.dropped.is_empty());
}

/// 섹션은 통째로 바뀌지만, 설치되지 않은 플러그인의 저장된 값은 문서에 그 플러그인이 있든 없든 남는다.
#[test]
fn stored_values_of_a_plugin_that_is_not_installed_stay() {
    let chosen = [SectionKind::Keybindings, SectionKind::PluginSettings];
    let document = customized().document(&chosen);
    let (here, gone) = ("com.example.here", "com.example.gone");
    let mut device = Device::new(booted()).with_plugin(here);
    for id in [here, gone, PLUGIN] {
        let own = PluginSettingValue::Integer(42);
        device.settings.set_plugin_setting(id, "own", own);
        let commands = BTreeMap::from([("own".to_owned(), ShortcutOverride::None)]);
        device.shortcuts.insert(id.to_owned(), commands);
    }
    let plan = device.plan(&document, &chosen);
    for id in [gone, PLUGIN] {
        let before = &device.settings.plugin_settings[id];
        assert_eq!(&plan.settings.plugin_settings[id], before);
        assert_eq!(plan.shortcuts[id], device.shortcuts[id]);
    }
    // 설치된 플러그인의 값은 문서에 없으면 지워지고 바뀐 값으로 알린다.
    assert!(!plan.settings.plugin_settings.contains_key(here));
    assert!(!plan.shortcuts.contains_key(here));
    let changed = |index: usize| -> Vec<&String> {
        let about = |path: &&String| path.contains("com.example");
        plan.sections[index].changed.iter().filter(about).collect()
    };
    assert_eq!(
        changed(0),
        ["plugin_shortcuts.\"com.example.here\".own.mode"]
    );
    assert_eq!(changed(1), ["plugin_settings.\"com.example.here\".own"]);
}

#[test]
fn values_that_do_not_fit_an_installed_plugin_follow_the_policy() {
    let chosen = [SectionKind::PluginSettings];
    let document = customized().document(&chosen);
    let mut device = Device::new(booted()).with_plugin(PLUGIN);
    let fitted = PluginSettingValue::Integer(1);
    device.plugins.conformed = BTreeMap::from([("count".to_owned(), fitted.clone())]);
    let value = |plan: &ImportPlan, key: &str| plan.settings.plugin_settings[PLUGIN][key].clone();
    let plan = device.plan(&document, &chosen);
    assert_eq!(value(&plan, "count"), fitted);
    assert_eq!(plan.adjusted[0].keys, ["count"]);

    // 관계 규칙에 어긋난 항목도 돌리고, 나머지 값은 문서의 값이다.
    let default = PluginSettingValue::Text("default".into());
    device.plugins.reset = BTreeMap::from([("name".to_owned(), default.clone())]);
    device.plugins.broken = vec!["name".to_owned()];
    let plan = device.plan(&document, &chosen);
    assert_eq!(value(&plan, "name"), default);
    assert_eq!(value(&plan, "ratio"), PluginSettingValue::Number(3.0));
    assert_eq!(plan.adjusted[0].keys, ["count", "name"]);

    // 값 하나는 어느 정책에서나 맞춘다. 관계 규칙에 어긋난 섹션만 정책에 따라 다르다.
    device.policy.plugin_rules = PluginRules::RefuseSection;
    let error = device.try_plan(&document, &chosen).expect_err("refused");
    let PlanError::Document(ImportError::Unreadable(error)) = error else {
        panic!("{error}");
    };
    assert_eq!(error.path, "plugin_settings.\"com.example.viewer\".name");
    device.plugins.broken.clear();
    let plan = device.plan(&document, &chosen);
    assert_eq!(value(&plan, "count"), fitted);
    assert_eq!(plan.adjusted[0].keys, ["count"]);
    // 설치되지 않은 플러그인에는 규칙이 없다.
    device.plugins.broken = vec!["name".to_owned()];
    device.plugins.installed.clear();
    device.plan(&document, &chosen);
}

/// 점이 든 이름의 자리가 달라졌으면 이어 붙인 글자가 같아도 바뀐 값이다.
#[test]
fn a_value_that_moves_to_another_plugin_is_reported_as_a_change() {
    let chosen = [SectionKind::PluginSettings];
    let with = |plugin: &str, key: &str| {
        let mut device = Device::new(booted());
        let value = PluginSettingValue::Integer(1);
        device.settings.set_plugin_setting(plugin, key, value);
        device
            .with_plugin("com.example.a")
            .with_plugin("com.example.a.b")
    };
    let document = with("com.example.a.b", "c").document(&chosen);
    let plan = with("com.example.a", "b.c").plan(&document, &chosen);
    assert_eq!(
        plan.sections[0].changed,
        [
            "plugin_settings.\"com.example.a\".\"b.c\"",
            "plugin_settings.\"com.example.a.b\".c"
        ]
    );
}

#[test]
fn ambiguous_terminal_rules_are_not_exported() {
    let chosen = [SectionKind::TerminalInput, SectionKind::Language];
    let rule = |app: &str, newline| TerminalInputRule {
        app: app.to_owned(),
        shift_enter_newline: newline,
    };
    for (rules, path, problem) in [
        (
            vec![rule("Foo.exe", true), rule("foo", false)],
            "terminal_input.rules[1].app",
            Problem::Duplicate,
        ),
        (
            vec![rule("foo.exe.exe", true)],
            "terminal_input.rules[0].app",
            Problem::WouldBeDropped(DropReason::UnstableName),
        ),
    ] {
        let mut device = Device::new(booted());
        device.settings.terminal_input.rules = rules;
        let out = device.export(&chosen);
        assert_eq!(out.sections, [SectionKind::Language]);
        let skipped = &out.skipped[0];
        assert_eq!(skipped.kind, SectionKind::TerminalInput);
        assert_eq!(
            (skipped.error.path.as_str(), &skipped.error.problem),
            (path, &problem)
        );
    }
}

// 테마

#[test]
fn a_changed_theme_becomes_a_new_file_that_shows_the_same_colors() {
    let chosen = [SectionKind::Theme];
    let mut sender = Device::new(booted());
    sender.settings.appearance.theme_overrides.blue = HexColor::from_hex("#123456");
    sender
        .settings
        .appearance
        .theme_overrides
        .surface_themes
        .insert(
            "viewer".into(),
            PartialSurfaceTheme {
                focused_bg: HexColor::from_hex("#010203"),
                ..PartialSurfaceTheme::default()
            },
        );
    let document = sender.document(&chosen);
    let mut receiver = Device::new(booted());
    receiver.settings.appearance.theme_overrides.red = HexColor::from_hex("#ffffff");
    let plan = receiver.plan(&document, &chosen);
    let theme = plan.new_theme.clone().expect("a new theme");
    assert_eq!(theme.id, plan.settings.appearance.theme);
    let selected = plan.theme.clone().expect("the selected theme");
    assert_eq!(selected.id, theme.id);
    assert!(selected.clears_edited_colors);
    assert!(plan.settings.appearance.theme_overrides.is_empty());
    assert_eq!(
        plan.sections[0].changed,
        [
            "theme.id",
            "theme.colors.blue",
            "theme.colors.red",
            "theme.surfaces.viewer"
        ]
    );
    let file = ThemeFile::parse(&theme.toml).expect("the file reads back");
    assert_eq!(file.to_toml().expect("toml"), theme.toml);

    let receiver = receiver.applied(plan);
    assert_eq!(receiver.document(&chosen).as_str(), document.as_str());
    // 기동 때처럼 파일의 색을 다시 합쳐도 같다.
    let mut again = receiver.settings.appearance.clone();
    again.theme_base.apply_partial(&file.to_partial().0);
    assert_eq!(again.theme_base, receiver.settings.appearance.theme_base);
}

#[test]
fn a_theme_with_the_same_content_is_chosen_whatever_its_label() {
    let chosen = [SectionKind::Theme];
    let sender = Device::new(booted());
    let document = sender.document(&chosen);
    let renamed = MOCHA_TOML_TEXT.replace("label = ", "label = \"Other\" # ");
    let mut receiver = Device::new(booted_with("latte", LATTE_TOML_TEXT));
    receiver.themes = vec![entry("mocha", LATTE_TOML_TEXT), entry("other", &renamed)];
    let plan = receiver.plan(&document, &chosen);
    assert_eq!(plan.new_theme, None);
    assert_eq!(plan.settings.appearance.theme, "other");
    // 고르는 테마의 이름은 문서의 이름이 아니라 이 기기의 이름이다.
    let selected = plan.theme.expect("the selected theme");
    assert_eq!(
        (selected.id.as_str(), selected.label.as_str()),
        ("other", "Other")
    );
    assert!(!selected.clears_edited_colors);
    // 목록에 없으면 내장 테마를 고른다.
    receiver.themes.clear();
    let plan = receiver.plan(&document, &chosen);
    assert_eq!(plan.new_theme, None);
    assert_eq!(plan.settings.appearance.theme, "mocha");
}

/// 화면 없이 실행한 앱은 테마 파일을 설정에 합치지 않는다. 그래도 같은 문서가 나오고 새 테마를 만들지 않는다.
#[test]
fn settings_without_the_theme_file_are_exported_as_the_app_shows_them() {
    let chosen = [SectionKind::Theme];
    let never_shown = Device::new(Settings::default());
    assert_eq!(never_shown.settings.appearance.theme_file_surfaces, None);
    let document = never_shown.document(&chosen);
    assert_eq!(
        document.as_str(),
        Device::new(booted()).document(&chosen).as_str()
    );
    for receiver in [never_shown, Device::new(booted())] {
        let plan = receiver.plan(&document, &chosen);
        assert_eq!(plan.new_theme, None);
        assert_eq!(plan.sections[0].changed, Vec::<String>::new());
    }
}

#[test]
fn a_theme_file_with_some_colors_only_is_not_compared() {
    let chosen = [SectionKind::Theme];
    let document = customized().document(&chosen);
    let theme = Device::new(booted())
        .plan(&document, &chosen)
        .new_theme
        .expect("a new theme");
    let partial: String = theme
        .toml
        .lines()
        .filter(|line| !line.starts_with("crust = "))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(partial.len() < theme.toml.len());
    let mut receiver = Device::new(booted());
    receiver.themes = vec![entry(&theme.id, &partial)];
    let plan = receiver.plan(&document, &chosen);
    let new = plan.new_theme.expect("a new theme");
    // 있던 파일을 덮지 않고 다음 번호를 쓴다.
    assert_ne!(new.id, theme.id);
    assert_eq!(
        (theme.id.as_str(), new.id.as_str()),
        ("catppuccin-mocha-2", "catppuccin-mocha-3")
    );
    receiver.themes = vec![entry("mine", &theme.toml)];
    assert_eq!(receiver.plan(&document, &chosen).new_theme, None);
}

/// 화면 종류는 어느 것도 필수가 아니다. 터미널 색이 없는 문서도 다시 가져오면 처음 만든 파일을 쓴다.
#[test]
fn a_theme_without_terminal_colors_is_created_once() {
    let chosen = [SectionKind::Theme];
    let mut sender = Device::new(booted());
    sender.settings.appearance.theme_overrides.blue = HexColor::from_hex("#123456");
    let mut theme = crate::theme::to_doc(&sender.source());
    theme.surfaces.remove("terminal").expect("terminal colors");
    let document = Document::create(&info(current_platform()), &[theme.into()]).expect("document");

    let receiver = Device::new(booted());
    let plan = receiver.plan(&document, &chosen);
    let first = plan.new_theme.clone().expect("a new theme").id;
    let receiver = receiver.applied(plan);
    let again = receiver.plan(&document, &chosen);
    assert_eq!(again.new_theme, None);
    assert_eq!(again.settings.appearance.theme, first);
}

/// 설정을 다시 읽을 때 내장 테마로 바뀌는 id는 내용이 같아도 고르지 않는다.
#[test]
fn a_theme_whose_id_changes_on_reload_is_not_chosen() {
    let chosen = [SectionKind::Theme];
    let mut sender = Device::new(booted());
    sender.settings.appearance.theme_overrides.blue = HexColor::from_hex("#123456");
    let document = sender.document(&chosen);
    let toml = Device::new(booted())
        .plan(&document, &chosen)
        .new_theme
        .expect("a new theme")
        .toml;
    let mut receiver = Device::new(booted());
    receiver.themes = vec![entry("catppuccin-mocha", &toml)];
    let plan = receiver.plan(&document, &chosen);
    assert!(plan.new_theme.is_some());
    let id = plan.settings.appearance.theme.clone();
    let mut reloaded = plan.settings;
    reloaded.normalize();
    assert_eq!(reloaded.appearance.theme, id);
}

#[test]
fn a_theme_without_an_active_match_color_does_not_keep_the_old_one() {
    let chosen = [SectionKind::Theme];
    let mut sender = Device::new(booted());
    sender.settings.appearance.theme_base.search_match_active_fg = None;
    let document = sender.document(&chosen);
    assert!(!document.as_str().contains("search_match_active_fg"));
    let plan = Device::new(booted()).plan(&document, &chosen);
    let appearance = &plan.settings.appearance;
    assert_eq!(appearance.theme_base.search_match_active_fg, None);
    assert!(plan.new_theme.is_some());
}

#[test]
fn a_document_is_read_by_the_crate_that_defines_it() {
    let document = customized().document(&desktop_sections());
    let again = parse(document.as_str());
    let entries = again.list(&Target::new(Platform::Linux));
    assert_eq!(entries.len(), 17);
}
