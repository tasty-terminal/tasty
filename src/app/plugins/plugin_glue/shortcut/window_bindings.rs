//! 한 키에 맞은 명령과 그 사건의 대상. View에는 레지스트리나 다른 플러그인의 송신기를 넘기지 않는다.

use crate::adapters::ui::input::key_level::{BindingMatches, BindingSite, KeyLevel, PathLevels};
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::input::tree::KeyPath;
use crate::plugin::{PluginManager, manifest::ToolAction};
use crate::plugin_bridge::key_dispatch;
use crate::runtime::{engine::engine_access::EngineMut, engine::engine_read::EngineRead};
use crate::state::{
    MainViewState, attach_pending::deferred::InvokedNotice, focusing::command_target::CommandTarget,
};
use winit::keyboard::{Key, ModifiersState};

struct BoundCommand {
    target: CommandTarget,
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
        target: CommandTarget,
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
            target,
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
    popups: Vec<(u64, BoundCommand)>,
    surface: Option<BoundCommand>,
    global: Option<BoundCommand>,
    delivery: Option<Delivery>,
}

impl WindowPluginBindings {
    pub(crate) fn for_path(
        state: &MainViewState,
        engine: &EngineRead<'_>,
        manager: Option<&PluginManager>,
        has_webview: impl Fn(u32) -> bool,
        key: &Key,
        mods: ModifiersState,
        path: &KeyPath,
    ) -> Self {
        let Some(manager) = manager else {
            return Self::default();
        };
        let mut owners = path
            .popup_nodes()
            .filter_map(|node| {
                let PopupNode::Plugin(id) = node else {
                    return None;
                };
                let plugin = manager.popup_instance(id)?.plugin_id.clone();
                let sid = match state.popups.plugin_scope(id) {
                    Some(PopupScope::Surface(sid)) => Some(*sid),
                    _ => None,
                };
                Some((id, (plugin, sid)))
            })
            .peekable();
        let closest_popup = owners.peek().map(|(_, owner)| owner.clone());
        let focused = key_dispatch::focused_plugin_surface(state, engine)
            .map(|(plugin, sid)| (plugin, Some(sid)));
        let sid = state.focused_surface_id(engine);
        if closest_popup.is_none()
            && crate::shortcuts::webview_edit_for_surface_key(sid, has_webview, engine, key, mods)
                .is_some()
        {
            return Self::default();
        }
        let lookup = |owner, level, target| {
            BoundCommand::find(
                manager,
                owner,
                engine,
                key,
                mods,
                PathLevels::only(level),
                target,
            )
        };
        let mut result = Self::default();
        for (id, owner) in owners {
            if let Some(target) = owner
                .1
                .and_then(|sid| state.command_target_for_surface(engine, sid))
                && let Some(command) = BoundCommand::find(
                    manager,
                    Some(&owner),
                    engine,
                    key,
                    mods,
                    PathLevels::only(KeyLevel::Surface),
                    target,
                )
            {
                result.popups.push((id, command));
            }
        }
        let target = state.command_target(engine);
        if path.levels().contains(KeyLevel::Surface)
            && let Some((_, PopupScope::Surface(sid))) = path.owner_at(KeyLevel::Surface)
            && let Some(owner) = &focused
            && owner.1 == Some(sid)
        {
            result.surface = lookup(Some(owner), KeyLevel::Surface, target);
        }
        if path.levels().contains(KeyLevel::Engine) {
            let owner = closest_popup.as_ref().or(focused.as_ref());
            let global_target = closest_popup
                .as_ref()
                .and_then(|(_, sid)| *sid)
                .and_then(|sid| state.command_target_for_surface(engine, sid))
                .unwrap_or(target);
            result.global = lookup(owner, KeyLevel::Engine, global_target);
        }
        result
    }

    pub(crate) fn matches(&self) -> BindingMatches {
        let mut levels = PathLevels::empty();
        if self.surface.is_some() {
            levels = levels.with(KeyLevel::Surface);
        }
        if self.global.is_some() {
            levels = levels.with(KeyLevel::Engine);
        }
        BindingMatches {
            levels,
            popups: self.popups.iter().map(|(id, _)| *id).collect(),
        }
    }

    pub(crate) fn run_site(
        &mut self,
        site: BindingSite,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
    ) -> bool {
        let command = match site {
            BindingSite::Popup(id) => self
                .popups
                .iter()
                .position(|(owner, _)| *owner == id)
                .map(|i| self.popups.remove(i).1),
            BindingSite::Level(KeyLevel::Surface) => self.surface.take(),
            BindingSite::Level(KeyLevel::Engine) => self.global.take(),
            BindingSite::Level(_) => None,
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
            let item = crate::adapters::ui::menus::tools_menu::command_item(
                &command.notice.plugin_id,
                &command.notice.command_id,
                action,
            );
            let result = crate::adapters::ui::menus::tools_menu::run_tool(
                state,
                engine,
                &item,
                &command.target,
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

/// 입력 시점의 명령이 여전히 등록되어 있고 수신 페이지가 실행할 수 있을 때만 그 명령을 실행한다.
pub(crate) fn run_forwarded_plugin_binding(
    state: &mut MainViewState,
    engine: &EngineMut<'_>,
    manager: Option<&mut PluginManager>,
    scope: tasty_plugin_manifest::CommandScope,
    (plugin, command): &(String, String),
    target: CommandTarget,
) -> bool {
    let Some(manager) = manager else { return false };
    let read = engine.read();
    let owner = target
        .surface_id()
        .and_then(|sid| key_dispatch::plugin_surface(&read, sid));
    if manager.config.is_disabled(plugin)
        || owner.as_ref().is_some_and(|(id, _)| id != plugin)
        || (scope == tasty_plugin_manifest::CommandScope::Surface && owner.is_none())
    {
        return false;
    }
    let Some(entry) = manager
        .command_registry
        .find(plugin, command)
        .filter(|entry| entry.scope == scope)
    else {
        return false;
    };
    let command = BoundCommand {
        target,
        notice: InvokedNotice {
            plugin_id: plugin.clone(),
            command_id: command.clone(),
            surface_id: owner.map(|(_, sid)| sid),
        },
        action: entry.action.clone(),
    };
    let mut bindings = WindowPluginBindings::default();
    let handled = bindings.execute(Some(command), state, &read);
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
    let mut bindings = WindowPluginBindings::default();
    let command = BoundCommand {
        target: *target,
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
