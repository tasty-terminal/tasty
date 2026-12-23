//! GUI 요청의 대상 자원을 가진 창을 찾는다. 자원 ID 해석은 core::request_target을 공유한다.

use crate::app::App;
use crate::core::request_target::request_resource_id;
use winit::window::WindowId;

/// 아래 메서드의 single_parent 폴백은 한 창 안에서만 유일성을 확인한다.
/// 대상 ID 없이 여러 창 중 하나를 골라야 하면 --surface를 요구한다.
/// 이미 ID가 지정됐다면 이 오류로 가로채지 않고 라우터가 대상 부재를 알리게 한다.
fn ambiguous_parent_fallback_requires_surface(
    method: &str,
    main_window_count: usize,
    target_named: bool,
) -> bool {
    !target_named
        && main_window_count > 1
        && matches!(
            method,
            "terminal.kill"
                | "terminal.release"
                | "terminal.respawn"
                | "terminal.broadcast"
                | "terminal.set_nickname"
        )
}

/// External 부모는 어느 창에도 속하지 않으므로 창이 여럿이면 `workspace`로 창을 고르게 한다.
/// 조회인 `terminal.children`·`terminal.tree`도 External 키로 부르면 포커스 창으로 새지 않도록 포함한다.
/// 기준을 생략했을 때는 다르다: children은 유일한 로컬 부모로 대신하고, tree는 기준을 반드시 받는다.
fn external_parent_requires_workspace(
    method: &str,
    main_window_count: usize,
    params: &serde_json::Value,
) -> bool {
    main_window_count > 1
        && params.get("parent_external").is_some_and(|v| !v.is_null())
        && matches!(
            method,
            "terminal.children"
                | "terminal.tree"
                | "terminal.kill"
                | "terminal.release"
                | "terminal.respawn"
                | "terminal.broadcast"
                | "terminal.set_nickname"
        )
}

impl App {
    /// 한 요청이 여러 engine의 surface를 가리킬 수 있는 메서드면 모든 engine의 열린 surface를 붙인다.
    /// 핸들러는 전달받은 engine 하나만 보므로 다른 창의 열린 surface를 닫힌 것으로 오판하지 않게 한다.
    pub(crate) fn with_open_surfaces_if_needed<'a>(
        &self,
        checked: &crate::ipc::handler::CheckedRequest<'a>,
    ) -> Option<crate::ipc::handler::CheckedRequest<'a>> {
        let request = checked.request();
        crate::core::request_target::needs_open_surfaces_of_every_engine(&request.method).then(
            || {
                checked.with_open_surfaces(crate::core::request_target::open_surfaces_of(
                    self.engines().all(),
                ))
            },
        )
    }

    /// 자원 ID, 문자열 workspace 순서로 소유 창을 찾는다. surface nickname은 요청 게이트가 접수할 때
    /// surface ID로 바꿔 두므로 자원 ID로 찾는다.
    /// 모호한 workspace 이름이나 대상 없는 다중 창 요청의 오류를 포커스 폴백으로 덮지 않는다.
    pub(crate) fn find_request_owner(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<Option<WindowId>, String> {
        self.engines.sessions.request_window(
            self.view.views.keys().copied(),
            self.workspace_window_count(),
            method,
            params,
        )
    }
}

impl crate::app::engine_registry::SessionRoots {
    /// Follow the published window order. The engine only needs IDs, even for a multi-window request.
    pub(in super::super) fn window_with_resource<'a>(
        &'a self,
        order: impl Iterator<Item = WindowId> + 'a,
        resource: crate::core::request_target::ResourceId,
    ) -> Option<WindowId> {
        self.windows_in(order)
            .find(|(_, e)| crate::core::request_target::engine_has_resource(e, resource))
            .map(|(window, _)| window)
    }

    /// A named request can fall through to its parked owner. Only an implicit target may use focus.
    /// Check ambiguous or malformed window targets even when admission already fixed an engine.
    pub(in super::super) fn structural_target<'a>(
        &'a self,
        order: impl Iterator<Item = WindowId> + Clone + 'a,
        main_window_count: usize,
        focus: Option<WindowId>,
        fixed: Option<crate::runtime::engine::engine_session::EngineId>,
        request: &crate::ipc::protocol::JsonRpcRequest,
    ) -> Result<crate::runtime::engine::engine_session::EngineId, String> {
        let named = request_resource_id(&request.method, &request.params);
        let owner =
            self.request_window(order, main_window_count, &request.method, &request.params)?;
        let window = if named.is_some() {
            owner
        } else {
            owner.or(focus)
        };
        // 창에 없는 workspace 를 지정했으면 그 workspace 를 가진 보관 engine 이 먼저다.
        let parked = (owner.is_none() && named.is_none())
            .then(|| self.parked_with_workspace_target(&request.params))
            .flatten();
        fixed
            .or(parked)
            .or_else(|| self.journal_engine(window, named))
            .ok_or_else(|| unavailable_engine_message(request))
    }

    pub(in super::super) fn request_window<'a>(
        &'a self,
        order: impl Iterator<Item = WindowId> + Clone + 'a,
        main_window_count: usize,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<Option<WindowId>, String> {
        resolve_request_owner(
            method,
            params,
            main_window_count,
            |rid| self.window_with_resource(order.clone(), rid),
            |target| {
                if let Some(id) = target.id
                    && let Some((window, _)) = self
                        .windows_in(order.clone())
                        .find(|(_, e)| e.has_workspace(id))
                {
                    return Ok(Some(window));
                }
                target.name.map_or(Ok(None), |name| {
                    super::super::window_access::find_workspace_by_name(
                        self.windows_in(order.clone())
                            .map(|(window, engine)| (window, engine.core)),
                        name,
                    )
                })
            },
        )
    }
}

/// 요청의 `workspace` 인자가 가리키는 것. 숫자는 id 이고, 문자열은 이름이면서 숫자로 읽히면 id 이기도 하다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct NamedWorkspace<'a> {
    pub(in super::super) id: Option<u32>,
    pub(in super::super) name: Option<&'a str>,
}

/// 플러그인은 workspace id 를 숫자로, CLI 는 문자열로 보낸다. 어느 쪽도 아니면 지정하지 않은 것이다.
pub(in super::super) fn named_workspace(params: &serde_json::Value) -> Option<NamedWorkspace<'_>> {
    let value = params.get("workspace")?;
    if let Some(name) = value.as_str() {
        return Some(NamedWorkspace {
            id: name.parse().ok(),
            name: Some(name),
        });
    }
    let id = u32::try_from(value.as_u64()?).ok()?;
    Some(NamedWorkspace {
        id: Some(id),
        name: None,
    })
}

pub(in super::super) fn unavailable_engine_message(
    request: &crate::ipc::protocol::JsonRpcRequest,
) -> String {
    request_resource_id(&request.method, &request.params).map_or_else(
        || "no engine is available for structural request".to_owned(),
        |resource| crate::core::request_target::unowned_target_message(resource, &request.method),
    )
}

/// 핸들러가 받을 `surface_id`를 실은 `surface.meta.*` 요청. 이 메서드들은 `workspace`를 쓰지 않으므로,
/// 메인 창에 없는 surface를 `workspace` 창으로 보내지 않고 호출부의 parked 조회와 공용 거절로 넘긴다.
/// 그 창 engine으로 가면 parked engine에 열린 surface를 없는 것으로 판정한다.
fn names_a_usable_meta_surface(method: &str, params: &serde_json::Value) -> bool {
    matches!(
        method,
        "surface.meta.set" | "surface.meta.get" | "surface.meta.unset" | "surface.meta.list"
    ) && crate::ipc::handler::surface_id_param(params).is_ok()
}

/// [`App::find_request_owner`]의 판정. 창 조회는 호출자가 넘긴다.
fn resolve_request_owner<W>(
    method: &str,
    params: &serde_json::Value,
    main_window_count: usize,
    find_main_with_resource: impl FnOnce(crate::core::request_target::ResourceId) -> Option<W>,
    find_main_with_workspace_target: impl FnOnce(NamedWorkspace<'_>) -> Result<Option<W>, String>,
) -> Result<Option<W>, String> {
    let named = request_resource_id(method, params);
    if let Some(rid) = named {
        let found = find_main_with_resource(rid);
        if found.is_some() {
            return Ok(found);
        }
    }
    if names_a_usable_meta_surface(method, params) {
        return Ok(None);
    }
    if let Some(target) = named_workspace(params) {
        return find_main_with_workspace_target(target);
    }
    if external_parent_requires_workspace(method, main_window_count, params) {
        return Err(format!(
            "multiple windows open; 'workspace' is required for '{method}' with \
             'parent_external' (cannot infer the target window from focus)"
        ));
    }
    if ambiguous_parent_fallback_requires_surface(method, main_window_count, named.is_some()) {
        return Err(format!(
            "multiple windows open; --surface is required for '{method}' \
             (cannot infer the target window from focus)"
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_window_allows_omitted_surface_for_ambiguous_methods() {
        for method in [
            "terminal.kill",
            "terminal.release",
            "terminal.respawn",
            "terminal.broadcast",
            "terminal.set_nickname",
        ] {
            assert!(
                !ambiguous_parent_fallback_requires_surface(method, 1, false),
                "{method}: 창이 하나이면 --surface 생략을 허용해야 한다"
            );
        }
        assert!(!ambiguous_parent_fallback_requires_surface(
            "terminal.kill",
            0,
            false
        ));
    }

    #[test]
    fn multiple_windows_reject_omitted_surface_for_ambiguous_methods() {
        for method in [
            "terminal.kill",
            "terminal.release",
            "terminal.respawn",
            "terminal.broadcast",
            "terminal.set_nickname",
        ] {
            assert!(
                ambiguous_parent_fallback_requires_surface(method, 2, false),
                "{method}: 창이 둘이면 --surface를 요구해야 한다"
            );
        }
    }

    /// 명시한 ID가 없다는 오류를 --surface 생략 오류로 덮지 않아야 한다.
    #[test]
    fn a_named_target_is_not_answered_with_the_ambiguity_error() {
        for method in [
            "terminal.kill",
            "terminal.release",
            "terminal.respawn",
            "terminal.broadcast",
            "terminal.set_nickname",
        ] {
            assert!(
                !ambiguous_parent_fallback_requires_surface(method, 2, true),
                "{method}: 이미 지정한 ID의 부재를 --surface 생략 오류로 덮으면 안 된다"
            );
            assert!(
                ambiguous_parent_fallback_requires_surface(method, 2, false),
                "{method}: 대상이 없으면 다중 창 폴백을 거절해야 한다"
            );
        }
    }

    #[test]
    fn unrelated_methods_are_unaffected_even_with_multiple_windows() {
        assert!(!ambiguous_parent_fallback_requires_surface(
            "terminal.spawn",
            2,
            false
        ));
        assert!(!ambiguous_parent_fallback_requires_surface(
            "terminal.tell",
            2,
            false
        ));
        assert!(!ambiguous_parent_fallback_requires_surface(
            "terminal.children",
            2,
            false
        ));
    }

    const META: [&str; 4] = [
        "surface.meta.set",
        "surface.meta.get",
        "surface.meta.unset",
        "surface.meta.list",
    ];
    /// `workspace` 문자열이 가리키는 창.
    const NAMED_WINDOW: u8 = 1;

    /// 대상 자원을 가진 메인 창이 없고 `workspace` 이름 조회가 `by_name`으로 답하는 두 창 상태에서 판정한다.
    fn owner_without_resource(
        method: &str,
        params: serde_json::Value,
        by_name: Result<Option<u8>, String>,
    ) -> Result<Option<u8>, String> {
        resolve_request_owner(method, &params, 2, |_| None, |_| by_name)
    }

    fn ambiguous_name() -> Result<Option<u8>, String> {
        Err("workspace name 'main' matches 2 windows".to_owned())
    }

    /// 메인 창에 없는 유효한 surface를 가리키는 meta 요청은 `workspace` 창으로 가지 않는다.
    /// 호출부가 parked engine을 찾고, 거기에도 없으면 공용 대상 부재 문구로 거절한다.
    #[test]
    fn a_meta_call_naming_a_surface_skips_the_workspace_fallback() {
        let params = serde_json::json!({ "surface_id": 7, "key": "k", "workspace": "main" });
        for method in META {
            assert_eq!(
                owner_without_resource(method, params.clone(), Ok(Some(NAMED_WINDOW))),
                Ok(None),
                "{method}"
            );
            assert_eq!(
                owner_without_resource(method, params.clone(), ambiguous_name()),
                Ok(None),
                "{method}: 이름 모호 오류보다 명시한 surface가 앞선다"
            );
        }
    }

    /// 메인 창에 있는 surface는 지금처럼 그 창이 처리한다.
    #[test]
    fn a_meta_call_naming_a_surface_in_a_window_goes_to_that_window() {
        let params = serde_json::json!({ "surface_id": 7, "key": "k", "workspace": "main" });
        for method in META {
            assert_eq!(
                resolve_request_owner(method, &params, 2, |_| Some(2u8), |_| Ok(Some(1u8))),
                Ok(Some(2)),
                "{method}"
            );
        }
    }

    /// 다른 메서드의 라우팅 순서는 그대로다.
    #[test]
    fn other_surface_methods_keep_the_workspace_fallback() {
        let params = serde_json::json!({ "surface_id": 7, "workspace": "main" });
        for method in ["surface.locate", "surface.send", "terminal.parent"] {
            assert_eq!(
                owner_without_resource(method, params.clone(), Ok(Some(NAMED_WINDOW))),
                Ok(Some(NAMED_WINDOW)),
                "{method}"
            );
            assert!(
                owner_without_resource(method, params.clone(), ambiguous_name()).is_err(),
                "{method}"
            );
        }
    }

    /// 핸들러가 받지 않을 `surface_id`(u32 밖, PTY 공간, 없음)를 실은 meta 요청은 지금처럼
    /// `workspace` 창으로 가서 그 창 핸들러가 인자 오류를 내거나, 이름 모호 오류를 받는다.
    #[test]
    fn a_meta_call_with_an_unusable_surface_id_keeps_the_workspace_fallback() {
        let pty = crate::runtime::terminals::terminal_store::PTY_ID_BASE;
        let unusable = [
            serde_json::json!({ "surface_id": u64::from(u32::MAX) + 1, "workspace": "main" }),
            serde_json::json!({ "surface_id": pty, "workspace": "main" }),
            serde_json::json!({ "surface_id": "7", "pane_id": 3, "workspace": "main" }),
            serde_json::json!({ "pane_id": 3, "workspace": "main" }),
        ];
        for method in META {
            for params in &unusable {
                assert_eq!(
                    owner_without_resource(method, params.clone(), Ok(Some(NAMED_WINDOW))),
                    Ok(Some(NAMED_WINDOW)),
                    "{method} {params}"
                );
                assert!(
                    owner_without_resource(method, params.clone(), ambiguous_name()).is_err(),
                    "{method} {params}"
                );
            }
            // 대상이 하나도 없으면 호출부가 포커스 창으로 보낸다.
            assert_eq!(
                owner_without_resource(
                    method,
                    serde_json::json!({ "workspace": "nowhere" }),
                    Ok(None)
                ),
                Ok(None),
                "{method}"
            );
        }
    }

    #[test]
    fn a_workspace_is_named_by_a_number_or_by_text() {
        let named = |value: serde_json::Value| {
            let params = serde_json::json!({ "workspace": value });
            named_workspace(&params).map(|w| (w.id, w.name.map(str::to_owned)))
        };
        assert_eq!(named(serde_json::json!(7)), Some((Some(7), None)));
        assert_eq!(
            named(serde_json::json!("7")),
            Some((Some(7), Some("7".to_owned())))
        );
        assert_eq!(
            named(serde_json::json!("main")),
            Some((None, Some("main".to_owned())))
        );
        for unusable in [
            serde_json::json!(null),
            serde_json::json!(-1),
            serde_json::json!(u64::from(u32::MAX) + 1),
        ] {
            assert_eq!(named(unusable.clone()), None, "{unusable}");
        }
        assert_eq!(named_workspace(&serde_json::json!({})), None);
    }

    /// 플러그인이 숫자로 준 workspace 도 그것을 가진 창을 찾는 데 쓴다.
    #[test]
    fn a_numeric_workspace_is_looked_up_like_a_named_one() {
        let params = serde_json::json!({ "workspace": 7 });
        let owner = resolve_request_owner(
            "attach.agent_target",
            &params,
            2,
            |_| None::<u8>,
            |target| Ok((target.id == Some(7)).then_some(NAMED_WINDOW)),
        );
        assert_eq!(owner, Ok(Some(NAMED_WINDOW)));
    }

    #[test]
    fn an_external_parent_needs_a_workspace_only_with_several_windows() {
        let external = serde_json::json!({ "parent_external": "codex:t", "child": 0 });
        for method in [
            "terminal.children",
            "terminal.tree",
            "terminal.kill",
            "terminal.release",
            "terminal.respawn",
            "terminal.broadcast",
            "terminal.set_nickname",
        ] {
            assert!(
                external_parent_requires_workspace(method, 2, &external),
                "{method}"
            );
            assert!(
                !external_parent_requires_workspace(method, 1, &external),
                "{method}"
            );
        }
        assert!(!external_parent_requires_workspace(
            "terminal.children",
            2,
            &serde_json::json!({ "surface": 7 })
        ));
        assert!(!external_parent_requires_workspace(
            "terminal.children",
            2,
            &serde_json::json!({ "parent_external": null })
        ));
        assert!(!external_parent_requires_workspace(
            "terminal.tell",
            2,
            &external
        ));
    }
}
