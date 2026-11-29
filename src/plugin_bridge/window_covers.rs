//! 메인 창의 창 덮개 후보(창 하한 후보). host 관리자와 plugin 인스턴스를 한 집합으로 모은다. 패스 시작 보정
//! (`PopupManager::release_closed_focus`)이 egui 내부 패스마다 이 집합으로 그 패스의 창 하한을 정한다.
//!
//! 후보의 입력은 프레임마다 그리기 전에 둔다(`prepare`·`prepare_stage`): 그리는 화면, 보임을 판정할 이번 프레임
//! 레이아웃, plugin 인스턴스 사본. plugin 매니저는 프레임 안에서 바뀌지 않으므로 사본은 프레임마다 한 번 뜬다. 창
//! 결속·펼침은 판정하는 순간의 창 상태를 읽는다.

use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::focus::WindowCover;
use crate::adapters::ui::popup::{PopupManager, PopupScope};
use crate::state::RequestContext;
use tasty_host_plugin::manager::PopupInstance;
use tasty_plugin_manifest::PopupScopeDecl;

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
    z: u64,
    decl: PopupScopeDecl,
    /// 선언과 결속 대상으로 정한 논리 범위. 대상이 없으면 그리지 않는다.
    logical: Option<PopupScope>,
    covers_scope: bool,
}

/// 일반 프레임의 후보 입력을 둔다. 그리기 전에 부른다.
pub(crate) fn prepare<'a>(
    state: &mut RequestContext,
    layout: Option<LayoutContext>,
    instances: impl Iterator<Item = (u64, &'a PopupInstance)>,
) {
    state.cover_pass = CoverPass {
        stage: false,
        layout,
        plugins: instances
            .map(|(id, inst)| PluginSeed {
                id,
                z: inst.z_seq,
                decl: inst.contribute.scope,
                logical: super::popup_scope::popup_scope(inst.contribute.scope, inst.scope_surface),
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
/// 덮는(선언 `covers_scope` 또는 펼침) 인스턴스다. 그리기의 배치(`popup_render::place_visible`)와 같은 판정이다.
pub(crate) fn window_covers(state: &RequestContext) -> Vec<WindowCover> {
    let pass = &state.cover_pass;
    if pass.stage {
        return Vec::new();
    }
    let layout = pass.layout.as_ref();
    let expanded = state.popups.plugin_expanded();
    let plugin = pass.plugins.iter().filter_map(|seed| {
        let logical = seed.logical.as_ref()?;
        let shown =
            super::popup_scope::drawn_in_window(&state.plugin_window_popups, seed.id, seed.decl)
                && PopupManager::is_scope_visible(logical, layout);
        let expands = expanded.contains(&seed.id);
        let on_window = expands || *logical == PopupScope::Window;
        (shown && on_window && (seed.covers_scope || expands))
            .then(|| super::popup_render::window_cover(seed.id, seed.z))
    });
    state
        .popups
        .host_window_covers(layout)
        .chain(plugin)
        .collect()
}
