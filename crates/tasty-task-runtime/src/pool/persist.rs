//! 배정 표를 `pools/.assignments.json` 에 쓰고, 호스트가 다시 뜰 때 되살린다.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_utils::local_path::LocalPathExt as _;

use super::*;

#[derive(Serialize, Deserialize)]
struct SavedAssignment {
    owner: Owner,
    value: Value,
    #[serde(default)]
    same_machine: bool,
    since_ms: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct SavedPool {
    #[serde(default)]
    assigned: BTreeMap<String, SavedAssignment>,
    #[serde(default)]
    created: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    pools: BTreeMap<String, SavedPool>,
}

/// 배정 표 파일을 쓴 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrote {
    Done,
    /// 쓰지 못했다. 파일은 그대로다.
    Failed,
    /// 이름을 바꾸기 직전에 호출자가 물렸다. 파일은 그대로다.
    Stopped,
}

impl PoolManager {
    /// 저장된 배정을 되살린다. task 의 배정은 그대로 두고 러너가 task 의 상태를 보고 정리한다. 터미널의
    /// 배정은 프로세스를 적은 것만, 그 프로세스가 살아 있고(생사를 판정하지 못하면 살아 있는 것으로 본다) 사용
    /// 시간이 남았을 때 남긴다. surface 만 적힌 배정은 그 surface 가 이 프로세스의
    /// 것이 아니므로 남기지 않는다.
    ///
    /// 파일이 없으면 배정이 없는 것이다. 파일이 있는데 읽거나 해석하지 못하면 `Err` 다. 그때는 누가 무엇을
    /// 쥐었는지 모르므로 아무것도 되살리지 않고, 호출자는 읽을 때까지 배정하지 않는다. 터미널의 배정을
    /// 되살렸으면 `Ok(true)` 다.
    pub(super) fn restore(state: &mut State, dir: &Path) -> Result<bool, String> {
        let path = dir.join_local(ASSIGNMENTS_FILE);
        let unreadable = |e: &dyn std::fmt::Display| {
            format!(
                "the pool assignments in {} cannot be read, so no element is assigned until the \
                 file is repaired or removed: {e}",
                path.display()
            )
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(unreadable(&e)),
        };
        let saved: Saved = serde_json::from_str(&text).map_err(|e| unreadable(&e))?;
        let mut terminals = false;
        let mut last_since = 0;
        let now = crate::runner_host::now_ms();
        for (name, pool) in saved.pools {
            let at = state.pools.entry(name.clone()).or_default();
            at.created = pool.created;
            for (id, a) in pool.assigned {
                let keep = match &a.owner {
                    Owner::Task { .. } => true,
                    Owner::Terminal(t) => {
                        t.pid.is_some() && super::terminal::terminal_alive(t, now)
                    }
                    Owner::Admission { .. } => false,
                };
                if !keep {
                    tracing::info!(
                        "pool '{name}': element '{id}' returned at start, its holder is gone"
                    );
                    continue;
                }
                terminals |= matches!(a.owner, Owner::Terminal(_));
                last_since = last_since.max(a.since_ms);
                at.assigned.entry(id).or_insert(Assignment {
                    owner: a.owner,
                    value: a.value,
                    same_machine: a.same_machine,
                    phase: Phase::Held,
                    since_ms: a.since_ms,
                    origin: None,
                    orphaned: false,
                    owed: false,
                    recounting: false,
                });
            }
        }
        state.last_since = state.last_since.max(last_since);
        Ok(terminals)
    }

    /// 배정 표를 파일에 쓴다. 쓰는 차례를 잡은 뒤에 표를 읽으므로 마지막에 쓴 파일이 가장 새 표다. 썼으면
    /// (쓸 것이 없는 경우 포함) `true` 다. 표를 통째로 쓰므로 한 번 쓰지 못한 것은 다음에 쓸 때 함께 적힌다.
    /// 저장된 표를 읽지 못한 동안에는 그 파일을 덮어쓰지 않는다.
    pub(super) fn persist(&self) -> bool {
        let _turn = recover_mutex(self.inner.persist.lock());
        self.sync(self.state())
    }

    /// [`Self::persist`] 의 본체. 호출자가 쓰는 차례를 쥔 채 부른다. 쓰지 못했으면 표가 파일보다 앞서 있다고
    /// 적어 두고, 터미널을 살피는 스레드가 다시 쓰게 한다.
    pub(super) fn sync(&self, state: MutexGuard<'_, State>) -> bool {
        if state.unreadable.is_some() {
            return false;
        }
        let saved = Self::snapshot(&state);
        drop(state);
        let written = self.write(&saved);
        let mut state = self.state();
        state.unsaved = !written;
        if !written {
            Self::spawn_reaper(&self.inner, &mut state);
        }
        written
    }

    /// 요소 하나의 주인을 `owner` 로 적은 표를 파일에 쓴다. 메모리의 표는 바꾸지 않는다. 호출자는 쓰는 차례
    /// (`Inner::persist`)를 쥔 채 부르고, 썼을 때만 메모리에 그 주인을 드러낸다. 그래서 파일에 적히지 않은
    /// 배정이나 주인이 다른 요청에 보이지 않는다.
    pub(super) fn write_as(
        &self,
        state: MutexGuard<'_, State>,
        pool: &str,
        element_id: &str,
        owner: &Owner,
        since_ms: u64,
    ) -> bool {
        let never = || false;
        self.write_with(state, &[(pool, element_id, owner, since_ms)], never) == Wrote::Done
    }

    /// 요소 하나의 배정을 뺀 표를 파일에 쓴다. 메모리의 표는 바꾸지 않는다. 호출자는 쓰는 차례를 쥔 채 부르고,
    /// 썼으면 메모리에서 그 배정을 반납한 것으로 드러낸다. 쓰지 못했으면 배정을 그대로 둔다(쓰는 동안 그
    /// 터미널의 surface 가 닫힌 경우만 쓰지 못했어도 반납한다).
    pub(super) fn write_without(
        &self,
        state: MutexGuard<'_, State>,
        pool: &str,
        element_id: &str,
    ) -> bool {
        if state.unreadable.is_some() {
            return false;
        }
        let mut saved = Self::snapshot(&state);
        drop(state);
        if let Some(at) = saved.pools.get_mut(pool) {
            at.assigned.remove(element_id);
        }
        self.write_unless(&saved, || false) == Wrote::Done
    }

    /// [`Self::write_as`] 와 같되 요소 여럿의 주인을 한 번의 쓰기로 적는다. 모두 적히거나 하나도 적히지 않는다.
    /// 임시 파일을 다 쓴 뒤 이름을 바꾸기 직전에 `stop` 을 묻고, 참이면 파일을 바꾸지 않는다
    /// ([`Wrote::Stopped`]). 이름 바꾸기가 파일이 바뀌는 순간이므로, 그 직전이 쓰기를 물릴 수 있는 마지막
    /// 자리다.
    pub(super) fn write_with(
        &self,
        state: MutexGuard<'_, State>,
        entries: &[(&str, &str, &Owner, u64)],
        stop: impl Fn() -> bool,
    ) -> Wrote {
        if state.unreadable.is_some() {
            return Wrote::Failed;
        }
        let mut saved = Self::snapshot(&state);
        for (pool, element_id, owner, since_ms) in entries {
            let entry = state
                .pools
                .get(*pool)
                .and_then(|p| p.assigned.get(*element_id))
                .map(|a| SavedAssignment {
                    owner: (*owner).clone(),
                    value: a.value.clone(),
                    same_machine: a.same_machine,
                    since_ms: *since_ms,
                });
            let Some(entry) = entry else {
                return Wrote::Failed;
            };
            let at = saved.pools.entry((*pool).to_string()).or_default();
            if matches!(owner, Owner::Admission { .. }) {
                at.assigned.remove(*element_id);
            } else {
                at.assigned.insert((*element_id).to_string(), entry);
            }
        }
        drop(state);
        self.write_unless(&saved, stop)
    }

    /// 파일에 쓸 표. 받는 중이거나 반납 뒤 정리 중인 배정은 넣지 않는다. 접수 중인 임시 주인의 배정은, 터미널이
    /// 쥐고 있던 것이면 그 터미널의 것으로 그 터미널이 받은 시각과 함께 적고(접수가 끝나기 전에 호스트가
    /// 멈추면 [`Self::restore`] 의 조건에 맞을 때 그 터미널의 같은 배정으로 되살아난다) 새로 받은 것이면 넣지 않는다. 그 터미널의 surface 가 그 사이
    /// 닫혔으면 그 배정은 끝난 것이라 넣지 않는다.
    fn snapshot(state: &State) -> Saved {
        let mut saved = Saved::default();
        for (name, pool) in &state.pools {
            let assigned: BTreeMap<String, SavedAssignment> = pool
                .assigned
                .iter()
                .filter(|(_, a)| a.phase.is_held())
                .filter_map(|(id, a)| {
                    let (owner, since_ms) = match (&a.owner, &a.origin) {
                        (Owner::Admission { .. }, Some(origin)) if !origin.closed => {
                            (Owner::Terminal(origin.terminal.clone()), origin.since_ms)
                        }
                        (Owner::Admission { .. }, _) => return None,
                        (owner, _) => (owner.clone(), a.since_ms),
                    };
                    let saved = SavedAssignment {
                        owner,
                        value: a.value.clone(),
                        same_machine: a.same_machine,
                        since_ms,
                    };
                    Some((id.clone(), saved))
                })
                .collect();
            if !assigned.is_empty() || !pool.created.is_empty() {
                saved.pools.insert(
                    name.clone(),
                    SavedPool {
                        assigned,
                        created: pool.created.clone(),
                    },
                );
            }
        }
        saved
    }

    fn write(&self, saved: &Saved) -> bool {
        self.write_unless(saved, || false) == Wrote::Done
    }

    fn write_unless(&self, saved: &Saved, stop: impl Fn() -> bool) -> Wrote {
        let Ok(dir) = self.dir() else {
            return Wrote::Failed;
        };
        let path = dir.join_local(ASSIGNMENTS_FILE);
        let empty = saved
            .pools
            .values()
            .all(|p| p.assigned.is_empty() && p.created.is_empty());
        // 쓸 것이 없고 파일도 없으면 쓰지 않는다. 파일이 없다고 확인됐을 때만이다. 있는지 볼 수 없으면(폴더에
        // 들어갈 수 없는 경우 등) 전에 쓴 표가 그대로 남아 있을 수 있으므로 쓰지 못한 것이다.
        if empty {
            match path.try_exists() {
                Ok(false) => return Wrote::Done,
                Ok(true) => {}
                Err(e) => {
                    tracing::warn!("pool assignments not checked at {}: {e}", path.display());
                    return Wrote::Failed;
                }
            }
        }
        let temp = dir.join_local(format!(
            "{ASSIGNMENTS_FILE}.{}.{}.tmp",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let forget = |temp: &std::path::Path| {
            if let Err(e) = std::fs::remove_file(temp)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::debug!("{} not removed: {e}", temp.display());
            }
        };
        let staged = serde_json::to_vec(saved)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                std::fs::create_dir_all(&dir)?;
                std::fs::write(&temp, bytes)
            });
        #[cfg(test)]
        {
            let hook = recover_mutex(self.inner.before_rename.lock()).clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        if staged.is_ok() && stop() {
            forget(&temp);
            return Wrote::Stopped;
        }
        let written = staged.and_then(|()| std::fs::rename(&temp, &path));
        if let Err(e) = written {
            tracing::warn!("pool assignments not written to {}: {e}", path.display());
            forget(&temp);
            return Wrote::Failed;
        }
        #[cfg(test)]
        {
            let hook = recover_mutex(self.inner.after_write.lock()).clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        Wrote::Done
    }
}
