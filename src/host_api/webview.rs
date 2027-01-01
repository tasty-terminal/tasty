//! 플랫폼별 native WebView와 공통 키 전달 계약.
//! 백엔드는 같은 이름의 메서드를 제공하고 cfg로 선택한다. 차이는 docs/design/systems/webview.md를 따른다.

#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
pub(crate) mod bed_focus;
#[cfg(any(target_os = "macos", windows, test))]
mod click_gesture;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod copy_feedback;
#[cfg(any(target_os = "macos", windows, test))]
pub(crate) mod edit_probe;
pub(crate) mod entry_response;
#[cfg(any(target_os = "macos", test))]
mod file_read_scope;
mod file_stamp;
#[cfg(any(windows, test))]
mod host_document;
#[cfg(any(windows, test))]
pub(crate) mod host_script;
#[cfg(target_os = "linux")]
pub(crate) mod http_context;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) mod http_endpoint;
#[cfg(target_os = "linux")]
pub(crate) mod http_native;
#[cfg(any(windows, target_os = "macos"))]
#[path = "webview/http_native/proxy_front.rs"]
pub(crate) mod http_native;
#[cfg(any(windows, test))]
pub(crate) mod http_profile;
pub mod key_give;
#[cfg(any(windows, target_os = "macos", test))]
mod key_hold;
pub mod keys;
mod load_generation;
mod message;
pub mod overlay;
pub(crate) mod overlay_host;
#[cfg(any(target_os = "macos", test))]
mod page_mask;
#[cfg(any(windows, test))]
mod parent_press;
pub mod press_book;
pub(crate) mod press_forecast;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod process_end;
#[cfg(any(windows, test))]
mod same_document;
#[cfg(any(windows, test))]
mod scan_resume;
pub mod script_gate;
#[cfg(any(target_os = "linux", test))]
pub mod stray_keys;
#[cfg(any(windows, test))]
mod window_region;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_shape;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::PlatformWebView;
#[cfg(target_os = "linux")]
pub use linux::sync_gdk_with_server;
#[cfg(target_os = "macos")]
pub use macos::PlatformWebView;

#[cfg(windows)]
pub use self::windows::PlatformWebView;
/// 중첩 메시지 루프(모달 메뉴·끌기 등)에 들어가기 직전에 부른다. 그 루프의 키는 winit 훅을 거치지 않는다.
#[cfg(windows)]
pub(crate) use self::windows::entering_nested_message_loop;
/// winit 메시지 훅이 WebView로 가는 키를 페이지보다 먼저 판정한다(Windows host 입력 경로).
#[cfg(windows)]
pub(crate) use self::windows::filter_host_input;

/// 생성 실패를 재시도 정책에 맞게 분류한다. native 창 생성·삭제가 다음 시도를 유발할 수 있어 상한이 필요하다.
#[derive(Debug, Clone)]
pub enum WebViewCreateError {
    /// 다음 시도를 허용하는 분류. 성공 가능성을 보장하지 않는다.
    // 이유: macOS 생성 경로는 이 분류를 사용하지 않는다.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Transient(String),
    /// 현재 생성 요청에서 재시도하지 않을 실패로 분류한 값.
    Permanent(String),
}

impl std::fmt::Display for WebViewCreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transient(m) => write!(f, "{m} (일시)"),
            Self::Permanent(m) => write!(f, "{m} (영구)"),
        }
    }
}

impl WebViewCreateError {
    pub fn is_permanent(&self) -> bool {
        matches!(self, Self::Permanent(_))
    }
}

pub use tasty_model::NavState;

pub use key_give::{GiveOutcome, GiveRefusal, WindowSample};
pub use keys::{
    HostShortcutPolicy, NativeInput, PressKind, ShortcutSources, WebViewEditAction,
    WebViewKeyBridge, WebViewKeyEvent,
};
pub use press_forecast::PressForecast;
#[cfg(any(target_os = "linux", test))]
pub use stray_keys::{KeyMap, StrayDecision, StrayRoute};

/// backend가 기록한 탐색 시도. user_gesture는 Linux·Windows 엔진의 보고값이고, macOS는 WebView가 받은 OS 클릭으로 정한다.
/// 제스처 안에서 페이지 스크립트가 바꾼 목적지도 포함될 수 있어 목적지에 대한 별도 사용자 동의는 아니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingNavigation {
    pub url: String,
    pub user_gesture: bool,
}

/// 사용자가 이 surface에서 직접 시작하는 탐색. 호스트 로드와 달리 사용자가 보고 있는 문서로
/// 처리한다(`HtmlScriptState::on_user_load_requested`). 에이전트 경로는 이 값을 만들지 않는다.
// 이유: release에서 이 값을 만드는 주소 표시줄 UI가 아직 없다. debug IPC가 같은 경로를 재현한다.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebViewUserNav {
    Back,
    Forward,
    Reload,
    /// 해석을 마친 주소(`file://`·`http(s)://`)를 연다. 상대 경로 해석과 파일 존재 확인은 호출자가 한다.
    Open(String),
}

/// 에이전트가 IPC로 요청한 히스토리 이동. 호스트 출처 로드로 처리한다(`HtmlScriptState::on_host_load_requested`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebViewHistoryStep {
    Back,
    Forward,
    Reload,
}

impl WebViewHistoryStep {
    /// 이 이동이 로드를 일으키는지. 히스토리 처음의 뒤로, 끝의 앞으로, 문서 없는 새로고침은 아니다.
    /// 사용자 탐색(`WebViewUserNav`)의 같은 조작도 이 기준을 쓴다.
    pub fn loads(self, info: &tasty_model::WebViewNavInfo) -> bool {
        match self {
            Self::Back => info.can_go_back,
            Self::Forward => info.can_go_forward,
            Self::Reload => info.url.is_some(),
        }
    }
}

/// 논리 좌표의 사각형. 물리 좌표 변환은 to_physical/from_physical로 모은다.
/// 플랫폼 호출 전 정수 절단의 경계가 바뀌지 않도록 f64를 유지한다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WebViewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 물리 픽셀 사각형. 플랫폼별 정수 변환은 호출자가 수행한다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalWebViewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WebViewBounds {
    pub fn from_physical(physical: PhysicalWebViewBounds, scale_factor: f64) -> Self {
        Self {
            x: physical.x / scale_factor,
            y: physical.y / scale_factor,
            width: physical.width / scale_factor,
            height: physical.height / scale_factor,
        }
    }

    /// 논리 좌표를 물리 픽셀로 바꾼다. Cocoa는 point를 사용하므로 이 변환을 쓰지 않는다.
    // 이유: macOS에도 왕복 검사를 남기기 위해 함수를 유지한다.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn to_physical(self, scale_factor: f64) -> PhysicalWebViewBounds {
        PhysicalWebViewBounds {
            x: self.x * scale_factor,
            y: self.y * scale_factor,
            width: self.width * scale_factor,
            height: self.height * scale_factor,
        }
    }
}

impl PhysicalWebViewBounds {
    /// 플랫폼 창에 넘길 정수 물리 px `(x, y, 너비, 높이)`. 반올림한다. 논리 좌표 왕복은 정수 경계를
    /// 바로 아래 값(61 → 60.999…)으로 돌려주므로 버리면 포커스 띠 행 같은 정수 경계를 1px 덮는다.
    /// X11 경로와 같은 반올림이고, 공통 구멍 계산(`webview_sync`)도 같은 정수 사각형을 쓴다.
    // 이유: Linux·macOS 빌드는 이 함수를 시험에서만 부른다.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn pixels(self) -> (i32, i32, i32, i32) {
        let px = |v: f64| v.round() as i32;
        (px(self.x), px(self.y), px(self.width), px(self.height))
    }
}

/// Check the actual window/backend before advertising the remote HTTP native renderer.
#[cfg(target_os = "linux")]
pub(crate) fn http_viewer_available(window: &winit::window::Window) -> bool {
    linux::http_available(window)
}
/// WebView2 shows a remote HTTP document through the same runtime as local HTML.
#[cfg(windows)]
pub(crate) fn http_viewer_available(_window: &winit::window::Window) -> bool {
    true
}
/// WebKit routes a data store through the document endpoint from macOS 14; the viewer is offered
/// only on releases where its loopback handling was measured.
#[cfg(target_os = "macos")]
pub(crate) fn http_viewer_available(_window: &winit::window::Window) -> bool {
    macos::http_available()
}

#[cfg(test)]
mod navigable_url_tests {
    use super::is_navigable_url;

    #[test]
    fn file_and_http_schemes_open_as_addresses() {
        for url in [
            "file:///tmp/a.html",
            "http://localhost:8080",
            "https://tasty.dev",
        ] {
            assert!(is_navigable_url(url), "{url}");
        }
    }

    #[test]
    fn anything_else_loads_as_raw_html() {
        for url in [
            "<!doctype html><html></html>",
            "about:blank",
            "data:text/html,x",
            "",
        ] {
            assert!(!is_navigable_url(url), "{url}");
        }
    }
}

#[cfg(test)]
mod bounds_tests {
    use super::{PhysicalWebViewBounds, WebViewBounds};

    #[test]
    fn the_physical_round_trip_returns_the_original_rect() {
        let physical = PhysicalWebViewBounds {
            x: 1920.0,
            y: 48.0,
            width: 1280.0,
            height: 720.0,
        };
        for sf in [1.0_f64, 1.25, 1.5, 1.75, 2.0, 2.4] {
            let logical = WebViewBounds::from_physical(physical, sf);
            let back = logical.to_physical(sf);
            for (got, want) in [
                (back.x, physical.x),
                (back.y, physical.y),
                (back.width, physical.width),
                (back.height, physical.height),
            ] {
                assert!(
                    (got - want).abs() < 1e-9,
                    "sf={sf}: {got} != {want} — 왕복이 상쇄되지 않으면 창이 어긋난다"
                );
            }
        }
    }

    /// 배율 1.75에서 물리 y 61(leaf top 57 + 띠 4)은 논리 왕복 뒤 60.999…가 된다. 창 좌표는 61이어야 한다.
    #[test]
    fn the_window_pixels_round_the_round_trip() {
        let physical = PhysicalWebViewBounds {
            x: 57.0,
            y: 61.0,
            width: 300.0,
            height: 200.0,
        };
        let back = WebViewBounds::from_physical(physical, 1.75).to_physical(1.75);
        assert!(
            back.y < 61.0,
            "the round trip lands just below the boundary"
        );
        assert_eq!(back.pixels(), (57, 61, 300, 200));
    }

    #[test]
    fn from_physical_divides_by_the_scale_factor() {
        let logical = WebViewBounds::from_physical(
            PhysicalWebViewBounds {
                x: 200.0,
                y: 100.0,
                width: 800.0,
                height: 600.0,
            },
            2.0,
        );
        assert_eq!(
            logical,
            WebViewBounds {
                x: 100.0,
                y: 50.0,
                width: 400.0,
                height: 300.0,
            }
        );
    }
}

/// 페이지 색상 모드 요청. 실제 적용 지원은 backend마다 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorScheme {
    Follow,
    Light,
    Dark,
}

/// plugin 설정에서 해석한 페이지 설정. sandbox_scripts는 JS 비활성화 요청이며 별도 격리 엔진이 아니다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HtmlWebViewSettings {
    pub zoom_percent: f64,
    pub javascript_enabled: bool,
    pub allow_remote_content: bool,
    pub color_scheme: ColorScheme,
}

impl Default for HtmlWebViewSettings {
    fn default() -> Self {
        Self {
            zoom_percent: 100.0,
            javascript_enabled: false,
            allow_remote_content: false,
            color_scheme: ColorScheme::Follow,
        }
    }
}

/// `webview.set_url`의 url을 주소로 열지(true) raw HTML로 실을지(false) 정한다.
/// 로드 분기와 host chrome의 URL 줄 표시가 같은 판정을 쓰도록 한 곳에 둔다.
pub fn is_navigable_url(url: &str) -> bool {
    url.starts_with("file://") || url.starts_with("http://") || url.starts_with("https://")
}

impl HtmlWebViewSettings {
    /// webview kind의 설정 출처에서 값을 정한다. 사용자가 저장한 값이 기본값보다 우선한다.
    /// 출처가 없는 kind는 호스트 기본값을 쓴다. 저장된 값의 타입이 다르면 기본값으로 본다.
    pub fn resolve(
        source: Option<
            &crate::runtime::surfaces::surface_registry::webview_kind::WebViewSettingsSource,
        >,
        settings: &crate::settings::Settings,
    ) -> Self {
        use crate::settings::PluginSettingValue;
        let Some(source) = source else {
            return Self::default();
        };
        let plugin_id = source.plugin_id.as_str();
        let defaults = &source.defaults;
        let number = |key: &str, default: f64| {
            settings
                .plugin_setting(plugin_id, key)
                .and_then(PluginSettingValue::as_number)
                .unwrap_or(default)
        };
        let flag = |key: &str, default: bool| match settings.plugin_setting(plugin_id, key) {
            Some(PluginSettingValue::Bool(b)) => *b,
            _ => default,
        };
        let scheme = match settings.plugin_setting(plugin_id, "color_scheme") {
            Some(PluginSettingValue::Text(t)) => t.as_str(),
            _ => defaults.color_scheme.as_str(),
        };
        Self {
            zoom_percent: number("zoom", defaults.zoom_percent),
            // sandbox_scripts가 켜져 있으면 JS를 끈다.
            javascript_enabled: !flag("sandbox_scripts", defaults.sandbox_scripts),
            allow_remote_content: flag("allow_remote_content", defaults.allow_remote_content),
            color_scheme: match scheme {
                "light" => ColorScheme::Light,
                "dark" => ColorScheme::Dark,
                _ => ColorScheme::Follow,
            },
        }
    }

    /// backend에 설정을 요청한다. 비동기 필터 준비·플랫폼의 미지원 항목 때문에 즉시 적용을 보장하지 않는다.
    pub fn apply(&self, wv: &PlatformWebView) {
        self.apply_changes(wv, None);
    }

    /// 새 페이지의 초기 설정과 콘텐츠 정책은 숨은 동안에도 반영한다.
    pub(crate) fn for_visibility(self, previous: Option<Self>, visible: bool) -> Self {
        match previous {
            Some(old) if !visible => Self {
                zoom_percent: old.zoom_percent,
                color_scheme: old.color_scheme,
                ..self
            },
            _ => self,
        }
    }

    pub(crate) fn apply_changes(self, wv: &PlatformWebView, previous: Option<Self>) {
        if previous.is_none_or(|old| old.zoom_percent != self.zoom_percent) {
            wv.set_zoom(self.zoom_percent / 100.0);
        }
        if previous.is_none_or(|old| old.javascript_enabled != self.javascript_enabled) {
            wv.set_javascript_enabled(self.javascript_enabled);
        }
        if previous.is_none_or(|old| old.color_scheme != self.color_scheme) {
            wv.set_color_scheme(self.color_scheme);
        }
        if previous.is_none_or(|old| old.allow_remote_content != self.allow_remote_content) {
            wv.set_remote_content_allowed(self.allow_remote_content);
        }
    }
}

#[cfg(test)]
mod settings_resolve_tests {
    use super::{ColorScheme, HtmlWebViewSettings};
    use crate::runtime::surfaces::surface_registry::webview_kind::{
        WebViewSettingDefaults, WebViewSettingsSource,
    };
    use crate::settings::{PluginSettingValue, Settings};

    fn bundled_source(manifest_toml: &str) -> WebViewSettingsSource {
        let manifest: tasty_plugin_manifest::Manifest =
            toml::from_str(manifest_toml).expect("bundled manifest");
        manifest.validate().expect("bundled manifest validates");
        let decl = manifest
            .surface_kinds
            .iter()
            .find(|k| k.rendering == tasty_plugin_manifest::SurfaceKindRendering::Webview)
            .expect("webview kind");
        WebViewSettingsSource {
            plugin_id: manifest.id.clone(),
            defaults: WebViewSettingDefaults::from_manifest(
                decl,
                &manifest.contributes.settings_pages,
            ),
        }
    }

    #[test]
    fn unregistered_kind_uses_host_defaults() {
        assert_eq!(
            HtmlWebViewSettings::resolve(None, &Settings::default()),
            HtmlWebViewSettings::default()
        );
    }

    #[test]
    fn bundled_html_and_markdown_keep_their_defaults() {
        let html = bundled_source(include_str!(
            "../../crates/tasty-test-support/fixtures/official-plugins/com.tasty.html/tasty-plugin.toml"
        ));
        assert_eq!(html.plugin_id, "com.tasty.html");
        assert_eq!(
            HtmlWebViewSettings::resolve(Some(&html), &Settings::default()),
            HtmlWebViewSettings {
                zoom_percent: 100.0,
                javascript_enabled: false,
                allow_remote_content: false,
                color_scheme: ColorScheme::Follow,
            }
        );
        let markdown = bundled_source(include_str!(
            "../../crates/tasty-test-support/fixtures/official-plugins/com.tasty.markdown/tasty-plugin.toml"
        ));
        assert_eq!(markdown.plugin_id, "com.tasty.markdown");
        assert_eq!(
            HtmlWebViewSettings::resolve(Some(&markdown), &Settings::default()),
            HtmlWebViewSettings {
                zoom_percent: 100.0,
                javascript_enabled: true,
                allow_remote_content: false,
                color_scheme: ColorScheme::Follow,
            }
        );
    }

    #[test]
    fn custom_kind_uses_its_plugin_defaults_and_saved_settings() {
        let source = WebViewSettingsSource {
            plugin_id: "com.example.view".into(),
            defaults: WebViewSettingDefaults {
                zoom_percent: 120.0,
                sandbox_scripts: false,
                allow_remote_content: false,
                color_scheme: "dark".into(),
            },
        };
        let mut settings = Settings::default();
        assert_eq!(
            HtmlWebViewSettings::resolve(Some(&source), &settings),
            HtmlWebViewSettings {
                zoom_percent: 120.0,
                javascript_enabled: true,
                allow_remote_content: false,
                color_scheme: ColorScheme::Dark,
            }
        );
        settings.set_plugin_setting(
            "com.example.view",
            "zoom",
            PluginSettingValue::Number(150.0),
        );
        settings.set_plugin_setting(
            "com.example.view",
            "sandbox_scripts",
            PluginSettingValue::Bool(true),
        );
        settings.set_plugin_setting(
            "com.example.view",
            "allow_remote_content",
            PluginSettingValue::Bool(true),
        );
        // 다른 plugin의 값은 읽지 않는다.
        settings.set_plugin_setting("com.tasty.html", "zoom", PluginSettingValue::Number(300.0));
        assert_eq!(
            HtmlWebViewSettings::resolve(Some(&source), &settings),
            HtmlWebViewSettings {
                zoom_percent: 150.0,
                javascript_enabled: false,
                allow_remote_content: true,
                color_scheme: ColorScheme::Dark,
            }
        );
        // 파일에 TOML 정수로 적은 zoom(`zoom = 130`)은 정수 변형으로 읽혀도 같은 수로 쓰인다.
        settings.set_plugin_setting("com.example.view", "zoom", PluginSettingValue::Integer(130));
        assert_eq!(
            HtmlWebViewSettings::resolve(Some(&source), &settings).zoom_percent,
            130.0
        );
    }
}

#[test]
fn hidden_pages_apply_policy_immediately_and_coalesce_visual_changes() {
    let old = HtmlWebViewSettings::default();
    let mut applied = old;
    for zoom in [125., 150., 175.] {
        let desired = HtmlWebViewSettings {
            zoom_percent: zoom,
            color_scheme: ColorScheme::Dark,
            javascript_enabled: !old.javascript_enabled,
            allow_remote_content: !old.allow_remote_content,
        };
        assert_eq!(desired.for_visibility(None, false), desired);
        applied = desired.for_visibility(Some(applied), false);
        assert_eq!(
            applied,
            HtmlWebViewSettings {
                zoom_percent: old.zoom_percent,
                color_scheme: old.color_scheme,
                ..desired
            }
        );
        assert_eq!(desired.for_visibility(Some(applied), true), desired);
    }
    let latest = HtmlWebViewSettings {
        zoom_percent: 175.,
        color_scheme: ColorScheme::Dark,
        ..applied
    };
    let shown = latest.for_visibility(Some(applied), true);
    assert_eq!(shown, latest);
    assert_eq!(latest.for_visibility(Some(shown), true), shown);
}
