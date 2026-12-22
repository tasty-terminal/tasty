//! 풀의 목록과 상태 보기(`agent.pool_list`).

use std::path::Path;

use super::*;

impl PoolManager {
    /// 정의된 풀과 배정이 남은 풀의 목록. 읽기 스크립트를 실행한다. `only` 를 주면 그 풀만이다.
    pub fn list(&self, only: Option<&str>) -> Result<Vec<PoolView>, PoolDefError> {
        let dir = self.dir()?;
        let mut names = PoolDef::names_in(&dir)?;
        {
            let state = self.state();
            for (name, pool) in &state.pools {
                let used = !pool.assigned.is_empty() || !pool.faults.is_empty();
                if used && !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        names.sort();
        Ok(names
            .iter()
            .filter(|name| only.is_none_or(|only| only == name.as_str()))
            .map(|name| self.view(&dir, name))
            .collect())
    }

    fn view(&self, dir: &Path, name: &str) -> PoolView {
        let stop = ScriptStop::new();
        let (def, listed) = match PoolDef::load(dir, name) {
            Ok(def) => {
                let listed = self.elements(&def, &stop).map_err(|e| e.to_string());
                (Some(def), listed)
            }
            Err(e) => (None, Err(e.to_string())),
        };
        let (mut elements, error) = match listed {
            Ok(elements) => (elements, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let state = self.state();
        let at = state.pools.get(name);
        // 목록에 없지만 배정이나 문제 표시가 남은 요소도 보인다.
        if let Some(at) = at {
            let held = at.assigned.iter().map(|(id, a)| a.element(id));
            let faulty = at.faults.keys().map(|id| PoolElement {
                id: id.clone(),
                value: Value::Null,
                same_machine: false,
            });
            for element in held.chain(faulty).collect::<Vec<_>>() {
                if !elements.iter().any(|e| e.id == element.id) {
                    elements.push(element);
                }
            }
        }
        let elements = elements
            .into_iter()
            .map(|element| {
                let assigned = at.and_then(|p| p.assigned.get(&element.id));
                let fault = at.and_then(|p| p.faults.get(&element.id)).cloned();
                let state = match (assigned.map(|a| a.phase), &fault) {
                    (Some(Phase::Preparing), _) => ElementState::Preparing,
                    (Some(Phase::Held | Phase::Moving), _) => ElementState::Assigned,
                    (Some(Phase::Settling), _) => ElementState::Releasing,
                    (None, Some(_)) => ElementState::Fault,
                    (None, None) => ElementState::Free,
                };
                // 주인과 시각은 주인에게 이어진 배정에만 싣는다. 새 주인과 시각은 파일에 쓰는 데 성공한 뒤에
                // 메모리에 드러난다(확정, 주인 바꾸기). 파일을 바꾼 직후 메모리를 바꾸기 전에는 잠깐 앞 주인이
                // 보인다. 받는 중인 배정은 아직 확정되지 않았고, 접수 중의 임시 주인은 파일에 적히지 않는다. 임시 주인이 터미널에게서 가져온
                // 요소는 그 터미널의 것으로 보이고, 그 터미널의 surface 가 닫혔으면 주인을 싣지 않는다. 그 밖의
                // 상태(받는 중, 정리 중, 정리를 마친 뒤)는 메모리의 것을 그대로 보이므로 파일보다 앞설 수 있다.
                let filed = assigned.filter(|a| a.phase.is_held()).and_then(|a| {
                    match (&a.owner, &a.origin) {
                        (Owner::Admission { .. }, Some(origin)) if !origin.closed => Some((
                            Owner::Terminal(origin.terminal.clone()).view(),
                            origin.since_ms,
                        )),
                        (Owner::Admission { .. }, _) => None,
                        (owner, _) => Some((owner.view(), a.since_ms)),
                    }
                });
                let state = match (state, &filed) {
                    (ElementState::Assigned, None) => ElementState::Preparing,
                    (state, _) => state,
                };
                ElementView {
                    id: element.id,
                    value: element.value,
                    same_machine: element.same_machine,
                    state,
                    owner: filed.as_ref().map(|(owner, _)| owner.clone()),
                    since_ms: filed.map(|(_, since)| since),
                    fault,
                }
            })
            .collect();
        PoolView {
            name: name.to_string(),
            scripts: def
                .as_ref()
                .map(|d| d.scripts().map(|(key, _)| key).collect())
                .unwrap_or_default(),
            baseline: def.as_ref().and_then(|d| d.baseline),
            elements,
            waiting: at.map(|p| p.waiters.len()).unwrap_or(0),
            error,
        }
    }
}
