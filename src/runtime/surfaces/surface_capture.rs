//! Freeze runtime content without activating lazy leaves or performing journal I/O.
use crate::core::layout_persistence::import::surface_data::SurfaceData;
use crate::runtime::engine::engine_session::EngineSession;

#[derive(Debug)]
pub(crate) struct CapturedSurface {
    pub surface: u32,
    pub kind: String,
    pub activation: Option<u64>,
    pub bytes: Vec<u8>,
    /// terminal 자료의 `restore_command`를 비워 두었다. journal worker가 [`RestoreLookup::fill`]로 채운다.
    pub restore_pending: bool,
    /// `bytes` 뒤에 붙일 terminal 내용. journal worker가 [`write_history`]로 붙인다. 메인 루프는 줄을
    /// 복사하지 않는다.
    pub history: Option<tasty_terminal::HistorySnapshot>,
}

/// capture가 비워 둔 terminal의 `restore.command`를 journal worker가 memory writer 순서로 읽어 채운다.
/// 메인 루프는 저장소를 기다리지 않고, capture 전에 넣은 metadata 쓰기는 이 읽기보다 먼저 반영된다.
pub(crate) struct RestoreLookup(tasty_memory::writer::MemoryAccess);

impl std::fmt::Debug for RestoreLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RestoreLookup").finish()
    }
}

impl RestoreLookup {
    pub(crate) fn of(session: &EngineSession) -> Self {
        Self(session.runtime.memory_access.clone())
    }

    /// 비워 둔 `restore_command`를 채운다. worker 스레드에서 writer 결과를 기다린다. 읽지 못하면 오류이고
    /// 자료는 비운 채 남는다.
    pub(crate) fn fill(&self, surfaces: &mut [CapturedSurface]) -> Result<(), String> {
        let ids: Vec<u32> = surfaces
            .iter()
            .filter(|surface| surface.restore_pending)
            .map(|surface| surface.surface)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let bytes = ids.len() * 64;
        let request = tasty_memory::writer::MemoryRequest::unit(bytes, move |memory| {
            Ok(ids
                .iter()
                .map(|id| {
                    (
                        *id,
                        crate::surface_meta::SurfaceMetaStore::get(
                            memory,
                            *id,
                            RESTORE_COMMAND_KEY,
                        ),
                    )
                })
                .collect::<Vec<_>>())
        });
        let found = self
            .0
            .run_and_wait(request, std::time::Duration::from_secs(30))
            .map_err(|why| format!("restore command lookup failed: {why:?}"))?
            .into_value::<Vec<(u32, Option<String>)>>()
            .ok_or("restore command lookup returned another value")?;
        for (id, command) in found {
            let Some(command) = command else { continue };
            let Some(surface) = surfaces.iter_mut().find(|s| s.surface == id) else {
                continue;
            };
            let mut data = SurfaceData::decode(&surface.bytes).map_err(|e| e.to_string())?;
            if let SurfaceData::Terminal {
                restore_command, ..
            } = &mut data
            {
                *restore_command = Some(command);
                surface.bytes = data.encode().map_err(|e| e.to_string())?;
            }
        }
        for surface in surfaces.iter_mut() {
            surface.restore_pending = false;
        }
        Ok(())
    }
}

const RESTORE_COMMAND_KEY: &str = "restore.command";
impl CapturedSurface {
    pub(crate) fn weight(&self) -> usize {
        self.kind
            .len()
            .saturating_add(self.bytes.len())
            .saturating_add(
                self.history
                    .as_ref()
                    .map_or(0, tasty_terminal::HistorySnapshot::serialized_len),
            )
            .saturating_add(96)
    }

    /// 미뤄 둔 terminal 내용을 `bytes`에 붙인다. 저장 worker에서 부른다.
    fn write_history(&mut self) {
        if let Some(history) = self.history.take() {
            history.serialize_into(&mut self.bytes);
        }
    }
}

/// capture가 미뤄 둔 terminal 내용을 모두 붙인다. 머리를 다시 쓰는 [`RestoreLookup::fill`] 뒤에 부르면
/// 내용을 한 번 더 복사하지 않는다.
pub(crate) fn write_history(surfaces: &mut [CapturedSurface]) {
    for surface in surfaces {
        surface.write_history();
    }
}

/// 내용이 뒤에 붙을 terminal 자료의 머리.
fn terminal_header(cwd: Option<String>, with_history: bool) -> Result<Vec<u8>, String> {
    SurfaceData::Terminal {
        cwd,
        restore_command: None,
        scrollback_ref: None,
        scrollback: with_history.then(Vec::new),
    }
    .encode()
    .map_err(|error| error.to_string())
}

/// The caller serializes captures for an engine. The worker allocates persistent content sequence
/// numbers in accepted submission order, independently of activation and physical Pty generations.
/// A placeholder contributes no new capture: its canonical immutable data/seed stays pinned.
pub(crate) fn capture(session: &EngineSession) -> Result<Vec<CapturedSurface>, String> {
    let include_content = session
        .as_ref()
        .runtime
        .settings
        .general
        .restore_surface_content;
    capture_selected(session, None, include_content)
}
/// Serialized terminal history the next [`capture`] would copy, summed without reading disk rows.
/// Each surface's stored bytes contain its whole history, so the request is at least this large.
pub(crate) fn content_lower_bound(session: &EngineSession) -> u64 {
    let engine = session.as_ref();
    if !engine.runtime.settings.general.restore_surface_content {
        return 0;
    }
    let mut total = 0u64;
    for workspace in engine.core.local_workspaces() {
        for id in workspace.all_surface_ids() {
            if engine.surface_object(id).is_some_and(|owner| {
                owner
                    .as_any()
                    .is::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>()
            }) {
                continue;
            }
            if let Some(terminal) = engine.runtime.terminals.get(id) {
                total = total.saturating_add(terminal.scrollback_serialized_len());
            }
        }
    }
    total
}
/// plugin surface에서 호스트가 보관한 cwd. snapshot에 담기지 않는 값만 저장한다. `source_cwd`를 쓰면
/// 파일 source의 부모가 보관 cwd로 굳어 재시작 뒤의 source 이동 결과가 달라진다.
pub(crate) fn saved_cwd(owner: &dyn tasty_model::Surface) -> Option<String> {
    owner
        .as_any()
        .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
        .and_then(crate::plugin_bridge::remote_surface::RemoteSurface::held_cwd)
        .map(|cwd| cwd.to_string_lossy().into_owned())
}

pub(crate) fn capture_selected(
    session: &EngineSession,
    selected: Option<&std::collections::HashSet<u32>>,
    include_content: bool,
) -> Result<Vec<CapturedSurface>, String> {
    let engine = session.as_ref();
    let mut result = Vec::new();
    for workspace in engine.core.local_workspaces() {
        for id in workspace.all_surface_ids() {
            if selected.is_some_and(|selected| !selected.contains(&id)) {
                continue;
            }
            let descriptor = engine
                .core
                .find_surface_by_id(id)
                .ok_or("capture descriptor missing")?;
            let owner = engine
                .surface_object(id)
                .ok_or("capture instance missing")?;
            if owner
                .as_any()
                .is::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>()
            {
                continue;
            }
            if descriptor.kind == "terminal" {
                // Legacy lazy terminals are consumed by the import adapter; capture must not
                // manufacture a replacement seed from current focus or default shell settings.
                let Some(terminal) = engine.runtime.terminals.get(id) else {
                    continue;
                };
                let cwd = engine
                    .runtime
                    .terminals
                    .cwd(id)
                    .map(|cwd| cwd.to_string_lossy().into_owned());
                // 복원 명령은 journal worker가 writer 순서로 읽어 채운다(RestoreLookup).
                result.push(CapturedSurface {
                    surface: id,
                    kind: descriptor.kind.clone(),
                    activation: descriptor.activation_generation,
                    bytes: terminal_header(cwd, include_content)?,
                    restore_pending: true,
                    history: include_content.then(|| terminal.history_snapshot()),
                });
                continue;
            }
            let data =
                if let Some(empty) = owner.as_any().downcast_ref::<tasty_model::EmptySurface>() {
                    if let Some(saved) = &empty.powered_off {
                        SurfaceData::Generic {
                            data: serde_json::json!({"power_v1":saved}),
                            cwd: empty.cwd.as_ref().map(|p| p.to_string_lossy().into_owned()),
                        }
                    } else {
                        match &empty.deferred {
                            Some(saved) => SurfaceData::Generic {
                                data: saved.snapshot.clone(),
                                cwd: None,
                            },
                            None => continue,
                        }
                    }
                } else {
                    let definition = engine
                        .runtime
                        .surface_registry
                        .get(&descriptor.kind)
                        .ok_or_else(|| {
                            format!("cannot capture unregistered kind {}", descriptor.kind)
                        })?;
                    SurfaceData::Generic {
                        data: (definition.snapshot)(owner).unwrap_or_else(|| serde_json::json!({})),
                        cwd: saved_cwd(owner),
                    }
                };
            result.push(CapturedSurface {
                surface: id,
                kind: descriptor.kind.clone(),
                activation: descriptor.activation_generation,
                bytes: data.encode().map_err(|error| error.to_string())?,
                restore_pending: false,
                history: None,
            });
        }
    }
    Ok(result)
}

/// 내용 없이 capture한 terminal에 history와 화면 줄을 `budget` bytes 안에서만 담는다. 직렬화
/// 하한이 남은 예산보다 큰 terminal은 디스크 줄을 읽지 않고 건너뛴다. 하한이 작은 terminal부터
/// 담아 내용을 지키는 terminal 수를 늘린다. 담지 못한 terminal은 내용 없이 남기고 그 ID를
/// 오름차순으로 돌려준다. 내용을 일부만 잘라 담지는 않는다.
pub(crate) fn add_history_within(
    session: &EngineSession,
    surfaces: &mut [CapturedSurface],
    budget: usize,
) -> Result<Vec<u32>, String> {
    let terminals = &session.as_ref().runtime.terminals;
    let mut candidates: Vec<(u64, usize)> = surfaces
        .iter()
        .enumerate()
        .filter(|(_, surface)| surface.kind == "terminal")
        .filter_map(|(index, surface)| {
            terminals
                .get(surface.surface)
                .map(|terminal| (terminal.scrollback_serialized_len(), index))
        })
        .collect();
    candidates.sort_unstable();
    let mut remaining = budget;
    let mut omitted = Vec::new();
    for (lower_bound, index) in candidates {
        let surface = &mut surfaces[index];
        let Some(terminal) = terminals.get(surface.surface) else {
            continue;
        };
        if lower_bound > remaining as u64 {
            omitted.push(surface.surface);
            continue;
        }
        let SurfaceData::Terminal { cwd, .. } =
            SurfaceData::decode(&surface.bytes).map_err(|e| e.to_string())?
        else {
            continue;
        };
        let bytes = terminal_header(cwd, true)?;
        let history = terminal.history_snapshot();
        let grown = bytes
            .len()
            .saturating_add(history.serialized_len())
            .saturating_sub(surface.bytes.len());
        if grown > remaining {
            omitted.push(surface.surface);
            continue;
        }
        remaining -= grown;
        surface.bytes = bytes;
        surface.history = Some(history);
    }
    omitted.sort_unstable();
    Ok(omitted)
}

pub(crate) fn decode_power(value: &serde_json::Value) -> Result<SurfaceData, String> {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD
        .decode(value.as_str().ok_or("missing power payload")?)
        .map_err(|e| e.to_string())?;
    SurfaceData::decode(&data).map_err(|e| e.to_string())
}

/// 끈 terminal의 저장 자료에 내용을 붙인다. 저장 worker에서 부른다.
pub(crate) fn add_power_history(
    input: &mut crate::runtime::journaling::journal_product::PreparationInput,
    history: tasty_terminal::HistorySnapshot,
) -> Result<(), String> {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    let payload = input
        .restore
        .as_mut()
        .and_then(|restore| restore.pointer_mut("/power_v1/payload"))
        .ok_or("missing power payload")?;
    let mut data = engine
        .decode(payload.as_str().ok_or("invalid power payload")?)
        .map_err(|e| e.to_string())?;
    history.serialize_into(&mut data);
    *payload = engine.encode(data).into();
    Ok(())
}

/// Only the live metadata store supplies commands. Never execute a command
/// embedded in an empty slot's serialized data.
pub(crate) fn prepare_power_on(
    input: &mut crate::runtime::journaling::journal_product::PreparationInput,
    id: u32,
    lookup: RestoreLookup,
) -> Result<(), String> {
    let saved = input
        .restore
        .as_ref()
        .and_then(|s| s.get("power_terminal"))
        .ok_or("missing terminal snapshot")?;
    let SurfaceData::Terminal { cwd, .. } = decode_power(saved)? else {
        return Err("invalid terminal snapshot".into());
    };
    let mut capture = CapturedSurface {
        surface: id,
        kind: "terminal".into(),
        activation: None,
        restore_pending: true,
        history: None,
        bytes: SurfaceData::Terminal {
            cwd,
            restore_command: None,
            scrollback_ref: None,
            scrollback: None,
        }
        .encode()
        .map_err(|e| e.to_string())?,
    };
    lookup.fill(std::slice::from_mut(&mut capture))?;
    let SurfaceData::Terminal {
        restore_command, ..
    } = SurfaceData::decode(&capture.bytes).map_err(|e| e.to_string())?
    else {
        return Err("invalid command source".into());
    };
    let shell = input.shell.as_mut().ok_or("missing shell recipe")?;
    shell.startup_command.clear();
    shell.restore_command = restore_command;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use tasty_utils::local_path::LocalPathExt as _;

    use super::{CapturedSurface, RestoreLookup, SurfaceData};
    use tasty_memory::MemoryStorage;

    fn terminal(surface: u32) -> CapturedSurface {
        let data = SurfaceData::Terminal {
            cwd: Some("/tmp".into()),
            restore_command: None,
            scrollback_ref: None,
            scrollback: None,
        };
        CapturedSurface {
            surface,
            kind: "terminal".into(),
            activation: None,
            bytes: data.encode().expect("encode"),
            restore_pending: true,
            history: None,
        }
    }

    /// 주 분기는 plugin surface가 보관한 cwd를 저장하고, 파일 source의 부모는 보관 cwd로 저장하지 않는다.
    #[test]
    fn a_plugin_surface_capture_stores_only_the_cwd_the_host_holds() {
        use tasty_core::DomainEvent as E;
        let html = |id| tasty_core::SurfaceSpec {
            id,
            kind: "html".into(),
            data: None,
        };
        let model = crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: 10,
            },
            E::TabCreated {
                id: 100,
                pane: 10,
                index: 0,
                name: "http".into(),
                surface: html(11),
            },
            E::TabCreated {
                id: 101,
                pane: 10,
                index: 1,
                name: "file".into(),
                surface: html(12),
            },
        ]);
        let (_state, mut session) = crate::state::tests::test_state_from_model(model);
        let (sender, _receiver) = std::sync::mpsc::channel();
        let decl = serde_json::from_value(serde_json::json!({
            "kind": "html", "display_name_i18n_key": "surface.kind.html", "rendering": "webview",
        }))
        .unwrap();
        crate::plugin_bridge::remote_kind::register_remote_kind(
            &session.runtime.surface_registry,
            "com.test.html",
            &decl,
            sender,
        );
        let definition = session.runtime.surface_registry.get_live("html").unwrap();
        let held = std::path::PathBuf::from(if cfg!(windows) { r"C:\held" } else { "/held" });
        let file = held.join_local("sub").join_local("a.html");
        let http = serde_json::json!({ "url": "http://127.0.0.1:9/" });
        let from_file = serde_json::json!({ "url": file });
        for (id, cwd, params) in [(11, Some(held.as_path()), &http), (12, None, &from_file)] {
            let surface = (definition.create)(id, cwd, params)
                .unwrap()
                .publish()
                .unwrap();
            let remote = surface
                .as_any()
                .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
                .unwrap();
            remote.cache_snapshot(params.clone());
            session.install_surface_object(id, surface);
        }
        let captured = super::capture_selected(&session, None, false).expect("capture");
        let decoded = |id: u32| {
            let surface = captured.iter().find(|s| s.surface == id).expect("captured");
            SurfaceData::decode(&surface.bytes).expect("decode")
        };
        assert_eq!(
            decoded(11),
            SurfaceData::Generic {
                data: http.clone(),
                cwd: Some(held.to_string_lossy().into_owned()),
            }
        );
        assert_eq!(
            decoded(12),
            SurfaceData::Generic {
                data: from_file.clone(),
                cwd: None,
            }
        );
    }

    // writer 경로에서 먼저 접수한 metadata 쓰기를 capture의 복원 명령 읽기가 본다.
    #[test]
    fn the_worker_fills_restore_commands_after_earlier_metadata_writes() {
        let memory: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(
            tasty_memory::MemoryStore::open_in_memory().expect("store"),
        ));
        let changes = Arc::new(tasty_memory::writer::ChangeFeed::default());
        let writer = tasty_memory::writer::spawn(
            tasty_memory::writer::WriterStore::shared(memory),
            changes.clone(),
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            Arc::new(|| {}),
        )
        .expect("writer");
        let access = tasty_memory::writer::MemoryAccess::writer(writer.handle(), changes);
        access.submit_detached(
            tasty_memory::writer::MemoryRequest::Write(tasty_memory::WriteOp::Put {
                owner: tasty_memory::HOST_OWNER.into(),
                scope: tasty_memory::Scope::Surface(3),
                key: "restore.command".into(),
                value: tasty_memory::MemoryValue::Text("claude -r x".into()),
                opts: tasty_memory::PutOpts::default(),
            }),
            "test metadata",
            None,
        );
        let mut surfaces = vec![terminal(3), terminal(4)];
        RestoreLookup(access).fill(&mut surfaces).expect("fill");
        let restored: Vec<Option<String>> = surfaces
            .iter()
            .map(|s| match SurfaceData::decode(&s.bytes).expect("decode") {
                SurfaceData::Terminal {
                    restore_command, ..
                } => restore_command,
                SurfaceData::Generic { .. } => panic!("terminal data changed kind"),
            })
            .collect();
        assert_eq!(restored, vec![Some("claude -r x".into()), None]);
        assert!(surfaces.iter().all(|s| !s.restore_pending));
    }
}
