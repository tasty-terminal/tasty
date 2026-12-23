//! Child terminal creation fixes its relation before entering the ordinary resource lifecycle.
use super::*;

pub(super) struct Spawn {
    request: create::Request,
    receipt: crate::runtime::terminals::child_terminal::Ticket,
}
impl Spawn {
    pub(super) fn weight(&self) -> usize {
        self.request.weight()
    }
}

pub(super) fn resolve_spawn(
    request: &JsonRpcRequest,
    session: &mut EngineSession,
    view: &crate::runtime::journaling::journal_product::CompletionView,
    pending: &mut Option<Spawn>,
    caller_plugin: Option<&str>,
) -> Result<Option<create::Request>, JsonRpcResponse> {
    if let Some(spawn) = pending.as_ref() {
        let Some(result) = spawn.receipt.poll() else {
            return Ok(None);
        };
        let index = result
            .map_err(|reason| JsonRpcResponse::internal_error(serde_json::Value::Null, reason))?
            .ok_or_else(|| {
                JsonRpcResponse::internal_error(
                    serde_json::Value::Null,
                    "child reservation returned no index",
                )
            })?;
        // 원격 holder 문맥의 spawn 이면 이 번호를 그 call 에 귀속한다. 같은 출처의 call 이 겹쳐도 섞이지 않는다.
        if let Some(context) = request
            .params
            .get("attach_context")
            .and_then(|v| v.as_str())
            && request
                .params
                .get("parent_external")
                .and_then(|v| v.as_str())
                .is_some_and(tasty_ipc::agent_child::is_attach_parent)
        {
            crate::remote::agent_children::record_spawn_slot(context, index);
        }
        let mut spawn = pending.take().unwrap();
        spawn
            .request
            .input
            .as_mut()
            .expect("retained child input")
            .child
            .as_mut()
            .expect("retained child recipe")
            .index = index;
        spawn.request.plan.tab_name = format!("child{index}");
        spawn.request.plan.explicit_name = Some(spawn.request.plan.tab_name.clone());
        if let create::Shape::Child { index: stored, .. } = &mut spawn.request.shape {
            *stored = index;
        }
        return Ok(Some(spawn.request));
    }
    use crate::ipc::handler::pipeline::params;
    let id = serde_json::Value::Null;
    let bad = |reason: String| JsonRpcResponse::invalid_params(id.clone(), reason);
    let input = &request.params;
    let parent = spawn_parent(input, &id)?;
    let workspace = input
        .get("workspace")
        .and_then(|value| value.as_str())
        .ok_or_else(|| bad("missing workspace".into()))?;
    let core = &session.core_state;
    let workspace = workspace
        .parse::<u32>()
        .ok()
        .and_then(|id| {
            core.workspaces()
                .into_iter()
                .find(|workspace| workspace.id == id)
        })
        .or_else(|| {
            core.workspaces()
                .into_iter()
                .find(|candidate| candidate.name == workspace)
        })
        .ok_or_else(|| {
            bad(format!(
                "workspace '{workspace}' not found — pass its numeric workspace id"
            ))
        })?;
    let pane = params::optional_u32(input, "pane", &id)?
        .or_else(|| workspace.pane_layout().all_pane_ids().into_iter().next())
        .ok_or_else(|| bad("workspace has no panes".into()))?;
    let pane_value = core
        .find_pane_by_id(pane)
        .ok_or_else(|| bad(format!("Pane {pane} not found")))?;
    let target = core
        .find_workspace_index_for_pane(pane)
        .and_then(|index| core.workspace_at(index))
        .ok_or_else(|| bad("pane workspace disappeared".into()))?;
    // 원격 holder 출처의 부모 키는 그 holder 의 call 을 처리하는 plugin 만 쓸 수 있다. 통과하면 그 holder 가
    // 점유한 workspace 의 hard 점유 거절만 건너뛴다. mirror 거절은 그대로다.
    let attach_parent = match &parent {
        crate::core::child_parent::ParentKey::External(key)
            if tasty_ipc::agent_child::is_attach_parent(key) =>
        {
            Some(key.clone())
        }
        _ => None,
    };
    let holder = match &attach_parent {
        Some(key) if !target.mirror => Some(
            crate::remote::agent_children::spawn_allowed(
                &session.live.occupancy,
                caller_plugin,
                key,
                input.get("attach_context").and_then(|v| v.as_str()),
                target.id,
            )
            .map_err(bad)?,
        ),
        _ => {
            if let Some(response) =
                crate::ipc::handler::spawn_target_guard(&session.as_ref(), pane, &id)
            {
                return Err(response);
            }
            None
        }
    };
    let workspace = target.id;
    let source_surface = match &parent {
        crate::core::child_parent::ParentKey::Surface(surface) => Some(*surface),
        crate::core::child_parent::ParentKey::External(_) if attach_parent.is_none() => {
            params::optional_u32(input, "origin_surface", &id)?
        }
        _ => None,
    };
    if let Some(surface) = source_surface {
        session
            .runtime
            .child_terminals
            .check_spawn_target(surface, workspace)
            .map_err(bad)?;
    }
    let tab_index = pane_value.tabs.len();
    let cwd = optional_str(input, "cwd");
    // 원격 holder 의 경로는 그 client 에서 바꾸지 않고 오므로, 상대 경로를 이 프로세스 cwd 로 풀지 않는다.
    if attach_parent.is_some()
        && let Some(path) = &cwd
        && !std::path::Path::new(path).is_absolute()
    {
        return Err(bad(format!(
            "cwd of a remote attach child must be an absolute path on this machine: {path}"
        )));
    }
    if let Some(path) = &cwd
        && tasty_utils::path_probe::is_dir(std::path::Path::new(path)) == Some(false)
    {
        return Err(bad(format!("cwd does not exist: {path}")));
    }
    // 원격 holder 의 자식은 client 가 고른 원본(host 가 확인해 넣은 예약 인자)을 잇는다. 없을 때만 이 서버의
    // View 선택과 설정을 쓴다(fallback). 로컬 호출자의 같은 이름 인자는 쓰지 않는다.
    let source = match &attach_parent {
        Some(_) => remote_cwd_source(input, pane_value, &id)?,
        None => super::create_spec::CwdSource::View,
    };
    let launch_cwd = launch_cwd(&session.as_ref(), view, pane, cwd.as_deref(), source);
    let mut result =
        create::Request::base(session, "terminal", &serde_json::json!({}), launch_cwd)?;
    let receipt = session
        .runtime
        .child_terminals
        .reserve_at(&parent, source_surface, workspace)
        .map_err(|reason| JsonRpcResponse::internal_error(id.clone(), reason))?;
    let index = 0;
    let command = optional_str(input, "command");
    let recipe = crate::runtime::journaling::journal_product::ChildRecipe {
        parent,
        index,
        workspace,
        runtime_epoch: result.binding.runtime_epoch,
        cwd,
        role: optional_str(input, "role"),
        nickname: optional_str(input, "nickname"),
        has_command: command.is_some(),
        replacing: false,
    };
    let preparation = result
        .input
        .as_mut()
        .ok_or_else(|| bad("child preparation input missing".into()))?;
    preparation.cwd_required = recipe.cwd.is_some();
    preparation.child = Some(recipe);
    result.plan.destination = tasty_core::CreationDestination::Tab {
        pane,
        tab: 0,
        index: tab_index,
    };
    // This private plan receives its child name only after the reservation receipt.
    result.shape = create::Shape::Child { index, workspace };
    result.activate = false;
    result.one_shot_input =
        command.map(
            |body| crate::runtime::terminals::pending_submit::ChildInput {
                body: crate::app::requests_in::terminal_input::tell_payload(&body),
                holder: holder.map(Box::new),
            },
        );
    *pending = Some(Spawn {
        request: result,
        receipt,
    });
    Ok(None)
}

/// 숫자 `parent`(별칭 `surface`) 또는 `parent_external` 중 하나. 숫자 부모의 해석은 이전과 같다.
fn spawn_parent(
    input: &serde_json::Value,
    id: &serde_json::Value,
) -> Result<crate::core::child_parent::ParentKey, JsonRpcResponse> {
    use crate::core::child_parent::ParentKey;
    use crate::ipc::handler::pipeline::params;
    match params::optional_external_parent(input, id)? {
        Some(external) => {
            for key in ["parent", "surface"] {
                if input.get(key).is_some_and(|value| !value.is_null()) {
                    return Err(params::both_parents(key, id));
                }
            }
            Ok(ParentKey::External(external))
        }
        None => Ok(ParentKey::Surface(
            params::require_u32(input, "parent", id)
                .or_else(|_| params::require_u32(input, "surface", id))?,
        )),
    }
}

fn optional_str(input: &serde_json::Value, key: &str) -> Option<String> {
    input
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::to_owned)
}

pub(super) fn resolve_respawn(
    request: &JsonRpcRequest,
    session: &EngineSession,
) -> Result<create::Request, JsonRpcResponse> {
    let id = serde_json::Value::Null;
    let input = &request.params;
    if input
        .get("parent_external")
        .and_then(|v| v.as_str())
        .is_some_and(tasty_ipc::agent_child::is_attach_parent)
    {
        return Err(JsonRpcResponse::invalid_params(
            id,
            "remote attach children cannot be respawned on the remote instance",
        ));
    }
    let parent = crate::ipc::handler::pipeline::params::optional_parent(input, "surface", &id)?
        .or_else(|| {
            session
                .runtime
                .child_terminals
                .single_parent(&session.core_state.live_surface_ids())
                .map(crate::core::child_parent::ParentKey::Surface)
        })
        .ok_or_else(|| {
            JsonRpcResponse::invalid_params(
                id.clone(),
                "missing 'surface' parameter (0 or >1 parents — specify --surface)",
            )
        })?;
    let index = crate::ipc::handler::pipeline::params::require_u32(input, "child", &id)?;
    let entry = session
        .runtime
        .child_terminals
        .find_child(&parent, index)
        .ok_or_else(|| {
            JsonRpcResponse::invalid_params(
                id.clone(),
                crate::ipc::handler::terminals::terminal::child_not_found_message(
                    &session.runtime.child_terminals,
                    &parent,
                    index,
                ),
            )
        })?;
    let cwd = optional_str(input, "cwd").ok_or_else(|| {
        JsonRpcResponse::invalid_params(id.clone(), "structural child respawn requires cwd")
    })?;
    if tasty_utils::path_probe::is_dir(std::path::Path::new(&cwd)) == Some(false) {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("cwd does not exist: {cwd}"),
        ));
    }
    let spec = super::create_spec::Spec {
        destination: super::create_spec::Destination::Convert {
            surface: entry.child_surface_id,
            respawn: true,
        },
        kind: "terminal".into(),
        cwd: Some(cwd.clone().into()),
        params: serde_json::json!({}),
    };
    let mut result = create::Request::from_spec(spec, session)?;
    let workspace = session
        .core_state
        .find_workspace_index_for_surface(entry.child_surface_id)
        .and_then(|(index, _)| session.core_state.workspace_at(index))
        .ok_or_else(|| JsonRpcResponse::invalid_params(id, "child surface disappeared"))?
        .id;
    let command = optional_str(input, "command");
    let preparation = result.input.as_mut().expect("fresh preparation");
    preparation.cwd_required = true;
    preparation.child = Some(crate::runtime::journaling::journal_product::ChildRecipe {
        parent,
        index,
        workspace,
        runtime_epoch: result.binding.runtime_epoch,
        cwd: Some(cwd),
        role: optional_str(input, "role").or_else(|| entry.role.clone()),
        // 명시한 값만 싣는다. 설치가 이 값을 꺼내 명시 대입으로 저장하고, 없으면 준비와 설치 사이의
        // nickname 변경을 덮지 않는다.
        nickname: optional_str(input, "nickname"),
        has_command: command.is_some(),
        replacing: true,
    });
    result.shape = create::Shape::ChildRespawn { index };
    result.one_shot_input = command
        .map(|body| crate::runtime::terminals::pending_submit::ChildInput { body, holder: None });
    Ok(result)
}

/// 자식 터미널의 시작 폴더. 명시 cwd, 원격 holder 가 고른 원본, 이 서버 View 의 선택 순서로 정한다.
/// 이 서버의 `inherit_cwd` 설정은 View 선택에만 적용한다. 원본을 고른 요청자는 이미 자기 설정으로 판단했다.
pub(super) fn launch_cwd(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    view: &crate::runtime::journaling::journal_product::CompletionView,
    pane: u32,
    explicit: Option<&str>,
    source: super::create_spec::CwdSource,
) -> Option<std::path::PathBuf> {
    use super::create_spec::CwdSource;
    if let Some(path) = explicit {
        return Some(std::path::PathBuf::from(path));
    }
    let surface = match source {
        CwdSource::Surface(surface) => {
            return super::create_spec::named_source_cwd(engine, surface);
        }
        CwdSource::NoInherit => return None,
        CwdSource::View if engine.runtime.settings.general.inherit_cwd => {
            super::create_spec::selected_in_view(engine.core, view, pane)?
        }
        CwdSource::View => return None,
    };
    engine.local_surface_cwd(surface)
}

/// 원격 holder 자식의 cwd 상속 원본. 원본 surface 는 자식을 만들 pane 에 있어야 한다. 서버 연결 처리가 이미
/// 확인했지만 plugin 을 거쳐 온 값이라 여기서 다시 확인한다. 모르는 값은 거절한다.
pub(super) fn remote_cwd_source(
    input: &serde_json::Value,
    pane: &tasty_model::Pane,
    id: &serde_json::Value,
) -> Result<super::create_spec::CwdSource, JsonRpcResponse> {
    use super::create_spec::CwdSource;
    use tasty_ipc::stream::InheritCwd;
    let Some(value) = input
        .get(tasty_ipc::agent_child::INHERIT_CWD_PARAM)
        .filter(|value| !value.is_null())
    else {
        return Ok(CwdSource::View);
    };
    let bad = |message: String| JsonRpcResponse::invalid_params(id.clone(), message);
    match serde_json::from_value::<InheritCwd>(value.clone()) {
        Ok(InheritCwd::NoInherit) => Ok(CwdSource::NoInherit),
        Ok(InheritCwd::Surface(surface))
            if pane.tabs.iter().any(|tab| tab.contains_surface(surface)) =>
        {
            Ok(CwdSource::Surface(surface))
        }
        Ok(InheritCwd::Surface(surface)) => Err(bad(format!(
            "inherit_cwd surface {surface} is not in pane {}",
            pane.id
        ))),
        Ok(InheritCwd::Unknown(_)) | Err(_) => {
            Err(bad(format!("unsupported inherit_cwd value {value}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::spawn_parent;
    use crate::core::child_parent::ParentKey;
    use serde_json::json;

    fn message(input: serde_json::Value) -> String {
        spawn_parent(&input, &json!(null))
            .expect_err("refused")
            .error
            .expect("error")
            .message
    }

    #[test]
    fn a_spawn_takes_one_numeric_or_one_external_parent() {
        let id = json!(null);
        assert_eq!(
            spawn_parent(&json!({ "parent": 7, "workspace": "w" }), &id).ok(),
            Some(ParentKey::Surface(7))
        );
        assert_eq!(
            spawn_parent(&json!({ "surface": 8 }), &id).ok(),
            Some(ParentKey::Surface(8))
        );
        assert_eq!(
            spawn_parent(&json!({ "parent_external": "codex:t" }), &id).ok(),
            Some(ParentKey::External("codex:t".into()))
        );
        assert_eq!(
            message(json!({ "parent": 7, "parent_external": "codex:t" })),
            "pass either 'parent' or 'parent_external', not both"
        );
        assert_eq!(
            message(json!({ "surface": 7, "parent_external": "codex:t" })),
            "pass either 'surface' or 'parent_external', not both"
        );
        assert_eq!(message(json!({})), "missing 'surface'");
        assert!(message(json!({ "parent_external": "a b" })).contains("whitespace"));
        assert!(message(json!({ "parent_external": 3 })).contains("must be a string"));
    }

    /// 숫자 부모로 기록된 이전 journal 레코드도 그대로 읽힌다.
    #[test]
    fn a_child_recipe_with_a_numeric_parent_still_reads() {
        let recipe: crate::runtime::journaling::journal_product::ChildRecipe =
            serde_json::from_value(json!({
                "parent": 513, "index": 2, "workspace": 1, "runtime_epoch": 4,
                "cwd": null, "role": "worker", "nickname": null, "has_command": true
            }))
            .expect("legacy recipe");
        assert_eq!(recipe.parent, ParentKey::Surface(513));
        assert!(!recipe.replacing);
        let external = crate::runtime::journaling::journal_product::ChildRecipe {
            parent: ParentKey::External("codex:t".into()),
            ..recipe
        };
        let value = serde_json::to_value(&external).unwrap();
        assert_eq!(value["parent"], json!("codex:t"));
        let back: crate::runtime::journaling::journal_product::ChildRecipe =
            serde_json::from_value(value).unwrap();
        assert_eq!(back.parent, external.parent);
    }

    /// 준비와 설치 사이에 nickname을 바꾸거나 지워도 `--nickname` 없는 `respawn --cwd`의 설치는 그 값을
    /// 남긴다. `--nickname`을 준 respawn은 설치가 명시 대입으로 저장하므로(레시피의 nickname은 설치가 먼저
    /// 꺼낸다) 그 경우는 실제 설치 시험(`replacement_settle_tests.rs`)이 맡는다.
    #[test]
    fn a_cwd_respawn_keeps_a_nickname_changed_after_preparation() {
        use crate::runtime::terminals::child_terminal::ChildEntry;
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let _home = crate::test_support::TastyHomeGuard::new();
        let cwd = tempfile::tempdir().expect("cwd");
        let mut events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "workspace".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
        ];
        for (index, id) in [1, 2].into_iter().enumerate() {
            events.push(E::TabCreated {
                id,
                pane: 1,
                index,
                name: "terminal".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
        let (_state, mut session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        // 준비는 journal 결합의 runtime_epoch를 recipe에 싣는다. 시험 세션에는 결합이 없어 하나 붙인다.
        session.journal_binding =
            Some(crate::runtime::journaling::journal_product::EngineBinding {
                journal_id: "journal".into(),
                stream: "slot".into(),
                incarnation: 1,
                runtime_epoch: 1,
                published_cut: Some(1),
                revision: Some(1),
            });
        let parent = ParentKey::Surface(1);
        let cases: [(Option<&str>, Option<&str>); 2] =
            [(Some("renamed"), Some("renamed")), (None, None)];
        for (changed, expected) in cases {
            {
                let engine = session.borrow_mut();
                let children = &mut engine.runtime.child_terminals;
                children.remove_child(&parent, 0);
                children.register_child(
                    1,
                    ChildEntry {
                        child_surface_id: 2,
                        index: 0,
                        cwd: None,
                        role: None,
                        nickname: Some("old".into()),
                    },
                );
            }
            let params = json!({ "surface": 1, "child": 0, "cwd": cwd.path() });
            let request = tasty_ipc::protocol::JsonRpcRequest {
                caller_agent_id: None,
                response_timeout_ms: None,
                idempotency_key: None,
                jsonrpc: "2.0".into(),
                id: Some(json!(7)),
                method: "terminal.respawn".into(),
                params,
                session_token: None,
            };
            let prepared = super::resolve_respawn(&request, &session).expect("prepared");
            let recipe = prepared
                .input
                .and_then(|input| input.child)
                .expect("child recipe");
            let engine = session.borrow_mut();
            let children = &mut engine.runtime.child_terminals;
            // 준비 뒤 terminal.set_nickname(또는 --clear)이 저장한 값.
            children.update_child(&parent, 0, |entry| {
                entry.nickname = changed.map(str::to_owned);
            });
            children.update_child(&parent, 0, |entry| recipe.apply_replacement(entry));
            let installed = children.find_child(&parent, 0).expect("child");
            assert_eq!(
                installed.nickname.as_deref(),
                expected,
                "changed {changed:?}"
            );
        }
    }

    /// 구조 요청으로 처리하는 kill과 cwd respawn도 틀린 `--child`에 올바른 번호를 안내한다.
    #[test]
    fn a_wrong_child_number_names_the_right_one_for_kill_and_cwd_respawn() {
        use crate::runtime::terminals::child_terminal::ChildEntry;
        let _home = crate::test_support::TastyHomeGuard::new();
        let cwd = tempfile::tempdir().unwrap();
        let (_state, mut session) = crate::state::tests::test_state();
        session.borrow_mut().runtime.child_terminals.register_child(
            1,
            ChildEntry {
                child_surface_id: 4242,
                index: 3,
                cwd: None,
                role: None,
                nickname: None,
            },
        );
        let refusal = |method: &str, child: u32| {
            let request: tasty_ipc::protocol::JsonRpcRequest = serde_json::from_value(json!({
                "jsonrpc": "2.0", "id": 1, "method": method,
                "params": { "surface": 1, "child": child, "cwd": cwd.path() },
            }))
            .unwrap();
            let response = if method == "terminal.kill" {
                super::super::close::Request::resolve(&request, &session, Default::default()).err()
            } else {
                super::resolve_respawn(&request, &session).err()
            };
            response
                .expect("no such child")
                .error
                .expect("an error")
                .message
        };
        for method in ["terminal.kill", "terminal.respawn"] {
            let swapped = refusal(method, 4242);
            assert!(swapped.contains("use `--child 3`"), "{method}: {swapped}");
            let unknown = refusal(method, 9);
            assert!(
                unknown.contains("valid child indices: 3"),
                "{method}: {unknown}"
            );
        }
    }
}
