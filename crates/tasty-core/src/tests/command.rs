use super::common::{batch, scenario_batches};
use crate::*;

fn initial() -> JournalModel {
    let mut model = JournalModel::default();
    for input in scenario_batches().into_iter().take(3) {
        evolve(&mut model, &input).unwrap();
    }
    model
}

fn execute(model: &mut JournalModel, cmd: &StructuralCommand) -> StructuralDecision {
    let before = model.clone();
    let decision = decide_structure(model, cmd).unwrap();
    assert_eq!(*model, before, "decide must not publish its candidate");
    let input = batch(
        model.applied.batch.unwrap() + 1,
        model.applied.revision.unwrap(),
        &decision.events,
    );
    evolve(model, &input).unwrap();
    decision
}

#[test]
fn category_delete_preserves_workspace_order_and_moves_members_to_normal() {
    let mut model = initial();
    let order = model.workspace_order.clone();
    execute(&mut model, &StructuralCommand::DeleteCategory { id: 1 });
    assert_eq!(model.workspace_order, order);
    assert!(model.workspaces.values().all(|w| w.category == 0));
    assert!(!model.categories.contains_key(&1));
    assert_eq!(
        decide_structure(&model, &StructuralCommand::DeleteCategory { id: 0 })
            .unwrap_err()
            .0,
        "the 'normal' category cannot be renamed or deleted"
    );
}

#[test]
fn optional_metadata_fields_preserve_unspecified_values_and_empty_names() {
    let mut model = initial();
    let surfaces = model.surfaces.clone();
    execute(
        &mut model,
        &StructuralCommand::UpdateWorkspaceMeta {
            workspace_id: 1,
            name: None,
            subtitle: Some("kept".into()),
            description: Some("old".into()),
        },
    );
    execute(
        &mut model,
        &StructuralCommand::UpdateWorkspaceMeta {
            workspace_id: 1,
            name: Some(String::new()),
            subtitle: None,
            description: Some("new".into()),
        },
    );
    assert_eq!(model.workspaces[&1].name, "");
    assert_eq!(model.workspaces[&1].subtitle, "kept");
    assert_eq!(model.workspaces[&1].description, "new");
    execute(
        &mut model,
        &StructuralCommand::RenameTab {
            tab_id: 1,
            name: Some(String::new()),
        },
    );
    assert_eq!(model.tabs[&1].explicit_name.as_deref(), Some(""));
    assert_eq!(model.surfaces, surfaces);
}

#[test]
fn queued_reordering_keeps_its_explicit_source_and_invalid_moves_stay_noops() {
    let mut model = initial();
    let queued = StructuralCommand::MoveWorkspace {
        workspace_id: 1,
        to_index: 1,
    };
    execute(
        &mut model,
        &StructuralCommand::MoveWorkspace {
            workspace_id: 2,
            to_index: 0,
        },
    );
    let response = execute(&mut model, &queued);
    assert_eq!(model.workspace_order, vec![2, 1]);
    assert_eq!(response.result, StructuralResult::Moved { moved: false });
    let invalid = execute(
        &mut model,
        &StructuralCommand::MoveWorkspace {
            workspace_id: 999,
            to_index: 0,
        },
    );
    assert!(invalid.events.is_empty());
    assert_eq!(invalid.result, StructuralResult::Moved { moved: false });
}

#[test]
fn ratio_target_precondition_prevents_a_delayed_drag_from_touching_another_split() {
    let model = initial();
    let before = model.clone();
    assert!(
        decide_structure(
            &model,
            &StructuralCommand::SetSurfaceRatio {
                tab_id: 1,
                path: vec![],
                expected_revision: model.applied.revision.unwrap(),
                expected_leaves: vec![999, 1],
                ratio: Ratio::from_f32(0.5)
            }
        )
        .is_err()
    );
    assert_eq!(model, before);
    let result = decide_structure(
        &model,
        &StructuralCommand::SetSurfaceRatio {
            tab_id: 1,
            path: vec![],
            expected_revision: model.applied.revision.unwrap(),
            expected_leaves: vec![3, 1],
            ratio: Ratio::from_f32(0.5),
        },
    )
    .unwrap();
    assert_eq!(result.events.len(), 1);
}

#[test]
fn a_recreated_split_with_the_same_leaves_rejects_the_old_revision() {
    let mut model = initial();
    let old = StructuralCommand::SetSurfaceRatio {
        tab_id: 1,
        path: vec![],
        expected_leaves: vec![3, 1],
        expected_revision: model.applied.revision.unwrap(),
        ratio: Ratio::from_f32(0.6),
    };
    assert!(decide_structure(&model, &old).is_ok());
    // A later committed structure with identical leaves must still reject the old drag.
    model.applied.revision = Some(model.applied.revision.unwrap() + 2);
    let before = model.clone();
    assert_eq!(
        decide_structure(&model, &old).unwrap_err().0,
        "split changed since the drag began"
    );
    assert_eq!(model, before);
}

fn remote_row(after: Option<u32>, category: u32) -> RemoteRow {
    RemoteRow {
        name: "build".into(),
        subtitle: String::new(),
        description: String::new(),
        category,
        after,
        rank: 0,
        binding: tasty_model::RemoteBinding {
            profile: "mac".into(),
            remote_workspace: 4,
        },
    }
}

#[test]
fn a_saved_remote_row_is_stored_changed_and_removed_without_touching_local_order() {
    let mut model = initial();
    let order = model.workspace_order.clone();
    execute(
        &mut model,
        &StructuralCommand::SetRemoteRow {
            id: 50,
            row: remote_row(None, 999),
        },
    );
    assert_eq!(
        model.remote_rows[&50].category,
        tasty_model::NORMAL_CATEGORY_ID
    );
    assert_eq!(model.workspace_order, order);
    let same = execute(
        &mut model,
        &StructuralCommand::SetRemoteRow {
            id: 50,
            row: remote_row(None, 999),
        },
    );
    assert!(same.events.is_empty(), "an unchanged row emits nothing");
    execute(&mut model, &StructuralCommand::DeleteCategory { id: 1 });
    assert!(
        decide_structure(
            &model,
            &StructuralCommand::SetRemoteRow {
                id: order[0],
                row: remote_row(None, 0),
            },
        )
        .is_err(),
        "a local workspace id cannot become a remote row"
    );
    execute(&mut model, &StructuralCommand::RemoveRemoteRow { id: 50 });
    assert!(model.remote_rows.is_empty());
    let missing = execute(&mut model, &StructuralCommand::RemoveRemoteRow { id: 50 });
    assert!(missing.events.is_empty());
}

#[test]
fn deleting_a_category_moves_its_saved_remote_rows_to_normal() {
    let mut model = initial();
    execute(
        &mut model,
        &StructuralCommand::SetRemoteRow {
            id: 50,
            row: remote_row(None, 1),
        },
    );
    assert_eq!(model.remote_rows[&50].category, 1);
    execute(&mut model, &StructuralCommand::DeleteCategory { id: 1 });
    assert_eq!(
        model.remote_rows[&50].category,
        tasty_model::NORMAL_CATEGORY_ID
    );
}

fn structure_only(model: &mut JournalModel) {
    // live projection은 metadata를 따로 싣는다. 구조 비교만 남긴다.
    model
        .workspaces
        .values_mut()
        .for_each(|w| w.metadata.clear());
    model.surfaces.values_mut().for_each(|s| s.metadata.clear());
}

fn set_row(model: &mut JournalModel, id: u32, after: Option<u32>, rank: usize) {
    execute(
        model,
        &StructuralCommand::SetRemoteRow {
            id,
            row: RemoteRow {
                rank,
                ..remote_row(after, 0)
            },
        },
    );
}

fn restored(model: &JournalModel) -> Vec<u32> {
    let mut core = CoreState::new_base();
    projection::bootstrap::initialize(&mut core, model).unwrap();
    core.workspaces().into_iter().map(|w| w.id).collect()
}

#[test]
fn replacing_workspaces_keeps_remote_neighbors_at_their_display_positions() {
    for backwards in [false, true] {
        let mut m = initial();
        structure_only(&mut m);
        let (a, b) = (m.workspace_order[0], m.workspace_order[1]);
        set_row(&mut m, 50, Some(a), 0);
        set_row(&mut m, 51, Some(b), 1);
        let (source, target, order) = if backwards {
            (b, a, vec![b, 50, 51])
        } else {
            (a, b, vec![50, a, 51])
        };
        let replacement = Replacement {
            source: EntityId {
                kind: IdKind::Workspace,
                id: source,
            },
            target: EntityId {
                kind: IdKind::Workspace,
                id: target,
            },
        };
        let (next, _) = replacement.simulate(&m).unwrap();
        assert_eq!(restored(&next), order);
    }
}

#[test]
fn bootstrap_places_saved_remote_rows_as_bare_mirrors_after_their_local() {
    let mut model = initial();
    structure_only(&mut model);
    let order = model.workspace_order.clone();
    set_row(&mut model, 50, None, 0);
    set_row(&mut model, 51, order.last().copied(), 1);
    let ids = restored(&model);
    assert_eq!(ids.first(), Some(&50));
    assert_eq!(ids.last(), Some(&51));
    let mut core = CoreState::new_base();
    projection::bootstrap::initialize(&mut core, &model).unwrap();
    let row = core.workspace_at(0).unwrap();
    assert!(row.is_saved_remote_row() && row.is_bare());
    assert_eq!(row.remote_row.as_ref().unwrap().profile, "mac");
}

/// Given 화면 [로컬 A, 저장 R, 로컬 B], When A를 닫고 재시작하면, Then R은 B 앞 맨 앞에 돌아온다.
#[test]
fn closing_the_local_before_a_saved_row_keeps_the_row_in_place() {
    let mut model = initial();
    structure_only(&mut model);
    let order = model.workspace_order.clone();
    assert!(order.len() >= 2, "{order:?}");
    let (a, b) = (order[0], order[1]);
    set_row(&mut model, 50, Some(a), 0);
    assert_eq!(&restored(&model)[..3], &[a, 50, b]);

    let input = batch(
        model.applied.batch.unwrap() + 1,
        model.applied.revision.unwrap(),
        &[DomainEvent::WorkspaceClosed { id: a }],
    );
    evolve(&mut model, &input).unwrap();
    assert_eq!(model.remote_rows[&50].after, None);
    assert_eq!(&restored(&model)[..2], &[50, b]);
}

/// Given 화면 [저장 S, 저장 R, 로컬 L](또는 S 자리에 에이전트 mirror), When S를 지우고 재시작하면,
/// Then R은 L 앞에 돌아온다. 저장 행의 자리는 다른 원격 행의 수에 기대지 않는다.
#[test]
fn removing_a_row_before_a_saved_row_keeps_the_row_in_place() {
    let mut model = initial();
    structure_only(&mut model);
    let first = model.workspace_order[0];
    set_row(&mut model, 50, None, 0);
    set_row(&mut model, 51, None, 1);
    assert_eq!(&restored(&model)[..3], &[50, 51, first]);
    execute(&mut model, &StructuralCommand::RemoveRemoteRow { id: 50 });
    assert_eq!(&restored(&model)[..2], &[51, first]);
}

/// Given 화면 [로컬 L0, 로컬 A, 저장 R, 로컬 B], When A의 마지막 pane을 B의 pane 자리로 옮겨(교체 이동)
/// A가 없어지고 재시작하면, Then R은 L0과 B 사이에 돌아온다. 닫기와 같은 규칙이다.
#[test]
fn a_replace_move_that_empties_the_local_before_a_saved_row_keeps_the_row_in_place() {
    let mut model = initial();
    structure_only(&mut model);
    let created = batch(
        model.applied.batch.unwrap() + 1,
        model.applied.revision.unwrap(),
        &[
            DomainEvent::WorkspaceCreated {
                id: 60,
                name: "b".into(),
                category: 0,
                index: 2,
                pane: 9,
            },
            DomainEvent::TabCreated {
                id: 9,
                pane: 9,
                index: 0,
                name: "b".into(),
                surface: super::common::surface(90, "terminal"),
            },
        ],
    );
    evolve(&mut model, &created).unwrap();
    let order = model.workspace_order.clone();
    let (l0, a, b) = (order[0], order[1], order[2]);
    assert_eq!(b, 60);
    assert_eq!(model.workspaces[&a].layout.leaves(), vec![3]);
    set_row(&mut model, 50, Some(a), 0);
    assert_eq!(restored(&model), vec![l0, a, 50, b]);

    let replacement = Replacement {
        source: EntityId {
            kind: IdKind::Pane,
            id: 3,
        },
        target: EntityId {
            kind: IdKind::Pane,
            id: 9,
        },
    };
    let (_, removed) = replacement.simulate(&model).unwrap();
    let input = batch(
        model.applied.batch.unwrap() + 1,
        model.applied.revision.unwrap(),
        &[DomainEvent::StructureReplaced {
            replacement,
            removed,
        }],
    );
    evolve(&mut model, &input).unwrap();
    assert!(!model.workspaces.contains_key(&a));
    assert_eq!(model.remote_rows[&50].after, Some(l0));
    assert_eq!(restored(&model), vec![l0, 50, b]);
}

/// Given 화면 [로컬 L, 저장 R0, 저장 R1, 저장 R2], When R0과 R1을 지우고 새 저장 행 T를 맨 뒤에 더한 뒤
/// 재시작하면, Then 순서는 [L, R2, T]다. 지운 행의 rank 빈칸이 남지 않는다.
#[test]
fn removing_saved_rows_renumbers_the_rest_so_a_new_row_stays_last() {
    let mut model = initial();
    structure_only(&mut model);
    let order = model.workspace_order.clone();
    let l = order[0];
    for (id, rank) in [(50, 0), (51, 1), (52, 2)] {
        set_row(&mut model, id, Some(l), rank);
    }
    assert_eq!(&restored(&model)[..4], &[l, 50, 51, 52]);
    execute(&mut model, &StructuralCommand::RemoveRemoteRow { id: 50 });
    execute(&mut model, &StructuralCommand::RemoveRemoteRow { id: 51 });
    assert_eq!(model.remote_rows[&52].rank, 0);
    // 화면 [L, R2, T]에서 T 앞의 저장 행은 R2 하나다.
    set_row(&mut model, 53, Some(l), 1);
    assert_eq!(&restored(&model)[..3], &[l, 52, 53]);
}

#[test]
fn a_remote_projection_keeps_the_saved_row_name_and_binding() {
    let mut core = CoreState::new_base();
    let binding = tasty_model::RemoteBinding {
        profile: "mac".into(),
        remote_workspace: 4,
    };
    let mut row = tasty_model::Workspace::new_remote_row(50, "mine".into(), binding.clone());
    row.category = 3;
    core.insert_mirror_workspace(0, row);
    let mut remote = tasty_model::Workspace::new_with_pane(50, "theirs".into(), Default::default());
    remote.mirror = true;
    assert!(core.replace_mirror_workspace(remote).is_ok());
    let ws = core.workspace_at(0).unwrap();
    assert_eq!(ws.name, "mine");
    assert_eq!(ws.category, 3);
    assert_eq!(ws.remote_row.as_ref(), Some(&binding));
}

#[test]
fn paired_mirror_transfer_checks_the_destination_before_detaching() {
    let mut src = initial();
    structure_only(&mut src);
    let dst = src.clone();
    set_row(&mut src, 50, None, 0);
    let plan = |model: &JournalModel, cmd| {
        let decision = decide_structure(model, &cmd).unwrap();
        batch(100, model.applied.revision.unwrap(), &decision.events)
    };
    let out = plan(&src, StructuralCommand::RemoveRemoteRow { id: 50 });
    let incoming = plan(
        &dst,
        StructuralCommand::SetRemoteRow {
            id: 50,
            row: remote_row(None, 0),
        },
    );
    let mut source = CoreState::new_base();
    projection::bootstrap::initialize(&mut source, &src).unwrap();
    let mut target = CoreState::new_base();
    let mut retired = Vec::new();
    let mut transfer = |source: &mut CoreState, target: &mut CoreState, init| {
        projection::apply_mirror_transfer(
            (source, &src, &out),
            (target, &dst, &incoming),
            50,
            init,
            &mut retired,
        )
    };
    assert!(transfer(&mut source, &mut target, false).is_err());
    assert_eq!(source.mirror_workspaces().len(), 1);
    assert!(transfer(&mut source, &mut target, true).unwrap().is_empty());
    assert!(source.mirror_workspaces().is_empty());
    let row = &target.mirror_workspaces()[0];
    assert_eq!(row.id, 50);
    assert_eq!(row.remote_row.as_ref().unwrap().profile, "mac");
}
