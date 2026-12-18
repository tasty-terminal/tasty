//! 저장 모양 → 화면 트리 변환의 두 길(증분 `projection::apply`, 마지막 모델의 bootstrap)이 같은 정규
//! 표현을 내는지 본다. 명령 열은 아래 결정 함수가 seed로 만든 `DomainBatch`다.

use std::collections::BTreeMap;

use tasty_model::SplitDirection;

use crate::canonical::{Canonical, SkipData, live};
use crate::{
    CoreState, DomainBatch, DomainEvent as E, JournalModel, Placement, RecordedEvent, projection,
};

use super::common::{split, surface};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*: 결정적이고 seed마다 다른 열을 낸다.
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())])
    }
}

/// seed에서 모델에 맞는 구조 이벤트 하나를 제안한다. 맞지 않는 제안은 부르는 쪽이 evolve로 거른다.
fn propose(model: &JournalModel, rng: &mut Rng, next_id: &mut u32) -> E {
    let mut fresh = || {
        *next_id += 1;
        *next_id
    };
    let panes: Vec<u32> = model.panes.keys().copied().collect();
    let tabs: Vec<u32> = model.tabs.keys().copied().collect();
    let surfaces: Vec<u32> = model.surfaces.keys().copied().collect();
    let workspaces: Vec<u32> = model.workspace_order.clone();
    let direction = if rng.below(2) == 0 {
        SplitDirection::Horizontal
    } else {
        SplitDirection::Vertical
    };
    let placement = if rng.below(2) == 0 {
        Placement::After
    } else {
        Placement::Before
    };
    let spec = split(direction, 0.25 + rng.below(3) as f32 * 0.25, placement);
    match rng.below(12) {
        0 | 1 => {
            let id = fresh();
            E::WorkspaceCreated {
                id,
                name: format!("w{id}"),
                category: 0,
                index: rng.below(workspaces.len() + 1),
                pane: fresh(),
            }
        }
        2 | 3 => {
            let id = fresh();
            E::TabCreated {
                id,
                pane: rng.pick(&panes).unwrap_or(0),
                index: 0,
                name: format!("t{id}"),
                surface: surface(fresh(), "empty"),
            }
        }
        4 | 5 => E::SurfaceSplit {
            target: rng.pick(&surfaces).unwrap_or(0),
            surface: surface(fresh(), "empty"),
            split: spec,
        },
        6 => E::PaneSplit {
            target: rng.pick(&panes).unwrap_or(0),
            pane: fresh(),
            split: spec,
        },
        7 => E::TabClosed {
            id: rng.pick(&tabs).unwrap_or(0),
        },
        8 => E::SurfaceClosed {
            id: rng.pick(&surfaces).unwrap_or(0),
        },
        9 => E::PaneClosed {
            id: rng.pick(&panes).unwrap_or(0),
        },
        10 => E::TabMoved {
            id: rng.pick(&tabs).unwrap_or(0),
            pane: rng.pick(&panes).unwrap_or(0),
            index: 0,
        },
        _ => E::WorkspaceClosed {
            id: rng.pick(&workspaces).unwrap_or(0),
        },
    }
}

/// seed의 명령 열. 각 batch는 evolve가 받는 이벤트 1~3개다.
pub(crate) fn random_batches(seed: u64, count: usize) -> Vec<DomainBatch> {
    let mut rng = Rng(seed | 1);
    let mut model = JournalModel::default();
    let mut next_id = 0;
    let mut batches = vec![{
        let first = DomainBatch {
            batch_id: 1,
            events: vec![RecordedEvent {
                revision: 1,
                event: E::CategoryCreated {
                    id: 0,
                    name: "normal".into(),
                    index: 0,
                },
            }],
        };
        crate::evolve(&mut model, &first).expect("first category");
        first
    }];
    let mut revision = 1;
    let mut attempts = 0;
    while batches.len() < count && attempts < count * 40 {
        attempts += 1;
        let mut candidate = model.clone();
        let mut events = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let event = propose(&candidate, &mut rng, &mut next_id);
            let recorded = RecordedEvent {
                revision: revision + events.len() as u64 + 1,
                event,
            };
            let mut trial = candidate.clone();
            let one = DomainBatch {
                batch_id: batches.len() as u64 + 1,
                events: vec![recorded.clone()],
            };
            if crate::evolve(&mut trial, &one).is_ok() {
                candidate = trial;
                events.push(recorded);
            }
        }
        if events.is_empty() {
            continue;
        }
        let batch = DomainBatch {
            batch_id: batches.len() as u64 + 1,
            events,
        };
        crate::evolve(&mut model, &batch).expect("accepted events evolve together");
        revision += batch.events.len() as u64;
        batches.push(batch);
    }
    batches
}

/// 증분으로 적용한 화면 트리와 마지막 모델.
pub(crate) fn incremental(batches: &[DomainBatch]) -> (CoreState, JournalModel) {
    let mut core = CoreState::new_base();
    let mut model = JournalModel::default();
    projection::bootstrap::initialize(&mut core, &model).expect("empty bootstrap");
    for batch in batches {
        let mut retired = Vec::new();
        projection::apply(&mut core, &model, batch, &mut retired)
            .unwrap_or_else(|error| panic!("batch {}: {error}", batch.batch_id));
        crate::evolve(&mut model, batch).expect("evolve");
    }
    (core, model)
}

pub(crate) const SEEDS: [u64; 4] = [0x9E37_79B9_7F4A_7C15, 7, 0xDEAD_BEEF, 12_345];

/// 기점 `5369c8a456`에서 seed마다 증분 적용 끝의 canonical digest.
const BASE_DIGESTS: [(u64, &str); 4] = [
    (0x9E37_79B9_7F4A_7C15, "849608a4b2c903ec"),
    (7, "be200f16674e9b1a"),
    (0xDEAD_BEEF, "b902fe5d44264069"),
    (12_345, "6fef5a75185beb76"),
];

#[test]
fn incremental_apply_and_bootstrap_give_the_same_canonical() {
    let mut digests = BTreeMap::new();
    for seed in SEEDS {
        let batches = random_batches(seed, 60);
        assert!(batches.len() > 30, "seed {seed}: {} batches", batches.len());
        let (core, model) = incremental(&batches);
        let mut fresh = CoreState::new_base();
        projection::bootstrap::initialize(&mut fresh, &model).expect("final bootstrap");
        let applied = live::core_canonical(&core);
        assert_eq!(applied, live::core_canonical(&fresh), "seed {seed}");
        assert_eq!(
            applied,
            Canonical::of_journal(&model, &SkipData),
            "seed {seed}"
        );
        assert!(
            !model.workspaces.is_empty() && model.tabs.len() > 2,
            "seed {seed}: the sequence must leave structure to compare"
        );
        digests.insert(seed, applied.digest());
    }
    let expected: BTreeMap<u64, String> = BASE_DIGESTS
        .iter()
        .map(|(seed, digest)| (*seed, (*digest).to_string()))
        .collect();
    assert_eq!(digests, expected, "digests pinned at the base commit");
}

/// Given seed마다 만든 구조 배치 열, When 배치 사이마다 모든 저장 노드의 선택 칸을 무작위 값으로 바꾸며 증분 적용하면,
/// Then 바꾼 직후의 정규 표현이 바꾸기 전과 같고, 이어지는 `projection::apply`가 실패하지 않으며, 끝의 digest가
/// 선택을 건드리지 않은 기점 값과 같다. 칸은 공유 참조로 쓰이므로 색인을 비우는 `&mut` 경로를 거치지 않는다.
#[test]
fn selection_writes_do_not_change_the_canonical_or_the_batch_comparison() {
    for (seed, base) in BASE_DIGESTS {
        let batches = random_batches(seed, 60);
        let mut rng = Rng(seed ^ 0x5E1E_C710);
        let mut core = CoreState::new_base();
        let mut model = JournalModel::default();
        projection::bootstrap::initialize(&mut core, &model).expect("empty bootstrap");
        let mut written = 0usize;
        for batch in &batches {
            let before = live::core_canonical(&core);
            let workspaces = core.workspaces();
            let nodes = workspaces.selection_nodes();
            let any = |rng: &mut Rng| (rng.below(3) > 0).then(|| rng.next() as u32);
            workspaces
                .workspace_selection()
                .write_selection(tasty_model::ChildSelection {
                    selected: any(&mut rng),
                    previous_order: vec![rng.next() as u32],
                });
            for ws in nodes.workspaces {
                ws.pane_selection()
                    .write_selection(tasty_model::ChildSelection {
                        selected: any(&mut rng),
                        previous_order: vec![],
                    });
            }
            for pane in nodes.panes {
                pane.tab_selection()
                    .write_selection(tasty_model::ChildSelection {
                        selected: any(&mut rng),
                        previous_order: vec![],
                    });
            }
            for tab in nodes.tabs {
                tab.surface_selection()
                    .write_selection(tasty_model::ChildSelection {
                        selected: any(&mut rng),
                        previous_order: vec![],
                    });
            }
            for node in nodes.splits {
                node.hint()
                    .write_selection(any(&mut rng).map(|v| v % 2 == 0));
                written += 1;
            }
            assert_eq!(
                live::core_canonical(&core),
                before,
                "seed {seed} batch {}",
                batch.batch_id
            );
            let mut retired = Vec::new();
            projection::apply(&mut core, &model, batch, &mut retired)
                .unwrap_or_else(|error| panic!("seed {seed} batch {}: {error}", batch.batch_id));
            crate::evolve(&mut model, batch).expect("evolve");
        }
        assert!(written > 0, "seed {seed}: some split hints were written");
        assert_eq!(live::core_canonical(&core).digest(), base, "seed {seed}");
    }
}
