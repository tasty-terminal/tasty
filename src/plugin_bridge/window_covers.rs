//! 메인 창의 창 덮개 후보(창 하한 후보). host 관리자와 plugin 인스턴스를 한 집합으로 모은다. 패스 시작 보정
//! (`PopupManager::release_closed_focus`)이 egui 내부 패스마다 이 집합으로 그 패스의 창 하한을 정한다.
//!
//! 후보의 입력은 프레임마다 그리기 전에 둔다(`prepare`·`prepare_stage`): 그리는 화면, 보임을 판정할 이번 프레임
//! 레이아웃, plugin 인스턴스 사본. plugin 매니저는 프레임 안에서 바뀌지 않으므로 사본은 프레임마다 한 번 뜬다. 창
//! 결속·펼침은 판정하는 순간의 창 상태를 읽는다.

use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::key_input::focus::WindowCover;
use crate::adapters::ui::popup::{PopupManager, PopupScope};
use crate::state::RequestContext;
use tasty_host_plugin::PopupInstance;

/// 이번 프레임 창 덮개 후보의 입력.
#[derive(Default)]
pub(crate) struct CoverPass {
    /// 무대를 그리는 프레임이다. 무대는 창 덮개를 그리지 않으므로 후보가 없다.
    stage: bool,
    /// 보임을 판정할 이번 프레임 레이아웃. 없으면 host 는 지난 그리기의 판정을 쓴다.
    layout: Option<LayoutContext>,
    /// 이번 프레임 plugin 인스턴스 사본.
    plugins: Vec<PluginSeed>,
}

/// plugin 인스턴스 하나에서 창 덮개 판정에 쓰는 값.
struct PluginSeed {
    id: u64,
    covers_scope: bool,
}

/// 일반 프레임의 후보 입력을 둔다. 그리기 전에 부른다.
pub(crate) fn prepare<'a>(
    state: &mut RequestContext,
    layout: Option<LayoutContext>,
    local_instances: impl Iterator<Item = (u64, &'a PopupInstance)>,
) {
    state.cover_pass = CoverPass {
        stage: false,
        layout,
        plugins: local_instances
            .map(|(id, inst)| PluginSeed {
                id,
                covers_scope: inst.contribute.layout.covers_scope,
            })
            .collect(),
    };
}

/// 무대 프레임의 후보 입력을 둔다(후보 없음).
pub(crate) fn prepare_stage(state: &mut RequestContext) {
    state.cover_pass = CoverPass {
        stage: true,
        ..Default::default()
    };
}

/// 지금 창 상태로 고른 창 덮개 후보. plugin 은 이 창에 그리고, 논리 범위가 보이고, 배치 범위가 창이고(펼침이면 창),
/// 덮는(선언 `covers_scope` 또는 펼침) 인스턴스이며, host 와 같이 포커스를 받지 않는 선언은 뺀다. 그리기의 배치(`popup_render::place_visible`)와 같은 판정이다.
pub(crate) fn window_covers(state: &RequestContext) -> Vec<WindowCover> {
    let pass = &state.cover_pass;
    if pass.stage {
        return Vec::new();
    }
    let layout = pass.layout.as_ref();
    let plugin = pass.plugins.iter().filter_map(|seed| {
        let (logical, rank) = state.popups.plugin_scope_and_rank(seed.id)?;
        let shown = PopupManager::is_scope_visible(logical, layout);
        let expands = state.popups.plugin_is_expanded(seed.id);
        let on_window = expands || *logical == PopupScope::Window;
        let takes = state.popups.plugin_takes_focus(seed.id);
        (shown && on_window && takes && (seed.covers_scope || expands))
            .then(|| super::popup_render::window_cover(seed.id, rank))
    });
    state
        .popups
        .host_window_covers(layout)
        .chain(plugin)
        .collect()
}

/// egui may hand focus to the next widget on the following pass. Carry only the
/// same owner's Tab boundary across that handoff, never across a pointer press.
pub(crate) fn constrain_tab(state: &RequestContext, ctx: &egui::Context) {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    let pass = &state.cover_pass;
    let marker = egui::Id::unique("partial_cover_tab_handoff");
    let pending = ctx.data_mut(|data| data.remove_temp::<Option<egui::LayerId>>(marker).flatten());
    let (tab, pressed) = ctx.input(|i| (i.key_pressed(egui::Key::Tab), i.pointer.any_pressed()));
    if pass.stage
        || pressed
        || (!tab && pending.is_none())
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return;
    }
    let layout = pass.layout.as_ref();
    let block = match state.live_key_owner() {
        Some(PopupNode::Host(id)) => state.popups.host_tab_block(id, layout),
        Some(PopupNode::Plugin(id)) => {
            let Some((scope, rank)) = state.popups.plugin_scope_and_rank(id) else {
                return;
            };
            (*scope != PopupScope::Window
                && PopupManager::is_scope_visible(scope, layout)
                && pass
                    .plugins
                    .iter()
                    .any(|seed| seed.id == id && seed.covers_scope))
            .then(|| super::popup_render::window_cover(id, rank).block)
        }
        None => None,
    };
    if let Some(layer) = block.filter(|layer| tab || pending == Some(*layer)) {
        if tab {
            ctx.data_mut(|data| data.insert_temp(marker, Some(layer)));
        }
        ctx.memory_mut(|m| m.sync_top_modal_layer(Some(layer)));
    }
}
