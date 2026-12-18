//! Lifetime decisions belong to the surface's original factory, not the global kind table.
use super::RemoteSurface;
use crate::settings::{PluginSettingValue, Settings};

pub(super) fn owner(remote: &RemoteSurface) -> Option<&str> {
    (remote.lazy_webview && !remote.plugin_id.is_empty()).then_some(remote.plugin_id.as_str())
}

pub(super) fn should_create(owner: Option<&str>, active: impl FnOnce() -> bool) -> bool {
    owner.is_none() || active()
}

pub(super) fn release(
    remote: &RemoteSurface,
    settings: &Settings,
    drawn: impl FnOnce() -> bool,
) -> bool {
    owner(remote).is_some_and(|id| {
        matches!(
            settings.plugin_setting(id, "release_hidden_webview"),
            Some(PluginSettingValue::Bool(true))
        ) && !drawn()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_surface_owner_can_opt_into_retirement() {
        let page = |id: &str, lazy| {
            RemoteSurface::new(1, "markdown", id.into(), "page".into()).with_lazy_webview(lazy)
        };
        let remote = page("com.example.owner", true);
        let mut settings = Settings::default();
        settings.set_plugin_setting(
            "com.tasty.markdown",
            "release_hidden_webview",
            PluginSettingValue::Bool(true),
        );
        assert_eq!(owner(&remote), Some("com.example.owner"));
        assert!(!should_create(owner(&remote), || false));
        assert!(should_create(owner(&remote), || true));
        assert!(!release(&remote, &settings, || false));
        settings.set_plugin_setting(
            "com.example.owner",
            "release_hidden_webview",
            PluginSettingValue::Bool(true),
        );
        assert!(release(&remote, &settings, || false));
        assert!(!release(&remote, &settings, || true));
        for ordinary in [page("", true), page("com.example.owner", false)] {
            assert_eq!(owner(&ordinary), None);
            assert!(should_create(owner(&ordinary), || false));
            assert!(!release(&ordinary, &settings, || false));
        }
    }
}
