//! native WebView의 키·동기화·세션.

#[cfg(feature = "gui")]
pub(crate) mod html_runtime;
#[cfg(all(
    feature = "gui",
    any(target_os = "linux", target_os = "macos", windows)
))]
pub(crate) mod http_session;
#[cfg(feature = "gui")]
pub(crate) mod webview_keys;
#[cfg(feature = "gui")]
pub(crate) mod webview_sync;
