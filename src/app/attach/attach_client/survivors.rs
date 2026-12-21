//! Preserve mirror IDs and runtime instances while applying server descriptor kinds.

#[cfg(test)]
#[path = "survivors/tests/lifecycle_tests.rs"]
mod lifecycle_tests;
#[cfg(test)]
mod tests;

use super::documents::DocumentMirror;
use super::mirror_objects::MirrorObjects;
use super::projection::{MirrorMarkdownLeaves, MirrorMeshInfo};
use super::resources::make_mirror_surface;
use crate::model::{EmptySurface, ExplorerPanel, TerminalSurface};
use crate::runtime::engine::engine_access::EngineMut;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use tasty_remote::client_session::SharedFrameSender;

fn mirror_descriptor_kind<'a>(
    s: &'a Value,
    registry: &crate::runtime::surfaces::surface_registry::SurfaceKindRegistry,
) -> &'a str {
    match s.get("role").and_then(Value::as_str) {
        Some(role @ ("terminal" | "explorer")) => role,
        Some("mesh") => s.get("kind").and_then(Value::as_str).unwrap_or("mesh"),
        Some("placeholder")
            if matches!(s["kind"].as_str(), Some("workflow_graph" | "child_graph")) =>
        {
            s["kind"].as_str().expect("graph kind")
        }
        _ => DocumentMirror::of(s)
            .and_then(|mirror| mirror.live_kind(registry, s))
            .unwrap_or("empty"),
    }
}

/// 지금 놓인 mirror 객체의 원격 종류. [`mirror_descriptor_kind`]와 비교한다.
fn mirrored_kind(surface: &dyn crate::model::Surface) -> &str {
    surface
        .as_any()
        .downcast_ref::<crate::model::AttachMeshSurface>()
        .map_or(surface.kind(), |mesh| mesh.remote_kind.as_str())
}

/// 재연결에서 살아남은 terminal mirror의 grid를 descriptor가 알린 서버 크기로 맞춘다.
///
/// mirror grid는 서버 echo로만 바뀌므로, 끊긴 연결과 함께 사라진 echo가 있으면 재연결 뒤에도
/// 서버 grid와 다르게 남는다. 재연결 descriptor는 새 snapshot과 같은 순간의 크기이고 새 연결의
/// 프레임보다 먼저 적용되므로, 여기서 맞추면 snapshot이 맞는 grid에 그려진다.
/// 구조 delta의 descriptor는 출력과 같은 순서의 값이 아니어서 이 함수를 부르지 않는다.
/// 크기가 없는 descriptor는 건너뛴다.
fn apply_reconnect_terminal_sizes(
    remote_to_local: &HashMap<u32, u32>,
    surfaces: &[Value],
    terminals: &mut crate::runtime::terminals::terminal_store::TerminalStore,
) {
    for s in surfaces {
        if s.get("role").and_then(|v| v.as_str()) != Some("terminal") {
            continue;
        }
        let Some(remote_id) = s
            .get("remote_id")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        let dims = (
            s.get("cols").and_then(|v| v.as_u64()),
            s.get("rows").and_then(|v| v.as_u64()),
        );
        let (Some(cols), Some(rows)) = dims else {
            continue;
        };
        if let Some(&local) = remote_to_local.get(&remote_id)
            && let Some(t) = terminals.get_mut(local)
        {
            t.resize(cols as usize, rows as usize);
            terminals.settle_deferred_size(local);
        }
    }
}

/// 기존 원격 surface의 로컬 ID·자원을 재사용하고 추가·삭제·kind 변경을 반영한다.
/// markdown은 기존 핸들을 공유해 구조 변경 때마다 문서를 다시 만들지 않는다.
/// 재연결 설치의 핵심부. 살아남은 mirror를 새 descriptor에 병합하고, terminal mirror를 서버 크기로
/// 맞추고, 옛 연결의 크기 요청 상태와 전경 이름을 비운다. 순서가 중요하다. 크기를 맞춘 뒤 상태를 비워야 다음
/// 리사이즈 스윕이 새 mirror grid와 목표를 비교해 요청을 다시 보내고, 그 응답을 새 연결에서 기다린다.
// 이유: 재연결 설치는 세션 상태의 여러 칸을 따로 빌려 받는다.
#[allow(clippy::too_many_arguments)]
pub(super) fn install_reconnected_survivors(
    remote_to_local: &mut HashMap<u32, u32>,
    resize_sync: &mut tasty_remote::resize_sync::ResizeSync,
    resize_acks: bool,
    surfaces: &[Value],
    ids: &crate::runtime::journaling::id_reservations::ReservedIds,
    frame_tx: &SharedFrameSender,
    objects: &mut MirrorObjects,
    engine: &mut EngineMut<'_>,
) -> anyhow::Result<SurvivorMapping> {
    let mut mapping =
        merge_survivor_mapping(remote_to_local, surfaces, ids, frame_tx, objects, engine)?;
    *remote_to_local = std::mem::take(&mut mapping.remote_to_local);
    apply_reconnect_terminal_sizes(remote_to_local, surfaces, &mut engine.runtime.terminals);
    resize_sync.reset_for_connection(resize_acks);
    // 옛 연결이 보낸 전경 이름은 새 연결의 첫 값(구버전 서버면 영영 없음) 전까지 쓰지 않는다.
    for &local in remote_to_local.values() {
        engine.reset_mirror_surface_foreground_for_connection(local);
    }
    Ok(mapping)
}

/// 구조 변경 뒤 terminal mirror로 남은 surface의 크기 요청 상태만 유지한다.
/// 닫히거나 다른 kind로 바뀐 surface의 대기와 실패 표시는 버린다.
pub(super) fn keep_terminal_resize_state(
    resize_sync: &mut tasty_remote::resize_sync::ResizeSync,
    remote_to_local: &HashMap<u32, u32>,
    mapping: &SurvivorMapping,
) {
    resize_sync.retain_surfaces(|remote| {
        remote_to_local
            .get(&remote)
            .is_some_and(|local| mapping.terminals.contains(local))
    });
}

pub(super) fn merge_survivor_mapping(
    old_map: &HashMap<u32, u32>,
    surfaces: &[Value],
    ids: &crate::runtime::journaling::id_reservations::ReservedIds,
    frame_tx: &SharedFrameSender,
    objects: &mut MirrorObjects,
    engine: &mut EngineMut<'_>,
) -> anyhow::Result<SurvivorMapping> {
    let mut new_map: HashMap<u32, u32> = HashMap::new();
    let mut terminal_locals: HashSet<u32> = HashSet::new();
    let mut mesh_locals: HashMap<u32, MirrorMeshInfo> = HashMap::new();
    let mut explorer_locals: HashMap<u32, std::path::PathBuf> = HashMap::new();
    let mut markdown_locals: MirrorMarkdownLeaves = HashMap::new();
    let mut html_locals = HashSet::new();
    let mut newly_created_remote_ids: Vec<u32> = Vec::new();
    use tasty_remote::mirror::{Mapping, mapping, surface_ids};
    for (s, remote_id) in surfaces.iter().zip(surface_ids(surfaces)?) {
        let role = s.get("role").and_then(|v| v.as_str());
        let is_terminal = role == Some("terminal");
        // 재구성할 실제 kind로 비교한다. 미등록 markdown이나 지원하지 않는 role은 empty다.
        let new_kind = mirror_descriptor_kind(s, &engine.runtime.surface_registry);
        let survivor_local = old_map.get(&remote_id).copied();
        let old_kind: Option<&'static str> =
            survivor_local.and_then(|l| objects.get(engine, l).map(|s| s.kind()));
        // client가 모르는 mesh는 종류가 그대로여도 객체를 매번 새로 만든다. 입력 대상이 바뀌었는지는 원격 종류의
        // 원문으로 가린다.
        if let Some(l) = survivor_local
            && objects
                .get(engine, l)
                .is_some_and(|old| mirrored_kind(old) != new_kind)
        {
            engine.runtime.input_target_changes.note(l);
        }
        let local_id = match mapping(survivor_local, old_kind, new_kind) {
            Mapping::Keep(l) => l,
            Mapping::Replace(l) => {
                // ID가 같아도 kind가 바뀌면 옛 자원은 정리한다. markdown destroy는 호출자가 맡는다.
                {
                    drop(objects.remove(engine, l));
                    if old_kind == Some("terminal") {
                        engine.runtime.terminals.remove(l);
                        engine.forget_mirror_surface_busy(l);
                        engine.forget_mirror_surface_foreground(l);
                    }
                    // cwd는 terminal뿐 아니라 explorer·markdown에도 있어 이전 kind와 함께 지운다.
                    engine.forget_mirror_surface_cwd(l);
                    engine.remote.client.explorer_sources.remove(l);
                    // 새 frame이 올 때까지 이전 kind의 화면을 그리지 않게 한다.
                    engine.remote.client.attach_mesh_frames.remove(l);
                }
                l
            }
            Mapping::Create => {
                let l = ids.next_surface()?;
                newly_created_remote_ids.push(remote_id);
                l
            }
        };
        if is_terminal && old_kind != Some("terminal") {
            let cols = s.get("cols").and_then(Value::as_u64).unwrap_or(80) as usize;
            let rows = s.get("rows").and_then(Value::as_u64).unwrap_or(24) as usize;
            make_mirror_surface(
                remote_id,
                local_id,
                cols,
                rows,
                frame_tx,
                &mut engine.runtime.terminals,
                engine.observer_router.wants(local_id),
            );
        }
        if is_terminal {
            terminal_locals.insert(local_id);
        } else if role == Some("mesh") {
            let kind = s
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("mesh")
                .to_string();
            let plugin_id = s
                .get("plugin_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let display_name = s
                .get("display_name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| kind.clone());
            mesh_locals.insert(
                local_id,
                MirrorMeshInfo {
                    display_name,
                    kind,
                    plugin_id,
                    bed_focus: s.get("bed_focus").and_then(Value::as_bool).unwrap_or(false),
                },
            );
        } else if role == Some("explorer") {
            let root = s
                .get("root")
                .and_then(|v| v.as_str())
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            explorer_locals.insert(local_id, root);
        } else if let Some(mirror) = DocumentMirror::of(s) {
            if mirror == DocumentMirror::Viewer {
                html_locals.insert(local_id);
            }
            let reuse = (old_kind == Some(new_kind) && new_kind != "empty").then_some(new_kind);
            if let Some(kind) = materialize_document(s, local_id, mirror, reuse, objects, engine) {
                markdown_locals.insert(local_id, kind);
            }
        }
        // Survivors keep their instance where it is (a tree leaf slot or the engine's
        // unplaced mirror store); only instances changed by the server are replaced.
        if is_terminal {
            objects.keep_or_insert(engine, local_id, || {
                Box::new(TerminalSurface { id: local_id })
            });
        } else if let Some(info) = mesh_locals.get(&local_id) {
            objects.replace(
                engine,
                local_id,
                Box::new(crate::model::AttachMeshSurface::new(
                    local_id,
                    &info.kind,
                    info.plugin_id.clone(),
                    info.display_name.clone(),
                    info.bed_focus,
                )),
            );
        } else if let Some(root) = explorer_locals.get(&local_id) {
            let same_kind = objects
                .get(engine, local_id)
                .is_some_and(|surface| surface.as_any().is::<ExplorerPanel>());
            if let Some(panel) = engine.remote.client.explorer_sources.sync(
                local_id,
                remote_id,
                root,
                frame_tx,
                same_kind,
                s.get("explorer_navigation")
                    .and_then(|nav| serde_json::from_value(nav.clone()).ok()),
            ) {
                objects.replace(engine, local_id, panel);
            }
        } else if !matches!(new_kind, "workflow_graph" | "child_graph")
            && !markdown_locals.contains_key(&local_id)
        {
            objects.replace(engine, local_id, Box::new(EmptySurface::new(local_id)));
        }
        new_map.insert(remote_id, local_id);
    }

    restore_graph_targets(surfaces, &new_map, objects, engine);
    for (&remote_id, &local_id) in old_map.iter() {
        if !new_map.contains_key(&remote_id) {
            drop(objects.remove(engine, local_id));
            engine.runtime.terminals.remove(local_id);
            engine.forget_mirror_surface_busy(local_id);
            engine.forget_mirror_surface_attention(local_id);
            engine.forget_mirror_surface_cwd(local_id);
            engine.forget_mirror_surface_foreground(local_id);
            engine.remote.client.explorer_sources.remove(local_id);
            engine.remote.client.attach_mesh_frames.remove(local_id);
            // 원격이 닫은 surface도 로컬 닫기처럼 soft 점유 등 점유 기록을 남기지 않는다.
            engine.forget_remotely_gone_surface(local_id);
            super::agent_children::forget_mirror_child(engine, local_id);
        }
    }

    Ok(SurvivorMapping {
        remote_to_local: new_map,
        terminals: terminal_locals,
        mesh: mesh_locals,
        explorer: explorer_locals,
        markdown: markdown_locals,
        html: html_locals,
        newly_created_remote_ids,
    })
}

/// Reuse an owned document or publish its registered/deferred plugin instance.
fn restore_graph_targets(
    surfaces: &[Value],
    new_map: &HashMap<u32, u32>,
    objects: &mut MirrorObjects,
    engine: &mut EngineMut<'_>,
) {
    // A graph may refer to a terminal that occurs later in the descriptor.
    for descriptor in surfaces {
        let Some(local) = descriptor["remote_id"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .and_then(|r| new_map.get(&r).copied())
        else {
            continue;
        };
        if descriptor["role"] != "placeholder" {
            continue;
        }
        let params = &descriptor["graph"];
        match descriptor["kind"].as_str() {
            Some("workflow_graph") => objects.replace(
                engine,
                local,
                Box::new(crate::model::WorkflowGraphSurface::with_target(
                    local,
                    params["workflow_id"].as_str().map(str::to_owned),
                    params["workspace_id"]
                        .as_u64()
                        .and_then(|id| u32::try_from(id).ok()),
                    params["direction"]
                        .as_str()
                        .map(crate::model::WorkflowDirection::from_str)
                        .unwrap_or_default(),
                )),
            ),
            Some("child_graph") => objects.replace(
                engine,
                local,
                Box::new(crate::model::ChildGraphSurface {
                    id: local,
                    base: params["base"]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .and_then(|id| new_map.get(&id).copied()),
                    full_tree: params["full_tree"].as_bool(),
                }),
            ),
            _ => {}
        }
    }
}

fn materialize_document(
    descriptor: &Value,
    local: u32,
    mirror: DocumentMirror,
    reuse: Option<&str>,
    objects: &mut MirrorObjects,
    engine: &mut EngineMut<'_>,
) -> Option<String> {
    if let Some(kind) = reuse {
        return Some(kind.to_owned());
    }
    let surface = mirror.materialize(descriptor, local, &engine.runtime.surface_registry)?;
    let kind = surface.kind().to_owned();
    objects.replace(engine, local, surface);
    Some(kind)
}

pub(super) struct SurvivorMapping {
    pub(super) remote_to_local: HashMap<u32, u32>,
    pub(super) terminals: HashSet<u32>,
    pub(super) mesh: HashMap<u32, MirrorMeshInfo>,
    pub(super) explorer: HashMap<u32, std::path::PathBuf>,
    pub(super) markdown: MirrorMarkdownLeaves,
    pub(super) html: HashSet<u32>,
    /// 새로 매핑한 원격 surface는 사용자 new-tab/split의 포커스 후보가 된다.
    pub(super) newly_created_remote_ids: Vec<u32>,
}

impl SurvivorMapping {
    pub(super) fn markdown_ids(&self) -> HashSet<u32> {
        self.markdown
            .keys()
            .filter(|id| !self.html.contains(id))
            .copied()
            .collect()
    }
}
