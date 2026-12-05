//! 메인 창 키 경로의 노드 목록과 단계 4 수신자 판정. 사건 시점 상태(포커스 노드, 팝업 선언·표시 상태, 노드
//! 키맵, surface 내용)로 출발 노드에서 engine 앞까지의 목록을 만들고 `route_key`에 넘긴다. 메인 창 view(단계 4),
//! App plugin 판정 게이트, 시험 대역이 같은 함수를 부른다. 규칙: `docs/architecture/input-layer.md`의 "키 경로와
//! 수신자".

use winit::keyboard::{Key, ModifiersState};

use super::edit_key::EditBindings;
use super::key_class::{KeyClass, KeyEventValue, classify_key};
use super::key_level::{BindingMatches, BindingPlan, PathLevels};
use super::key_level::{FieldLevel, KEYBINDING_LEVELS, KeyLevel, NumericAxis, numeric_axis_level};
use super::key_route::{
    AttachedNode, AttachedPopup, KeyNode, KeyReceiver, PopupFold, PopupKeyNode, RouteKey, Routed,
    ScopeContent, ScopeKeyNode, route_key, text_edit_builtin,
};
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard};
use crate::input::tree::dispatch::LayoutAccess;
use crate::input::tree::{
    KeyPath, SurfaceKeyHandler, WindowAccess, route_window_key, surface_handler,
};
use crate::runtime::engine_read::EngineRead;
use crate::settings::KeybindingSettings;
use crate::state::MainViewState;
use crate::state::focus_node::FocusNode;

/// 단계 4의 결과. 지금 경로로 남는 사건은 `Current`다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyDecision {
    #[default]
    Current,
    Path(Routed),
}

/// The receiver and the binding candidates that the event reached before its fallback.
#[derive(Default)]
pub(crate) struct SettledKey {
    pub(crate) decision: KeyDecision,
    pub(crate) bindings: BindingPlan,
}

#[cfg(test)]
pub(crate) fn settle_key(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    value: &KeyEventValue<'_>,
    replay_edit: bool,
    egui_surface: bool,
) -> SettledKey {
    PreparedKey::capture(state, engine, value, replay_edit, egui_surface, |_, _| {
        Default::default()
    })
    .resolve(WindowAccess::Query(state), LayoutAccess::Read(engine))
}

pub(crate) enum PreparedKey {
    Settled(SettledKey),
    Branch(KeyHandlers),
}

pub(crate) struct KeyHandlers {
    path: KeyPath,
    nodes: Vec<KeyNode>,
    key: RouteKey,
    edits: EditBindings,
    matching: BindingMatches,
    host: PathLevels,
    target: crate::state::command_target::CommandTarget,
    surface: Option<(tasty_model::NodeKey, SurfaceKeyHandler)>,
}

impl PreparedKey {
    pub(crate) fn capture(
        state: &MainViewState,
        engine: &EngineRead<'_>,
        value: &KeyEventValue<'_>,
        replay_edit: bool,
        egui_surface: bool,
        plugins: impl FnOnce(&Key, &KeyPath) -> BindingMatches,
    ) -> Self {
        let start = super::key_path::key_start_node(state, engine);
        if settings_latch_ends(state, engine, value) {
            return Self::Settled(SettledKey {
                decision: settings_latch_decision(),
                ..Default::default()
            });
        }
        let path = KeyPath::capture(state, engine, start);
        let Some((key, nodes, lookup)) =
            window_path_key(state, engine, value, replay_edit, egui_surface, &path)
        else {
            return Self::Settled(SettledKey {
                decision: KeyDecision::Current,
                ..Default::default()
            });
        };
        let edits =
            EditBindings::from_settings(&engine.settings.keybindings).with_judged(replay_edit);
        let host = PathLevels::from_levels(window_matches(state, engine, &lookup, value.mods));
        let mut matching = plugins(&lookup, &path);
        matching.levels = host.toward_root().fold(matching.levels, PathLevels::with);
        let target = state.command_target(engine);
        let surface = surface_handler(&path, engine);
        Self::Branch(KeyHandlers {
            path,
            nodes,
            key,
            edits,
            matching,
            host,
            target,
            surface,
        })
    }

    pub(crate) fn resolve(self, window: WindowAccess<'_>, layout: LayoutAccess<'_>) -> SettledKey {
        let Self::Branch(plan) = self else {
            let Self::Settled(settled) = self else {
                unreachable!()
            };
            return settled;
        };
        let (routed, mut bindings) = route_window_key(
            window,
            layout,
            &plan.path,
            plan.surface,
            &plan.nodes,
            plan.key,
            &plan.edits,
            &plan.matching,
        );
        bindings.host = plan.host;
        bindings.target = plan.target;
        SettledKey {
            decision: KeyDecision::Path(routed),
            bindings,
        }
    }
}
/// 메인 창 키 사건 하나의 단계 4([`settle_key`]의 수신자). 제품은 [`settle_key`] 하나를 쓰고, 시험이 수신자만 읽는다.
#[cfg(test)]
pub(crate) fn window_key_decision(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    value: &KeyEventValue<'_>,
    replay_edit: bool,
    egui_surface: bool,
) -> KeyDecision {
    settle_key(state, engine, value, replay_edit, egui_surface).decision
}

/// 이 누름이 설정 열기 요청 래치 노드(출발 노드 `FocusNode::SettingsRequest`)에서 끝나는지. 뗌은 지금 경로다.
fn settings_latch_ends(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    value: &KeyEventValue<'_>,
) -> bool {
    value.pressed
        && crate::adapters::ui::input::key_path::key_start_node(state, engine)
            == FocusNode::SettingsRequest
}

/// 경로 키의 단계 4 수신자. 지금 경로로 남는 사건은 `None` 이다. 단계 6 편집 대상과 단계 8 붙여넣기 대상이 읽는다.
pub(crate) fn path_receiver(decision: KeyDecision) -> Option<KeyReceiver> {
    match decision {
        KeyDecision::Path(routed) => Some(routed.receiver),
        KeyDecision::Current => None,
    }
}

/// 단계 4 수신자가 설정 열기 요청 래치 노드인지. 단계 6(편집 판정)·단계 11(래치 끝, Esc 적용)이 같은 판정 값으로
/// 읽는다.
pub(crate) fn settings_latch_receives(decision: KeyDecision) -> bool {
    matches!(
        decision,
        KeyDecision::Path(Routed {
            receiver: KeyReceiver::SettingsRequest,
            ..
        })
    )
}

/// 설정 열기 요청 래치 중 누름의 단계 4. 출발 노드(`FocusNode::SettingsRequest`)가 그 키를 끝낸다. 경로에 다른
/// 노드가 없어 level 은 engine 뿐이지만 단축키 단계로 가지 않으므로 후보를 보지 않는다.
fn settings_latch_decision() -> KeyDecision {
    KeyDecision::Path(Routed {
        receiver: KeyReceiver::SettingsRequest,
        levels: super::key_level::PathLevels::engine_only(),
        escape: false,
    })
}

/// egui 사건으로 들어온 bare Esc 누름(debug 주입)의 단계 4. winit 키와 같은 순서로 래치 중이면 래치 노드가 받고,
/// 아니면 포커스 노드에서 시작한 경로의 Esc 수신자다(`route_escape`). 부르는 곳이 debug 주입과 시험뿐이다.
#[cfg(any(debug_assertions, test))]
pub(crate) fn bare_escape_decision(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    egui_surface: bool,
) -> KeyDecision {
    if crate::adapters::ui::input::key_path::key_start_node(state, engine)
        == FocusNode::SettingsRequest
    {
        return settings_latch_decision();
    }
    let key = RouteKey {
        key: Some(egui::Key::Escape),
        modifiers: egui::Modifiers::NONE,
        super_held: false,
    };
    let lookup = Key::Named(winit::keyboard::NamedKey::Escape);
    let mods = ModifiersState::empty();
    let branch = KeyPath::capture(
        state,
        engine,
        super::key_path::key_start_node(state, engine),
    );
    let path = window_key_path(
        state,
        engine,
        key,
        &lookup,
        mods,
        egui_surface,
        false,
        &branch,
    );
    let edits = EditBindings::from_settings(&engine.settings.keybindings);
    let matching = window_matches(state, engine, &lookup, mods);
    KeyDecision::Path(
        route_window_key(
            WindowAccess::Query(state),
            LayoutAccess::Read(engine),
            &branch,
            surface_handler(&branch, engine),
            &path,
            key,
            &edits,
            &BindingMatches {
                levels: PathLevels::from_levels(matching),
                ..Default::default()
            },
        )
        .0,
    )
}

fn window_matches(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    lookup: &Key,
    mods: ModifiersState,
) -> Vec<KeyLevel> {
    matching_levels(
        &engine.settings.keybindings,
        explorer_key_use(state, engine, lookup, mods),
        engine.settings.general.workspace_categories_enabled,
        lookup,
        mods,
    )
}

/// 시험: 창이 지금 상태에서 정한 App plugin 게이트([`settle_key`]).
#[cfg(test)]
pub(crate) fn plugin_key_gate_open(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    value: &KeyEventValue<'_>,
) -> bool {
    let egui_surface = focused_surface_takes_egui(state, engine);
    let plan = PreparedKey::capture(state, engine, value, false, egui_surface, |_, _| {
        BindingMatches {
            levels: PathLevels::all(),
            popups: Vec::new(),
        }
    });
    match plan
        .resolve(WindowAccess::Query(state), LayoutAccess::Read(engine))
        .decision
    {
        KeyDecision::Current => !state.window_keys_to_overlay(),
        KeyDecision::Path(routed) => matches!(routed.receiver, KeyReceiver::Shortcut { .. }),
    }
}

/// 편집 키 하나가 지금 포커스 노드에서 닿는 경로 끝 surface. plugin surface 편집 보류의 대상이 아직 키를 받는지(App
/// 보류 정리)와 지금 경로로 남는 사건의 plugin surface 편집 대상이 읽는다. 노드 목록은 키 사건과 같은 함수
/// (`window_key_path`)이고, 그 키는 egui 키가 없는 수식키 없는 편집 누름으로 본다: `Text` 노드는 쓰고 `Keys`·`None`
/// 팝업은 경로 위로 넘긴다(`RouteKey::consumed_by`). 단축키 후보는 보지 않는다. 덮인 surface·무대·래치면 없다.
pub(crate) fn edit_key_surface(state: &MainViewState, engine: &EngineRead<'_>) -> Option<u32> {
    let key = RouteKey {
        key: None,
        modifiers: egui::Modifiers::NONE,
        super_held: false,
    };
    let lookup = Key::Unidentified(winit::keyboard::NativeKey::Unidentified);
    let egui_surface = focused_surface_takes_egui(state, engine);
    let branch = KeyPath::capture(
        state,
        engine,
        super::key_path::key_start_node(state, engine),
    );
    let path = window_key_path(
        state,
        engine,
        key,
        &lookup,
        ModifiersState::empty(),
        egui_surface,
        true,
        &branch,
    );
    let edits = EditBindings::from_settings(&engine.settings.keybindings).with_judged(true);
    match route_window_key(
        WindowAccess::Query(state),
        LayoutAccess::Read(engine),
        &branch,
        surface_handler(&branch, engine),
        &path,
        key,
        &edits,
        &Default::default(),
    )
    .0
    .receiver
    {
        KeyReceiver::Surface(sid) => Some(sid),
        _ => None,
    }
}

/// 포커스 surface 가 egui 로 입력을 받는 host 위젯(registry `consumes_egui_input`)인지.
pub(crate) fn focused_surface_takes_egui(state: &MainViewState, engine: &EngineRead<'_>) -> bool {
    state
        .focused_surface_type(engine)
        .kind_capability(engine, |d| d.consumes_egui_input)
}

/// native WebView 가 넘긴 키를 받은 surface 가 막는지(창 전체 차단은 빼고). 키는 포커스 노드 하나에서 시작하므로 받은
/// surface 가 창의 키 쥘 곳(`key_focus::webview_key_holder_of`)이 아니면 막는다. 덮인 surface 는 포커스 노드가 될 수
/// 없으므로 덮음도 이 비교 안에 든다. 호출자는 포커스를 정규화한 뒤 부른다(`webview_keys::forwarded_key_gate_open`).
pub(crate) fn received_key_blocked(
    state: &MainViewState,
    core: &crate::core::CoreState,
    sid: u32,
) -> bool {
    crate::state::key_focus::webview_key_holder_of(
        state.focus_node(core),
        crate::adapters::ui::restore_notice::has_keyboard_focus(&state.popups),
    ) != Some(sid)
}

/// 경로 키면 그 키와 노드 목록, 단축키 조회 키.
fn window_path_key(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    value: &KeyEventValue<'_>,
    replay_edit: bool,
    egui_surface: bool,
    branch: &KeyPath,
) -> Option<(RouteKey, Vec<KeyNode>, Key)> {
    let lookup = tasty_key_match::shortcut_lookup_key(value.logical, &value.physical, value.mods);
    match classify_key(value) {
        KeyClass::Current(_) => None,
        KeyClass::Path(key) => {
            let path = window_key_path(
                state,
                engine,
                key,
                &lookup,
                value.mods,
                egui_surface,
                replay_edit,
                branch,
            );
            Some((key, path, lookup))
        }
    }
}

/// 포커스 노드에서 engine 앞까지의 노드. 범위 노드는 경로 level과 같은 값(`key_path::start_scope_levels`)으로
/// 만든다. 덮는 팝업은 덮은 범위의 부모로, 펼친 팝업과 무대는 engine 으로 잇는다.
pub(crate) fn window_key_path(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    key: RouteKey,
    lookup: &Key,
    mods: ModifiersState,
    egui_surface: bool,
    replay_edit: bool,
    branch: &KeyPath,
) -> Vec<KeyNode> {
    use crate::adapters::ui::input::key_path::key_start_node;
    let kb = &engine.settings.keybindings;
    let notice = crate::adapters::ui::restore_notice::focused_notice(&state.popups);
    let start = key_start_node(state, engine);
    let mut scopes = branch
        .binding_levels()
        .filter(|level| *level != KeyLevel::Engine)
        .map(|level| {
            KeyNode::Scope(ScopeKeyNode {
                level,
                content: ScopeContent::None,
                attached: attached_popups(state, branch, level),
            })
        })
        .collect::<Vec<_>>();
    let first = match (start, notice) {
        (FocusNode::SettingsRequest, _) => return Vec::new(),
        (FocusNode::Stage, _) => KeyNode::Stage {
            exit: crate::shortcuts::matches_any_binding(&kb.fullscreen_stage_exit, lookup, mods),
        },
        (FocusNode::Popup(_), _) => {
            let mut popups = branch
                .popup_nodes()
                .filter_map(|node| popup_key_node(state, node, key, kb).map(KeyNode::Popup))
                .collect::<Vec<_>>();
            popups.append(&mut scopes);
            return popups;
        }
        (_, Some(iid)) => KeyNode::Notice(iid),
        (FocusNode::Tutorial, None) => KeyNode::Tutorial,
        (FocusNode::HtmlAddress(sid), None) => KeyNode::HtmlAddress {
            sid,
            keymap: crate::view::main::address_keymap_receives(kb, lookup, mods),
        },
        (FocusNode::Surface(Some(sid)), None) => {
            if let Some(KeyNode::Scope(surface)) = scopes.first_mut() {
                surface.content =
                    surface_content(state, engine, sid, key, egui_surface, replay_edit);
            }
            return scopes;
        }
        (FocusNode::Surface(None), None) => return scopes,
    };
    scopes.insert(0, first);
    scopes
}

/// 이 level 범위 노드에 붙은 팝업(host·plugin 을 한 z 순서로, 최상단 먼저): 그 level 범위에 놓인 보이는 비덮음
/// 인스턴스(`MainViewState::attached_popup_nodes`) 가운데 범위가 명령 대상의 같은 level 노드인 것. 경로의 범위 노드가
/// 명령 대상의 조상이므로(`key_path::popup_scope_levels`) 같은 대상으로 고른다.
fn attached_popups(state: &MainViewState, branch: &KeyPath, level: KeyLevel) -> Vec<AttachedPopup> {
    let Some((owner, scope)) = branch.owner_at(level) else {
        return Vec::new();
    };
    let mut found = state
        .attached_popup_nodes(owner, &scope)
        .map(|(node, z, escape)| (z, node, escape))
        .collect::<Vec<_>>();
    found.sort_by_key(|(z, _, _)| std::cmp::Reverse(*z));
    let mut attached: Vec<AttachedPopup> = found
        .into_iter()
        .map(|(_, node, escape)| AttachedPopup {
            node: AttachedNode::Popup(node),
            escape,
        })
        .collect();
    // 직전 패스에 그린 tutorial 말풍선은 Window 에 붙은 비덮음 노드다(목록 맨 끝). 쓰지 않은 Esc 는 튜토리얼을 끝낸다.
    if level == KeyLevel::Window && state.tutorial.callout_drawn {
        attached.push(AttachedPopup {
            node: AttachedNode::Tutorial,
            escape: PopupEscape::Close,
        });
    }
    attached
}

/// 팝업 노드의 선언·표시 상태와 노드 키맵 수신 판정.
fn popup_key_node(
    state: &MainViewState,
    node: PopupNode,
    key: RouteKey,
    kb: &KeybindingSettings,
) -> Option<PopupKeyNode> {
    let place = crate::adapters::ui::input::key_path::popup_place(state, node)?;
    match node {
        PopupNode::Host(iid) => {
            let p = state.popups.instance(iid)?;
            Some(host_popup_key_node(
                p,
                key,
                Some(kb),
                place.expanded,
                place.covers,
            ))
        }
        PopupNode::Plugin(id) => {
            let (keyboard, escape) = state
                .plugin_popup_key_decls
                .get(&id)
                .copied()
                .unwrap_or((PopupKeyboard::Text, PopupEscape::Close));
            Some(PopupKeyNode {
                node,
                keyboard,
                escape,
                fold: if place.expanded {
                    PopupFold::Expanded
                } else {
                    PopupFold::Fits
                },
                keymap: false,
                covers: place.covers,
            })
        }
    }
}

/// host 팝업 인스턴스의 경로 노드. `expanded`·`covers` 는 사건 시점 표시 상태다. `kb` 가 없는 창(별도 창)에는 find
/// 키맵을 쓰는 팝업(검색 띠)이 없다.
fn host_popup_key_node(
    p: &crate::adapters::ui::popup::PopupState,
    key: RouteKey,
    kb: Option<&KeybindingSettings>,
    expanded: bool,
    covers: bool,
) -> PopupKeyNode {
    let fold = if expanded {
        PopupFold::Expanded
    } else if p.collapsed() {
        PopupFold::Collapsed
    } else {
        PopupFold::Fits
    };
    PopupKeyNode {
        node: PopupNode::Host(p.instance),
        keyboard: p.keyboard(),
        escape: p.escape_decl(),
        fold,
        keymap: host_keymap_receives(p, key, kb),
        covers,
    }
}

/// 별도 창(설정·Preset·Plugins) 키 하나의 단계 4 수신자. 메인 창과 같은 `route_key` 가 정한다. 노드 목록은 사건 시점
/// 노드가 팝업이면 그 팝업(`popup`)이고, 그 위에 창 범위 노드가 온다. 창 범위 노드의 내용은 창 위젯
/// (`ScopeContent::Window`)이고 붙은 팝업은 그 창의 보이는 비덮음 인스턴스다(`attached`, z 최상단 먼저). 창을 덮는
/// 팝업이 노드면 창 범위 노드는 경로에 없다(메인 창의 덮은 범위와 같다): 덮인 창 위젯과 창 범위 후보는 받지 않고
/// engine level 후보만 받는다. `own` 은 이 키가 창 자체 처리의 바인딩(설정 창의 toggle_settings, engine level)에 맞는지다.
/// 별도 창은 편집 바인딩 없이 팝업을 그린다(`EditBindings::default`).
pub(crate) fn separate_window_receiver(
    popup: Option<&crate::adapters::ui::popup::PopupState>,
    attached: Vec<AttachedPopup>,
    key: RouteKey,
    own: bool,
) -> KeyReceiver {
    let mut path = Vec::with_capacity(2);
    path.extend(
        popup.map(|p| KeyNode::Popup(host_popup_key_node(p, key, None, p.expanded(), p.covers()))),
    );
    if separate_window_levels(popup).contains(KeyLevel::Window) {
        path.push(KeyNode::Scope(ScopeKeyNode {
            level: KeyLevel::Window,
            content: ScopeContent::Window,
            attached,
        }));
    }
    let matching: &[KeyLevel] = if own { &[KeyLevel::Engine] } else { &[] };
    route_key(&path, key, &EditBindings::default(), matching).receiver
}

/// 별도 창 키 경로의 level 집합: engine 과, 사건 시점 노드(`popup`, None 이면 창 위젯)가 창을 덮는 팝업이 아니면 창
/// 범위(Window). 수신자(`separate_window_receiver`)의 창 범위 노드와 단계 11 더블탭 동작 거르기
/// (`judged_event::window_tap_front`)가 이 한 값을 읽는다.
pub(crate) fn separate_window_levels(
    popup: Option<&crate::adapters::ui::popup::PopupState>,
) -> super::key_level::PathLevels {
    let levels = super::key_level::PathLevels::engine_only();
    if popup.is_none_or(|p| !p.covers()) {
        levels.with(KeyLevel::Window)
    } else {
        levels
    }
}

/// 별도 창 관리자의 창 범위 노드에 붙는 팝업(`separate_window_receiver`): 보이는 비덮음 host 인스턴스를 z 최상단
/// 먼저(`PopupManager::attached_nodes`, 별도 창의 팝업은 모두 Window 범위다).
pub(crate) fn separate_window_attached(
    popups: &crate::adapters::ui::popup::PopupManager,
) -> Vec<AttachedPopup> {
    let mut found = popups
        .attached_nodes()
        .map(|(iid, _, z, escape)| (z, iid, escape))
        .collect::<Vec<_>>();
    found.sort_by_key(|(z, _, _)| std::cmp::Reverse(*z));
    found
        .into_iter()
        .map(|(_, iid, escape)| AttachedPopup {
            node: AttachedNode::Popup(PopupNode::Host(iid)),
            escape,
        })
        .collect()
}

/// host 팝업의 활성 노드 키맵에 이 키가 맞는지. 사건 시점에 정해지는 조건(find 바인딩)만 본다.
fn host_keymap_receives(
    p: &crate::adapters::ui::popup::PopupState,
    key: RouteKey,
    kb: Option<&KeybindingSettings>,
) -> bool {
    let Some(egui_key) = key.key else {
        return false;
    };
    if p.id == crate::adapters::ui::search_bar::SEARCH_BAR_POPUP_ID {
        return kb.is_some_and(|kb| {
            crate::adapters::ui::search_bar::find_keymap_receives(
                &kb.find,
                egui_key,
                key.modifiers,
                key.super_held,
            )
        });
    }
    // 파일 피커 목록 키는 세 모드가 같은 표라 payload(메인 피커·별도 창 선택기)를 보지 않는다.
    if p.id == crate::adapters::ui::popup::file_picker::FILE_PICKER_POPUP_ID {
        return crate::adapters::ui::popup::file_picker::list_keys::list_keymap_receives(
            key.modifiers,
            egui_key,
        );
    }
    false
}

/// 포커스 surface 내용. egui surface(explorer·dag graph)는 입력칸이 활성일 때 그 입력칸이 쓰는 키를 받는다.
/// 그 밖의 surface 는 조상 바인딩에 양보하고 남은 키를 받는다(터미널 PTY·mesh·WebView).
fn surface_content(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    sid: u32,
    key: RouteKey,
    egui: bool,
    replay_edit: bool,
) -> ScopeContent {
    if !egui {
        return ScopeContent::Yielding(sid);
    }
    let typing = crate::shortcuts::focused_explorer_typing(state, engine);
    let edits = EditBindings::from_settings(&engine.settings.keybindings).with_judged(replay_edit);
    let takes = typing
        && (key.consumed_by(PopupKeyboard::Text, &edits)
            || key.key.is_some_and(|k| text_edit_builtin(k, key.modifiers)));
    ScopeContent::Egui { sid, takes }
}

/// 사건 시점 탐색기 키 사용: 탐색기가 포커스인지, 이 키로 주소 확인을 버리는지, 선택 해제 바인딩을 쓰는지. 판정은
/// 실행부가 거절하는 조건과 같은 함수다(`shortcuts::explorer_cancels_address_check`·`explorer_takes_clear_selection`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExplorerKeyUse {
    pub(crate) focused: bool,
    draft_explorer: bool,
    address_band: bool,
    pub(crate) cancels_address_check: bool,
    pub(crate) clears_selection: bool,
}

fn explorer_key_use(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    key: &Key,
    mods: ModifiersState,
) -> ExplorerKeyUse {
    let target = state.command_target(engine);
    let draft = target
        .draft
        .and_then(|id| state.attach_pending.waiting_entry(engine, id));
    let draft_explorer = draft.is_some_and(|entry| entry.kind == "explorer");
    let address_band = draft.is_some_and(|entry| {
        engine
            .surface_registry
            .get(&entry.kind)
            .is_some_and(|def| def.capabilities.address_band)
    }) || target.surface_id().is_some_and(|sid| {
        !engine.is_mirror_surface(sid)
            && engine
                .find_surface_by_id(sid)
                .and_then(|s| s.remote_webview())
                .is_some_and(|s| s.capabilities().address_band)
    });
    let focused = crate::shortcuts::focused_explorer_surface_id(state, engine).is_some();
    ExplorerKeyUse {
        focused,
        draft_explorer,
        address_band,
        cancels_address_check: crate::shortcuts::explorer_cancels_address_check(
            state, engine, key, mods,
        ),
        clears_selection: crate::shortcuts::explorer_takes_clear_selection(state, engine),
    }
}

/// 이 키에 맞는 host 단축키 후보의 level(경로 필터 전). 메인 창 단축키 단계가 부르지 않는 필드(설정 창 코드
/// 영역 키, 무대 종료 키는 무대 노드가 본다)와, 탐색기가 포커스가 아닐 때의 탐색기 키는 후보가 아니다. 탐색기가 쓰지
/// 않는 선택 해제는 후보가 아니고, 주소 확인을 버리는 Esc(바인딩이 아닌 고정 키)는 surface level 후보다.
pub(crate) fn matching_levels(
    kb: &KeybindingSettings,
    explorer: ExplorerKeyUse,
    categories: bool,
    key: &Key,
    mods: ModifiersState,
) -> Vec<KeyLevel> {
    let mut out = Vec::new();
    if explorer.cancels_address_check {
        out.push(KeyLevel::Surface);
    }
    for (field, level) in KEYBINDING_LEVELS {
        let FieldLevel::Level(level) = level else {
            continue;
        };
        if matches!(
            *field,
            "code_area_apply" | "code_area_cancel" | "fullscreen_stage_exit"
        ) || (field.starts_with("explorer_")
            && !(explorer.focused
                || explorer.draft_explorer
                || (*field == "explorer_focus_address" && explorer.address_band)))
            || (*field == "explorer_clear_selection" && !explorer.clears_selection)
        {
            continue;
        }
        let hit = if *field == "script_bindings" {
            kb.script_bindings
                .iter()
                .any(|b| tasty_key_match::matches_binding(&b.combo, key, mods))
        } else {
            kb.get_bindings(field)
                .is_some_and(|b| crate::shortcuts::matches_any_binding(b, key, mods))
        };
        if hit && !out.contains(level) {
            out.push(*level);
        }
    }
    if let Some(axis) = numeric_axis_for(kb, categories, key, mods) {
        let level = numeric_axis_level(axis);
        if !out.contains(&level) {
            out.push(level);
        }
    }
    out
}

/// 숫자 전환 단계(`handle_numeric_switch_shortcuts`)가 이 키로 전환할 축.
fn numeric_axis_for(
    kb: &KeybindingSettings,
    categories: bool,
    key: &Key,
    mods: ModifiersState,
) -> Option<NumericAxis> {
    use tasty_key_match::matches_binding;
    let individual = KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER;
    let hit = |next: &str, prev: &str, slots: &[String]| {
        matches_binding(next, key, mods)
            || matches_binding(prev, key, mods)
            || slots
                .iter()
                .any(|c| !c.is_empty() && matches_binding(c, key, mods))
    };
    if kb.tab_switch_modifier == individual
        && hit(
            kb.tab_next_key(),
            kb.tab_prev_key(),
            &kb.tab_switch_slot_keys,
        )
    {
        return Some(NumericAxis::Tab);
    }
    if kb.workspace_switch_modifier == individual
        && hit(
            kb.workspace_next_key(),
            kb.workspace_prev_key(),
            &kb.workspace_switch_slot_keys,
        )
    {
        return Some(NumericAxis::Workspace);
    }
    if kb.category_switch_modifier == individual
        && categories
        && hit(
            kb.category_next_key(),
            kb.category_prev_key(),
            &kb.category_switch_slot_keys,
        )
    {
        return Some(NumericAxis::Category);
    }
    let Key::Character(c) = key else {
        return None;
    };
    let ch = c.as_str();
    let (alt, option) = tasty_key_match::token_axes(mods);
    use crate::adapters::ui::switch_overlay::{SwitchTarget, switch_target_for};
    let (axis, next, prev, slots) =
        match switch_target_for(kb, mods.control_key(), mods.shift_key(), alt, option)? {
            SwitchTarget::Tab => (
                NumericAxis::Tab,
                kb.tab_next_key(),
                kb.tab_prev_key(),
                &kb.tab_switch_slot_keys.as_slice(),
            ),
            SwitchTarget::Workspace => (
                NumericAxis::Workspace,
                kb.workspace_next_key(),
                kb.workspace_prev_key(),
                &kb.workspace_switch_slot_keys.as_slice(),
            ),
            SwitchTarget::Category if categories => (
                NumericAxis::Category,
                kb.category_next_key(),
                kb.category_prev_key(),
                &kb.category_switch_slot_keys.as_slice(),
            ),
            SwitchTarget::Category => return None,
        };
    (ch == next || ch == prev || slots.iter().any(|k| k == ch)).then_some(axis)
}

#[cfg(test)]
#[path = "key_nodes_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "explorer_escape_tests.rs"]
mod explorer_escape_tests;
