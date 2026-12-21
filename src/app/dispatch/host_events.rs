//! 대기 중인 호스트 이벤트를 프로토콜 payload로 바꿔 전달한다.

mod misc;
mod pane;
pub(in crate::app) mod surface;
mod tab;
mod workspace;

#[cfg(test)]
#[path = "host_events/tests/created_window_tests.rs"]
mod created_window_tests;
#[cfg(test)]
#[path = "host_events/tests/focus_delivery_tests.rs"]
mod focus_delivery_tests;
#[cfg(all(test, unix))]
#[path = "host_events/tests/process_delivery_tests.rs"]
mod process_delivery_tests;
#[cfg(test)]
#[path = "host_events/tests/resize_delivery_tests.rs"]
mod resize_delivery_tests;

use crate::app::App;
use crate::app::window_access::engines_mut;
use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::PendingHostEvent;

pub(crate) fn take_current_host_events(engine: &mut EngineMut<'_>) -> Vec<PendingHostEvent> {
    let mut events = engine.take_pending_host_events();
    let departed = &engine.runtime.departed_surfaces;
    events.retain(|event| match event {
        PendingHostEvent::SurfaceTitleChanged {
            surface_id,
            generation,
            ..
        } => engine
            .runtime
            .terminals
            .matches_generation(*surface_id, *generation),
        // 닫기 이벤트는 이 큐보다 먼저 나간다. 닫힌 surface의 크기와 조합을 그 뒤에 알리지 않는다.
        PendingHostEvent::SurfaceResized { surface_id, .. } => engine.has_surface(*surface_id),
        PendingHostEvent::ImeCompositionStart { surface_id }
        | PendingHostEvent::ImeCompositionEnd { surface_id } => {
            engine.has_surface(*surface_id) || departed.contains(surface_id)
        }
        PendingHostEvent::FileStepRequested { target, kind, .. }
        | PendingHostEvent::SurfaceRefreshRequested { target, kind, .. }
        | PendingHostEvent::SurfaceZoomRequested { target, kind, .. } => {
            crate::core::host_event::refresh_target_current(&engine.as_ref(), target, kind)
        }
        _ => true,
    });
    events
}

/// 프로세스의 시작과 종료를 알리는 이벤트의 surface.
fn process_surface(event: &PendingHostEvent) -> Option<u32> {
    match event {
        PendingHostEvent::ProcessStarted { surface_id, .. }
        | PendingHostEvent::ProcessExited { surface_id, .. } => Some(*surface_id),
        _ => None,
    }
}

/// 프로세스는 구조를 확정하기 전에 뜨므로 시작과 종료가 생성보다 먼저 쌓일 수 있다. 같은 surface의 생성 뒤로
/// 옮기고 둘의 순서는 지킨다.
fn order_processes_after_creation(events: &mut [PendingHostEvent]) {
    for at in 0..events.len() {
        if let PendingHostEvent::SurfaceCreated { surface_id, .. } = &events[at] {
            let created = *surface_id;
            events[..=at].sort_by_key(|event| process_surface(event) == Some(created));
        }
    }
}

/// 생성 알림이 아직 큐에 오지 않은 surface의 시작과 종료는 큐에 되돌려 다음 발행을 기다린다. 생성은 요청이
/// 끝난 뒤에야 알리므로, 먼저 쌓인 것이 앞선 회차에 나갈 수 있다. 기다리는 사이 닫힌 surface의 시작은 버리고,
/// 시작을 알리지 않은 프로세스의 종료도 버린다. 닫기 이벤트가 이 큐보다 먼저 나갔다.
fn settle_process_events(
    events: &mut Vec<PendingHostEvent>,
    engine: &mut EngineMut<'_>,
    creation_unannounced: impl Fn(u32) -> bool,
) {
    let mut untold = Vec::new();
    let mut at = 0;
    while at < events.len() {
        let Some(surface) = process_surface(&events[at]) else {
            at += 1;
            continue;
        };
        if creation_unannounced(surface) {
            let held = events.remove(at);
            engine.enqueue_host_event(held);
            continue;
        }
        let gone = match &events[at] {
            PendingHostEvent::ProcessStarted { .. } => {
                let gone = !engine.has_surface(surface);
                if gone {
                    untold.push(surface);
                }
                gone
            }
            _ => untold.contains(&surface),
        };
        if gone {
            events.remove(at);
        } else {
            at += 1;
        }
    }
}

/// 조합 이벤트가 쌓인 engine에는 없지만 다른 engine에 있는 surface와, 이벤트가 쌓인 engine. 쌓은 뒤 옮겨 간 것이다.
/// 쌓인 이벤트만 훑으므로 조용한 회차에는 하는 일이 없다.
pub(crate) fn compositions_living_elsewhere<'a, I>(
    sessions: impl Fn() -> I,
) -> Vec<(crate::runtime::engine::engine_session::EngineId, u32)>
where
    I: Iterator<Item = &'a EngineSession>,
{
    let mut moved = Vec::new();
    for session in sessions() {
        for event in &session.runtime.pending_host_events {
            let (PendingHostEvent::ImeCompositionStart { surface_id }
            | PendingHostEvent::ImeCompositionEnd { surface_id }) = event
            else {
                continue;
            };
            if !session.core_state.has_surface(*surface_id)
                && sessions().any(|other| other.core_state.has_surface(*surface_id))
            {
                moved.push((session.id, *surface_id));
            }
        }
    }
    moved
}

impl App {
    pub(crate) fn dispatch_pending_host_events(&mut self) {
        for (state, mut engine) in engines_mut!(self).sessions() {
            observe_window_focus(state, &mut engine);
        }
        let now = std::time::Instant::now();
        let mut drained = std::mem::take(&mut self.state.pending_host_events);
        let moved = compositions_living_elsewhere(|| self.engines.sessions_in_any_order());
        for (engine, surface) in moved {
            if let Some(session) = self.engines.session_mut(engine) {
                session.runtime.departed_surfaces.push(surface);
            }
        }
        // Includes parked, pending and retiring owners; delivery never depends on a live View.
        drained.extend(drain_host_events(
            &self.services,
            self.engines.all_sessions_mut(),
            now,
            |surface| self.journal.creation_unannounced(surface),
        ));
        self.publish_host_events(drained);
        // 위에서 모든 창의 조합을 확인했으므로 다음 회차에는 필요 없다.
        for session in self.engines.sessions_in_any_order_mut() {
            session.runtime.departed_surfaces.clear();
            session.runtime.input_target_changes.clear();
        }
    }

    /// 닫는 창의 engine `closing`에 쌓인 이벤트를 닫기 통지보다 먼저 낸다. 저장 기록이 구조를 반영하는 중이거나 멈췄으면
    /// 이벤트를 낼 수 없어 큐에 남긴다. 다른 창의 이벤트 일부는 아직 그 창의 큐에 있다. 여기서 다른 engine의 것을 내면
    /// 그 창 안의 순서가 바뀌므로 정규 발행에 맡긴다. 닫기 큐는 정규 발행에서도 늘 먼저 나가므로 모두 내도 된다.
    pub(crate) fn publish_before_window_close(
        &mut self,
        closing: crate::runtime::engine::engine_session::EngineId,
    ) {
        if self.journal.is_halted() || self.journal.pauses_observation() {
            return;
        }
        self.dispatch_pending_surface_lifecycle();
        let moved = compositions_living_elsewhere(|| self.engines.sessions_in_any_order());
        // 옮겨 온 surface의 생성 알림은 처음 만든 engine의 큐에 있다. 프로세스의 시작과 종료는 그 뒤에 나가야 한다.
        let created_elsewhere: Vec<u32> = self
            .engines
            .sessions_in_any_order()
            .filter(|session| session.id != closing)
            .flat_map(|session| &session.runtime.pending_host_events)
            .filter_map(|event| match event {
                PendingHostEvent::SurfaceCreated { surface_id, .. } => Some(*surface_id),
                _ => None,
            })
            .collect();
        let Some(session) = self.engines.session_mut(closing) else {
            return;
        };
        for (engine, surface) in moved {
            if engine == closing {
                session.runtime.departed_surfaces.push(surface);
            }
        }
        let drained = drain_host_events(
            &self.services,
            std::iter::once(session),
            std::time::Instant::now(),
            |surface| {
                created_elsewhere.contains(&surface) || self.journal.creation_unannounced(surface)
            },
        );
        self.publish_host_events(drained);
    }

    /// 꺼낸 이벤트를 순서대로 플러그인과 Lua에 보낸다.
    fn publish_host_events(&mut self, drained: Vec<PendingHostEvent>) {
        if drained.is_empty() {
            return;
        }
        let scripts = self.autofire_scripts();
        macro_rules! af {
            () => {
                crate::hooks::lua::AutofireCtx {
                    scripts: &scripts,
                    guard: &mut self.lua_autofire,
                    runs: &mut self.lua_runs,
                }
            };
        }
        let lua_send = crate::app::dispatch::lua_commands::lua_send!(self);
        let lua = lua_send.as_ref();
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        for ev in drained {
            match ev {
                PendingHostEvent::SurfaceFocused {
                    surface_id,
                    prev_surface_id,
                } => surface::emit_focused(mgr, surface_id, prev_surface_id),
                PendingHostEvent::SurfaceUnfocused {
                    surface_id,
                    next_surface_id,
                } => surface::emit_unfocused(mgr, surface_id, next_surface_id),
                PendingHostEvent::SurfaceTitleChanged {
                    surface_id, title, ..
                } => surface::emit_title_changed(mgr, surface_id, title),
                PendingHostEvent::SurfaceResized {
                    surface_id,
                    width_px,
                    height_px,
                } => surface::emit_resized(mgr, surface_id, width_px, height_px),
                PendingHostEvent::SurfaceCreated {
                    surface_id,
                    kind,
                    tab_id,
                    pane_id,
                    workspace_id,
                    created_by_plugin,
                } => surface::emit_created(
                    mgr,
                    lua,
                    af!(),
                    surface_id,
                    kind,
                    tab_id,
                    pane_id,
                    workspace_id,
                    created_by_plugin,
                ),
                PendingHostEvent::WorkspaceActivated {
                    workspace_id,
                    prev_workspace_id,
                } => workspace::emit_activated(mgr, workspace_id, prev_workspace_id),
                PendingHostEvent::WorkspaceRenamed {
                    workspace_id,
                    name,
                    subtitle,
                    description,
                    user_direct,
                } => workspace::emit_renamed(
                    mgr,
                    lua,
                    af!(),
                    workspace::RenameEvent {
                        workspace_id,
                        name,
                        subtitle,
                        description,
                        user_direct,
                    },
                ),
                PendingHostEvent::WorkspaceCreated { workspace_id, name } => {
                    // 쌓을 때는 창을 모르므로 발행 시점의 소유 창을 찾는다.
                    let windows = self.engines.windows_in(self.view.views.keys().copied());
                    let window = workspace::created_window(
                        windows.map(|(wid, e)| (wid, e.core)),
                        workspace_id,
                    );
                    workspace::emit_created(mgr, lua, af!(), workspace_id, window, name)
                }
                PendingHostEvent::WorkspaceClosed {
                    workspace_id,
                    is_user_close,
                } => workspace::emit_closed(
                    mgr,
                    lua,
                    af!(),
                    workspace_id,
                    close_reason(is_user_close),
                ),
                PendingHostEvent::TabFocused {
                    tab_id,
                    pane_id,
                    prev_tab_id,
                } => tab::emit_focused(mgr, tab_id, pane_id, prev_tab_id),
                PendingHostEvent::TabRenamed {
                    tab_id,
                    title,
                    user_direct,
                } => tab::emit_renamed(mgr, lua, af!(), tab_id, title, user_direct),
                PendingHostEvent::TabCreated {
                    tab_id,
                    pane_id,
                    workspace_id,
                    kind,
                } => tab::emit_created(mgr, lua, af!(), tab_id, pane_id, workspace_id, kind),
                PendingHostEvent::TabClosed {
                    tab_id,
                    pane_id,
                    is_user_close,
                } => tab::emit_closed(
                    mgr,
                    lua,
                    af!(),
                    tab_id,
                    pane_id,
                    close_reason(is_user_close),
                ),
                PendingHostEvent::TabMoved {
                    tab_id,
                    from_pane,
                    to_pane,
                } => tab::emit_moved(mgr, tab_id, from_pane, to_pane),
                PendingHostEvent::PaneCreated {
                    pane_id,
                    workspace_id,
                } => pane::emit_created(mgr, lua, af!(), pane_id, workspace_id),
                PendingHostEvent::PaneClosed {
                    pane_id,
                    is_user_close,
                } => pane::emit_closed(mgr, lua, af!(), pane_id, close_reason(is_user_close)),
                PendingHostEvent::PaneSplit {
                    original_pane,
                    new_pane,
                    direction,
                } => pane::emit_split(mgr, original_pane, new_pane, direction),
                PendingHostEvent::SplitRatioChanged {
                    owner_id,
                    in_tab,
                    path,
                    ratio,
                } => pane::emit_ratio_changed(mgr, owner_id, in_tab, path, ratio),
                PendingHostEvent::ProcessStarted {
                    surface_id,
                    pid,
                    command,
                    ..
                } => misc::emit_process_started(mgr, surface_id, pid, command),
                PendingHostEvent::ImeCompositionStart { surface_id } => {
                    surface::emit_ime_start(mgr, surface_id)
                }
                PendingHostEvent::ImeCompositionEnd { surface_id } => {
                    surface::emit_ime_end(mgr, surface_id)
                }
                PendingHostEvent::ToolInvoked { tool_id, plugin_id } => {
                    misc::emit_tool_invoked(mgr, tool_id, plugin_id)
                }
                PendingHostEvent::ProcessExited {
                    surface_id,
                    exit_code,
                } => misc::emit_process_exited(mgr, surface_id, exit_code),
                PendingHostEvent::NotificationCreated {
                    id,
                    level,
                    title,
                    body,
                    source,
                } => misc::emit_notification_created(mgr, id, title, body, source, level),
                PendingHostEvent::HookFired {
                    hook_id,
                    event_kind,
                    surface_id,
                    exit_code: _,
                    payload,
                } => misc::emit_hook_fired(mgr, hook_id, event_kind, surface_id, payload),
                PendingHostEvent::PluginLoaded { plugin_id, version } => {
                    misc::emit_plugin_loaded(mgr, plugin_id, version)
                }
                PendingHostEvent::PluginEnableToggled { plugin_id, enabled } => {
                    misc::emit_plugin_enable_toggled(mgr, plugin_id, enabled)
                }
                PendingHostEvent::PluginUnloaded { plugin_id, reason } => {
                    misc::emit_plugin_unloaded(mgr, plugin_id, reason)
                }
                PendingHostEvent::PluginError {
                    plugin_id,
                    error_kind,
                    message,
                } => misc::emit_plugin_error(mgr, plugin_id, error_kind, message),
                PendingHostEvent::PluginRegistryChanged {
                    plugin_id,
                    change_kind,
                    detail,
                } => misc::emit_plugin_registry_changed(mgr, plugin_id, change_kind, detail),
                PendingHostEvent::PluginSurfaceKindRegistered {
                    plugin_id,
                    kind,
                    rendering,
                } => misc::emit_plugin_surface_kind_registered(mgr, plugin_id, kind, rendering),
                PendingHostEvent::FileStepRequested {
                    target,
                    kind,
                    forward,
                } => {
                    let payload = serde_json::json!({
                        "surface_id": target.surface_id(),
                        "kind": kind,
                        "forward": forward,
                    });
                    mgr.emit_host_event(
                        "surface.file_step_requested",
                        &payload,
                        tasty_plugin_protocol::EventScope::Surface,
                    );
                }
                PendingHostEvent::SurfaceRefreshRequested {
                    target,
                    kind,
                    trigger,
                } => surface::emit_refresh_requested(mgr, target.surface_id(), kind, trigger),
                PendingHostEvent::SurfaceZoomRequested {
                    target,
                    kind,
                    change,
                    trigger,
                    zoom,
                } => surface::emit_zoom_requested(
                    mgr,
                    target.surface_id(),
                    kind,
                    (change, trigger),
                    zoom,
                ),
            }
        }
    }
}

/// 창 하나의 포커스 변화를 감지해 plugin 이벤트 큐에 넣는다. 탭의 OSC 제목은 선택이 바뀔 때만 새 선택 surface의
/// 것으로 다시 읽는다. 키 포커스 진입(`surface.focused`)은 제목을 다시 읽지 않는다. 배경 탭의 포커스 변경은 여기서
/// 감지하지 않아 닫기·이동 경로가 직접 반영한다.
pub(crate) fn observe_window_focus(
    state: &mut crate::state::MainViewState,
    engine: &mut EngineMut<'_>,
) {
    if let Some(selected) = state.detect_selection_change(engine.core) {
        engine.refresh_tab_osc_title(selected);
    }
    let mut observed = {
        let core: &crate::core::CoreState = engine.core;
        state.detect_focus_change(|sid| core.has_surface(sid))
    };
    observed.extend(state.detect_workspace_activation(engine.core));
    observed.extend(state.detect_tab_focus_change(engine.core));
    // 조합 중인 surface가 이 창에서 사라졌거나 종류가 바뀌었으면 끝낸다. 닫힌 surface의 끝은 발행할 때 빠진다.
    state.ime_composition.leave_missing(
        |sid| engine.core.has_surface(sid),
        &engine.runtime.input_target_changes,
        &mut state.pending_host_events,
    );
    observed.append(&mut state.pending_host_events);
    engine.runtime.pending_host_events.extend(observed);
}

/// 닫기 사유. surface·탭·pane·workspace의 종료 이벤트가 같이 쓴다.
pub(super) fn close_reason(is_user_close: bool) -> tasty_plugin_protocol::events::LifecycleReason {
    use tasty_plugin_protocol::events::LifecycleReason;
    if is_user_close {
        LifecycleReason::User
    } else {
        LifecycleReason::Ipc
    }
}

/// 모든 세션의 대기 이벤트를 꺼낸다. 생성을 알리기 전에 옮겨 간 surface는 생성과 프로세스 이벤트가 서로 다른
/// 세션에서 나오므로, 순서는 이은 뒤에 맞춘다.
pub(crate) fn drain_host_events<'a>(
    services: &crate::app::services::AppServices,
    sessions: impl Iterator<Item = &'a mut EngineSession>,
    now: std::time::Instant,
    creation_unannounced: impl Fn(u32) -> bool,
) -> Vec<PendingHostEvent> {
    let mut drained = Vec::new();
    for session in sessions {
        let mut engine = session.borrow_mut();
        engine.enqueue_due_surface_sizes(now);
        drained.extend(drain_session_host_events(
            services,
            &mut engine,
            &creation_unannounced,
        ));
    }
    order_processes_after_creation(&mut drained);
    drained
}

/// 세션 하나의 대기 이벤트를 꺼낸다. 낡은 제목·새로고침 요청을 거르고 그 engine으로 훅 대기를 완료한다. 키 포커스
/// 진입(`surface.focused`)이 있어도 탭 제목을 다시 읽지 않는다. 제목 갱신은 `observe_window_focus`의 선택 변경 하나다.
pub(crate) fn drain_session_host_events(
    services: &crate::app::services::AppServices,
    engine: &mut EngineMut<'_>,
    creation_unannounced: impl Fn(u32) -> bool,
) -> Vec<PendingHostEvent> {
    let mut events = take_current_host_events(engine);
    settle_process_events(&mut events, engine, creation_unannounced);
    resolve_hook_fired_task_waits(services, &engine.as_ref(), &events);
    events
}

/// 이벤트를 다른 창의 이벤트와 합치기 전에 해당 engine으로 대기 작업을 완료한다.
/// 다른 engine을 넘기면 대기자를 깨울 waker hub가 달라진다.
fn resolve_hook_fired_task_waits(
    core: &crate::app::services::AppServices,
    engine: &EngineRef<'_>,
    events: &[PendingHostEvent],
) {
    for ev in events {
        if let PendingHostEvent::HookFired {
            hook_id, exit_code, ..
        } = ev
        {
            core.tasks.resolve_hook_task_wait(
                engine.task_scope,
                *hook_id,
                *exit_code,
                core.now_unix_millis() as u64,
            );
        }
    }
}

#[cfg(test)]
mod terminal_generation_tests {
    use super::*;

    #[test]
    fn the_real_host_queue_drops_only_the_old_connection_title() {
        let (_state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let surface = engine
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        let old = engine.runtime.terminals.generation(surface).unwrap();
        drop(engine.take_pending_host_events());
        engine.enqueue_host_event(PendingHostEvent::SurfaceTitleChanged {
            surface_id: surface,
            generation: old,
            title: "stale-title".into(),
        });
        engine.runtime.terminals.replace(
            surface,
            tasty_terminal::Terminal::new_detached(80, 24),
            None,
        );
        let current = engine.runtime.terminals.generation(surface).unwrap();
        engine.enqueue_host_event(PendingHostEvent::SurfaceTitleChanged {
            surface_id: surface,
            generation: current,
            title: "current-title".into(),
        });
        engine.enqueue_host_event(PendingHostEvent::SurfaceFocused {
            surface_id: surface,
            prev_surface_id: None,
        });
        let events = take_current_host_events(&mut engine);
        assert_eq!(events.len(), 2);
        assert!(
            matches!(&events[0], PendingHostEvent::SurfaceTitleChanged { title, .. } if title == "current-title")
        );
        assert!(matches!(events[1], PendingHostEvent::SurfaceFocused { .. }));
        assert!(engine.take_pending_host_events().is_empty());
    }
}
