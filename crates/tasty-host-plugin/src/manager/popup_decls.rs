//! 실행 중인 플러그인이 등록한 팝업 선언을 프로세스 수명 동안 보관한다.

use tasty_plugin_manifest::{PopupContribute, PopupRendering, PopupScopeDecl};
use tasty_plugin_protocol::popup_decl::{
    PopupAnchor, PopupDecl, PopupOutsideClick, PopupScopeKind,
};

use super::PluginManager;

impl PluginManager {
    pub(super) fn check_ui_declaration_owner(&self, plugin_id: &str) -> Result<(), String> {
        if !self.processes.contains_key(plugin_id) {
            return Err(format!("plugin '{plugin_id}' is not running"));
        }
        let pkg = self
            .packages
            .iter()
            .find(|p| p.manifest.id == plugin_id)
            .ok_or_else(|| format!("plugin '{plugin_id}' is not installed"))?;
        if !tasty_plugin_manifest::supports_api(&pkg.manifest.api_version) {
            return Err(format!(
                "plugin '{plugin_id}' has api_version '{}' incompatible with host '{}'",
                pkg.manifest.api_version,
                tasty_plugin_manifest::HOST_API_VERSION
            ));
        }
        Ok(())
    }

    /// 실행 중인 plugin의 팝업 선언을 등록한다. 같은 id가 있으면 바꾼다.
    ///
    /// 이미 열린 인스턴스는 연 때의 선언을 유지하고, 새 선언은 다음 열기부터 쓴다.
    /// 실행 중 선언은 egui-mesh로 그리므로 매니페스트 `api_version`이 host와 호환돼야 한다.
    pub fn declare_popup(
        &mut self,
        plugin_id: &str,
        popup_id: &str,
        decl: PopupDecl,
    ) -> Result<(), String> {
        self.check_ui_declaration_owner(plugin_id)?;
        tasty_plugin_manifest::validate_popup_decl(popup_id, &decl)?;
        self.popup_decls
            .insert((plugin_id.to_string(), popup_id.to_string()), decl);
        Ok(())
    }

    pub fn popup_decl(&self, plugin_id: &str, popup_id: &str) -> Option<PopupDecl> {
        self.popup_decls
            .get(&(plugin_id.to_owned(), popup_id.to_owned()))
            .copied()
    }

    pub fn declared_popup_keys(&self) -> Vec<(String, String)> {
        let mut keys: Vec<_> = self.popup_decls.keys().cloned().collect();
        keys.sort_unstable();
        keys
    }

    pub(super) fn forget_popup_decls(&mut self, plugin_id: &str) {
        self.popup_decls.retain(|(p, _), _| p != plugin_id);
    }

    pub(super) fn resolve_open_popup_contribute(
        &self,
        plugin_id: &str,
        popup_id: &str,
    ) -> Option<PopupContribute> {
        self.popup_decl(plugin_id, popup_id)
            .map(|decl| instance_contribute(popup_id, &decl))
    }
}

/// 실행 중 선언을 지금 plugin 팝업 렌더러가 읽는 인스턴스 값으로 옮긴다.
///
/// 범위는 선언이 지정하고 실제 부모는 여는 요청의 대상이 정한다.
/// `scope_top`·`at_point`·`column`은 범위 가운데에 놓는다. 크기는 정수 논리 픽셀로 반올림한다.
/// 덮음·좁은 범위·Esc·키 선언은 그대로 옮긴다(`layout`).
// TODO(popup): 인스턴스가 PopupHost로 옮겨지면 선언을 그대로 담고 이 변환을 없앤다.
fn instance_contribute(popup_id: &str, decl: &PopupDecl) -> PopupContribute {
    let scope = match decl.scope_kind {
        PopupScopeKind::Window => PopupScopeDecl::Window,
        PopupScopeKind::Surface => PopupScopeDecl::Surface,
        PopupScopeKind::Workspace => PopupScopeDecl::Workspace,
        PopupScopeKind::Pane => PopupScopeDecl::Pane,
        PopupScopeKind::Tab => PopupScopeDecl::Tab,
    };
    let anchor = match decl.anchor {
        PopupAnchor::Cursor => tasty_plugin_manifest::PopupAnchor::Cursor,
        PopupAnchor::ScopeCenter
        | PopupAnchor::ScopeTop
        | PopupAnchor::AtPoint
        | PopupAnchor::Column => tasty_plugin_manifest::PopupAnchor::ScreenCenter,
    };
    let px = |v: f32| v.round().max(1.0) as u32;
    PopupContribute {
        id: popup_id.to_string(),
        size_hint: Some(tasty_plugin_manifest::PopupSizeHint {
            width: px(decl.size.width.value()),
            height: px(decl.size.height.value()),
        }),
        anchor,
        scope,
        dismiss_on_outside_click: decl.outside_click == PopupOutsideClick::Close,
        rendering: PopupRendering::EguiMesh,
        layout: tasty_plugin_manifest::PopupLayout::of(decl),
    }
}
