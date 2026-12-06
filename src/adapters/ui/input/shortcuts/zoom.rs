//! Zoom in / out / reset 단축키. 터미널·host 내장 kind 는 그 글꼴 설정을 바꾸고, 플러그인이 등록한 kind 는 설정을 바꾸지 않고
//! 그 surface 로 `surface.zoom_requested` 요청을 보낸다(배율과 유지 기간은 플러그인이 정한다).

#[cfg(test)]
mod tests;

use winit::keyboard::{Key, ModifiersState};

use crate::app::engine_action::{SettingsPatch, ZoomChange};
use crate::intent::RefreshTrigger;
use crate::state::attach_pending::deferred::{CommandSurfaceTarget, DeferredCommand};
use crate::state::command_target::CommandTarget;
use crate::view::main::MainView;
use tasty_key_match::matches_any_binding;

/// 키 입력과 명령 팔레트가 공유하는 줌 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZoomAction {
    In,
    Out,
    Reset,
}

impl MainView {
    pub(super) fn handle_zoom_shortcut(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine_read::EngineRead<'_>,
        kb: &crate::settings::KeybindingSettings,
        key: &Key,
        mods: ModifiersState,
        target: &CommandTarget,
    ) -> bool {
        let action = if matches_any_binding(&kb.zoom_in, key, mods) {
            ZoomAction::In
        } else if matches_any_binding(&kb.zoom_out, key, mods) {
            ZoomAction::Out
        } else if matches_any_binding(&kb.zoom_reset, key, mods) {
            ZoomAction::Reset
        } else {
            return false;
        };
        Self::apply_zoom(state, engine, action, target, RefreshTrigger::Shortcut)
    }

    /// 줌 실행. 명령 대상 surface 의 kind 가 줌 대상이 아니면 `false`. 대상이 생성 대기 초안이면 초안이 만들
    /// kind 로 판정해 걸어 두고, 생성된 surface 에 같은 판정으로 적용한다.
    pub(crate) fn apply_zoom(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine_read::EngineRead<'_>,
        action: ZoomAction,
        target: &CommandTarget,
        trigger: RefreshTrigger,
    ) -> bool {
        let change = match action {
            ZoomAction::In => ZoomChange::In,
            ZoomAction::Out => ZoomChange::Out,
            ZoomAction::Reset => ZoomChange::Reset,
        };
        match target.surface {
            Some(CommandSurfaceTarget::Pending(pending)) => {
                hold_zoom_for_draft(state, engine, pending, change, trigger)
            }
            Some(CommandSurfaceTarget::Surface(sid)) => {
                let Some(kind) = engine.find_surface_by_id(sid).map(|s| s.kind().to_string())
                else {
                    return false;
                };
                zoom_surface(state, engine, sid, &kind, change, trigger)
            }
            None => false,
        }
    }
}

/// `kind` surface 의 줌이 가는 곳.
#[derive(Debug)]
enum ZoomRoute {
    /// 터미널·host 내장 kind 의 글꼴 설정.
    Font(SettingsPatch),
    /// 플러그인이 등록한 kind. 설정을 바꾸지 않고 그 플러그인에 요청한다.
    Plugin,
}

/// `kind` 의 줌 경로. 줌 대상이 아니면 없다. 판정은 지금 등록된 정의의 `zoomable` 과 kind 출처다. 플러그인의 WebView
/// 설정 출처는 보지 않으므로 같은 이름의 출처가 남아 있어도 host 내장 kind 는 글꼴 설정으로 간다.
fn zoom_route(
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    kind: &str,
    change: ZoomChange,
) -> Option<ZoomRoute> {
    if kind == "terminal" {
        return Some(ZoomRoute::Font(SettingsPatch::FontSize {
            kind: None,
            change,
        }));
    }
    let def = engine.surface_registry.get(kind).filter(|d| d.zoomable)?;
    Some(match def.source {
        crate::runtime::surface_registry::KindSource::Plugin(_) => ZoomRoute::Plugin,
        crate::runtime::surface_registry::KindSource::HostBuiltin => {
            ZoomRoute::Font(SettingsPatch::FontSize {
                kind: Some(kind.to_string()),
                change,
            })
        }
    })
}

/// `sid`(kind `kind`)의 줌을 요청한다. 글꼴 설정은 실행 주체가 쌓인 변경을 순서대로 적용하고, 플러그인 요청은 대상을
/// 지금의 세대·kind 로 고정해 넘긴다.
fn zoom_surface(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    sid: u32,
    kind: &str,
    change: ZoomChange,
    trigger: RefreshTrigger,
) -> bool {
    match zoom_route(engine, kind, change) {
        None => false,
        Some(ZoomRoute::Font(patch)) => {
            state.dispatch_intent(
                crate::intent::Intent::PatchSettings(patch).from_user_shortcut("zoom"),
            );
            true
        }
        Some(ZoomRoute::Plugin) => {
            let Some(target) =
                crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
            else {
                return false;
            };
            state.dispatch_intent(
                crate::intent::UiIntent::RequestSurfaceZoom {
                    target,
                    kind: kind.to_string(),
                    change,
                    trigger,
                }
                .from_user_shortcut("zoom"),
            );
            true
        }
    }
}

/// 초안이 만들 kind 가 줌 대상이면 줌을 걸어 둔다. 대상이 아니면 걸지 않고 false 다.
fn hold_zoom_for_draft(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    pending: crate::state::attach_pending::PendingId,
    change: ZoomChange,
    trigger: RefreshTrigger,
) -> bool {
    let Some(entry) = state.attach_pending.waiting_entry(engine, pending) else {
        tracing::info!(
            "zoom for pending {} dropped: the draft is no longer waiting",
            pending.0
        );
        return false;
    };
    let kind = entry.kind.clone();
    if zoom_route(engine, &kind, change).is_none() {
        tracing::info!(
            "zoom for pending {} ignored: a '{kind}' surface does not zoom",
            pending.0
        );
        return false;
    }
    state.attach_pending.deferred.push(
        pending,
        DeferredCommand::Zoom {
            change,
            kind,
            trigger,
        },
    );
    true
}

/// 초안에 건 줌을 생성된 `sid` 에 적용한다. 접수 때와 kind 가 다르면 적용하지 않고 버린다.
pub(crate) fn run_held_zoom(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    change: ZoomChange,
    kind: &str,
    trigger: RefreshTrigger,
    sid: u32,
) {
    let now = engine.find_surface_by_id(sid).map(|s| s.kind().to_string());
    if now.as_deref() != Some(kind) {
        tracing::info!(
            "deferred zoom dropped: surface {sid} is {now:?}, not the accepted '{kind}'"
        );
        return;
    }
    if !zoom_surface(state, engine, sid, kind, change, trigger) {
        tracing::info!("deferred zoom did nothing on surface {sid}");
    }
}
