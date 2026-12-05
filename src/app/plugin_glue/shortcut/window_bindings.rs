//! 한 키에 맞은 명령과 그 사건의 대상. View에는 레지스트리나 다른 플러그인의 송신기를 넘기지 않는다.

use crate::adapters::ui::input::key_level::{KeyLevel, PathLevels};
use crate::adapters::ui::input::key_nodes::PluginKeyStep;
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::plugin::{PluginManager, manifest::ToolAction};
use crate::plugin_bridge::key_dispatch;
use crate::runtime::{engine_access::EngineMut, engine_read::EngineRead};
use crate::state::{
    MainViewState, attach_pending::deferred::InvokedNotice, command_target::CommandTarget,
    focus_node::FocusNode,
};
use winit::keyboard::{Key, ModifiersState};

struct BoundCommand {
    notice: InvokedNotice,
    action: Option<ToolAction>,
}

enum Delivery {
    Invoke(InvokedNotice),
    Notify(InvokedNotice),
}

#[derive(Default)]
pub(crate) struct WindowPluginBindings {
    target: CommandTarget,
    popup: Option<BoundCommand>,
    surface: Option<BoundCommand>,
    global: Option<BoundCommand>,
    delivery: Option<Delivery>,
}

impl WindowPluginBindings {
    pub(crate) fn capture(
        state: &MainViewState,
        engine: &EngineMut<'_>,
        manager: Option<&PluginManager>,
        has_webview: impl Fn(u32) -> bool,
        key: &Key,
        mods: ModifiersState,
        step: PluginKeyStep,
    ) -> Self {
        let Some(manager) = manager.filter(|_| step.gate_open) else {
            return Self::default();
        };
        let read = engine.read();
        let focus = crate::adapters::ui::input::key_path::key_start_node(state, &read);
        let popup_owner = match focus {
            FocusNode::Popup(PopupNode::Plugin(id)) => manager.popup_instance(id).map(|popup| {
                let surface = match state.popups.plugin_scope(id) {
                    Some(PopupScope::Surface(sid)) => Some(*sid),
                    _ => None,
                };
                (popup.plugin_id.clone(), surface)
            }),
            _ => None,
        };
        let popup = popup_owner.is_some();
        let owner = popup_owner.or_else(|| {
            key_dispatch::focused_plugin_surface(state, &engine.as_ref())
                .map(|(p, sid)| (p, Some(sid)))
        });
        let source = owner.as_ref().and_then(|(_, sid)| *sid);
        if crate::shortcuts::webview_edit_for_surface_key(
            state.focused_surface_id(&read),
            has_webview,
            &read,
            key,
            mods,
        )
        .is_some()
        {
            return Self::default();
        }
        let path = step.levels.unwrap_or_else(PathLevels::all);
        let lookup = |level| {
            let scope = Some(PathLevels::only(level));
            let kb = &read.settings.keybindings;
            let (plugin_id, command_id) = match &owner {
                Some((plugin, _)) => (
                    plugin.clone(),
                    key_dispatch::match_plugin_shortcut(manager, plugin, key, mods, kb, scope)?,
                ),
                None => key_dispatch::match_global_shortcut(manager, key, mods, kb, scope)?,
            };
            let action = manager
                .command_registry
                .find(&plugin_id, &command_id)?
                .action
                .clone();
            Some(BoundCommand {
                notice: InvokedNotice {
                    plugin_id,
                    command_id,
                    surface_id: source,
                },
                action,
            })
        };
        let mut bindings = Self {
            target: state.command_target(&read),
            ..Self::default()
        };
        if popup {
            bindings.popup = lookup(KeyLevel::Surface);
        } else if path.contains(KeyLevel::Surface) {
            bindings.surface = lookup(KeyLevel::Surface);
        }
        if path.contains(KeyLevel::Engine) {
            bindings.global = lookup(KeyLevel::Engine);
        }
        bindings
    }

    pub(crate) fn run_popup(&mut self, state: &mut MainViewState, engine: &EngineRead<'_>) -> bool {
        let command = self.popup.take();
        self.execute(command, state, engine)
    }

    pub(crate) fn run_at(
        &mut self,
        level: KeyLevel,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
    ) -> bool {
        let command = match level {
            KeyLevel::Surface => self.surface.take(),
            KeyLevel::Engine => self.global.take(),
            _ => None,
        };
        self.execute(command, state, engine)
    }

    fn execute(
        &mut self,
        command: Option<BoundCommand>,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
    ) -> bool {
        let Some(command) = command else { return false };
        if let Some(action) = command.action {
            let item = crate::adapters::ui::tools_menu::command_item(
                &command.notice.plugin_id,
                &command.notice.command_id,
                action,
            );
            let result = crate::adapters::ui::tools_menu::run_tool(
                state,
                engine,
                &item,
                &self.target,
                Some(command.notice),
                |notice| self.delivery = Some(Delivery::Notify(notice.clone())),
            );
            if let Err(blocked) = result {
                blocked.log_not_run("plugin command", &item.key);
                return false;
            }
        } else {
            self.delivery = Some(Delivery::Invoke(command.notice));
        }
        true
    }

    pub(crate) fn finish(self, manager: Option<&mut PluginManager>) {
        let Some(manager) = manager else { return };
        match self.delivery {
            Some(Delivery::Invoke(n)) => key_dispatch::dispatch_plugin_command(
                manager,
                &n.plugin_id,
                &n.command_id,
                n.surface_id,
            ),
            Some(Delivery::Notify(n)) => key_dispatch::emit_command_invoked(
                manager,
                &n.plugin_id,
                &n.command_id,
                n.surface_id,
            ),
            None => {}
        }
    }
}
