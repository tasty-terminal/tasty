//! 같은 머신에서 돌아야 하는 자리의 묶음. 머신은 묶음마다 하나를 고른다.

use std::collections::BTreeSet;

use crate::binding::{InputBinding, SourceRead, escape};
use crate::element::handover;
use crate::error::DefinitionError;
use crate::graph::JobGraph;
use crate::plan::{Job, Slot, Work};

/// 한 머신에서 도는 자리들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    /// 정의에 적힌 순서다.
    pub slots: Vec<String>,
    /// 묶음 밖의 자리 가운데 안의 자리와 간선으로 닿는 것. 안의 자리를 판정하는 데 끝난 모양이 필요하거나, 안의
    /// 자리가 전이나 fallback 으로 가리킨다.
    pub outside: BTreeSet<String>,
}

/// job 하나의 자리를 묶음으로 나눈다. 같은 머신 연결을 끝까지 따라가 모으고, 연결이 없는 자리는 혼자 한
/// 묶음이다. 묶음의 순서는 첫 자리의 순서다.
///
/// `entrusted` 는 다른 머신에 맡길 수 있는 자리인지, `tied` 는 자리가 그 입력 필드로 넘겨받는 풀 요소 때문에 앞
/// 자리와 같은 머신이어야 하는지 답한다. 맡길 수 없는 자리와 하위 호출은 묶음에 들지 않는다. 오류의 위치는 job
/// 안의 위치다.
pub fn bundles(
    job: &Job,
    entrusted: &dyn Fn(&Slot) -> bool,
    tied: &dyn Fn(&Slot, &str) -> bool,
) -> Result<Vec<Bundle>, DefinitionError> {
    let member: Vec<bool> = job
        .slots
        .iter()
        .map(|slot| matches!(slot.work, Work::Task(_)) && entrusted(slot))
        .collect();
    // 자리마다 묶음의 번호. 잇는 두 묶음을 앞의 번호로 합친다.
    let mut group: Vec<usize> = (0..job.slots.len()).collect();
    for (at, slot) in job.slots.iter().enumerate() {
        for (from, loc) in ties(slot, tied) {
            let Some(other) = job.slots.iter().position(|s| s.id == from) else {
                continue;
            };
            if !(member[at] && member[other]) {
                let stays = if member[at] { from } else { &slot.id };
                return Err(DefinitionError::new(
                    format!(
                        "task {} must run on the machine of task {from}, but task {stays} is not \
                         placed on a machine",
                        slot.id
                    ),
                    format!("/graph/tasks/{at}{loc}"),
                ));
            }
            let (a, b) = (group[at], group[other]);
            for g in &mut group {
                if *g == a || *g == b {
                    *g = a.min(b);
                }
            }
        }
    }
    let graph = JobGraph::new(job.slots.iter());
    let first = (0..job.slots.len()).filter(|&i| member[i] && group[i] == i);
    Ok(first
        .map(|i| {
            let slots: Vec<String> = (i..job.slots.len())
                .filter(|&j| member[j] && group[j] == i)
                .map(|j| job.slots[j].id.clone())
                .collect();
            let outside = slots
                .iter()
                .flat_map(|id| graph.touching(id))
                .filter(|id| !slots.contains(id))
                .collect();
            Bundle { slots, outside }
        })
        .collect())
}

/// 자리를 앞 자리와 같은 머신에 묶는 연결(앞 자리, 자리 안의 위치).
fn ties<'s>(slot: &'s Slot, tied: &dyn Fn(&Slot, &str) -> bool) -> Vec<(&'s str, String)> {
    let mut out = Vec::new();
    if let Some(from) = &slot.same_machine_as {
        out.push((from.as_str(), "/same_machine_as".to_string()));
    }
    for (field, binding) in &slot.bindings {
        let at = format!("/bindings/{}", escape(field));
        for source in binding.sources() {
            if source.read == SourceRead::Session {
                out.push((source.from_task.as_str(), at.clone()));
            }
        }
        if handover(binding).is_some()
            && tied(slot, field)
            && let InputBinding::FromTask { source, .. } = binding
        {
            out.push((source.from_task.as_str(), at));
        }
    }
    out
}
