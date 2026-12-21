use crate::adapters::ui::input::key_level::{KeyLevel, PathLevels};
use crate::adapters::ui::input::key_path::{
    levels_from, popup_place, scope_level, start_scope_levels,
};
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::{PopupInputAddress, PopupManager, PopupScope};
use crate::core::CoreState;
use crate::state::MainViewState;
use crate::state::focusing::focus_node::FocusNode;
use tasty_core::{NodeAddress, NodeKind, TreeNodeId};
use tasty_model::NodeKey;

#[derive(Clone)]
pub(super) enum Position {
    Popup(PopupInputAddress),
    Draft(crate::state::attach_pending::PendingId, NodeKey),
    Layout(TreeNodeId, NodeAddress, Option<u32>),
    Window(NodeKey),
    Engine,
}

impl Position {
    pub(super) fn level(&self) -> Option<KeyLevel> {
        match self {
            Self::Popup(_) => None,
            Self::Draft(..) => Some(KeyLevel::Surface),
            Self::Layout(id, ..) => match id.kind() {
                NodeKind::Surface => Some(KeyLevel::Surface),
                NodeKind::Tab => Some(KeyLevel::Tab),
                NodeKind::Pane => Some(KeyLevel::Pane),
                NodeKind::Workspace => Some(KeyLevel::Workspace),
                NodeKind::PaneSplit | NodeKind::SurfaceSplit => None,
            },
            Self::Window(_) => Some(KeyLevel::Window),
            Self::Engine => Some(KeyLevel::Engine),
        }
    }

    pub(super) fn key(&self) -> Option<NodeKey> {
        match self {
            Self::Popup(address) => Some(address.key()),
            Self::Draft(_, key) => Some(*key),
            Self::Layout(node, ..) => Some(node.key()),
            Self::Window(key) => Some(*key),
            Self::Engine => None,
        }
    }

    pub(super) fn scope(&self) -> Option<PopupScope> {
        match self {
            Self::Popup(address) => Some(address.scope().clone()),
            Self::Window(_) => Some(PopupScope::Window),
            Self::Layout(id, _, Some(domain)) => match id.kind() {
                NodeKind::Surface => Some(PopupScope::Surface(*domain)),
                NodeKind::Tab => Some(PopupScope::Tab(*domain)),
                NodeKind::Pane => Some(PopupScope::Pane(*domain)),
                NodeKind::Workspace => Some(PopupScope::Workspace(*domain)),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn popup(&self) -> Option<PopupNode> {
        match self {
            Self::Popup(address) => Some(address.node()),
            _ => None,
        }
    }

    pub(super) fn is_live(
        &self,
        core: &CoreState,
        popups: &PopupManager,
        window: NodeKey,
        drafts: &[crate::state::attach_pending::Entry],
    ) -> bool {
        match self {
            Self::Popup(address) => popups.input_address_is_live(address),
            Self::Draft(id, key) => drafts
                .iter()
                .any(|draft| draft.id == *id && draft.input_key.get() == *key),
            Self::Layout(id, address, _) => core.node_at(address, id.key()) == Some(*id),
            Self::Window(key) => *key == window,
            Self::Engine => true,
        }
    }
}

/// Positions are captured once. Checking a position never asks the tree to recompute an index.
pub(crate) struct KeyPath {
    pub(super) positions: Vec<Position>,
    levels: PathLevels,
    pub(super) layout_index: std::sync::Arc<tasty_core::TreeIndex>,
}

impl KeyPath {
    pub(crate) fn capture(state: &MainViewState, core: &CoreState, start: FocusNode) -> Self {
        let index = core.tree_snapshot();
        let mut positions = Vec::new();
        let notice = crate::adapters::ui::notices::restore_notice::focused_notice(&state.popups);
        let popup = match start {
            FocusNode::Popup(node) => Some(node),
            FocusNode::Stage | FocusNode::SettingsRequest => None,
            _ => notice.map(PopupNode::Host),
        };
        let branch = popup
            .map(|node| state.popups.input_branch(node))
            .unwrap_or_default();
        let draft = matches!(start, FocusNode::Surface(None))
            .then(|| state.attach_pending.selected(core, &state.navigation))
            .flatten()
            .filter(|_| popup.is_none());
        let layout = if let Some(first) = branch.first() {
            // A newly opened popup can still await its first layout publication.
            // Its runtime key remains authoritative as soon as an owner exists.
            first.layout().or_else(|| scope_key(core, first.scope()))
        } else if let Some(draft) = draft {
            positions.push(Position::Draft(draft.id, draft.input_key.get()));
            core.workspaces()
                .into_iter()
                .find(|ws| ws.id == draft.workspace)
                .and_then(|ws| ws.pane_layout().find_pane(draft.pane))
                .and_then(|p| p.tabs.iter().find(|t| t.id == draft.tab))
                .map(|t| t.key())
        } else if matches!(start, FocusNode::Surface(_) | FocusNode::HtmlAddress(_))
            && popup.is_none()
        {
            selected_key(state, core, start)
        } else {
            None
        };
        positions.extend(branch.into_iter().map(Position::Popup));
        if let Some(start) = layout
            && let Some(nodes) = index.addressed_path(start)
        {
            positions.extend(
                nodes
                    .into_iter()
                    .map(|(id, address)| Position::Layout(id, address, core.domain_id_of(id))),
            );
        }
        positions.push(Position::Window(state.window_key.get()));
        positions.push(Position::Engine);
        // The popup cover rules still omit covered levels during this stage.
        let allowed = match start {
            FocusNode::Popup(node) => popup_place(state, node)
                .filter(|place| !place.expanded)
                .map(|place| levels_from(scope_level(&place.scope), !place.covers))
                .unwrap_or_default(),
            _ => start_scope_levels(state, core, start),
        };
        // A popup bound to a concrete layout ancestor may have the same persisted scope
        // id as a node on another workspace. Only the actual common ancestors can bind.
        let command_branch = popup.and_then(|_| {
            let selected = selected_key(
                state,
                core,
                FocusNode::Surface(state.focused_surface_id(core)),
            )?;
            index.addressed_path(selected)
        });
        let levels = positions
            .iter()
            .filter(|position| match (position, &command_branch) {
                (Position::Layout(node, ..), Some(command)) => {
                    command.iter().any(|(selected, _)| selected == node)
                }
                _ => true,
            })
            .filter_map(Position::level)
            .filter(|level| allowed.contains(level))
            .fold(PathLevels::engine_only(), PathLevels::with);
        Self {
            positions,
            levels,
            layout_index: index,
        }
    }

    pub(super) fn from_layout(
        state: &MainViewState,
        core: &CoreState,
        start: NodeKey,
    ) -> Option<Self> {
        let layout_index = core.tree_snapshot();
        let mut positions = layout_index
            .addressed_path(start)?
            .into_iter()
            .map(|(id, address)| Position::Layout(id, address, core.domain_id_of(id)))
            .collect::<Vec<_>>();
        positions.push(Position::Window(state.window_key.get()));
        positions.push(Position::Engine);
        let levels = positions
            .iter()
            .filter_map(Position::level)
            .fold(PathLevels::engine_only(), PathLevels::with);
        Some(Self {
            positions,
            levels,
            layout_index,
        })
    }

    /// The window node alone, for a pointer event whose hit is the window (a modal, or no layout node).
    pub(super) fn window(state: &MainViewState, core: &CoreState) -> Self {
        let positions = vec![Position::Window(state.window_key.get()), Position::Engine];
        let levels = positions
            .iter()
            .filter_map(Position::level)
            .fold(PathLevels::engine_only(), PathLevels::with);
        Self {
            positions,
            levels,
            layout_index: core.tree_snapshot(),
        }
    }

    pub(crate) fn owner_at(&self, level: KeyLevel) -> Option<(NodeKey, PopupScope)> {
        let position = self.positions.iter().find(|p| p.level() == Some(level))?;
        Some((position.key()?, position.scope()?))
    }

    pub(crate) fn popup_nodes(&self) -> impl Iterator<Item = PopupNode> + '_ {
        self.positions.iter().filter_map(Position::popup)
    }

    /// 바깥 단축키는 편집을 시도한 팝업부터 이 누름의 경로에 남은 순서로만 실행한다.
    pub(crate) fn popup_edit_bindings(
        &self,
        popup: PopupNode,
        matching: &crate::adapters::ui::input::key_level::BindingMatches,
    ) -> Option<crate::adapters::ui::input::key_level::PopupEditBindings> {
        use crate::adapters::ui::input::key_level::{BindingSite, PopupEditBindings};
        let start = self
            .positions
            .iter()
            .position(|p| p.popup() == Some(popup))?;
        let owner = self.positions[start].key()?;
        let sites = self.positions[start..]
            .iter()
            .filter_map(|p| match p.popup() {
                Some(PopupNode::Plugin(id)) => Some(BindingSite::Popup(id)),
                _ => p
                    .level()
                    .filter(|&level| self.levels.contains(level))
                    .map(BindingSite::Level),
            })
            .filter(|&site| matching.matches(site))
            .collect();
        Some(PopupEditBindings { owner, sites })
    }

    pub(crate) fn binding_levels(&self) -> impl Iterator<Item = KeyLevel> + '_ {
        self.positions
            .iter()
            .filter_map(Position::level)
            .filter(|&level| self.levels.contains(level))
    }

    pub(crate) fn levels(&self) -> PathLevels {
        self.levels
    }
}

fn scope_key(core: &CoreState, scope: &PopupScope) -> Option<NodeKey> {
    match *scope {
        PopupScope::Window => None,
        PopupScope::Workspace(id) => core.node_of_workspace(id),
        PopupScope::Pane(id) => core.node_of_pane(id),
        PopupScope::Tab(id) => core.node_of_tab(id),
        PopupScope::Surface(id) => core.node_of_surface(id),
    }
    .map(TreeNodeId::key)
}

pub(crate) fn selected_key(
    state: &MainViewState,
    core: &CoreState,
    start: FocusNode,
) -> Option<NodeKey> {
    let workspace = core.workspace_at(state.active_workspace_index(core))?;
    let pane = match state.focused_pane(core) {
        Some(pane) => pane,
        None => return Some(workspace.key()),
    };
    let Some(tab) = pane.tabs.get(state.navigation.tab_index(pane)) else {
        return Some(pane.key());
    };
    let surface = match start {
        FocusNode::Surface(sid) => sid.or_else(|| state.command_target(core).cwd_source()),
        FocusNode::HtmlAddress(sid) => Some(sid),
        _ => None,
    };
    let Some(sid) = surface else {
        return Some(tab.key());
    };
    core.tree_snapshot()
        .surface_in_tab(tab.key(), sid)
        .or_else(|| core.node_of_surface(sid))
        .map(TreeNodeId::key)
}
