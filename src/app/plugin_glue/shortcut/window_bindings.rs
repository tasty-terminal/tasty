//! 한 키에 맞은 명령과 그 사건의 대상. View에는 레지스트리나 다른 플러그인의 송신기를 넘기지 않는다.

use crate::adapters::ui::input::key_level::{KeyLevel, PathLevels};
use crate::adapters::ui::input::key_nodes::PluginKeyStep;
use crate::adapters::ui::popup::PopupScope;
use crate::plugin::{PluginManager, manifest::ToolAction};
use crate::plugin_bridge::key_dispatch;
use crate::runtime::{engine_access::EngineMut, engine_read::EngineRead};
use crate::state::{
    MainViewState, attach_pending::deferred::InvokedNotice, command_target::CommandTarget,
};
use winit::keyboard::{Key, ModifiersState};

struct BoundCommand {
    notice: InvokedNotice,
    action: Option<ToolAction>,
}

impl BoundCommand {
    fn find(
        manager: &PluginManager,
        owner: Option<&(String, Option<u32>)>,
        engine: &EngineRead<'_>,
        key: &Key,
        mods: ModifiersState,
        levels: PathLevels,
    ) -> Option<Self> {
        let levels = Some(levels);
        let kb = &engine.settings.keybindings;
        let (plugin_id, command_id, surface_id) = match owner {
            Some((plugin, source)) => (
                plugin.clone(),
                key_dispatch::match_plugin_shortcut(manager, plugin, key, mods, kb, levels)?,
                *source,
            ),
            None => {
                let (plugin, command) =
                    key_dispatch::match_global_shortcut(manager, key, mods, kb, levels)?;
                (plugin, command, None)
            }
        };
        let action = manager
            .command_registry
            .find(&plugin_id, &command_id)?
            .action
            .clone();
        Some(Self {
            notice: InvokedNotice {
                plugin_id,
                command_id,
                surface_id,
            },
            action,
        })
    }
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
        let popup_owner = step.popup_owner.and_then(|id| {
            let popup = manager.popup_instance(id)?;
            let surface = match state.popups.plugin_scope(id) {
                Some(PopupScope::Surface(sid)) => Some(*sid),
                _ => None,
            };
            Some((popup.plugin_id.clone(), surface))
        });
        let popup = popup_owner.is_some();
        let popup_surface = popup_owner.as_ref().and_then(|(_, sid)| *sid);
        let owner = popup_owner.or_else(|| {
            key_dispatch::focused_plugin_surface(state, &engine.as_ref())
                .map(|(p, sid)| (p, Some(sid)))
        });
        if crate::shortcuts::webview_edit_for_surface_key(
            if popup {
                None
            } else {
                state.focused_surface_id(&read)
            },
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
            BoundCommand::find(
                manager,
                owner.as_ref(),
                &read,
                key,
                mods,
                PathLevels::only(level),
            )
        };
        let mut bindings = Self {
            target: popup_surface
                .and_then(|sid| state.command_target_for_surface(&read, sid))
                .unwrap_or_else(|| state.command_target(&read)),
            ..Self::default()
        };
        if popup {
            if popup_surface.is_some() {
                bindings.popup = lookup(KeyLevel::Surface);
            }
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

/// 전달된 WebView 키는 입력을 받은 surface에 묶인다. 같은 명령 조회·실행을 사용하고, native 입구의
/// 일치 순서와 편집 우선권은 유지한다.
pub(crate) fn run_forwarded_plugin_binding(
    state: &mut MainViewState,
    engine: &EngineMut<'_>,
    manager: Option<&mut PluginManager>,
    has_webview: impl Fn(u32) -> bool,
    key: &Key,
    mods: ModifiersState,
    sid: u32,
) -> bool {
    let Some(manager) = manager else { return false };
    let read = engine.read();
    if crate::adapters::ui::input::key_nodes::received_key_blocked(state, &read, sid)
        || crate::shortcuts::webview_edit_for_surface_key(Some(sid), has_webview, &read, key, mods)
            .is_some()
    {
        return false;
    }
    let owner = key_dispatch::plugin_surface(&engine.as_ref(), sid).map(|(p, s)| (p, Some(s)));
    let command = BoundCommand::find(manager, owner.as_ref(), &read, key, mods, PathLevels::all());
    let target = state
        .command_target_for_surface(&read, sid)
        .unwrap_or(CommandTarget {
            surface: Some(
                crate::state::attach_pending::deferred::CommandSurfaceTarget::Surface(sid),
            ),
            ..Default::default()
        });
    let mut bindings = WindowPluginBindings {
        target,
        ..Default::default()
    };
    let handled = bindings.execute(command, state, &read);
    bindings.finish(Some(manager));
    handled
}

#[cfg(test)]
pub(super) fn run_shortcut_action(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    mgr: Option<&mut PluginManager>,
    (plugin_id, command_id, surface_id): (String, String, Option<u32>),
    action: ToolAction,
    target: &CommandTarget,
) -> bool {
    let mut bindings = WindowPluginBindings {
        target: *target,
        ..Default::default()
    };
    let command = BoundCommand {
        notice: InvokedNotice {
            plugin_id,
            command_id,
            surface_id,
        },
        action: Some(action),
    };
    let handled = bindings.execute(Some(command), state, engine);
    bindings.finish(mgr);
    handled
}
