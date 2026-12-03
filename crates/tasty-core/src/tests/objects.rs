//! 투영과 mirror workspace 교체·제거가 잎의 실행 객체 칸을 잎과 함께 옮기는지 본다.

use tasty_model::{EmptySurface, Pane, PaneNode, SplitDirection, Surface, Workspace};

use super::common::{batch, scenario, split};
use crate::{CoreState, DomainEvent, JournalModel, Placement, evolve, projection};

fn object(id: u32) -> Box<dyn Surface> {
    Box::new(EmptySurface::new(id))
}

/// 그 id의 잎 칸에 새 객체를 넣고 바꿔 끼운 옛 객체를 돌려준다. 잎이 없으면 시험 실패다.
fn put(core: &mut CoreState, id: u32) -> Option<Box<dyn Surface>> {
    match core.put_leaf_object(id, object(id)) {
        Ok(old) => old,
        Err(_) => panic!("surface {id} has no leaf"),
    }
}

fn address_of(object: &dyn Surface) -> *const () {
    object as *const dyn Surface as *const ()
}

struct Live {
    core: CoreState,
    model: JournalModel,
    batch: u64,
}

impl Live {
    fn new() -> Self {
        Self {
            core: CoreState::new_base(),
            model: JournalModel::default(),
            batch: 0,
        }
    }

    fn apply(&mut self, events: &[DomainEvent]) -> Vec<projection::Retired> {
        self.batch += 1;
        let after = self.model.applied.revision.unwrap_or(0);
        let batch = batch(self.batch, after, events);
        let mut retired = Vec::new();
        if let Err(error) = projection::apply(&mut self.core, &self.model, &batch, &mut retired) {
            panic!("projection: {error}");
        }
        evolve(&mut self.model, &batch).expect("evolve");
        retired
    }

    fn address(&self, id: u32) -> *const () {
        address_of(self.core.leaf_object(id).expect("object in a leaf"))
    }
}

/// 시나리오 앞 두 batch와 workspace 2(pane 3: surface 4)를 만든 batch: workspace 1(pane 1: surface 3·1
/// 분할, pane 2: surface 2). 시나리오 셋째 batch의 메타데이터는 실시간 정본형이 비교하지 않으므로 뺀다.
/// 시작 모델은 bootstrap으로 투영하고, 그 뒤 batch만 실시간 투영으로 적용한다.
fn live_with_objects() -> (Live, Vec<(u32, *const ())>) {
    let mut live = Live::new();
    let mut batches: Vec<_> = scenario().into_iter().take(3).collect();
    batches[2].retain(|event| !matches!(event, DomainEvent::MetadataSet { .. }));
    for events in batches {
        live.batch += 1;
        let after = live.model.applied.revision.unwrap_or(0);
        evolve(&mut live.model, &batch(live.batch, after, &events)).expect("evolve");
    }
    if let Err(error) = projection::bootstrap::initialize(&mut live.core, &live.model) {
        panic!("bootstrap: {error}");
    }
    for id in [1, 2, 3, 4] {
        assert!(put(&mut live.core, id).is_none());
    }
    let addresses = [1, 2, 3, 4].map(|id| (id, live.address(id))).to_vec();
    (live, addresses)
}

#[test]
fn projection_carries_objects_with_moved_leaves() {
    let (mut live, addresses) = live_with_objects();
    let same = |live: &Live| {
        for (id, address) in &addresses {
            assert_eq!(live.address(*id), *address, "surface {id} keeps its object");
        }
        assert_eq!(live.core.leaf_objects().len(), addresses.len());
    };
    live.apply(&[DomainEvent::SurfaceMoved {
        id: 3,
        target: 2,
        split: split(SplitDirection::Vertical, 0.5, Placement::After),
    }]);
    assert_eq!(live.core.find_tab_for_surface(3), Some(2), "moved to tab 2");
    same(&live);
    live.apply(&[DomainEvent::TabMoved {
        id: 3,
        pane: 1,
        index: 1,
    }]);
    same(&live);
    live.apply(&[DomainEvent::PaneMoved {
        id: 2,
        target: 3,
        split: split(SplitDirection::Horizontal, 0.75, Placement::Before),
    }]);
    same(&live);
}

#[test]
fn surface_conversion_keeps_the_object_slot() {
    let (mut live, addresses) = live_with_objects();
    let retired = live.apply(&[DomainEvent::SurfaceConverted {
        id: 2,
        kind: "terminal".to_owned(),
        data: None,
    }]);
    assert_eq!(
        live.core.find_surface_by_id(2).map(|s| s.kind()),
        Some("terminal")
    );
    assert_eq!(
        live.address(2),
        addresses[1].1,
        "the old object stays for the caller to read"
    );
    assert!(matches!(
        retired.as_slice(),
        [projection::Retired::Surface(leaf)] if !leaf.has_object()
    ));
}

#[test]
fn closing_retires_leaves_whose_slots_the_caller_emptied() {
    let (mut live, _) = live_with_objects();
    assert!(
        live.core.take_leaf_object(3).is_some(),
        "capture takes the object first"
    );
    let retired = live.apply(&[DomainEvent::SurfaceClosed { id: 3 }]);
    assert!(matches!(
        retired.as_slice(),
        [projection::Retired::Surface(leaf)] if leaf.id == 3 && !leaf.has_object()
    ));
    assert!(!live.core.has_surface_leaf(3));
    assert_eq!(live.core.leaf_objects().len(), 3);
}

fn mirror(id: u32, layout: PaneNode) -> Workspace {
    let mut workspace = Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
    workspace.mirror = true;
    workspace
}

fn pane(id: u32, tab: u32, surface: u32) -> Pane {
    Pane::new_with_terminal_marker(id, tab, surface)
}

#[test]
fn replace_mirror_workspace_carries_objects_by_id() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(
        5,
        PaneNode::split(
            SplitDirection::Vertical,
            0.5,
            PaneNode::Leaf(pane(50, 500, 51)),
            PaneNode::Leaf(pane(52, 520, 53)),
        ),
    ));
    for id in [51, 53] {
        assert!(put(&mut core, id).is_none());
    }
    let kept = address_of(core.leaf_object(51).expect("object"));
    // 새 값은 51을 다른 pane·탭에 두고, 53을 뺀다.
    let rest = core
        .replace_mirror_workspace(mirror(5, PaneNode::Leaf(pane(60, 600, 51))))
        .ok()
        .expect("mirror exists");
    assert_eq!(address_of(core.leaf_object(51).expect("carried")), kept);
    assert_eq!(
        rest.iter().map(|o| o.surface_id()).collect::<Vec<_>>(),
        vec![Some(53)],
        "an object without a leaf comes back to the caller"
    );
    assert!(core.leaf_object(53).is_none());
    assert!(
        core.replace_mirror_workspace(mirror(9, PaneNode::Leaf(pane(90, 900, 91))))
            .is_err()
    );
}

#[test]
fn workspace_removal_hands_objects_to_remaining_same_id_leaves() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(pane(70, 700, 9))));
    core.push_mirror_workspace(mirror(8, PaneNode::Leaf(pane(80, 800, 9))));
    core.push_mirror_workspace(mirror(6, PaneNode::Leaf(pane(60, 600, 10))));
    assert!(put(&mut core, 9).is_none());
    assert!(put(&mut core, 10).is_none());
    let nine = address_of(core.leaf_object(9).expect("object"));

    // 객체가 든 첫 잎의 workspace를 지워도 남은 같은 id 잎이 객체를 든다.
    let removed = core.remove_mirror_workspace(7).expect("mirror");
    assert_eq!(address_of(core.leaf_object(9).expect("handed over")), nine);
    let mut left = 0;
    removed.pane_layout().find_pane(70).expect("pane").tabs[0]
        .for_each_leaf(&mut |leaf| left += usize::from(leaf.has_object()));
    assert_eq!(left, 0, "the removed value keeps no handed-over object");

    // 같은 id 잎이 없으면 객체는 돌려준 값에 남는다.
    let removed = core.remove_mirror_workspace(6).expect("mirror");
    assert!(core.leaf_object(10).is_none());
    let mut kept = 0;
    removed.pane_layout().find_pane(60).expect("pane").tabs[0]
        .for_each_leaf(&mut |leaf| kept += usize::from(leaf.has_object()));
    assert_eq!(kept, 1);

    // 교체도 같은 id 잎이 남은 트리 다른 workspace에 있으면 그 잎으로 넘긴다.
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(pane(70, 700, 9))));
    let rest = core
        .replace_mirror_workspace(mirror(8, PaneNode::Leaf(pane(81, 810, 11))))
        .ok()
        .expect("mirror exists");
    assert!(rest.is_empty());
    assert_eq!(address_of(core.leaf_object(9).expect("handed over")), nine);
}
