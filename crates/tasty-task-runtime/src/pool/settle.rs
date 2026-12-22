//! 반납된 요소의 정리: 삭제 스크립트가 있으면 기준 개수를 넘는 만큼 지우고 배정에서 뺀다.

use super::*;

impl PoolManager {
    /// 배정을 정리 중으로 바꾼다. 그 배정이 있어 바꿨으면 `true` 다. 바꾼 것은 [`Self::settle`] 로 끝낸다.
    pub(super) fn mark_settling(state: &mut State, pool: &str, element_id: &str) -> bool {
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
        else {
            return false;
        };
        a.phase = Phase::Settling;
        state.settling += 1;
        true
    }

    /// 반납된 요소를 정리한다. 삭제 스크립트가 있으면 다른 스레드에서 기준 개수를 넘는지 보고 지운다.
    pub(super) fn settle(&self, pool: String, element_id: String) {
        let def = match self.load(&pool) {
            Ok(def) => Some(def),
            Err(e) => {
                tracing::warn!(
                    "pool '{pool}': definition not read when element '{element_id}' came back, \
                     nothing is deleted: {e}"
                );
                None
            }
        };
        let Some(def) = def.filter(|def| def.delete.is_some()) else {
            self.free(&pool, &element_id, None);
            return;
        };
        let manager = self.clone();
        let (p, id) = (pool.clone(), element_id.clone());
        let spawned = std::thread::Builder::new()
            .name("agent-pool-settle".into())
            .spawn(move || manager.shrink(&def, &p, &id));
        if let Err(e) = spawned {
            tracing::warn!(
                "pool '{pool}': settle thread not started, element '{element_id}' kept: {e}"
            );
            self.free(&pool, &element_id, None);
        }
    }

    /// 요소가 기준 개수보다 많으면 넘는 만큼을 지운다. 지울 것은 나중에 만든 것부터 고르고, 그 가운데
    /// 지금 빈 것(방금 반납된 것 포함)만 지운다. 쓰이고 있는 것은 반납될 때 다시 본다.
    fn shrink(&self, def: &PoolDef, pool: &str, element_id: &str) {
        let stop = ScriptStop::new();
        let mut faults: Vec<(String, String)> = Vec::new();
        let mut deleted: Vec<String> = Vec::new();
        'shrink: {
            let waits = Limits {
                deadline: None,
                waits_turn: true,
                scripts: true,
            };
            let Ok(_busy) = self.busy(pool, &stop, waits) else {
                break 'shrink;
            };
            let elements = match self.elements(def, &stop) {
                Ok(elements) => elements,
                Err(e) => {
                    tracing::warn!("pool '{pool}': elements not read after a release: {e}");
                    break 'shrink;
                }
            };
            let baseline = def.baseline.unwrap_or(u32::MAX) as usize;
            let excess = elements.len().saturating_sub(baseline);
            let Some(delete) = def.delete.as_ref().filter(|_| excess > 0) else {
                break 'shrink;
            };
            let doomed: Vec<PoolElement> = {
                let state = self.state();
                let at = state.pools.get(pool);
                let made = |id: &str| at.and_then(|p| p.created.iter().position(|c| c == id));
                let mut ranked: Vec<(Option<usize>, usize, &PoolElement)> = elements
                    .iter()
                    .enumerate()
                    .map(|(listed, e)| (made(&e.id), listed, e))
                    .collect();
                ranked.sort_by_key(|(made, listed, _)| (*made, *listed));
                ranked
                    .into_iter()
                    .rev()
                    .take(excess)
                    .map(|(_, _, e)| e)
                    .filter(|e| {
                        e.id == element_id
                            || at.is_none_or(|p| {
                                !p.assigned.contains_key(&e.id) && !p.faults.contains_key(&e.id)
                            })
                    })
                    .cloned()
                    .collect()
            };
            for element in doomed {
                let doc = script_input(pool, "delete", Some(&element), None);
                match run_script(delete, &doc, &stop) {
                    Ok(_) => deleted.push(element.id),
                    Err(failure) => {
                        let message = failure.to_string();
                        tracing::warn!(
                            "pool '{pool}': delete failed for element '{}', left out of assignment: {message}",
                            element.id
                        );
                        faults.push((element.id, format!("delete: {message}")));
                    }
                }
            }
            let mut state = self.state();
            if let Some(at) = state.pools.get_mut(pool) {
                // 목록에서 사라진 요소의 생성 기록은 더 쓸 일이 없다.
                at.created
                    .retain(|id| !deleted.contains(id) && elements.iter().any(|e| &e.id == id));
                for (id, fault) in faults.drain(..) {
                    at.faults.insert(id, fault);
                }
            }
        }
        self.free(pool, element_id, None);
    }

    pub(super) fn free(&self, pool: &str, element_id: &str, fault: Option<String>) {
        let mut state = self.state();
        state.settling = state.settling.saturating_sub(1);
        if let Some(at) = state.pools.get_mut(pool) {
            at.assigned.remove(element_id);
            if let Some(fault) = fault {
                at.faults.insert(element_id.to_string(), fault);
            }
            at.generation += 1;
        }
        drop(state);
        self.persist();
        self.inner.changed.notify_all();
    }
}
