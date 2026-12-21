//! PopupDef는 PluginManager에 직접 접근할 수 없어 팔레트 명령 목록을 MainViewState에 복사한다.

use crate::app::App;

pub(crate) fn tutorial_guides(
    mgr: &tasty_host_plugin::PluginManager,
) -> Vec<tasty_tutorial::PluginGuide> {
    mgr.packages()
        .iter()
        .filter_map(|pkg| {
            let id = &pkg.manifest.id;
            let guide = pkg.manifest.contributes.tutorial.as_ref()?;
            (!mgr.config.is_disabled(id) && !mgr.is_auto_disabled(id)).then(|| {
                tasty_tutorial::PluginGuide {
                    owner: id.clone(),
                    order: guide.order,
                    title_key: guide.title_key.clone(),
                    body_key: guide.body_key.clone(),
                }
            })
        })
        .collect()
}

impl App {
    /// 플러그인 활성 상태가 바뀌면 갱신한다.
    /// 창 복원 때 옛 목록을 표시하지 않도록 parked 상태도 함께 갱신한다.
    pub(crate) fn refresh_palette_plugin_commands(&mut self) {
        let menus = self
            .plugin_manager
            .as_ref()
            .map(crate::view::main::menus::plugin_menu::catalog)
            .unwrap_or_default();
        let (commands, guides) = match self.plugin_manager.as_ref() {
            Some(mgr) => (mgr.plugin_palette_commands(), tutorial_guides(mgr)),
            None => return,
        };
        for (state, _engine) in self.engines_mut().sessions() {
            state.dialogs.surface_menus = menus.clone();
            state.palette_plugin_commands = commands.clone();
            state.tutorial.set_plugin_guides(&guides);
        }
    }
}
