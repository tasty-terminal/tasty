use super::*;
use crate::core::host_event::PendingHostEvent;
use crate::model::BinaryTree;
use crate::state::layout_preview::{DividerCommit, LayoutTarget};

/// pane 배치는 first와 second 안의 분할로, 첫 pane의 첫 tab은 surface 분할로 이루어진다.
fn nested_layout() -> serde_json::Value {
    let leaf = serde_json::json!({"Leaf":{"Generic":{"kind":"empty","data":{}}}});
    let tab = serde_json::json!({"name":"split","explicit_name":null,"surface":{"Split":{"direction":"Vertical","ratio":0.5,"first":leaf,"second":leaf}}});
    let pane = serde_json::json!({"Leaf":{"tabs":[tab],"active_tab":0}});
    let inner = serde_json::json!({"Split":{"direction":"Horizontal","ratio":0.5,"first":pane,"second":pane}});
    serde_json::json!({"version":2,"active_workspace":0,"workspaces":[{"name":"ratios","subtitle":"","description":"","focused_pane_index":0,"pane_layout":{"Split":{"direction":"Vertical","ratio":0.5,"first":pane,"second":inner}}}]})
}

type RatioEvent = (u32, bool, Vec<bool>, f32);

fn take_ratio_events(session: &mut EngineSession) -> Vec<RatioEvent> {
    std::mem::take(&mut session.runtime.pending_host_events)
        .into_iter()
        .filter_map(|event| match event {
            PendingHostEvent::SplitRatioChanged {
                owner_id,
                in_tab,
                path,
                ratio,
            } => Some((owner_id, in_tab, path, ratio)),
            _ => None,
        })
        .collect()
}

fn commit(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    target: LayoutTarget,
    path: Vec<bool>,
    leaves: Vec<u32>,
    ratio: f32,
) {
    let revision = session.core_state.committed_structure_revision().unwrap();
    journal
        .admit_divider(
            session,
            DividerCommit {
                sequence: 1,
                target,
                path,
                leaves,
                revision,
                ratio,
            },
            &crate::intent::IntentOrigin::System,
        )
        .unwrap();
    metadata::finish_intents(journal, session);
    let response = journal.commands.completed_dividers.pop().unwrap().3;
    assert!(response.error.is_none(), "{:?}", response.error);
}

#[test]
fn a_committed_ratio_change_queues_one_event_with_its_owner_and_path() {
    let (mut session, mut journal) = boot_with_layout(Some(nested_layout()));
    let workspace = &session.core_state.local_workspaces()[0];
    let workspace_id = workspace.id;
    let (_, _, first, inner) = workspace.pane_layout().split_parts().unwrap();
    let inner_panes = inner.all_pane_ids();
    let tab = &first.find_pane(first.all_pane_ids()[0]).unwrap().tabs[0];
    let tab_id = tab.id;
    let surfaces = tab.all_surface_ids();
    take_ratio_events(&mut session);

    commit(
        &mut journal,
        &mut session,
        LayoutTarget::Workspace(workspace_id),
        vec![true],
        inner_panes,
        0.3,
    );
    assert_eq!(
        take_ratio_events(&mut session),
        [(workspace_id, false, vec![true], 0.3)]
    );

    commit(
        &mut journal,
        &mut session,
        LayoutTarget::Tab(tab_id),
        Vec::new(),
        surfaces.clone(),
        0.65,
    );
    assert_eq!(
        take_ratio_events(&mut session),
        [(tab_id, true, Vec::new(), 0.65)]
    );

    // 같은 값을 다시 커밋하면 바뀐 것이 없으므로 쌓지 않는다.
    commit(
        &mut journal,
        &mut session,
        LayoutTarget::Tab(tab_id),
        Vec::new(),
        surfaces,
        0.65,
    );
    assert_eq!(take_ratio_events(&mut session), []);
}
