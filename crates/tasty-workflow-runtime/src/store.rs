//! memory 저장소에 둔 workflow 실행 기록.

use std::cell::OnceCell;
use std::collections::BTreeSet;

use serde_json::Value;
use tasty_memory::writer::MemoryAccess;
use tasty_memory::{
    BatchMode, HOST_OWNER, ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp,
};
use tasty_workflow::{RunStore, Write};

type Result<T> = std::result::Result<T, String>;

fn json(key: &str, value: MemoryValue) -> Result<Value> {
    match value {
        MemoryValue::Json(value) => Ok(value),
        _ => Err(format!("{key} does not hold JSON")),
    }
}

/// memory 요청의 본문 안에서 읽기만 한다.
pub(crate) struct Reading<'a>(pub &'a dyn MemoryStorage);

impl RunStore for Reading<'_> {
    fn get(&self, key: &str) -> Result<Option<Value>> {
        let entry = self.0.get(&Scope::Global, key).map_err(|e| e.to_string())?;
        entry.map(|e| json(key, e.value)).transpose()
    }

    fn list(&self, prefix: &str) -> Result<Vec<(String, Value)>> {
        let opts = ListOpts {
            prefix: Some(prefix.to_string()),
            ..Default::default()
        };
        let entries = self
            .0
            .list(&Scope::Global, &opts)
            .map_err(|e| e.to_string())?;
        entries
            .into_iter()
            .map(|e| {
                let value = json(&e.key, e.value)?;
                Ok((e.key, value))
            })
            .collect()
    }

    fn commit(&mut self, _writes: Vec<Write>) -> Result<()> {
        Err("this view of the run records is read-only".into())
    }

    fn entry_max_bytes(&self) -> usize {
        max_bytes(self.0)
    }
}

fn max_bytes(mem: &dyn MemoryStorage) -> usize {
    usize::try_from(mem.config().entry_max_bytes).unwrap_or(usize::MAX)
}

/// 엔진 스레드가 쓰는 저장소. 요청마다 결과를 기다린다.
pub(crate) struct MemoryRuns {
    memory: MemoryAccess,
    max_bytes: OnceCell<usize>,
    /// 열린 실행의 id. 실행 기록은 엔진 스레드만 쓰므로 쓰기를 따라가면 저장소와 같다. 아직 훑지 않았거나
    /// 쓰기가 실패해 확실하지 않으면 없다.
    open: Option<BTreeSet<String>>,
}

impl MemoryRuns {
    pub fn new(memory: MemoryAccess) -> Self {
        Self {
            memory,
            max_bytes: OnceCell::new(),
            open: None,
        }
    }

    pub fn open_runs(&self) -> Option<&BTreeSet<String>> {
        self.open.as_ref()
    }

    /// 저장소를 훑어 찾은 열린 실행. 이 뒤로는 쓰기를 따라간다.
    pub fn follow_open_runs(&mut self, found: BTreeSet<String>) {
        self.open = Some(found);
    }
}

impl RunStore for MemoryRuns {
    fn get(&self, key: &str) -> Result<Option<Value>> {
        let key = key.to_string();
        self.memory
            .run_blocking(0, move |mem| Reading(mem).get(&key))
            .map_err(|e| e.to_string())?
    }

    fn list(&self, prefix: &str) -> Result<Vec<(String, Value)>> {
        let prefix = prefix.to_string();
        self.memory
            .run_blocking(0, move |mem| Reading(mem).list(&prefix))
            .map_err(|e| e.to_string())?
    }

    fn get_many(&self, keys: &[String]) -> Result<Vec<Option<Value>>> {
        let keys = keys.to_vec();
        self.memory
            .run_blocking(0, move |mem| Reading(mem).get_many(&keys))
            .map_err(|e| e.to_string())?
    }

    fn commit(&mut self, writes: Vec<Write>) -> Result<()> {
        // 실패한 쓰기는 남았는지 모를 수 있다. 성공한 뒤에만 되돌려 놓는다.
        let mut open = self.open.take();
        if let Some(open) = &mut open {
            for (run_id, stays) in writes.iter().filter_map(Write::leaves_run_open) {
                if stays {
                    open.insert(run_id.to_string());
                } else {
                    open.remove(run_id);
                }
            }
        }
        let ops: Vec<WriteOp> = writes.into_iter().map(op).collect();
        self.memory
            .run_blocking(0, move |mem| {
                mem.write_batch(BatchMode::Atomic, &ops)
                    .map(|_| ())
                    .map_err(|e| e.error.to_string())
            })
            .map_err(|e| e.to_string())??;
        self.open = open;
        Ok(())
    }

    fn entry_max_bytes(&self) -> usize {
        if let Some(known) = self.max_bytes.get() {
            return *known;
        }
        match self.memory.run_blocking(0, |mem| max_bytes(mem)) {
            Ok(max) => *self.max_bytes.get_or_init(|| max),
            // 상한을 모르면 여기서 거절하지 않는다. 너무 큰 기록은 쓸 때 저장소가 거절한다.
            Err(_) => usize::MAX,
        }
    }
}

fn op(write: Write) -> WriteOp {
    let owner = HOST_OWNER.to_string();
    match write {
        Write::Put { key, value } => WriteOp::Put {
            owner,
            scope: Scope::Global,
            key,
            value: MemoryValue::Json(value),
            opts: PutOpts::default(),
        },
        Write::Delete { key } => WriteOp::Delete {
            owner,
            scope: Scope::Global,
            key,
            cas: None,
        },
    }
}
