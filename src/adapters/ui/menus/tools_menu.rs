//! 사이드바 도구 메뉴. 본체 항목과 활성 플러그인의 도구 항목을 표시한다.
//! 플러그인 이벤트·팝업 요청은 큐에 넣고 surface 열기는 입력 때 정한 pane을 대상으로 한다.

use crate::adapters::ui::popup::{self, PopupChoice, PopupPayload};
use crate::i18n::t;
use crate::intent::UiIntent;
use crate::plugin::manifest::ToolAction;
use crate::plugin::tool_registry::{ToolItem, ToolRegistry};
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::state::attach_pending::PendingId;
use crate::state::attach_pending::deferred::{
    CommandSurfaceTarget, DeferredCommand, InvokedNotice,
};
use crate::state::focusing::command_target::CommandTarget;
use crate::theme;
use tasty_ui_widgets::{MenuBody, MenuBodyItem, MenuBodyRow, MenuMark};

/// 메뉴의 최상위에 보이는 내장 행 하나. 플러그인이 기여하지 않는다.
enum BuiltinEntry {
    Tool(BuiltinTool),
    /// 하위 메뉴로 여는 묶음. 누르면 펼치기만 한다.
    Group {
        label_key: &'static str,
        tools: &'static [BuiltinTool],
    },
}

/// 내장 도구 하나. `action` 으로 popup / 별도 winit 윈도우 오픈을 구분한다.
struct BuiltinTool {
    label_key: &'static str,
    action: BuiltinAction,
}

#[derive(Clone, Copy)]
pub(crate) enum BuiltinAction {
    /// 일반 popup 열기.
    Popup(&'static str),
    /// 별도 winit 윈도우 열기.
    Window(WindowKind),
    /// workspace 스코프 popup 열기. 스코프는 정의가 아니라 **여는 시점**의 활성
    /// workspace 로 정해지므로 `Popup` 과 분기가 다르다 — 이 창은 그 workspace
    /// 를 벗어나면 숨고 돌아오면 다시 뜬다.
    WorkspacePopup(&'static str),
    NewDisplay,
    ChildGraph,
    /// 파일 피커(docs/features/native-file-picker/index.md) — 단순 `Popup` 과 달리 여는 *전* 활성 workspace 의
    /// mirror 여부로 로컬/원격을 판별해 파일 피커 인스턴스 데이터를 채워야 하므로
    /// 별도 분기.
    FilePicker,
}

impl BuiltinAction {
    /// `tool.invoked`로 공개하는 도구 ID. 팝업을 여는 도구는 그 팝업의 ID다.
    pub(crate) fn tool_id(self) -> &'static str {
        match self {
            Self::Popup(id) | Self::WorkspacePopup(id) => id,
            Self::Window(WindowKind::Network) => "network",
            Self::Window(WindowKind::Preset) => "preset",
            Self::Window(WindowKind::Setup) => "setup",
            Self::NewDisplay => "new_display",
            Self::ChildGraph => "child_graph",
            Self::FilePicker => super::super::popup::kinds::file_picker::FILE_PICKER_POPUP_ID,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum WindowKind {
    Network,
    Preset,
    Setup,
}

const DISPLAY_WINDOW_TOOLS: &[BuiltinTool] = &[
    BuiltinTool {
        label_key: "display_window.new",
        action: BuiltinAction::NewDisplay,
    },
    BuiltinTool {
        label_key: "display_window.list_menu_item",
        action: BuiltinAction::Popup(super::super::popup::kinds::display_windows::ID),
    },
];

const BUILTIN_TOOLS: &[BuiltinEntry] = &[
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "command_palette.tools_menu_item",
        action: BuiltinAction::Popup(
            super::super::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID,
        ),
    }),
    BuiltinEntry::Group {
        label_key: "display_window.list_title",
        tools: DISPLAY_WINDOW_TOOLS,
    },
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "port_scanner.tools_menu_item",
        action: BuiltinAction::Popup(
            super::super::popup::kinds::port_scanner::PORT_SCANNER_POPUP_ID,
        ),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "remote_tool.tools_menu_item",
        action: BuiltinAction::Popup(super::super::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "network_window.tools_menu_item",
        action: BuiltinAction::Window(WindowKind::Network),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "preset.tools.menu_item",
        action: BuiltinAction::Window(WindowKind::Preset),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "setup.tools_menu_item",
        action: BuiltinAction::Window(WindowKind::Setup),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "tutorial.tools_menu_item",
        action: BuiltinAction::Popup(
            crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID,
        ),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "workflow_list.tools_menu_item",
        action: BuiltinAction::WorkspacePopup(
            super::super::popup::kinds::workflow_list::WORKFLOW_LIST_POPUP_ID,
        ),
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "child_graph.tools_menu_item",
        action: BuiltinAction::ChildGraph,
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "filepicker.tools_menu_item",
        action: BuiltinAction::FilePicker,
    }),
    BuiltinEntry::Tool(BuiltinTool {
        label_key: "screenshot_queue.menu_item",
        action: BuiltinAction::Popup(super::super::overlays::capture_queue::ID),
    }),
];

pub(crate) enum ToolChoice {
    Builtin(BuiltinAction),
    Plugin(ToolItem),
}

impl ToolChoice {
    pub(crate) fn apply(
        self,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
        target: &CommandTarget,
    ) {
        let builtin = match &self {
            Self::Builtin(action) => Some(action.tool_id()),
            // 플러그인 도구는 실제로 실행하는 자리에서 남긴다.
            Self::Plugin(_) => None,
        };
        let ran = match self {
            Self::Plugin(item) => {
                if let Err(blocked) = run_tool(state, engine, &item, target, None, |_| {}) {
                    blocked.log_not_run("tool", &item.key);
                }
                false
            }
            Self::Builtin(BuiltinAction::NewDisplay) => {
                state.dialogs.displays.pending = Some(crate::app::display::Request::New);
                true
            }
            Self::Builtin(BuiltinAction::ChildGraph) => {
                if let Some(sid) = target.surface_id() {
                    state.dispatch_intent(
                        UiIntent::OpenPopup(crate::adapters::ui::popup::child_graph::request(
                            sid,
                            engine.settings.child_graph.show_full_tree,
                        ))
                        .from_user_context_menu(),
                    );
                }
                target.surface_id().is_some()
            }
            Self::Builtin(BuiltinAction::FilePicker) => {
                crate::adapters::ui::menus::file_open_tool::open(state, engine)
            }
            Self::Builtin(BuiltinAction::Window(WindowKind::Setup)) => {
                state.dialogs.pending_open_setup_wizard = true;
                true
            }
            Self::Builtin(BuiltinAction::Window(WindowKind::Network)) => {
                state.dialogs.pending_open_network_window = true;
                true
            }
            Self::Builtin(BuiltinAction::Window(WindowKind::Preset)) => {
                state.dialogs.pending_open_preset_window = true;
                true
            }
            Self::Builtin(BuiltinAction::Popup(id)) => {
                open_tool_popup(state, id, popup::PopupScope::Window);
                true
            }
            Self::Builtin(BuiltinAction::WorkspacePopup(id)) => {
                let scope = popup::PopupScope::Workspace(state.active_workspace(engine).id);
                open_tool_popup(state, id, scope);
                true
            }
        };
        if let Some(tool_id) = builtin.filter(|_| ran) {
            state
                .pending_host_events
                .push(crate::state::PendingHostEvent::ToolInvoked {
                    tool_id: tool_id.to_owned(),
                    plugin_id: None,
                });
        }
    }
}

fn open_tool_popup(state: &mut MainViewState, id: &'static str, scope: popup::PopupScope) {
    state.dispatch_intent(
        UiIntent::OpenPopup(
            crate::intent::OpenRequest::new(id, scope)
                .centered()
                .focused(),
        )
        .from_user_menu("tools_menu"),
    );
}

/// 내장 행의 라벨과, 묶음이면 그 하위 도구의 라벨.
#[cfg(all(test, feature = "gui"))]
pub(crate) fn builtin_labels() -> Vec<(String, Vec<String>)> {
    let label = |key| t(key).to_owned();
    BUILTIN_TOOLS
        .iter()
        .map(|entry| match entry {
            BuiltinEntry::Tool(tool) => (label(tool.label_key), Vec::new()),
            BuiltinEntry::Group { label_key, tools } => (
                label(label_key),
                tools.iter().map(|tool| label(tool.label_key)).collect(),
            ),
        })
        .collect()
}

/// 내장 도구, 구분선, 플러그인 도구 순서의 메뉴 항목. 구분선은 둘 다 있을 때만 둔다.
/// 실행할 수 없는 도구는 숨기지 않고 비활성으로 둔다.
struct ToolRows {
    rows: Vec<ToolRow>,
    plugins: Vec<ToolItem>,
}

struct ToolRow {
    id: egui::Id,
    label: String,
    enabled: bool,
    /// 묶음이면 하위 메뉴의 행.
    tools: Option<Vec<ToolRow>>,
}

/// 도구의 고유 이름. 메뉴가 열린 동안 목록이 바뀌어도 활성 행과 누른 행을 이 이름으로 다시 찾는다.
/// 플러그인 항목의 이름은 `<plugin_id>/<tool_id>`라 플러그인끼리 겹치지 않는다.
#[derive(Debug, Hash)]
enum ToolName<'a> {
    Builtin(&'a str),
    Plugin(&'a str),
}

impl ToolRow {
    fn builtin(label_key: &'static str, tools: Option<&[BuiltinTool]>) -> Self {
        Self {
            id: egui::Id::unique(ToolName::Builtin(label_key)),
            label: t(label_key).to_owned(),
            enabled: true,
            tools: tools.map(|tools| {
                tools
                    .iter()
                    .map(|tool| Self::builtin(tool.label_key, None))
                    .collect()
            }),
        }
    }

    fn item(&self) -> MenuBodyItem<'_> {
        MenuBodyItem::Row(MenuBodyRow {
            id: Some(self.id),
            label: &self.label,
            keys: Vec::new(),
            icon: None,
            enabled: self.enabled,
            tooltip: None,
            submenu: self
                .tools
                .as_ref()
                .map(|tools| tools.iter().map(Self::item).collect()),
        })
    }
}

impl ToolRows {
    fn new(registry: &ToolRegistry, target: Option<CommandSurfaceTarget>) -> Self {
        let plugins = registry.visible_items();
        let rows = BUILTIN_TOOLS
            .iter()
            .map(|entry| match entry {
                BuiltinEntry::Tool(tool) => ToolRow::builtin(tool.label_key, None),
                BuiltinEntry::Group { label_key, tools } => {
                    ToolRow::builtin(label_key, Some(*tools))
                }
            })
            .chain(plugins.iter().map(|item| ToolRow {
                id: egui::Id::unique(ToolName::Plugin(&item.key)),
                label: crate::adapters::ui::label_or_raw_key(&item.label_i18n_key),
                enabled: tool_action_block(registry, &item.action, target).is_none(),
                tools: None,
            }))
            .collect();
        Self { rows, plugins }
    }

    fn items(&self) -> Vec<MenuBodyItem<'_>> {
        let mut items: Vec<_> = self.rows.iter().map(ToolRow::item).collect();
        if !self.plugins.is_empty() && !BUILTIN_TOOLS.is_empty() {
            items.insert(BUILTIN_TOOLS.len(), MenuBodyItem::Separator);
        }
        items
    }

    /// [`Self::items`]에서 단계마다의 줄 번호 `path`가 고르는 도구.
    fn choice(&self, path: &[usize]) -> Option<ToolChoice> {
        let (&row, deeper) = path.split_first()?;
        if let Some(entry) = BUILTIN_TOOLS.get(row) {
            let tool = match (entry, deeper) {
                (BuiltinEntry::Tool(tool), []) => tool,
                (BuiltinEntry::Group { tools, .. }, [row]) => tools.get(*row)?,
                _ => return None,
            };
            return Some(ToolChoice::Builtin(tool.action));
        }
        let separator = usize::from(!BUILTIN_TOOLS.is_empty());
        self.plugins
            .get(row.checked_sub(BUILTIN_TOOLS.len() + separator)?)
            .filter(|_| deeper.is_empty())
            .cloned()
            .map(ToolChoice::Plugin)
    }

    fn size(&self, ctx: &egui::Context, room: egui::Vec2) -> egui::Vec2 {
        let th = theme::theme();
        MenuBody::tools(&th, &self.items()).size(ctx, &th, room)
    }
}

pub(crate) fn draw_tools_menu(
    ui: &mut egui::Ui,
    registry: &ToolRegistry,
    target: Option<CommandSurfaceTarget>,
    payload: &mut PopupPayload,
    keys: &mut popup::key_input::keys::PopupKeys,
    instance: popup::PopupInstanceId,
) -> PopupChoice<ToolChoice> {
    let th = theme::theme();
    let rows = ToolRows::new(registry, target);
    let room = super::super::chrome::sidebar::tools::room(ui.ctx());
    let measured = rows.size(ui.ctx(), room.size());
    if !matches!(payload, PopupPayload::ToolsMenu { .. }) {
        *payload = PopupPayload::ToolsMenu {
            size: egui::Vec2::ZERO,
            mark: MenuMark::new(ui.ctx()),
        };
    }
    let PopupPayload::ToolsMenu { size, mark } = payload else {
        return PopupChoice::Stay;
    };
    if *size != measured {
        *size = measured;
        ui.ctx().request_repaint();
    }
    let items = rows.items();
    let body = MenuBody::tools(&th, &items);
    super::super::menus::menu_keys::show(ui, &body, room, mark, keys, instance)
        .and_then(|path| rows.choice(&path))
        .map_or(PopupChoice::Stay, PopupChoice::Submit)
}

#[cfg(test)]
pub(crate) fn draw_for_test(
    ui: &mut egui::Ui,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    cx: &mut popup::PopupCx<'_>,
) -> popup::PopupAction {
    let target = state.command_target(engine);
    draw_tools_menu(
        ui,
        &state.tool_registry,
        target.surface,
        cx.payload,
        &mut cx.keys,
        cx.instance,
    )
    .finish(|choice| choice.apply(state, engine, &target))
}

/// 지금 항목으로 잰 메뉴 크기(테두리 제외). `room`은 테두리까지 포함한 메뉴가 쓸 수 있는 크기다.
pub(crate) fn measure(ctx: &egui::Context, state: &MainViewState, room: egui::Vec2) -> egui::Vec2 {
    ToolRows::new(&state.tool_registry, None).size(ctx, room)
}

/// 열기 전에 현재 항목으로 크기를 잰 인스턴스 데이터. 첫 프레임부터 내용 크기로 연다. 창 크기로는 줄이지 않는다.
pub fn measure_on_open(ctx: &egui::Context, state: &MainViewState) -> PopupPayload {
    PopupPayload::ToolsMenu {
        size: measure(ctx, state, egui::Vec2::INFINITY),
        mark: MenuMark::new(ctx),
    }
}

/// 도구·명령 동작을 지금 실행할 수 없는 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolBlocked {
    /// surface 범위로 선언한 팝업인데 대상 surface 도 생성 대기 초안도 없다.
    NoSurfaceTarget,
    /// 대상이던 생성 대기 초안이 이미 끝났거나 사라졌다.
    DraftGone,
    /// surface 를 열 pane 이 입력 때 정해지지 않았거나 그 사이 사라졌다.
    PaneGone,
}

impl ToolBlocked {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NoSurfaceTarget => "the popup needs a surface target and no surface is focused",
            Self::DraftGone => "the pending draft it targets is no longer waiting",
            Self::PaneGone => "the pane it opens a surface in is gone",
        }
    }

    /// 입력 뒤 대상이 사라진 정상 경합인지. 초안이 끝났거나 열 pane 이 사라진 경우다.
    fn is_race(self) -> bool {
        matches!(self, Self::DraftGone | Self::PaneGone)
    }

    /// 실행하지 않은 명령 하나를 한 줄로 남긴다. 입력 뒤 대상이 사라진 경합은 info, 그 밖은 warn 이다.
    pub(crate) fn log_not_run(self, what: &str, key: &str) {
        if self.is_race() {
            tracing::info!("{what} '{key}' not run: {}", self.message());
        } else {
            tracing::warn!("{what} '{key}' not run: {}", self.message());
        }
    }
}

/// 도구·명령을 입력 시점 대상으로 실행했는지, 생성 대기 초안에 걸어 두었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolRun {
    Ran,
    Deferred(PendingId),
}

/// 이 동작을 지금 실행할 수 없는지. 도구 메뉴 비활성 표시와 모든 실행 경로가 같은 판정을 쓴다.
pub(crate) fn tool_action_blocked(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    action: &ToolAction,
) -> bool {
    tool_action_block(
        &state.tool_registry,
        action,
        state.command_surface_target(engine),
    )
    .is_some()
}

fn tool_action_block(
    registry: &ToolRegistry,
    action: &ToolAction,
    target: Option<CommandSurfaceTarget>,
) -> Option<ToolBlocked> {
    (registry.needs_surface(action) && target.is_none()).then_some(ToolBlocked::NoSurfaceTarget)
}

/// 입력 시점에 정한 `target`으로 도구·명령 동작을 실행한다. 대상이 생성 대기 초안이면 팝업 동작은
/// 걸어 두고 생성된 surface에서 실행한다. surface 열기의 pane 과 cwd 원본은 `target` 에 입력 때 정해진
/// 값이고 여기서 다시 고르지 않는다. `command.invoked`(`invoked`)는 실제로 실행할 때만
/// `notify`로 알린다. 실행할 수 없으면 알리지도 실행하지도 않고 이유를 돌려준다.
pub(crate) fn run_tool(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    item: &ToolItem,
    target: &CommandTarget,
    invoked: Option<InvokedNotice>,
    notify: impl FnOnce(&InvokedNotice),
) -> Result<ToolRun, ToolBlocked> {
    if let Some(blocked) = tool_action_block(&state.tool_registry, &item.action, target.surface) {
        return Err(blocked);
    }
    let surface = match target.surface {
        Some(CommandSurfaceTarget::Pending(pending)) => {
            match draft_run(state, engine, &item.action, pending, target)? {
                DraftRun::Hold => {
                    state.attach_pending.deferred.push(
                        pending,
                        DeferredCommand::Tool {
                            item: item.clone(),
                            invoked,
                        },
                    );
                    return Ok(ToolRun::Deferred(pending));
                }
                DraftRun::OpenAt(at) => {
                    if let Some(blocked) = open_pane_gone(engine, at) {
                        return Err(blocked);
                    }
                    match &invoked {
                        Some(invoked) => notify(invoked),
                        None => note_plugin_tool(state, item),
                    }
                    if let ToolAction::OpenSurface { surface_kind } = &item.action {
                        open_surface_at(state, surface_kind, at);
                    }
                    return Ok(ToolRun::Ran);
                }
                DraftRun::NoSurface => None,
            }
        }
        Some(CommandSurfaceTarget::Surface(sid)) => Some(sid),
        None => None,
    };
    let at = target.structure_target();
    if matches!(item.action, ToolAction::OpenSurface { .. })
        && let Some(blocked) = open_pane_gone(engine, at)
    {
        return Err(blocked);
    }
    match &invoked {
        Some(invoked) => notify(invoked),
        None => note_plugin_tool(state, item),
    }
    invoke_tool_on(state, engine, item, surface, at);
    Ok(ToolRun::Ran)
}

/// 플러그인 도구의 실행을 `tool.invoked`로 남긴다. 플러그인 명령은 `command.invoked`로 따로 알린다.
pub(crate) fn note_plugin_tool(state: &mut MainViewState, item: &ToolItem) {
    let crate::plugin::tool_registry::ToolSource::Plugin { plugin_id, tool_id } = &item.source;
    state
        .pending_host_events
        .push(crate::state::PendingHostEvent::ToolInvoked {
            tool_id: tool_id.clone(),
            plugin_id: Some(plugin_id.clone()),
        });
}

/// surface 열기를 입력 때 정한 pane 에 할 수 없는지. pane 이 정해지지 않았거나 그 사이 사라졌으면 다른 pane
/// 으로 바꾸지 않고, 실행하지도 알리지도 않도록 막는다. 로그는 호출자가 `ToolBlocked::log_not_run` 으로 남긴다.
fn open_pane_gone(
    engine: &EngineRead<'_>,
    at: crate::intent::StructureTarget,
) -> Option<ToolBlocked> {
    match at.pane {
        Some(pane) if engine.find_pane_by_id(pane).is_some() => None,
        _ => Some(ToolBlocked::PaneGone),
    }
}

/// 생성 대기 초안이 대상일 때 동작을 어떻게 할지.
enum DraftRun {
    /// 걸어 두었다가 생성된 surface 에서 실행한다.
    Hold,
    /// 초안이 기댄 기존 pane 에 surface 를 지금 연다.
    OpenAt(crate::intent::StructureTarget),
    /// 대상 surface 를 쓰지 않는 동작이라 지금 실행한다.
    NoSurface,
}

/// 팝업은 선언 범위와 관계없이 대상 surface 의 문맥(cwd·mirror)을 받으므로 걸어 둔다. surface 열기는 pane
/// 명령이라 구조 명령과 같이 판정한다. 새 탭·surface 분할 초안이면 기댄 기존 pane 이 대상이라 지금 열고 pane
/// 과 cwd 원본은 입력 때 `target` 에 정한 값(초안 뒤 탭에서 그때 골라져 있던 surface)이다. 새 pane 초안이면
/// 만들 pane 이 대상이라 걸어 둔다. 지금 판정하는 것은 초안이 아직 기다리는지뿐이고, 끝났으면 실행하지 않는다.
/// 대상 surface 를 쓰지 않는 이벤트는 지금 실행한다.
fn draft_run(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    action: &ToolAction,
    pending: PendingId,
    target: &CommandTarget,
) -> Result<DraftRun, ToolBlocked> {
    match action {
        ToolAction::OpenWindow { .. } => Ok(DraftRun::NoSurface),
        ToolAction::OpenPopup { .. } => Ok(DraftRun::Hold),
        ToolAction::Event { .. } => Ok(DraftRun::NoSurface),
        ToolAction::OpenSurface { .. } => {
            let Some(entry) = state.attach_pending.waiting_entry(engine, pending) else {
                return Err(ToolBlocked::DraftGone);
            };
            if matches!(
                entry.creation,
                Some(crate::state::attach_pending::Creation::Pane(_))
            ) {
                return Ok(DraftRun::Hold);
            }
            Ok(DraftRun::OpenAt(target.structure_target()))
        }
    }
}

/// 생성 대기 초안 `pending` 이 대상일 때 걸어 둘 동작인지.
pub(crate) fn defers(
    state: &MainViewState,
    engine: &EngineRead<'_>,
    action: &ToolAction,
    pending: PendingId,
    target: &CommandTarget,
) -> bool {
    matches!(
        draft_run(state, engine, action, pending, target),
        Ok(DraftRun::Hold)
    )
}

/// plugin 명령을 도구 항목으로 만든다. 명령 팔레트와 명령 단축키가 같은 모양을 쓴다.
pub(crate) fn command_item(plugin_id: &str, command_id: &str, action: ToolAction) -> ToolItem {
    ToolItem {
        source: crate::plugin::tool_registry::ToolSource::Plugin {
            plugin_id: plugin_id.to_string(),
            tool_id: command_id.to_string(),
        },
        key: format!("{plugin_id}/{command_id}"),
        label_i18n_key: String::new(),
        icon: None,
        action,
        order_hint: 0,
    }
}

/// 팔레트에서 고른 plugin 명령의 대상이 생성 대기 초안이고 걸어 둘 동작이면 고른 지금 초안에 건다.
/// 그래야 App 이 큐를 처리하기 전에 초안이 정산돼도 명령을 잃지 않고, 다른 진입점과 입력 순서가 맞는다.
/// 걸어 두었으면 true, 아니면 false 를 돌려주고 호출자가 App 큐로 넘긴다.
pub(crate) fn defer_palette_command(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    cmd: &crate::state::command_palette::PaletteCommand,
    target: &CommandTarget,
) -> bool {
    let (
        Some(CommandSurfaceTarget::Pending(pending)),
        crate::state::command_palette::PaletteCommand::Plugin {
            plugin_id,
            command_id,
            ..
        },
    ) = (target.surface, cmd)
    else {
        return false;
    };
    let Some(action) = state
        .palette_plugin_commands
        .iter()
        .find(|e| e.plugin_id == *plugin_id && e.command_id == *command_id)
        .and_then(|e| e.action.clone())
        .filter(|action| defers(state, engine, action, pending, target))
    else {
        return false;
    };
    let item = command_item(plugin_id, command_id, action);
    let invoked = InvokedNotice {
        plugin_id: plugin_id.clone(),
        command_id: command_id.clone(),
        surface_id: None,
    };
    matches!(
        run_tool(state, engine, &item, target, Some(invoked), |_| {}),
        Ok(ToolRun::Deferred(_))
    )
}

/// `surface_kind` 새 탭을 `at` 에 연다.
fn open_surface_at(
    state: &mut MainViewState,
    surface_kind: &str,
    at: crate::intent::StructureTarget,
) {
    state.dispatch_intent(
        crate::intent::Intent::NewTab {
            kind: Some(surface_kind.to_string()),
            params: serde_json::Value::Null,
            target: at,
        }
        .from_user_menu("tools_menu/open_surface"),
    );
}

/// 플러그인 도구·명령 동작을 `surface`를 대상으로 실행한다. surface 열기는 `at` 의 pane 에 열고 cwd 원본도
/// `at` 의 것이다. 대상은 호출자가 입력 시점에 정한 값이다.
pub(crate) fn invoke_tool_on(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    item: &ToolItem,
    surface: Option<u32>,
    at: crate::intent::StructureTarget,
) {
    match &item.action {
        ToolAction::Event { event_key } => {
            let payload = serde_json::json!({ "tool_id": item.key });
            state.pending_tool_events.push((event_key.clone(), payload));
        }
        ToolAction::OpenSurface { surface_kind } => open_surface_at(state, surface_kind, at),
        ToolAction::OpenWindow { window_id } => {
            let crate::plugin::tool_registry::ToolSource::Plugin { plugin_id, .. } = &item.source;
            state
                .dialogs
                .plugin_window_requests
                .push((plugin_id.clone(), window_id.clone(), true));
        }
        ToolAction::OpenPopup { popup_id } => {
            // plugin/id를 나누어 팝업 요청을 큐에 넣는다. 대상 surface의 cwd·mirror 정보를
            // 함께 전달하며 local_surface_id는 원격 조회 대상에 사용한다.
            if let Some((plugin_id, local_id)) = popup_id.split_once('/') {
                let context = state.popup_surface_context(&engine.as_ref(), surface);
                state
                    .pending_popup_opens
                    .push(crate::state::PendingPopupOpen {
                        plugin_id: plugin_id.to_string(),
                        popup_id: local_id.to_string(),
                        context,
                        target_surface: surface,
                    });
            } else {
                tracing::warn!(
                    "invoke_tool_on: open_popup '{}' is not in '<plugin_id>/<id>' form",
                    popup_id
                );
            }
        }
    }
}

/// 생성된 surface가 정해진 걸어 둔 명령(도구·변환 입력·내장 액션)을 그 surface에서 접수 순서대로 실행한다.
/// 실행 직전에 surface가 사라졌으면 버린다. 실행한 명령의 `command.invoked` 알림을 돌려준다.
pub(crate) fn run_deferred_tools(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
) -> Vec<InvokedNotice> {
    let mut notices = Vec::new();
    for (local, command) in state.attach_pending.deferred.take_ready() {
        if !engine.has_surface(local) {
            tracing::info!(
                "deferred command '{}' dropped: its surface {local} is gone",
                command.key()
            );
            continue;
        }
        // 앞의 창 액션이 아직 실행되지 않았으면 접수 순서를 지키려 그 뒤로 미룬다.
        if state.attach_pending.deferred.waits_for_view(local) {
            state.attach_pending.deferred.put_back(local, command);
            continue;
        }
        match command {
            DeferredCommand::Tool { item, invoked } => {
                match invoked {
                    Some(invoked) => notices.push(invoked),
                    None => note_plugin_tool(state, &item),
                }
                // 걸어 둔 명령의 대상은 생성된 surface 이고 그 pane 은 생성 결과로 정해진다.
                let at = crate::intent::StructureTarget {
                    pane: engine.find_pane_for_surface(local),
                    cwd_source: Some(local),
                };
                invoke_tool_on(state, engine, &item, Some(local), at);
            }
            DeferredCommand::ConvertInput { kind } => {
                state.open_deferred_convert_input(engine, &kind, local);
            }
            DeferredCommand::Action { id, kind, trigger } => {
                crate::shortcuts::surface_actions::run_held_action(
                    state, engine, id, &kind, trigger, local,
                );
            }
            DeferredCommand::Zoom {
                change,
                kind,
                trigger,
            } => {
                crate::shortcuts::run_held_zoom(state, engine, change, &kind, trigger, local);
            }
            DeferredCommand::Structure { command, source } => {
                crate::shortcuts::structure::run_held(state, engine, command, source, local);
            }
        }
    }
    notices
}

/// PopupDef.sizer — 열 때와 매 프레임 지금 항목으로 잰 크기다.
pub fn tools_menu_sizer(
    state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &PopupPayload,
) -> egui::Vec2 {
    tools_menu_size(state, payload)
}

/// `payload`에 잰 메뉴 크기(테두리 제외). 아직 재지 않았으면 기본 크기다.
pub fn tools_menu_size(_state: &MainViewState, payload: &PopupPayload) -> egui::Vec2 {
    match payload {
        PopupPayload::ToolsMenu { size, .. } => *size,
        _ => tools_menu_default_size(),
    }
}

/// 등록할 때와 아직 재지 않았을 때의 크기. 하한 폭에 본체의 최상위 항목만 쌓은 높이다.
pub fn tools_menu_default_size() -> egui::Vec2 {
    let th = theme::theme();
    let ring = popup::content_margin().scaled(2.0);
    let rows = th.menu_item_height().scaled(BUILTIN_TOOLS.len() as f32);
    egui::vec2(
        th.tools_menu_min_width().value() - th.border_width.value() * 2.0,
        (ring + rows).value(),
    )
}

#[cfg(test)]
mod row_tests {
    use super::*;

    /// 갤러리의 도구 메뉴 예제가 앱과 같은 내장 항목을 같은 순서로 보인다.
    #[test]
    fn the_gallery_lists_the_same_built_in_tools() {
        let gallery = include_str!(
            "../../../../crates/tasty-gallery/src/catalog/components/chrome/tools_menu.rs"
        );
        let list = gallery
            .split_once("const BUILTIN:")
            .and_then(|(_, rest)| rest.split_once("= ["))
            .and_then(|(_, rest)| rest.split_once("\n];"))
            .expect("the gallery lists its built-in tools")
            .0;
        let shown = list.replace(char::is_whitespace, "");
        let shown = shown.replace(",]", "]").replace(",)", ")");
        let app: String = BUILTIN_TOOLS
            .iter()
            .map(|entry| {
                let (key, tools) = match entry {
                    BuiltinEntry::Tool(tool) => (tool.label_key, &[][..]),
                    BuiltinEntry::Group { label_key, tools } => (*label_key, *tools),
                };
                let tools: Vec<_> = tools
                    .iter()
                    .map(|tool| format!("{:?}", tool.label_key))
                    .collect();
                format!("({key:?},&[{}]),", tools.join(","))
            })
            .collect();
        assert_eq!(shown, app);
    }

    #[test]
    fn network_opens_a_window_after_remote_connections() {
        crate::i18n::init("en");
        let rows = ToolRows::new(&ToolRegistry::default(), None);
        assert_eq!(rows.rows.len(), 12);
        assert_eq!(
            rows.rows[3].label,
            crate::i18n::t("remote_tool.tools_menu_item")
        );
        assert_eq!(rows.rows[4].label, "Network…");
        assert!(matches!(
            rows.choice(&[4]),
            Some(ToolChoice::Builtin(BuiltinAction::Window(
                WindowKind::Network
            )))
        ));
    }

    /// 묶음은 명령 팔레트 바로 다음에 있고, 하위에는 새 디스플레이 윈도우와 그 목록이 이 순서로만 있다.
    #[test]
    fn the_display_window_tools_are_only_under_their_parent() {
        crate::i18n::init("en");
        let rows = ToolRows::new(&ToolRegistry::default(), None);
        let labels = |rows: &[ToolRow]| -> Vec<String> {
            rows.iter().map(|row| row.label.clone()).collect()
        };
        let top = labels(&rows.rows);
        assert_eq!(top[..3], ["Command palette…", "Display windows", "Ports…"]);
        let tools = rows.rows[1].tools.as_deref().expect("a parent");
        let tools = labels(tools);
        assert_eq!(tools, ["New display window", "Display windows…"]);
        assert!(!top.iter().any(|label| tools.contains(label)), "{top:?}");
        assert!(rows.choice(&[1]).is_none(), "the parent runs nothing");
        assert!(matches!(
            rows.choice(&[1, 0]),
            Some(ToolChoice::Builtin(BuiltinAction::NewDisplay))
        ));
        assert!(matches!(
            rows.choice(&[1, 1]),
            Some(ToolChoice::Builtin(BuiltinAction::Popup(id)))
                if id == super::popup::kinds::display_windows::ID
        ));
        assert!(rows.choice(&[1, 2]).is_none());
        assert!(rows.choice(&[0, 0]).is_none(), "a tool holds no tools");
        assert!(matches!(
            rows.choice(&[2]),
            Some(ToolChoice::Builtin(BuiltinAction::Popup(id)))
                if id == super::popup::kinds::port_scanner::PORT_SCANNER_POPUP_ID
        ));

        // 고른 하위 도구는 자기 ID로 한 번 남고, 묶음 행은 아무것도 남기지 않는다.
        let parent = BUILTIN_TOOLS
            .iter()
            .position(|entry| matches!(entry, BuiltinEntry::Group { .. }))
            .expect("a parent");
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        let engine = session.borrow_mut();
        let read = engine.read();
        let target = state.command_target(&read);
        for (path, noted) in [
            (vec![parent], None),
            (vec![parent, 0], Some("new_display")),
            (
                vec![parent, 1],
                Some(super::popup::kinds::display_windows::ID),
            ),
        ] {
            let choice = rows.choice(&path);
            assert_eq!(choice.is_some(), noted.is_some(), "{path:?}");
            if let Some(choice) = choice {
                choice.apply(&mut state, &read, &target);
            }
            let noted: Vec<_> = noted.map(|id| (id.to_owned(), None)).into_iter().collect();
            assert_eq!(block_tests::invoked_tools(&mut state), noted, "{path:?}");
        }
    }

    /// 본 상자의 크기는 최상위 행만으로 정한다.
    #[test]
    fn the_menu_is_as_tall_as_its_top_rows() {
        let ctx = tasty_egui_theme::new_context();
        ctx.run_pass(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let rows = ToolRows::new(&ToolRegistry::default(), None);
        let size = rows.size(&ctx, egui::Vec2::INFINITY);
        let th = theme::theme();
        let top = th.menu_item_height().value() * BUILTIN_TOOLS.len() as f32
            + th.popup_content_margin().value() * 2.0;
        assert_eq!(size.y, top);
        assert_eq!(tools_menu_default_size().y, top);
    }

    /// 행 번호는 구분선을 건너 플러그인 도구로 이어진다.
    #[test]
    fn a_row_past_the_separator_chooses_its_plugin_tool() {
        let mut registry = ToolRegistry::default();
        registry.set_plugin_items(
            ["one", "two"]
                .map(|id| {
                    let event_key = format!("com.example.{id}");
                    command_item("com.example", id, ToolAction::Event { event_key })
                })
                .to_vec(),
        );
        let rows = ToolRows::new(&registry, None);
        let n = BUILTIN_TOOLS.len();
        let plugin = |row| match rows.choice(&[row]) {
            Some(ToolChoice::Plugin(item)) => Some(item.key),
            _ => None,
        };
        assert_eq!(rows.items().len(), n + 3);
        assert!(matches!(
            rows.choice(&[n - 1]),
            Some(ToolChoice::Builtin(BuiltinAction::Popup(id))) if id == super::super::super::overlays::capture_queue::ID
        ));
        assert!(rows.choice(&[n]).is_none(), "the separator chooses nothing");
        assert_eq!(plugin(n + 1).as_deref(), Some("com.example/one"));
        assert_eq!(plugin(n + 2).as_deref(), Some("com.example/two"));
        assert!(rows.choice(&[n + 3]).is_none());
    }

    /// 플러그인 항목의 이름이 내장 항목의 이름과 같은 글자여도 다른 행이다.
    #[test]
    fn a_plugin_tool_named_like_a_built_in_one_is_another_row() {
        let label = "command_palette.tools_menu_item";
        let mut item = command_item(
            "a",
            "b",
            ToolAction::Event {
                event_key: "a.b".into(),
            },
        );
        item.key = label.into();
        let mut registry = ToolRegistry::default();
        registry.set_plugin_items(vec![item]);
        let rows = ToolRows::new(&registry, None).rows;
        let ids: std::collections::HashSet<_> = rows.iter().map(|row| row.id).collect();
        assert_eq!(ids.len(), BUILTIN_TOOLS.len() + 1);
    }
}

#[cfg(test)]
mod block_tests {
    use super::*;
    use std::sync::Arc;

    const SURFACE_POPUP: &str = "com.example.viewer/confirm";
    const WINDOW_POPUP: &str = "com.example.viewer/list";

    fn open(popup_id: &str) -> ToolAction {
        ToolAction::OpenPopup {
            popup_id: popup_id.into(),
        }
    }

    fn item(popup_id: &str) -> ToolItem {
        ToolItem {
            source: crate::plugin::tool_registry::ToolSource::Plugin {
                plugin_id: "com.example.viewer".into(),
                tool_id: "t".into(),
            },
            key: popup_id.into(),
            label_i18n_key: String::new(),
            icon: None,
            action: open(popup_id),
            order_hint: 0,
        }
    }

    fn notice(command_id: &str) -> InvokedNotice {
        InvokedNotice {
            plugin_id: "com.example.viewer".into(),
            command_id: command_id.into(),
            surface_id: None,
        }
    }

    fn begin_tab_draft(
        state: &mut MainViewState,
        read: &EngineRead<'_>,
    ) -> (
        Arc<tasty_remote::pending_request::PendingRequest>,
        Arc<tasty_remote::connection::ConnectionSender>,
        Arc<()>,
    ) {
        let anchor = state.focused_surface_id(read).unwrap();
        let (sender, _queue) = tasty_remote::connection::channel();
        let view = Arc::new(());
        let receipt = state
            .attach_pending
            .begin(
                read,
                &state.navigation,
                &crate::ipc::stream::StructuralOp::NewTab {
                    anchor_surface_id: anchor,
                    surface_kind: "terminal".into(),
                    params: serde_json::json!({}),
                    inherit_cwd: None,
                },
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap();
        (receipt, sender, view)
    }

    /// 새 탭 생성 초안이 선택돼 포커스 surface 는 없고 초안이 명령 대상인 장면에서 판정한다.
    fn with_pending_draft(check: impl FnOnce(&mut MainViewState, &EngineRead<'_>, PendingId)) {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        state
            .tool_registry
            .set_surface_popups([SURFACE_POPUP.to_string()].into_iter().collect());
        let engine = session.borrow_mut();
        let read = engine.read();
        let _draft = begin_tab_draft(&mut state, &read);
        assert_eq!(state.focused_surface_id(&read), None);
        let pending = state.attach_pending.entries[0].id;
        assert_eq!(
            state.command_surface_target(&read),
            Some(CommandSurfaceTarget::Pending(pending))
        );
        check(&mut state, &read, pending);
    }

    /// 생성 대기 초안도 명령 대상이므로 surface 팝업 도구를 막지 않는다. 대상이 아예 없을 때만 막는다.
    #[test]
    fn a_pending_draft_is_a_target_and_only_no_target_blocks_a_surface_tool() {
        with_pending_draft(|state, read, _| {
            assert!(!tool_action_blocked(state, read, &open(SURFACE_POPUP)));
            assert!(!tool_action_blocked(state, read, &open(WINDOW_POPUP)));
            assert_eq!(
                tool_action_block(&state.tool_registry, &open(SURFACE_POPUP), None),
                Some(ToolBlocked::NoSurfaceTarget)
            );
            assert_eq!(
                tool_action_block(&state.tool_registry, &open(WINDOW_POPUP), None),
                None
            );
        });
    }

    /// 초안이 대상이면 surface 팝업 도구 행도 누를 수 있다.
    #[test]
    fn a_surface_tool_row_is_enabled_while_a_draft_is_pending() {
        with_pending_draft(|state, read, _| {
            let mut a = item(SURFACE_POPUP);
            a.label_i18n_key = "tool.surface".into();
            let mut b = item(WINDOW_POPUP);
            b.label_i18n_key = "tool.window".into();
            state.tool_registry.set_plugin_items(vec![a, b]);
            let rows = |target| {
                let rows = ToolRows::new(&state.tool_registry, target);
                rows.rows
                    .into_iter()
                    .skip(BUILTIN_TOOLS.len())
                    .map(|row| (row.label, row.enabled))
                    .collect::<Vec<_>>()
            };
            let target = state.command_surface_target(read);
            assert_eq!(
                rows(target),
                vec![
                    ("tool.surface".to_string(), true),
                    ("tool.window".to_string(), true)
                ]
            );
            assert_eq!(
                rows(None),
                vec![
                    ("tool.surface".to_string(), false),
                    ("tool.window".to_string(), true)
                ]
            );
        });
    }

    /// 초안 대상 팝업 도구는 걸어 두기만 하고 알림도 팝업 요청도 만들지 않는다.
    /// 대상이 필요 없는 이벤트 도구는 바로 실행한다.
    #[test]
    fn a_popup_tool_on_a_pending_draft_is_deferred_without_a_notice() {
        with_pending_draft(|state, read, pending| {
            let target = state.command_target(read);
            let mut notified = 0;
            assert_eq!(
                run_tool(
                    state,
                    read,
                    &item(SURFACE_POPUP),
                    &target,
                    Some(notice("confirm")),
                    |_| notified += 1
                ),
                Ok(ToolRun::Deferred(pending))
            );
            assert_eq!(notified, 0);
            assert!(state.pending_popup_opens.is_empty());
            assert_eq!(state.attach_pending.deferred.waiting_for(pending), 1);
            let mut event = item(SURFACE_POPUP);
            event.action = ToolAction::Event {
                event_key: "com.example.viewer.go".into(),
            };
            assert_eq!(
                run_tool(state, read, &event, &target, None, |_| {}),
                Ok(ToolRun::Ran)
            );
            assert_eq!(state.pending_tool_events.len(), 1);
        });
    }

    /// 걸어 둔 명령은 사용자가 대기 중 다른 surface 를 골라도 생성된 surface 에서 접수 순서대로 실행되고,
    /// 실행할 때 command.invoked 를 한 번 알린다.
    #[test]
    fn deferred_tools_run_on_the_created_surface_in_input_order_after_focus_moves() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        let engine = session.borrow_mut();
        let read = engine.read();
        let (receipt, sender, view) = begin_tab_draft(&mut state, &read);
        let target = state.command_target(&read);
        assert!(matches!(
            target.surface,
            Some(CommandSurfaceTarget::Pending(_))
        ));
        for (popup, invoked) in [
            (SURFACE_POPUP, Some(notice("confirm"))),
            (WINDOW_POPUP, None),
        ] {
            run_tool(&mut state, &read, &item(popup), &target, invoked, |_| {}).unwrap();
        }
        assert!(state.focus_surface_by_id(&read, 101));
        receipt.bind(0);
        state
            .attach_pending
            .result(&sender.epoch(), 0, Some(99), true);
        state.attach_pending.applied(
            &read,
            &state.navigation,
            &sender.epoch(),
            Some(&Arc::downgrade(&view)),
            &[(99, 102)].into_iter().collect(),
            &[99],
        );
        assert_eq!(state.focused_surface_id(&read), Some(101));
        assert_eq!(invoked_tools(&mut state), [], "held tools did not run yet");
        let notices = run_deferred_tools(&mut state, &read);
        assert_eq!(notices, vec![notice("confirm")]);
        let tool = ("t".to_owned(), Some("com.example.viewer".to_owned()));
        assert_eq!(invoked_tools(&mut state), [tool]);
        let opened: Vec<_> = state
            .pending_popup_opens
            .iter()
            .map(|o| {
                (
                    o.popup_id.as_str(),
                    o.target_surface,
                    o.context["origin_surface_id"].as_u64(),
                )
            })
            .collect();
        assert_eq!(
            opened,
            vec![
                ("confirm", Some(102), Some(102)),
                ("list", Some(102), Some(102))
            ]
        );
        assert!(run_deferred_tools(&mut state, &read).is_empty());
    }

    /// 실행하기 전에 생성된 surface 가 사라졌으면 실행하지 않고 버린다.
    #[test]
    fn a_deferred_tool_whose_surface_is_gone_is_dropped() {
        with_pending_draft(|state, read, pending| {
            state.attach_pending.deferred.push(
                pending,
                crate::state::attach_pending::deferred::test_popup_command(SURFACE_POPUP),
            );
            state.attach_pending.entries[0].receipt.bind(0);
            let epoch = state.attach_pending.entries[0].epoch.clone().unwrap();
            state.attach_pending.result(&epoch, 0, Some(99), true);
            let view = state.attach_pending.entries[0].view.clone();
            state.attach_pending.applied(
                read,
                &state.navigation,
                &epoch,
                Some(&view),
                &[(99, 9_999)].into_iter().collect(),
                &[99],
            );
            assert!(run_deferred_tools(state, read).is_empty());
            assert!(state.pending_popup_opens.is_empty());
        });
    }

    /// 바로 실행하는 도구는 실행 시점의 포커스가 아니라 입력 시점에 정한 surface 를 대상으로 연다.
    #[test]
    fn an_immediate_tool_runs_on_the_input_time_surface_not_the_current_focus() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        let engine = session.borrow_mut();
        let read = engine.read();
        let target = state.command_target(&read);
        assert_eq!(target.surface, Some(CommandSurfaceTarget::Surface(201)));
        assert!(state.focus_surface_by_id(&read, 101));
        assert_eq!(
            run_tool(
                &mut state,
                &read,
                &item(SURFACE_POPUP),
                &target,
                None,
                |_| {}
            ),
            Ok(ToolRun::Ran)
        );
        assert_eq!(state.pending_popup_opens[0].target_surface, Some(201));
        assert_eq!(
            state.pending_popup_opens[0].context["origin_surface_id"].as_u64(),
            Some(201)
        );
    }
    /// 이 창에 쌓인 도구 실행을 꺼낸다.
    pub(super) fn invoked_tools(state: &mut MainViewState) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut state.pending_host_events)
            .into_iter()
            .map(|event| match event {
                crate::state::PendingHostEvent::ToolInvoked { tool_id, plugin_id } => {
                    (tool_id, plugin_id)
                }
                other => panic!("unexpected event {other:?}"),
            })
            .collect()
    }

    /// 실행할 수 있는 본체 도구 전부. 묶음은 그 안의 도구로 펼친다.
    fn runnable_builtin_tools() -> Vec<&'static BuiltinTool> {
        BUILTIN_TOOLS
            .iter()
            .flat_map(|entry| match entry {
                BuiltinEntry::Tool(tool) => std::slice::from_ref(tool),
                BuiltinEntry::Group { tools, .. } => *tools,
            })
            .collect()
    }

    /// 본체 도구는 하위 메뉴의 것까지 열 때마다 자기 ID로 한 번 남는다. 열지 못한 파일 피커와 대상 없는 자식 그래프는 남지 않는다.
    #[test]
    fn a_builtin_tool_is_noted_once_when_it_opens() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        let engine = session.borrow_mut();
        let read = engine.read();
        let target = state.command_target(&read);
        let tools = runnable_builtin_tools();
        let mut ids = Vec::new();
        for tool in &tools {
            ToolChoice::Builtin(tool.action).apply(&mut state, &read, &target);
            let noted = invoked_tools(&mut state);
            assert_eq!(noted, [(tool.action.tool_id().to_owned(), None)]);
            ids.push(noted[0].0.clone());
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), tools.len(), "every tool has its own ID");
        for id in [
            "new_display",
            super::super::super::popup::kinds::display_windows::ID,
        ] {
            assert!(ids.iter().any(|noted| noted == id), "{id} is in a submenu");
        }

        ToolChoice::Builtin(BuiltinAction::FilePicker).apply(&mut state, &read, &target);
        let nowhere = CommandTarget {
            surface: None,
            ..target
        };
        ToolChoice::Builtin(BuiltinAction::ChildGraph).apply(&mut state, &read, &nowhere);
        assert_eq!(invoked_tools(&mut state), []);
    }

    /// 플러그인 도구는 실행할 때 한 번 남고, 막힌 실행과 플러그인 명령은 남지 않는다.
    #[test]
    fn a_plugin_tool_is_noted_once_when_it_runs() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        state
            .tool_registry
            .set_surface_popups([SURFACE_POPUP.to_string()].into_iter().collect());
        let engine = session.borrow_mut();
        let read = engine.read();
        let target = state.command_target(&read);
        ToolChoice::Plugin(item(SURFACE_POPUP)).apply(&mut state, &read, &target);
        let tool = ("t".to_owned(), Some("com.example.viewer".to_owned()));
        assert_eq!(invoked_tools(&mut state), [tool]);

        let command = Some(notice("confirm"));
        run_tool(
            &mut state,
            &read,
            &item(SURFACE_POPUP),
            &target,
            command,
            |_| {},
        )
        .expect("runs");
        assert_eq!(invoked_tools(&mut state), []);

        let nowhere = CommandTarget {
            surface: None,
            ..target
        };
        ToolChoice::Plugin(item(SURFACE_POPUP)).apply(&mut state, &read, &nowhere);
        assert_eq!(invoked_tools(&mut state), []);
    }
}
