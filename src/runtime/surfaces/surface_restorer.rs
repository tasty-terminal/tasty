//! Resolve one selected engine's immutable surface capture before requesting an activation.
use crate::core::CoreState;
use crate::core::layout_persistence::import::surface_data::SurfaceData;
use crate::runtime::journaling::journal_product::{PreparationInput, ShellRecipe};
use tasty_model::Surface;
/// Exists only behind the bootstrap read/render barrier. SurfaceRestorer replaces this with the
/// selected kind or its ordinary lazy/plugin placeholder after reading the referenced payload.
pub(crate) const MAX_ACTIVATION_ATTEMPTS: u32 = 5;
pub(crate) struct JournalPlaceholder {
    pub(crate) id: u32,
    pub(crate) kind: String,
    pub(crate) data: Option<tasty_core::DataRef>,
    pub(crate) creation_seed: Option<tasty_core::DataRef>,
    pub(crate) activation: Option<tasty_core::Activation>,
    pub(crate) attempts: u32,
    pub(crate) failure: Option<String>,
    pub(crate) recovery_blocked: bool,
}

impl Surface for JournalPlaceholder {
    tasty_model::impl_surface_any!();
    fn kind(&self) -> &'static str {
        "empty"
    }
    fn type_name(&self) -> &'static str {
        "Pending"
    }
    fn surface_id(&self) -> Option<u32> {
        Some(self.id)
    }
    fn to_tree_json(&self) -> serde_json::Value {
        serde_json::json!({"id":self.id,"surface_id":self.id,"type":"Pending","kind":self.kind,"pty_ready":false,"restore_error":self.failure})
    }
    fn source_cwd(&self) -> Option<std::path::PathBuf> {
        None
    }
}

#[derive(Clone)]
pub(crate) struct RestoreInput {
    pub(crate) surface_id: u32,
    pub(crate) reference: Option<tasty_core::DataRef>,
    from_creation_seed: bool,
    pub(crate) input: PreparationInput,
    pub(crate) plan: tasty_core::CreationPlan,
}

pub(crate) fn describe(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
) -> Vec<RestoreInput> {
    let core = engine.core;
    let shell = crate::core::state::ShellConfig::from_settings(&engine.runtime.settings);
    core.local_workspaces()
        .iter()
        .flat_map(|workspace| {
            let startup_command = restored_startup_command(engine, workspace.id);
            workspace
                .all_surface_ids()
                .into_iter()
                .map(move |id| (id, startup_command.clone()))
        })
        .filter_map(|(id, startup_command)| {
            let placeholder = engine
                .surface_object(id)?
                .as_any()
                .downcast_ref::<JournalPlaceholder>()?;
            if placeholder.recovery_blocked {
                return None;
            }
            Some(RestoreInput {
                surface_id: id,
                reference: placeholder.data.or(placeholder.creation_seed),
                from_creation_seed: placeholder.data.is_none()
                    && placeholder.creation_seed.is_some(),
                plan: tasty_core::CreationPlan {
                    destination: tasty_core::CreationDestination::Restore {
                        surface: id,
                        previous_activation: placeholder
                            .activation
                            .map(|activation| activation.generation),
                    },
                    surface: tasty_core::SurfaceSpec {
                        id,
                        kind: placeholder.kind.clone(),
                        data: placeholder.data,
                    },
                    tab_name: String::new(),
                    explicit_name: None,
                },
                input: PreparationInput {
                    adopt: None,
                    child: None,
                    kind: placeholder.kind.clone(),
                    cwd: None,
                    params: serde_json::json!({}),
                    restore: None,
                    discard_capture: false,
                    cwd_required: false,
                    shell: (placeholder.kind == "terminal").then(|| ShellRecipe {
                        executable: shell.shell.clone(),
                        arguments: shell.args.clone(),
                        environment: shell.envs.clone(),
                        cols: engine.runtime.default_cols,
                        rows: engine.runtime.default_rows,
                        scrollback_lines: engine.runtime.settings.general.scrollback_lines,
                        disk_scrollback: engine.runtime.settings.performance.scrollback_disk_swap,
                        disk_scrollback_lines: engine
                            .runtime
                            .settings
                            .performance
                            .scrollback_disk_cap(),
                        startup_command,
                        restore_command: None,
                    }),
                },
            })
        })
        .collect()
}

/// 복원하는 터미널에 보낼 시작 명령. workflow workspace 안의 터미널에는 보내지 않는다: 그 workspace 는
/// 호스트가 task 를 돌리려고 두는 곳이라, 다시 시작할 때마다 사용자의 명령이 그 안에서 돌지 않게 한다.
fn restored_startup_command(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    workspace: u32,
) -> String {
    let workflow = engine.persistence.is_workflow()
        || engine.task_scope.runner_registry().workflow_workspace() == Some(workspace);
    if workflow {
        return String::new();
    }
    engine.runtime.settings.general.startup_command.clone()
}

pub(crate) fn from_saved(id: u32, value: &tasty_core::Surface, shell: ShellRecipe) -> RestoreInput {
    RestoreInput {
        surface_id: id,
        reference: value.data.or(value.creation_seed),
        from_creation_seed: value.data.is_none() && value.creation_seed.is_some(),
        plan: tasty_core::CreationPlan {
            destination: tasty_core::CreationDestination::Restore {
                surface: id,
                previous_activation: None,
            },
            surface: tasty_core::SurfaceSpec {
                id,
                kind: value.kind.clone(),
                data: value.data,
            },
            tab_name: String::new(),
            explicit_name: None,
        },
        input: PreparationInput {
            adopt: None,
            child: None,
            kind: value.kind.clone(),
            cwd: None,
            params: serde_json::json!({}),
            restore: None,
            discard_capture: false,
            cwd_required: false,
            shell: (value.kind == "terminal").then_some(shell),
        },
    }
}

pub(crate) fn accept_payload(
    request: &mut RestoreInput,
    reference: tasty_core::DataRef,
    bytes: &[u8],
) -> Result<(), String> {
    if request.reference != Some(reference) {
        return Err("restore payload belongs to another immutable capture".into());
    }
    if request.from_creation_seed {
        let seed: PreparationInput =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if seed.kind != request.input.kind {
            return Err("creation seed belongs to another surface kind".into());
        }
        request.input.cwd = seed.cwd;
        if request.input.kind == "terminal" {
            if let Some(shell) = request.input.shell.as_mut() {
                shell.restore_command = seed.shell.and_then(|shell| shell.restore_command);
            }
        } else {
            request.input.params = seed.params;
            request.input.restore = seed.restore;
        }
        // Terminal restart uses current shell settings and explicit restore.command, never the
        // previous activation's raw launch command, arguments or startup input.
        return Ok(());
    }
    let data = SurfaceData::decode(bytes).map_err(|error| error.to_string())?;
    match data {
        SurfaceData::Terminal {
            cwd,
            restore_command,
            ..
        } if request.input.kind == "terminal" => {
            request.input.cwd = cwd.map(std::path::PathBuf::from);
            request
                .input
                .shell
                .as_mut()
                .ok_or("terminal restore recipe missing")?
                .restore_command = restore_command;
        }
        SurfaceData::Generic { .. } if request.input.kind != "terminal" => {
            // The claim reads the existing capture. Do not resend/store a potentially large JSON
            // value through the bounded command queue merely to restore the same immutable data.
        }
        _ => return Err("restore payload kind differs from the committed surface".into()),
    }
    Ok(())
}

/// 읽거나 해석하지 못한 capture 대신 빈 상태로 시작하게 한다. 터미널은 현재 셸 설정으로 새로 열리고
/// 다른 kind는 저장된 복원 값 없이 시작한다. 원본 payload 참조와 보존은 호출자가 맡는다.
pub(crate) fn discard_payload(request: &mut RestoreInput) {
    request.input.cwd = None;
    request.input.params = serde_json::json!({});
    request.input.restore = None;
    request.input.discard_capture = true;
    if let Some(shell) = request.input.shell.as_mut() {
        shell.restore_command = None;
    }
}

/// Initial activation follows explicit imported/restored View IDs, never a mutable tree index.
pub(crate) fn initial_terminal_selection(
    core: &CoreState,
    presentation: Option<&tasty_model::RestoredPresentation>,
) -> std::collections::HashSet<u32> {
    use tasty_model::StructurePresentation;
    let Some(workspace) = presentation
        .and_then(|view| view.active_workspace)
        .and_then(|id| {
            core.local_workspaces()
                .iter()
                .find(|workspace| workspace.id == id)
        })
        .or_else(|| core.local_workspaces().first())
    else {
        return Default::default();
    };
    workspace
        .pane_layout()
        .all_pane_ids()
        .into_iter()
        .flat_map(|id| {
            let pane = workspace.pane_layout().find_pane(id).expect("listed pane");
            let index = presentation.map_or(0, |view| view.selection.tab_index(pane));
            pane.tabs
                .get(index)
                .map(|tab| tab.all_surface_ids())
                .unwrap_or_default()
        })
        .collect()
}

/// Install only logical placeholders; selected activation is a separate committed operation.
pub(crate) fn initialize_instances(
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    model: &tasty_core::JournalModel,
) {
    for (id, surface) in &model.surfaces {
        let blocked = model.operations.values().find(|operation| {
            operation
                .creation
                .as_ref()
                .is_some_and(|plan| plan.surface.id == *id)
                && (operation.outcome.is_none()
                    || matches!(
                        operation.outcome,
                        Some(tasty_core::OperationOutcome::Uncertain { .. })
                    ))
        });
        let failure = blocked.map(|operation| {
            format!(
                "resource recovery required for operation {}",
                operation.id.0
            )
        });
        if session.has_surface_object(*id) {
            continue;
        }
        let placeholder = Box::new(JournalPlaceholder {
            attempts: 0,
            failure,
            id: *id,
            kind: surface.kind.clone(),
            data: surface.data,
            creation_seed: surface.creation_seed,
            activation: surface.activation,
            recovery_blocked: blocked.is_some(),
        });
        // bootstrap의 정본형 일치 검사가 잎 없는 model surface를 막으므로 넣기는 늘 잎을 찾는다.
        if session.put_surface_object(*id, placeholder).is_err() {
            tracing::warn!(surface = *id, "restore placeholder has no leaf");
        }
    }
}

pub(crate) fn recovery_blocked_reason(
    session: &crate::runtime::engine::engine_session::EngineSession,
    surface: u32,
) -> Option<&str> {
    let placeholder = session
        .surface_object(surface)?
        .as_any()
        .downcast_ref::<JournalPlaceholder>()?;
    placeholder.recovery_blocked.then_some(
        placeholder
            .failure
            .as_deref()
            .unwrap_or_else(|| crate::i18n::t("surface.restore.recovery_unresolved")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_input(kind: &str) -> RestoreInput {
        let mut input = from_saved(
            7,
            &serde_json::from_value::<tasty_core::Surface>(serde_json::json!({
                "tab": 1, "kind": kind, "data": null, "creation_seed": 3, "metadata": {}
            }))
            .unwrap(),
            ShellRecipe {
                executable: "/bin/sh".into(),
                arguments: Vec::new(),
                environment: Vec::new(),
                cols: 80,
                rows: 24,
                scrollback_lines: 100,
                disk_scrollback: false,
                disk_scrollback_lines: None,
                startup_command: String::new(),
                restore_command: Some("old".into()),
            },
        );
        input.input.cwd = Some("/old".into());
        input
    }

    /// An unparsable seed and a seed of another kind are both rejected, and discarding the payload
    /// leaves a plain start with nothing from the unreadable capture.
    #[test]
    fn rejected_seeds_fall_back_to_an_empty_start() {
        let mut garbage = seed_input("terminal");
        assert!(accept_payload(&mut garbage, tasty_core::DataRef(3), b"{not json").is_err());
        let mut other = seed_input("terminal");
        let seed = serde_json::to_vec(&PreparationInput {
            kind: "markdown".into(),
            ..garbage.input.clone()
        })
        .unwrap();
        assert!(accept_payload(&mut other, tasty_core::DataRef(3), &seed).is_err());
        discard_payload(&mut other);
        assert!(other.input.discard_capture);
        assert_eq!(other.input.cwd, None);
        assert_eq!(other.input.shell.as_ref().unwrap().restore_command, None);
        assert_eq!(other.reference, Some(tasty_core::DataRef(3)));
    }
}
