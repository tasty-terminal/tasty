//! kind가 선언한 host 기능 능력. 등록 때 한 번 해석해 정의·메타데이터·surface에 싣는다.
//! 호출 지점은 kind 이름이나 plugin id가 아니라 이 값만 본다.

use tasty_plugin_manifest::SurfaceKindCapabilityDecl;

/// 해석한 능력. 키와 뜻은 [`SurfaceKindCapabilityDecl`]과 같다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KindCapabilities {
    pub remote_control: Option<bool>,
    pub remote_display: Option<bool>,
    pub mirror_mesh: Option<bool>,
    pub address_band: bool,
    pub inset_notices: bool,
    pub script_gate: bool,
    pub opens_url: bool,
    pub remote_http_serve: bool,
    pub mirror_viewer: bool,
    pub mirror_content: bool,
    pub bed_focus: bool,
}

impl KindCapabilities {
    pub(crate) fn allows_remote_mesh(self) -> bool {
        self.remote_control != Some(false)
            && self.remote_display != Some(false)
            && self.mirror_mesh != Some(false)
    }

    /// 이름과 소유자에 관계없이 명시적으로 켠 기능만 허용한다.
    pub fn resolve(decl: &SurfaceKindCapabilityDecl) -> Self {
        // Explicit permissions can only narrow the routes supported by this kind.
        let attach = decl.remote_control != Some(false) && decl.remote_display != Some(false);
        Self {
            remote_control: decl.remote_control,
            remote_display: decl.remote_display,
            mirror_mesh: decl.mirror_mesh,
            address_band: decl.address_band.unwrap_or_default(),
            inset_notices: decl.inset_notices.unwrap_or_default(),
            script_gate: decl.script_gate.unwrap_or_default(),
            opens_url: decl.opens_url.unwrap_or_default(),
            remote_http_serve: attach && decl.remote_http_serve.unwrap_or_default(),
            mirror_viewer: attach && decl.mirror_viewer.unwrap_or_default(),
            mirror_content: attach && decl.mirror_content.unwrap_or_default(),
            bed_focus: decl.bed_focus.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
impl KindCapabilities {
    /// 등록을 생략한 시험에서 번들의 선언을 대신한다.
    pub fn fixture(kind: &str, plugin_id: &str) -> Self {
        let html = kind == "html" && plugin_id == "com.tasty.html";
        let official_markdown = kind == "markdown" && plugin_id == "com.tasty.markdown";
        let official_image = kind == "image" && plugin_id == "com.tasty.image";
        Self {
            address_band: html,
            inset_notices: html,
            script_gate: html,
            opens_url: html,
            remote_http_serve: html,
            mirror_viewer: html,
            mirror_content: official_markdown,
            bed_focus: official_markdown || official_image,
            ..Self::default()
        }
    }
}

#[cfg(feature = "gui")]
impl super::SurfaceKindRegistry {
    /// 능력이 맞는 철회되지 않은 kind 중 이름 순으로 첫 kind.
    pub fn first_live_kind_with(
        &self,
        wanted: impl Fn(&KindCapabilities) -> bool,
    ) -> Option<&'static str> {
        self.metadata_snapshot()
            .into_iter()
            .filter(|(_, metadata)| wanted(&metadata.capabilities))
            .map(|(kind, _)| kind)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(toml: &str) -> SurfaceKindCapabilityDecl {
        let manifest: tasty_plugin_manifest::SurfaceKindDecl = toml::from_str(&format!(
            "kind = \"k\"\ndisplay_name_i18n_key = \"k\"\n{toml}"
        ))
        .expect("surface kind");
        manifest.capabilities
    }

    #[test]
    fn remote_flags_only_restrict_existing_transports() {
        for denied in ["remote_control = false", "remote_display = false"] {
            let raw = decl(&format!(
                "{denied}\naddress_band = true\nscript_gate = true\nremote_http_serve = true\nmirror_viewer = true\nmirror_content = true"
            ));
            let html = KindCapabilities::resolve(&raw);
            assert!(html.address_band && html.script_gate);
            assert!(!html.remote_http_serve && !html.mirror_viewer);
            assert!(!KindCapabilities::resolve(&raw).mirror_content);
        }
        let allowed = decl("remote_control = true\nremote_display = true\nmirror_mesh = true");
        let unknown = KindCapabilities::resolve(&allowed);
        assert!(!unknown.mirror_viewer && !unknown.mirror_content && !unknown.remote_http_serve);
    }

    #[test]
    fn a_declared_key_wins_over_the_name() {
        let off = decl("address_band = false\nmirror_viewer = false");
        let caps = KindCapabilities::resolve(&off);
        assert!(!caps.address_band);
        assert!(!caps.mirror_viewer);
        assert!(!caps.script_gate);

        let on = decl("address_band = true\nscript_gate = true");
        let caps = KindCapabilities::resolve(&on);
        assert!(caps.address_band);
        assert!(caps.script_gate);
        assert!(!caps.inset_notices);
        assert!(!caps.mirror_viewer);
    }

    #[test]
    fn undeclared_html_has_no_capabilities() {
        let kind: tasty_plugin_manifest::SurfaceKindDecl = toml::from_str(
            r#"kind = "html"
display_name_i18n_key = "html""#,
        )
        .unwrap();
        assert_eq!(
            KindCapabilities::resolve(&kind.capabilities),
            KindCapabilities::default()
        );
    }
}
