//! 쓰기를 모아 두는 저장소. 기존 task 연산을 그대로 돌려 바뀔 키를 메모리에서 계산하고, 끝에
//! 원자 묶음 하나(`write_batch(BatchMode::Atomic, …)`)로 확정한다. 묶음이 거절되거나 저장에 실패하면
//! 아무것도 남지 않는다.
//!
//! 읽기는 모은 쓰기를 먼저 보고 나머지는 원래 저장소에서 읽는다. 키마다 마지막 값 하나만 묶음에
//! 넣으므로 확정 뒤의 version 은 원래 version + 1 이다. 읽기가 돌려주는 version 도 그 값으로 맞춰
//! 종결 알림의 revision 이 확정된 레코드와 같게 한다. 정규 키의 put·get·list·delete 와 쓰기 묶음만
//! 다룬다. 비밀 키·정리 연산은 받지 않는다.

use std::collections::BTreeMap;

use tasty_memory::{
    BatchFailure, BatchMode, BatchResult, ImportStats, ListOpts, MemoryChange, MemoryConfig,
    MemoryEntry, MemoryError, MemoryStats, MemoryStorage, MemoryValue, PurgeStats, PutOpts, Result,
    Scope, WriteOp, WriteOutput,
};

/// 모은 쓰기 하나. `None` 은 지움이다.
struct Pending {
    owner: String,
    scope: Scope,
    value: Option<(MemoryValue, PutOpts)>,
}

pub struct StagedMemory<'a> {
    base: &'a mut dyn MemoryStorage,
    writes: BTreeMap<(String, String), Pending>,
}

fn unsupported(what: &str) -> MemoryError {
    MemoryError::InvalidScope(format!("staged workflow writes do not support {what}"))
}

impl<'a> StagedMemory<'a> {
    pub fn new(base: &'a mut dyn MemoryStorage) -> Self {
        Self {
            base,
            writes: BTreeMap::new(),
        }
    }

    /// 모은 쓰기를 원자 묶음 하나로 확정한다. 원래 저장소에 없는 키의 지움은 넣지 않는다.
    pub fn commit(self) -> std::result::Result<usize, BatchFailure> {
        let Self { base, writes } = self;
        let mut ops = Vec::with_capacity(writes.len());
        for ((_, key), p) in writes {
            match p.value {
                Some((value, opts)) => ops.push(WriteOp::Put {
                    owner: p.owner,
                    scope: p.scope,
                    key,
                    value,
                    opts,
                }),
                None => {
                    let present = base
                        .get(&p.scope, &key)
                        .map_err(|error| BatchFailure { index: None, error })?;
                    if present.is_some() {
                        ops.push(WriteOp::Delete {
                            owner: p.owner,
                            scope: p.scope,
                            key,
                            cas: None,
                        });
                    }
                }
            }
        }
        if ops.is_empty() {
            return Ok(0);
        }
        let outcomes = base.write_batch(BatchMode::Atomic, &ops)?;
        for (index, outcome) in outcomes.into_iter().enumerate() {
            if let Err(error) = outcome {
                return Err(BatchFailure {
                    index: Some(index),
                    error,
                });
            }
        }
        Ok(ops.len())
    }

    fn slot(scope: &Scope, key: &str) -> (String, String) {
        (scope.as_token(), key.to_string())
    }

    /// 확정 뒤 이 키가 가질 version.
    fn next_version(&self, scope: &Scope, key: &str) -> Result<u64> {
        Ok(self.base.get(scope, key)?.map_or(1, |e| e.version + 1))
    }
}

impl MemoryStorage for StagedMemory<'_> {
    fn config(&self) -> &MemoryConfig {
        self.base.config()
    }

    fn put(
        &mut self,
        owner: &str,
        scope: &Scope,
        key: &str,
        value: &MemoryValue,
        opts: &PutOpts,
    ) -> Result<u64> {
        if opts.cas.is_some() {
            return Err(unsupported("compare-and-set"));
        }
        let version = self.next_version(scope, key)?;
        self.writes.insert(
            Self::slot(scope, key),
            Pending {
                owner: owner.to_string(),
                scope: scope.clone(),
                value: Some((value.clone(), opts.clone())),
            },
        );
        Ok(version)
    }

    fn get(&self, scope: &Scope, key: &str) -> Result<Option<MemoryEntry>> {
        match self.writes.get(&Self::slot(scope, key)) {
            Some(Pending { value: None, .. }) => Ok(None),
            Some(Pending {
                value: Some((value, opts)),
                owner,
                ..
            }) => Ok(Some(MemoryEntry {
                scope: scope.as_token(),
                key: key.to_string(),
                value: value.clone(),
                created_at: 0,
                updated_at: 0,
                expires_at: opts.expires_at,
                version: self.next_version(scope, key)?,
                owner: Some(owner.clone()),
            })),
            None => self.base.get(scope, key),
        }
    }

    fn exists(&self, scope: &Scope, key: &str) -> Result<bool> {
        Ok(self.get(scope, key)?.is_some())
    }

    fn delete(&mut self, owner: &str, scope: &Scope, key: &str, cas: Option<u64>) -> Result<()> {
        if cas.is_some() {
            return Err(unsupported("compare-and-set"));
        }
        if self.get(scope, key)?.is_none() {
            return Err(MemoryError::NotFound {
                scope: scope.as_token(),
                key: key.to_string(),
            });
        }
        self.writes.insert(
            Self::slot(scope, key),
            Pending {
                owner: owner.to_string(),
                scope: scope.clone(),
                value: None,
            },
        );
        Ok(())
    }

    /// 접두사만 받는다. 키 순서로 돌려준다.
    fn list(&self, scope: &Scope, opts: &ListOpts) -> Result<Vec<MemoryEntry>> {
        if opts.limit.is_some() || opts.offset.is_some() || opts.since.is_some() {
            return Err(unsupported("list windows"));
        }
        if opts.until.is_some() {
            return Err(unsupported("list windows"));
        }
        let base = self.base.list(
            scope,
            &ListOpts {
                prefix: opts.prefix.clone(),
                ..Default::default()
            },
        )?;
        let token = scope.as_token();
        let prefix = opts.prefix.as_deref().unwrap_or("");
        let mut out: BTreeMap<String, MemoryEntry> = base
            .into_iter()
            .filter(|e| !self.writes.contains_key(&(token.clone(), e.key.clone())))
            .map(|e| (e.key.clone(), e))
            .collect();
        for ((t, key), _) in self.writes.range((token.clone(), prefix.to_string())..) {
            if t != &token || !key.starts_with(prefix) {
                break;
            }
            if let Some(e) = self.get(scope, key)? {
                out.insert(key.clone(), e);
            }
        }
        Ok(out.into_values().collect())
    }

    fn count(&self, scope: &Scope, prefix: Option<&str>) -> Result<u64> {
        let opts = ListOpts {
            prefix: prefix.map(str::to_string),
            ..Default::default()
        };
        Ok(self.list(scope, &opts)?.len() as u64)
    }

    fn scopes(&self) -> Result<Vec<String>> {
        Err(unsupported("scope listing"))
    }

    fn stats(&self, _scope: Option<&Scope>) -> Result<MemoryStats> {
        Err(unsupported("stats"))
    }

    fn query(
        &self,
        _scope: &Scope,
        _path: &str,
        _expected: &serde_json::Value,
        _opts: &ListOpts,
    ) -> Result<Vec<MemoryEntry>> {
        Err(unsupported("queries"))
    }

    fn export_regular(&self, _scope: Option<&Scope>) -> Result<Vec<MemoryEntry>> {
        Err(unsupported("export"))
    }

    fn import_regular(
        &mut self,
        _caller_owner: &str,
        _entries: &[MemoryEntry],
        _replace: bool,
    ) -> Result<ImportStats> {
        Err(unsupported("import"))
    }

    fn put_secret(
        &mut self,
        _owner: &str,
        _scope: &Scope,
        _key: &str,
        _value: &MemoryValue,
        _opts: &PutOpts,
    ) -> Result<u64> {
        Err(unsupported("secret keys"))
    }

    fn get_secret(&self, _owner: &str, _scope: &Scope, _key: &str) -> Result<Option<MemoryEntry>> {
        Err(unsupported("secret keys"))
    }

    fn exists_secret(&self, _owner: &str, _scope: &Scope, _key: &str) -> Result<bool> {
        Err(unsupported("secret keys"))
    }

    fn delete_secret(
        &mut self,
        _owner: &str,
        _scope: &Scope,
        _key: &str,
        _cas: Option<u64>,
    ) -> Result<()> {
        Err(unsupported("secret keys"))
    }

    fn list_secret(
        &self,
        _owner: &str,
        _scope: &Scope,
        _opts: &ListOpts,
    ) -> Result<Vec<MemoryEntry>> {
        Err(unsupported("secret keys"))
    }

    fn count_secret(&self, _owner: &str, _scope: &Scope, _prefix: Option<&str>) -> Result<u64> {
        Err(unsupported("secret keys"))
    }

    fn scopes_secret(&self, _owner: &str) -> Result<Vec<String>> {
        Err(unsupported("secret keys"))
    }

    fn stats_secret(&self, _owner: &str, _scope: Option<&Scope>) -> Result<MemoryStats> {
        Err(unsupported("secret keys"))
    }

    /// 묶음의 요청을 차례로 모은다. 확정은 [`StagedMemory::commit`] 이 한 번에 한다.
    fn write_batch(&mut self, _mode: BatchMode, ops: &[WriteOp]) -> BatchResult {
        let mut out = Vec::with_capacity(ops.len());
        for (index, op) in ops.iter().enumerate() {
            let r = match op {
                WriteOp::Put {
                    owner,
                    scope,
                    key,
                    value,
                    opts,
                } => self
                    .put(owner, scope, key, value, opts)
                    .map(WriteOutput::Version),
                WriteOp::Delete {
                    owner,
                    scope,
                    key,
                    cas,
                } => self
                    .delete(owner, scope, key, *cas)
                    .map(|()| WriteOutput::Deleted),
                WriteOp::PutSecret { .. } | WriteOp::DeleteSecret { .. } => {
                    Err(unsupported("secret keys"))
                }
            };
            match r {
                Ok(o) => out.push(Ok(o)),
                Err(error) => {
                    return Err(BatchFailure {
                        index: Some(index),
                        error,
                    });
                }
            }
        }
        Ok(out)
    }

    fn run_unit(
        &mut self,
        body: &mut dyn FnMut(&mut dyn MemoryStorage) -> Result<()>,
    ) -> Result<()> {
        body(self)
    }

    fn prune_prefix_keep_recent(&mut self, _prefix: &str, _keep_recent: u64) -> Result<u64> {
        Err(unsupported("pruning"))
    }

    fn prune_prefix_older_than(&mut self, _prefix: &str, _cutoff_ms: u64) -> Result<u64> {
        Err(unsupported("pruning"))
    }

    fn purge_expired(&mut self) -> Result<PurgeStats> {
        Err(unsupported("purging"))
    }

    fn purge_scope(&mut self, _scope: &Scope) -> Result<PurgeStats> {
        Err(unsupported("purging"))
    }

    fn take_pending_changes(&mut self) -> Vec<MemoryChange> {
        Vec::new()
    }
}
