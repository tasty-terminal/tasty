use super::*;
use tasty_model::PhysicalPx;
fn rect() -> PhysicalRect {
    PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1000.0),
        height: PhysicalPx(600.0),
    }
}
fn tab(anchor: u32) -> StructuralOp {
    StructuralOp::NewTab {
        anchor_surface_id: anchor,
        surface_kind: "terminal".into(),
        params: serde_json::json!({}),
        inherit_cwd: None,
    }
}

#[test]
fn prelayout_has_no_domain_or_input_target_and_failure_preserves_only_its_own_error() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let original = core.live_surface_ids();
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let first = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            Arc::downgrade(&view),
            std::time::Instant::now(),
        )
        .unwrap();
    first.bind(0);
    assert_eq!(state.focused_surface_id(core), None);
    assert_eq!(state.pending_regions(core, rect(), 1.0).len(), 1);
    let second = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            Arc::downgrade(&view),
            std::time::Instant::now(),
        )
        .unwrap();
    second.bind(2);
    state.attach_pending.result(&sender.epoch(), 0, None, false);
    state.attach_pending.retain(core);
    assert_eq!(state.attach_pending.entries.len(), 2);
    let failed = state.attach_pending.entries[0].id;
    assert!(state.attach_pending.entries[0].failed);
    state
        .attach_pending
        .result(&sender.epoch(), 0, Some(99), true);
    assert!(state.attach_pending.dismiss_failure(failed));
    assert_eq!(state.attach_pending.entries[0].receipt.op(), Some(2));
    assert_eq!(core.live_surface_ids(), original);
    let target = state.command_target(core);
    crate::shortcuts::close_active_action(&mut state, &engine.read(), &target);
    assert!(state.take_pending_intents().is_empty());
    assert!(!state.close_active_pane(&engine.read()));
    state.attach_pending.deselect();
    assert_eq!(state.focused_surface_id(core), Some(anchor));
}

#[test]
fn both_split_axes_use_normal_geometry_and_only_clip_real_resources() {
    for direction in [SplitAxis::Horizontal, SplitAxis::Vertical] {
        for pane_split in [false, true] {
            let (mut state, engine) = crate::state::tests::test_mirror_state();
            let core = &engine.core_state;
            let anchor = state.focused_surface_id(core).unwrap();
            let (sender, _queue) = tasty_remote::connection::channel();
            let view = Arc::new(());
            let op = if pane_split {
                StructuralOp::SplitPane {
                    placement: Default::default(),
                    anchor_surface_id: anchor,
                    direction,
                    surface_kind: "terminal".into(),
                    params: serde_json::json!({}),
                    inherit_cwd: None,
                }
            } else {
                StructuralOp::SplitSurface {
                    placement: Default::default(),
                    surface_id: anchor,
                    direction,
                    surface_kind: "terminal".into(),
                    params: serde_json::json!({}),
                    inherit_cwd: None,
                }
            };
            state
                .attach_pending
                .begin(
                    core,
                    &state.navigation,
                    &op,
                    sender.epoch(),
                    Arc::downgrade(&view),
                    std::time::Instant::now(),
                )
                .unwrap();
            let placeholders = state.pending_regions(core, rect(), 1.0);
            assert_eq!(placeholders.len(), 1);
            assert_eq!(placeholders[0].2, pane_split);
            assert!(
                placeholders[0].1.width.value() > 0.0 && placeholders[0].1.height.value() > 0.0
            );
            assert!(state.attach_pending.clips_surface(core, anchor));
            assert_eq!(state.focused_surface_id(core), None);
            assert_eq!(core.live_surface_ids().len(), 1);
            let id = placeholders[0].0;
            state.attach_pending.entries[0].receipt.bind(7);
            state.attach_pending.result(&sender.epoch(), 7, None, false);
            state.attach_pending.retain(core);
            let after = state.pending_regions(core, rect(), 1.);
            assert_eq!(after.len(), 1);
            assert_eq!(after[0].0, id);
            let bounds = |r: PhysicalRect| [r.x, r.y, r.width, r.height];
            assert_eq!(bounds(after[0].1), bounds(placeholders[0].1));
            assert!(
                state
                    .attach_pending
                    .selected(core, &state.navigation)
                    .unwrap()
                    .failed
            );
            assert!(state.command_surface_target(core).is_none());
            let target = state.command_target(core);
            crate::shortcuts::close_active_action(&mut state, &engine.read(), &target);
            assert!(!state.attach_pending.dismiss_failure(id));
            assert!(state.pending_regions(core, rect(), 1.0).is_empty());
            assert!(state.take_pending_intents().is_empty());
            assert_eq!(core.live_surface_ids().len(), 1);
        }
    }
}

#[test]
fn result_waits_for_applied_delta_and_preserves_user_selection() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let identity = Arc::downgrade(&view);
    let receipt = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            identity.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    receipt.bind(1);
    state
        .attach_pending
        .result(&sender.epoch(), 1, Some(99), true);
    assert!(!receipt.finished(), "Result alone is not applied structure");
    state.attach_pending.deselect();
    let mapping = [(99, anchor)].into_iter().collect();
    assert_eq!(
        state.attach_pending.applied(
            core,
            &state.navigation,
            &sender.epoch(),
            Some(&identity),
            &mapping,
            &[99]
        ),
        None
    );
    assert!(receipt.finished());
}

#[test]
fn retired_epoch_cannot_reappear_or_become_a_new_connection_result() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (old, _queue) = tasty_remote::connection::channel();
    let (new, _new_queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let receipt = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            old.epoch(),
            Arc::downgrade(&view),
            std::time::Instant::now(),
        )
        .unwrap();
    receipt.bind(1);
    state.attach_pending.result(&new.epoch(), 1, Some(99), true);
    assert!(!receipt.has_result());
    old.retire();
    state.attach_pending.retain(core);
    assert!(state.attach_pending.entries.is_empty());
    assert_eq!(state.focused_surface_id(core), Some(anchor));
}

#[test]
fn a_closed_view_keeps_the_request_but_never_recreates_its_layout_or_focus() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let receipt = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            Arc::downgrade(&view),
            std::time::Instant::now(),
        )
        .unwrap();
    receipt.bind(0);
    drop(view);
    assert!(state.pending_regions(core, rect(), 1.0).is_empty());
    assert_eq!(state.focused_surface_id(core), Some(anchor));
    assert_eq!(state.attach_pending.entries.len(), 1);
    state
        .attach_pending
        .result(&sender.epoch(), 0, Some(99), true);
    assert_eq!(
        state.attach_pending.applied(
            core,
            &state.navigation,
            &sender.epoch(),
            None,
            &[(99, anchor)].into_iter().collect(),
            &[99]
        ),
        None
    );
    assert!(receipt.finished());
}

#[test]
fn an_exact_creation_result_does_not_fold_other_unsent_drafts() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let identity = Arc::downgrade(&view);
    let a = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            identity.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    a.bind(0);
    let b = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            identity.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    state
        .attach_pending
        .result(&sender.epoch(), 0, Some(99), true);
    assert_eq!(
        state.attach_pending.applied(
            core,
            &state.navigation,
            &sender.epoch(),
            Some(&identity),
            &[(99, anchor)].into_iter().collect(),
            &[99]
        ),
        None
    );
    assert!(a.finished());
    assert!(!b.finished());
    assert!(
        state
            .attach_pending
            .entries
            .iter()
            .filter(|entry| !entry.receipt.finished())
            .all(|entry| entry.visible)
    );
    assert_eq!(state.pending_regions(core, rect(), 1.0).len(), 1);
    assert_eq!(state.focused_surface_id(core), None);
}

#[test]
fn keyboard_tab_navigation_uses_the_same_real_and_pending_order_as_the_strip() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    for _ in 0..2 {
        state
            .attach_pending
            .begin(
                core,
                &state.navigation,
                &tab(anchor),
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap();
    }
    let ids: Vec<_> = state
        .attach_pending
        .entries
        .iter()
        .map(|entry| entry.id)
        .collect();
    state.prev_tab_in_pane(core);
    assert_eq!(
        state
            .attach_pending
            .selected(core, &state.navigation)
            .unwrap()
            .id,
        ids[0]
    );
    state.prev_tab_in_pane(core);
    assert_eq!(state.focused_surface_id(core), Some(anchor));
    state.next_tab_in_pane(core);
    assert_eq!(
        state
            .attach_pending
            .selected(core, &state.navigation)
            .unwrap()
            .id,
        ids[0]
    );
    assert_eq!(
        state.goto_tab_in_pane(core, 2),
        tasty_model::TabSwitch::Switched
    );
    assert_eq!(
        state
            .attach_pending
            .selected(core, &state.navigation)
            .unwrap()
            .id,
        ids[1]
    );
    assert_eq!(
        state.goto_tab_in_pane(core, 3),
        tasty_model::TabSwitch::OutOfRange { tabs: 3 }
    );
    state.next_tab_in_pane(core);
    assert_eq!(state.focused_surface_id(core), Some(anchor));
}

#[cfg(feature = "gui")]
#[test]
fn clicking_a_live_tab_with_a_creation_outstanding_keeps_the_late_surface_from_taking_focus() {
    use crate::adapters::ui::chrome::tab_bar::{TabBarAction, apply_tab_bar_actions};
    for result_first in [true, false] {
        let (mut state, engine) = crate::state::tests::test_mirror_state();
        let read = engine.read();
        let anchor = state.focused_surface_id(&read).unwrap();
        let pane = state.focused_pane(&read).unwrap().id;
        let (sender, _queue) = tasty_remote::connection::channel();
        let view = Arc::new(());
        let identity = Arc::downgrade(&view);
        let creation = state
            .attach_pending
            .begin(
                &read,
                &state.navigation,
                &tab(anchor),
                sender.epoch(),
                identity.clone(),
                std::time::Instant::now(),
            )
            .unwrap();
        creation.bind(0);
        assert!(
            state
                .attach_pending
                .selected(&read, &state.navigation)
                .is_some()
        );
        apply_tab_bar_actions(
            &mut state,
            &read,
            vec![TabBarAction::SwitchTab {
                pane_id: pane,
                tab_index: 0,
            }],
            &[],
            100.0,
            1.0,
        );
        let mapping = [(99, anchor)].into_iter().collect();
        if result_first {
            state
                .attach_pending
                .result(&sender.epoch(), 0, Some(99), true);
        }
        assert_eq!(
            state.attach_pending.applied(
                &read,
                &state.navigation,
                &sender.epoch(),
                Some(&identity),
                &mapping,
                &[99]
            ),
            None
        );
        if !result_first {
            state
                .attach_pending
                .result(&sender.epoch(), 0, Some(99), true);
            assert_eq!(
                state.attach_pending.applied_before_result(
                    &sender.epoch(),
                    0,
                    &state.navigation,
                    Some(&identity),
                    &mapping
                ),
                None
            );
        }
        assert!(creation.finished());
        assert_eq!(state.focused_surface_id(&read), Some(anchor));
    }
}

#[test]
fn exact_result_after_delta_finishes_only_its_receipt_without_stealing_selection() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let identity = Arc::downgrade(&view);
    let a = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            identity.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    a.bind(0);
    let b = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &tab(anchor),
            sender.epoch(),
            identity.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    b.bind(1);
    let mapping = [(99, anchor)].into_iter().collect();
    assert_eq!(
        state.attach_pending.applied(
            core,
            &state.navigation,
            &sender.epoch(),
            Some(&identity),
            &mapping,
            &[99]
        ),
        None
    );
    assert!(!a.finished());
    state
        .attach_pending
        .result(&sender.epoch(), 0, Some(99), true);
    assert_eq!(
        state.attach_pending.applied_before_result(
            &sender.epoch(),
            0,
            &state.navigation,
            Some(&identity),
            &mapping
        ),
        None
    );
    assert!(a.finished());
    assert!(!b.finished());
    assert_eq!(state.focused_surface_id(core), None);
}

#[test]
fn noncreation_requests_wait_for_result_and_delta_without_prelayout_or_focus_change() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    for (index, op) in [
        StructuralOp::CloseSurface { surface_id: anchor },
        StructuralOp::CloseTab {
            anchor_surface_id: anchor,
        },
        StructuralOp::ClosePane {
            anchor_surface_id: anchor,
        },
        StructuralOp::MoveTab {
            anchor_surface_id: anchor,
            tab_surface_id: Some(anchor),
            from_index: 0,
            to_index: 1,
        },
        StructuralOp::RestoreClosedItem {
            anchor_surface_id: anchor,
        },
        StructuralOp::ConvertSurface {
            surface_id: anchor,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            cwd: None,
            inherit_cwd: None,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let receipt = state
            .attach_pending
            .begin(
                core,
                &state.navigation,
                &op,
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap();
        receipt.bind(index as u64);
        assert!(state.pending_regions(core, rect(), 1.0).is_empty());
        assert_eq!(state.focused_surface_id(core), Some(anchor));
        state
            .attach_pending
            .result(&sender.epoch(), index as u64, None, true);
        assert!(!receipt.finished());
        state.attach_pending.applied(
            core,
            &state.navigation,
            &sender.epoch(),
            None,
            &Default::default(),
            &[],
        );
        assert!(receipt.finished());
        state.attach_pending.retain(core);
    }
}

mod correlation;

mod deferred_settle {
    use super::*;

    const POPUP: &str = "com.example.viewer/confirm";

    fn deferred_draft(
        state: &mut crate::state::RequestContext,
        core: &CoreState,
    ) -> (
        Arc<PendingRequest>,
        PendingId,
        Arc<tasty_remote::connection::ConnectionSender>,
        Arc<()>,
    ) {
        let anchor = state.focused_surface_id(core).unwrap();
        let (sender, _queue) = tasty_remote::connection::channel();
        let view = Arc::new(());
        let receipt = state
            .attach_pending
            .begin(
                core,
                &state.navigation,
                &tab(anchor),
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap();
        receipt.bind(0);
        let id = state.attach_pending.entries[0].id;
        state
            .attach_pending
            .deferred
            .push(id, deferred::test_popup_command(POPUP));
        (receipt, id, sender, view)
    }

    fn ready_keys(state: &mut crate::state::RequestContext) -> Vec<(u32, String)> {
        state
            .attach_pending
            .deferred
            .take_ready()
            .into_iter()
            .map(|(local, command)| (local, command.key().to_string()))
            .collect()
    }

    /// 결과보다 먼저 적용된 생성도 그 local surface로 실행 목록에 옮긴다.
    #[test]
    fn a_creation_applied_before_its_result_readies_the_commands_on_its_surface() {
        let (mut state, engine) = crate::state::tests::test_mirror_state();
        let core = &engine.core_state;
        let anchor = state.focused_surface_id(core).unwrap();
        let (_receipt, id, sender, view) = deferred_draft(&mut state, core);
        state
            .attach_pending
            .result(&sender.epoch(), 0, Some(99), true);
        state.attach_pending.applied_before_result(
            &sender.epoch(),
            0,
            &state.navigation,
            Some(&Arc::downgrade(&view)),
            &[(99, anchor)].into_iter().collect(),
        );
        assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
        assert_eq!(ready_keys(&mut state), vec![(anchor, POPUP.to_string())]);
    }

    /// 실패한 생성 요청의 초안이 정리되면 걸어 둔 명령도 실행하지 않고 버린다.
    #[test]
    fn a_failed_creation_drops_its_commands_when_the_draft_is_retired() {
        let (mut state, engine) = crate::state::tests::test_mirror_state();
        let core = &engine.core_state;
        let (_receipt, id, sender, _view) = deferred_draft(&mut state, core);
        state.attach_pending.result(&sender.epoch(), 0, None, false);
        state.attach_pending.retain(core);
        assert!(state.attach_pending.entries[0].failed);
        assert!(state.command_surface_target(core).is_none());
        assert!(state.attach_pending.dismiss_failure(id));
        assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
        assert!(ready_keys(&mut state).is_empty());
    }

    /// 연결 세대가 끝난 초안의 명령도 버린다.
    #[test]
    fn an_ended_epoch_drops_the_commands_when_the_draft_is_retired() {
        let (mut state, engine) = crate::state::tests::test_mirror_state();
        let core = &engine.core_state;
        let (_receipt, id, sender, _view) = deferred_draft(&mut state, core);
        sender.retire();
        state.attach_pending.retain(core);
        assert!(state.attach_pending.entries.is_empty());
        assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
        assert!(ready_keys(&mut state).is_empty());
    }
}

#[test]
fn a_retired_conversion_cannot_block_the_reconnected_surface() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let sid = state.focused_surface_id(core).unwrap();
    let (old, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    let op = StructuralOp::ConvertSurface {
        surface_id: sid,
        surface_kind: "markdown".into(),
        params: serde_json::json!({}),
        cwd: None,
        inherit_cwd: None,
    };
    let receipt = state
        .attach_pending
        .begin(
            core,
            &state.navigation,
            &op,
            old.epoch(),
            Arc::downgrade(&view),
            std::time::Instant::now(),
        )
        .unwrap();
    receipt.bind(17);
    assert!(state.loading_surface(core, sid));
    old.retire();
    assert!(!state.loading_surface(core, sid));
    state.attach_pending.result(&old.epoch(), 17, None, true);
    assert!(!state.loading_surface(core, sid));
}

#[test]
fn local_results_are_correlated_without_binding_remote_ids_or_undoing_newer_selection() {
    let (mut state, engine) = crate::state::tests::two_pane_fixture();
    let core = &engine.core_state;
    let view = Arc::new(());
    let begin = |state: &mut crate::state::RequestContext| {
        state
            .attach_pending
            .begin_local(
                core,
                &state.navigation,
                &tab(201),
                Arc::downgrade(&view),
                std::time::Instant::now(),
                false,
            )
            .unwrap()
    };
    let first = begin(&mut state);
    let second = begin(&mut state);
    assert!(!state.attach_pending.settle_local(first, Some(201), false));
    assert_eq!(
        state
            .attach_pending
            .selected(core, &state.navigation)
            .unwrap()
            .id,
        second
    );
    assert!(state.attach_pending.settle_local(second, None, true));
    assert!(!state.attach_pending.settle_local(second, Some(101), false));
    state.attach_pending.retain(core);
    assert_eq!(state.attach_pending.entries.len(), 1);
    assert!(state.attach_pending.entries[0].failed);
    assert!(state.attach_pending.dismiss_failure(second));
    assert_eq!(state.focused_surface_id(core), Some(201));
}

#[test]
fn local_split_before_keeps_its_bounds_after_failure() {
    let (mut state, engine) = crate::state::tests::two_pane_fixture();
    let core = &engine.core_state;
    let view = Arc::new(());
    let op = StructuralOp::SplitSurface {
        placement: tasty_ipc::stream::SplitPlacement::Before,
        surface_id: 201,
        direction: SplitAxis::Vertical,
        surface_kind: "terminal".into(),
        params: serde_json::json!({}),
        inherit_cwd: None,
    };
    let id = state
        .attach_pending
        .begin_local(
            core,
            &state.navigation,
            &op,
            Arc::downgrade(&view),
            std::time::Instant::now(),
            true,
        )
        .unwrap();
    let draft = state.pending_regions(core, rect(), 1.)[0].1;
    let real = state.surface_rect_by_id(core, 201, rect(), 1.).unwrap();
    assert!(draft.x < real.x);
    state.attach_pending.settle_local(id, None, true);
    assert_eq!(state.pending_regions(core, rect(), 1.)[0].1.x, draft.x);
}

#[test]
fn converting_a_slot_keeps_a_dismissible_error_without_creating_a_tab() {
    let (mut state, engine) = crate::state::tests::two_pane_fixture();
    let core = &engine.core_state;
    let view = Arc::new(());
    let anchor = state.focused_surface_id(core).unwrap();
    let op = StructuralOp::ConvertSurface {
        surface_id: anchor,
        surface_kind: "markdown".into(),
        params: serde_json::json!({}),
        cwd: None,
        inherit_cwd: None,
    };
    let nav = state.navigation.generation();
    let id = state
        .attach_pending
        .begin_local(
            core,
            &state.navigation,
            &op,
            Arc::downgrade(&view),
            std::time::Instant::now(),
            false,
        )
        .unwrap();
    assert!(state.loading_surface(core, anchor));
    state.attach_pending.settle_local(id, None, true);
    state.attach_pending.retain(core);
    assert!(state.pending_regions(core, rect(), 1.).is_empty());
    let (loading, _) = state
        .loading_regions(core, rect(), 1., egui::Rect::EVERYTHING)
        .next()
        .unwrap();
    assert_eq!(loading.conversion_error, Some(id));
    assert!(loading.replace);
    assert_eq!(loading.target, anchor);
    assert!(state.attach_pending.dismiss_failure(id));
    assert!(!state.loading_surface(core, anchor));
    assert!(state.navigation.matches_generation(&nav));
}

#[test]
fn a_late_conversion_rejection_cannot_hide_the_newer_result() {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let core = &engine.core_state;
    let anchor = state.focused_surface_id(core).unwrap();
    let (sender, _queue) = tasty_remote::connection::channel();
    let view = Arc::new(());
    for id in [1, 2] {
        let op = StructuralOp::ConvertSurface {
            surface_id: anchor,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            cwd: None,
            inherit_cwd: None,
        };
        state
            .attach_pending
            .begin(
                core,
                &state.navigation,
                &op,
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap()
            .bind(id);
    }
    state.attach_pending.result(&sender.epoch(), 1, None, false);
    assert!(!state.attach_pending.entries[0].failed);
    state.attach_pending.result(&sender.epoch(), 2, None, false);
    state.attach_pending.retain(core);
    assert_eq!(state.attach_pending.entries.len(), 1);
    assert!(state.attach_pending.entries[0].failed);
    sender.retire();
    state.attach_pending.retain(core);
    assert!(state.attach_pending.entries.is_empty());
}

#[test]
fn pending_remote_close_is_scoped_to_the_origin_and_does_not_rewind_focus() {
    let (mut state, session) = crate::state::tests::two_pane_fixture();
    let read = session.read();
    let (sender, _queue) = tasty_remote::connection::channel();
    let identity = Arc::new(());
    let view = Arc::downgrade(&identity);
    let receipt = state
        .attach_pending
        .begin(
            &read,
            &state.navigation,
            &StructuralOp::ClosePane {
                anchor_surface_id: 201,
            },
            sender.epoch(),
            view.clone(),
            std::time::Instant::now(),
        )
        .unwrap();
    receipt.bind(19);
    let mut closing = std::collections::BTreeSet::new();
    state
        .attach_pending
        .extend_remote_closures(&read, &Weak::new(), &mut closing);
    assert!(closing.is_empty());
    state
        .attach_pending
        .extend_remote_closures(&read, &view, &mut closing);
    assert_eq!(closing, [201].into());
    assert!(state.project_closing(&read, closing));
    let selected = state.focused_surface_id(&read).unwrap();
    assert_ne!(selected, 201);
    assert!(read.has_surface(201));
    state
        .attach_pending
        .result(&sender.epoch(), 19, None, false);
    let mut next = std::collections::BTreeSet::new();
    state
        .attach_pending
        .extend_remote_closures(&read, &view, &mut next);
    assert!(next.is_empty());
    state.project_closing(&read, next);
    assert_eq!(state.focused_surface_id(&read), Some(selected));
}
