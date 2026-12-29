use tasty_account_doc::Platform;
use tasty_account_doc::sections::{
    AltDisplayStyle, CloseBehavior, General, LinkClickModifier, OptionDisplayStyle,
    ShiftDisplayStyle,
};
use tasty_settings::GeneralSettings;

use super::{choice, to_i64, to_u32, to_usize};

pub(crate) fn to_doc(
    settings: &GeneralSettings,
    platform: Platform,
    repaired: &mut Vec<String>,
) -> General {
    let GeneralSettings {
        // 이 기기의 경로와 명령.
        shell: _,
        startup_command: _,
        // `language` 섹션.
        language: _,
        scrollback_lines,
        confirm_close_running,
        click_to_move_cursor,
        inherit_cwd,
        close_behavior,
        restore_layout,
        restore_surface_content,
        wheel_line_scroll,
        screenshot_history,
        link_click_modifier,
        link_handlers: _,
        // 클립보드를 읽도록 허용하는 보안 설정이라 기기마다 정한다.
        allow_clipboard_read: _,
        reverse_screen_enabled,
        bell_notification,
        bell_sound,
        mouse_capture_hint,
        mouse_capture_blacklist,
        mouse_capture_banner_blacklist,
        workspace_categories_enabled,
        workspace_switch_crosses_category,
        // 마지막으로 쓴 보기 상태.
        explorer_view_mode: _,
        explorer_refresh_file_details,
        explorer_props_time_format,
        #[cfg(target_os = "macos")]
        option_as_meta,
        alt_display_style,
        option_display_style,
        // `keybindings` 섹션.
        mac_alt_key: _,
        shift_display_style,
    } = settings;
    let default = General::default();
    // Command 는 macOS 에만 있다. 다른 OS 는 이 값을 ctrl 로 읽는다.
    let link = LinkClickModifier::from_name(link_click_modifier)
        .filter(|m| *m != LinkClickModifier::Super || platform == Platform::Macos);
    General {
        scrollback_lines: to_i64(*scrollback_lines),
        confirm_close_running: *confirm_close_running,
        click_to_move_cursor: *click_to_move_cursor,
        inherit_cwd: *inherit_cwd,
        close_behavior: choice(
            CloseBehavior::from_name(close_behavior),
            default.close_behavior,
            "general.close_behavior",
            repaired,
        ),
        restore_layout: *restore_layout,
        restore_surface_content: *restore_surface_content,
        wheel_line_scroll: *wheel_line_scroll,
        screenshot_history: to_u32(*screenshot_history),
        link_click_modifier: choice(
            link,
            default.link_click_modifier,
            "general.link_click_modifier",
            repaired,
        ),
        reverse_screen_enabled: *reverse_screen_enabled,
        bell_notification: *bell_notification,
        bell_sound: *bell_sound,
        mouse_capture_hint: *mouse_capture_hint,
        mouse_capture_blacklist: mouse_capture_blacklist.clone(),
        mouse_capture_banner_blacklist: mouse_capture_banner_blacklist.clone(),
        workspace_categories_enabled: *workspace_categories_enabled,
        workspace_switch_crosses_category: *workspace_switch_crosses_category,
        explorer_refresh_file_details: *explorer_refresh_file_details,
        explorer_props_time_format: explorer_props_time_format.clone(),
        alt_display_style: choice(
            AltDisplayStyle::from_name(alt_display_style),
            default.alt_display_style,
            "general.alt_display_style",
            repaired,
        ),
        option_display_style: choice(
            OptionDisplayStyle::from_name(option_display_style),
            default.option_display_style,
            "general.option_display_style",
            repaired,
        ),
        shift_display_style: choice(
            ShiftDisplayStyle::from_name(shift_display_style),
            default.shift_display_style,
            "general.shift_display_style",
            repaired,
        ),
        #[cfg(target_os = "macos")]
        option_as_meta: (platform == Platform::Macos).then_some(*option_as_meta),
        #[cfg(not(target_os = "macos"))]
        option_as_meta: None,
    }
}

pub(crate) fn apply(section: General, settings: &mut GeneralSettings) {
    let General {
        scrollback_lines,
        confirm_close_running,
        click_to_move_cursor,
        inherit_cwd,
        close_behavior,
        restore_layout,
        restore_surface_content,
        wheel_line_scroll,
        screenshot_history,
        link_click_modifier,
        reverse_screen_enabled,
        bell_notification,
        bell_sound,
        mouse_capture_hint,
        mouse_capture_blacklist,
        mouse_capture_banner_blacklist,
        workspace_categories_enabled,
        workspace_switch_crosses_category,
        explorer_refresh_file_details,
        explorer_props_time_format,
        alt_display_style,
        option_display_style,
        shift_display_style,
        #[cfg(target_os = "macos")]
        option_as_meta,
        // macOS 밖에서는 문서 읽기가 이 값을 버리고 알린다.
        #[cfg(not(target_os = "macos"))]
            option_as_meta: _,
    } = section;
    settings.scrollback_lines = to_usize(scrollback_lines);
    settings.confirm_close_running = confirm_close_running;
    settings.click_to_move_cursor = click_to_move_cursor;
    settings.inherit_cwd = inherit_cwd;
    settings.close_behavior = close_behavior.as_str().to_owned();
    settings.restore_layout = restore_layout;
    settings.restore_surface_content = restore_surface_content;
    settings.wheel_line_scroll = wheel_line_scroll;
    settings.screenshot_history = to_usize(screenshot_history.into());
    settings.link_click_modifier = link_click_modifier.as_str().to_owned();
    settings.reverse_screen_enabled = reverse_screen_enabled;
    settings.bell_notification = bell_notification;
    settings.bell_sound = bell_sound;
    settings.mouse_capture_hint = mouse_capture_hint;
    settings.mouse_capture_blacklist = mouse_capture_blacklist;
    settings.mouse_capture_banner_blacklist = mouse_capture_banner_blacklist;
    settings.workspace_categories_enabled = workspace_categories_enabled;
    settings.workspace_switch_crosses_category = workspace_switch_crosses_category;
    settings.explorer_refresh_file_details = explorer_refresh_file_details;
    settings.explorer_props_time_format = explorer_props_time_format;
    settings.alt_display_style = alt_display_style.as_str().to_owned();
    settings.option_display_style = option_display_style.as_str().to_owned();
    settings.shift_display_style = shift_display_style.as_str().to_owned();
    #[cfg(target_os = "macos")]
    {
        settings.option_as_meta = option_as_meta.unwrap_or_default();
    }
}
