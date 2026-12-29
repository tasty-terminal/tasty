//! 플러그인 창의 Tasty Hub 탭: 공식 플러그인을 찾아 설치·업데이트·제거한다.
//! 상태와 행은 [`crate::view::hub_plugins`]가 맡고 여기서는 열의 자리만 정한다.

use super::{PluginsAction, PluginsSnapshot, PluginsUiState};
use crate::theme;
use crate::view::hub_plugins::InstalledVersions;

/// 화면에 보이는 설치된 플러그인의 id와 버전.
pub(super) fn installed(snapshot: &PluginsSnapshot) -> InstalledVersions<'_> {
    snapshot
        .plugins
        .iter()
        .map(|plugin| (plugin.id.as_str(), plugin.version.as_str()))
        .collect()
}

pub(super) fn draw_hub_tab(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    let th = theme::theme();
    let installed = installed(snapshot);
    let margin = egui::Margin {
        left: th.spacing_xl.value() as i8,
        right: th.spacing_xl.value() as i8,
        top: th.plugins_add_pad_y().value() as i8,
        bottom: th.plugins_add_pad_bottom().value() as i8,
    };
    ctx.root_ui(|root_ui| {
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.global_style()).inner_margin(egui::Margin::ZERO))
            .show(root_ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .show(ui, |ui| {
                        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                            ui.set_max_width(th.measure_xl.value().min(ui.available_width()));
                            ui_state.hub.show(ui, &th, &installed, actions);
                        });
                    });
            })
    });
}

#[cfg(test)]
#[path = "tests/hub_tab_tests.rs"]
mod tests;
