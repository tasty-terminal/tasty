//! 가짜 task 쪽, 저장소, 시계.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::result::Result;

use serde_json::{Value, json};
use tasty_contract::types::{TypeDefs, TypeSchema};

use crate::*;

/// 가짜 task 쪽이 가진 실행 하나.
#[derive(Debug, Clone)]
pub struct Run {
    pub request: Value,
    pub key: String,
    pub elements: BTreeMap<String, ElementFrom>,
    pub keep: Vec<String>,
    pub report: TaskRunReport,
    pub attempts: u32,
}

/// 정의를 저장하고 실행 요청을 받는 가짜. 실행은 시험이 끝낸다.
#[derive(Default)]
pub struct Tasks {
    pub contents: RefCell<BTreeMap<String, Value>>,
    pub runs: RefCell<BTreeMap<String, Run>>,
    /// 받은 요청 수. 같은 키의 요청도 센다.
    pub requests: Cell<usize>,
    pub cancels: RefCell<Vec<String>>,
    pub releases: RefCell<Vec<(String, String)>>,
    /// 모든 물음에 답하지 못한다.
    pub down: Cell<bool>,
    /// 요청이 닿지 않는다.
    pub refuse_requests: Cell<bool>,
    /// 요청을 받고도 답을 잃는다.
    pub lose_reply: Cell<bool>,
    /// 키 조회만 답하지 못한다.
    pub find_down: Cell<bool>,
    /// 취소를 받아도 바로 끝나지 않는다.
    pub slow_cancel: Cell<bool>,
}

fn fresh_report() -> TaskRunReport {
    TaskRunReport {
        state: TaskRunState::Running,
        attempt_id: None,
        output: None,
        session: None,
        error: None,
    }
}

impl Tasks {
    fn up(&self) -> Result<(), Unavailable> {
        if self.down.get() {
            Err(Unavailable("task side is down".into()))
        } else {
            Ok(())
        }
    }

    pub fn change(&self, id: &str, change: impl FnOnce(&mut Run)) {
        change(self.runs.borrow_mut().get_mut(id).expect("task run"));
    }

    pub fn end(&self, id: &str, state: TaskRunState, output: Option<Value>) {
        self.change(id, |run| {
            run.report.state = state;
            run.report.attempt_id = Some(format!("{id}#{}", run.attempts));
            run.report.output = output;
            run.report.error =
                (state == TaskRunState::Failed).then(|| Failure::new("execution", "boom"));
        });
    }
}

impl TaskRuns for Tasks {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        self.up().map_err(SaveError::Unavailable)?;
        for key in ["input_schema", "output_schema"] {
            if let Some(schema) = content.get(key) {
                TypeSchema::from_json(schema).map_err(|e| SaveError::Invalid {
                    message: e.to_string(),
                    location: format!("/{key}{}", e.path),
                })?;
            }
        }
        let mut contents = self.contents.borrow_mut();
        if let Some((id, _)) = contents.iter().find(|(_, c)| *c == content) {
            return Ok(id.clone());
        }
        let id = format!("task-{}", contents.len());
        contents.insert(id.clone(), content.clone());
        Ok(id)
    }

    fn pin(&self, task_id: &str) -> Result<Option<PinnedTask>, Unavailable> {
        self.up()?;
        Ok(self
            .contents
            .borrow()
            .contains_key(task_id)
            .then(|| PinnedTask {
                task_id: task_id.to_string(),
                version: "v1".into(),
            }))
    }

    fn contract(&self, task: &PinnedTask) -> Result<TaskContract, Unavailable> {
        self.up()?;
        let contents = self.contents.borrow();
        let content = &contents[&task.task_id];
        let schema = |key: &str, default: TypeSchema| {
            content
                .get(key)
                .map_or(default, |v| TypeSchema::from_json(v).expect("schema"))
        };
        Ok(TaskContract {
            types: TypeDefs::default(),
            input: schema("input_schema", TypeSchema::unit()),
            output: schema("output_schema", TypeSchema::json()),
            session: content.get("session").map(|_| TypeSchema::string()),
        })
    }

    fn placeable(&self, task: &PinnedTask) -> Result<Result<(), Refused>, Unavailable> {
        self.up()?;
        let contents = self.contents.borrow();
        // 내용이 스스로 밝힌 자리로 거절한다. 실제 판정은 task 쪽이 시험한다.
        Ok(match contents[&task.task_id].get("stays") {
            Some(at) => Err(Refused {
                message: "it stays here".into(),
                location: at.as_str().expect("a location").into(),
            }),
            None => Ok(()),
        })
    }

    fn request(&self, request: &RunRequest) -> Result<String, Unavailable> {
        self.up()?;
        if self.refuse_requests.get() {
            return Err(Unavailable("request did not arrive".into()));
        }
        self.requests.set(self.requests.get() + 1);
        let known = self.find(&request.key).ok().flatten();
        let id = known.unwrap_or_else(|| {
            let mut runs = self.runs.borrow_mut();
            let id = format!("r-{}", runs.len());
            let run = Run {
                request: serde_json::to_value(request).expect("request"),
                key: request.key.clone(),
                elements: request.elements.clone(),
                keep: request.keep.clone(),
                report: fresh_report(),
                attempts: 1,
            };
            runs.insert(id.clone(), run);
            id
        });
        if self.lose_reply.get() {
            return Err(Unavailable("reply lost".into()));
        }
        Ok(id)
    }

    fn find(&self, key: &str) -> Result<Option<String>, Unavailable> {
        self.up()?;
        if self.find_down.get() {
            return Err(Unavailable("cannot look up".into()));
        }
        let runs = self.runs.borrow();
        Ok(runs
            .iter()
            .find(|(_, r)| r.key == key)
            .map(|(id, _)| id.clone()))
    }

    fn status(&self, task_run: &str) -> Result<TaskRunReport, Unavailable> {
        self.up()?;
        Ok(self.runs.borrow()[task_run].report.clone())
    }

    fn exists(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.up()?;
        Ok(self.runs.borrow().contains_key(task_run))
    }

    fn cancel(&self, task_run: &str) -> Result<(), Unavailable> {
        self.up()?;
        self.cancels.borrow_mut().push(task_run.to_string());
        self.change(task_run, |run| {
            if !run.report.state.is_terminal() && !self.slow_cancel.get() {
                run.report.state = TaskRunState::Cancelled;
            }
        });
        Ok(())
    }

    fn retry(&self, task_run: &str) -> Result<(), Unavailable> {
        self.up()?;
        self.change(task_run, |run| {
            run.attempts += 1;
            run.report = fresh_report();
        });
        Ok(())
    }

    fn release(&self, task_run: &str, field: &str) -> Result<(), Unavailable> {
        self.up()?;
        if !self.runs.borrow().contains_key(task_run) {
            return Err(Unavailable(format!("task run not found: {task_run}")));
        }
        self.releases
            .borrow_mut()
            .push((task_run.to_string(), field.to_string()));
        Ok(())
    }
}

/// 정한 만큼만 쓰고 멈추는 저장소. 멈춘 뒤의 쓰기는 모두 실패한다.
pub struct Disk {
    pub entries: BTreeMap<String, Value>,
    /// 더 받을 쓰기 묶음 수. 없으면 끝없이 받는다.
    pub left: Option<usize>,
    pub commits: usize,
    pub entry_max: usize,
}

impl RunStore for Disk {
    fn get(&self, key: &str) -> Result<Option<Value>, String> {
        Ok(self.entries.get(key).cloned())
    }

    fn list(&self, prefix: &str) -> Result<Vec<(String, Value)>, String> {
        Ok(self
            .entries
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    fn commit(&mut self, writes: Vec<Write>) -> Result<(), String> {
        for write in &writes {
            if let Write::Put { key, value } = write
                && value.to_string().len() > self.entry_max
            {
                return Err(format!("{key} is larger than one record"));
            }
        }
        match &mut self.left {
            Some(0) => return Err("stopped".into()),
            Some(n) => *n -= 1,
            None => {}
        }
        for write in writes {
            let ok = write
                .key()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
            assert!(ok && write.key().len() <= 256, "key {}", write.key());
            match write {
                Write::Put { key, value } => {
                    self.entries.insert(key, value);
                }
                Write::Delete { key } => {
                    self.entries.remove(&key);
                }
            }
        }
        self.commits += 1;
        Ok(())
    }

    fn entry_max_bytes(&self) -> usize {
        self.entry_max
    }
}

#[derive(Default)]
pub struct Clock {
    now: Cell<u64>,
    keys: Cell<u64>,
}

impl Host for Clock {
    fn now_ms(&self) -> u64 {
        self.now.set(self.now.get() + 1);
        self.now.get()
    }

    fn new_key(&self) -> String {
        self.keys.set(self.keys.get() + 1);
        format!("key-{}", self.keys.get())
    }
}

pub struct World {
    pub disk: Disk,
    pub tasks: Tasks,
    pub clock: Clock,
}

impl World {
    pub fn new() -> Self {
        Self {
            disk: Disk {
                entries: BTreeMap::new(),
                left: None,
                commits: 0,
                entry_max: 1024 * 1024,
            },
            tasks: Tasks::default(),
            clock: Clock::default(),
        }
    }

    pub fn engine(&mut self) -> Engine<'_> {
        Engine::new(
            &mut self.disk,
            Runners::this_machine(&self.tasks),
            &self.clock,
        )
    }

    pub fn submit(&mut self, definition: Value) -> String {
        self.submit_with(definition, Value::Null)
    }

    pub fn submit_with(&mut self, definition: Value, inputs: Value) -> String {
        let submitted = self
            .engine()
            .submit(&definition, &inputs, None)
            .expect("submit");
        assert_eq!(submitted.report.errors, []);
        submitted.run_id
    }

    /// job 하나짜리 workflow 를 제출한다.
    pub fn graph(&mut self, slots: Vec<Value>) -> String {
        self.submit(one_job(slots))
    }

    /// job 하나짜리 `local` workflow 를 제출한다.
    pub fn local_graph(&mut self, slots: Vec<Value>) -> String {
        self.submit(local(one_job(slots)))
    }

    /// 제출이 거절된 까닭. 실행 기록은 남지 않는다.
    pub fn refused(&mut self, definition: Value) -> DefinitionError {
        self.refused_with(definition, Value::Null)
    }

    pub fn refused_with(&mut self, definition: Value, inputs: Value) -> DefinitionError {
        let before = self.disk.entries.clone();
        let error = self
            .engine()
            .submit(&definition, &inputs, None)
            .expect_err("refused");
        assert_eq!(self.disk.entries, before, "a refusal stores nothing");
        match error {
            Error::Definition(e) => e,
            other => panic!("expected a definition error, got {other:?}"),
        }
    }

    pub fn view(&mut self, run: &str) -> RunView {
        self.engine().load(run).expect("load").expect("run")
    }

    pub fn slot(&mut self, run: &str, slot: &str) -> SlotRecord {
        self.view(run).slots[slot].clone()
    }

    pub fn state(&mut self, run: &str, slot: &str) -> SlotState {
        self.slot(run, slot).state
    }

    pub fn job(&mut self, run: &str, job: &str) -> JobRecord {
        self.view(run).jobs[job].clone()
    }

    pub fn doc(&mut self, run: &str, job: &str) -> Value {
        self.job(run, job).result.expect("result document")
    }

    pub fn not_selected(&mut self, run: &str, slot: &str) -> bool {
        self.slot(run, slot).skip == Some(SkipReason::BranchNotSelected)
    }

    pub fn task_run(&mut self, run: &str, slot: &str) -> String {
        let rec = self.slot(run, slot);
        rec.task_run
            .unwrap_or_else(|| panic!("{slot} is {:?}: {:?}", rec.state, rec.error))
    }

    /// 자리의 실행이 받은 입력.
    pub fn input(&mut self, run: &str, slot: &str) -> Value {
        let id = self.task_run(run, slot);
        self.tasks.runs.borrow()[&id].request["input"].clone()
    }

    pub fn notify(&mut self, task_run: &str) -> Report {
        self.engine().run_finished(task_run).expect("notice")
    }

    fn end(&mut self, run: &str, slot: &str, state: TaskRunState, out: Option<Value>) -> Report {
        let id = self.task_run(run, slot);
        self.tasks.end(&id, state, out);
        let report = self.notify(&id);
        assert_eq!(report.errors, []);
        report
    }

    pub fn done(&mut self, run: &str, slot: &str, output: Value) -> Report {
        self.end(run, slot, TaskRunState::Succeeded, Some(output))
    }

    pub fn fail(&mut self, run: &str, slot: &str) -> Report {
        self.end(run, slot, TaskRunState::Failed, None)
    }

    pub fn reconcile(&mut self) -> Report {
        self.engine().reconcile().expect("reconcile")
    }

    /// 저장된 기록과 맞지 않는 색인이나 남은 회수가 없는지 본다.
    pub fn check_indexes(&mut self) {
        let owned: BTreeSet<String> = self
            .disk
            .entries
            .iter()
            .filter(|(k, _)| k.starts_with("tasty.workflow.node."))
            .filter_map(|(_, v)| v.get("task_run")?.as_str().map(str::to_string))
            .collect();
        let indexed: BTreeSet<String> = self
            .disk
            .entries
            .keys()
            .filter_map(|k| k.strip_prefix("tasty.workflow.by_task_run."))
            .map(str::to_string)
            .collect();
        assert_eq!(owned, indexed);
    }
}

pub fn one_job(slots: Vec<Value>) -> Value {
    json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": slots}}]})
}

/// 제출받은 머신에서만 도는 workflow 로 바꾼다.
pub fn local(mut definition: Value) -> Value {
    definition["local"] = json!(true);
    definition
}

/// 자리. `content` 는 task 내용이고 `wiring` 은 자리가 적는 것이다.
pub fn slot(id: &str, content: Value, wiring: Value) -> Value {
    let mut out = json!({"id": id, "task": content});
    for (key, value) in wiring.as_object().expect("wiring") {
        out[key] = value.clone();
    }
    out
}

pub fn plain(id: &str) -> Value {
    slot(id, json!({}), json!({}))
}

pub fn after(id: &str, deps: &[&str]) -> Value {
    slot(id, json!({}), json!({"depends_on": deps}))
}

pub fn object(fields: Value) -> Value {
    json!({"type": "object", "fields": fields})
}

/// `out` 타입을 내는 자리.
pub fn gives(id: &str, out: Value) -> Value {
    slot(id, json!({"output_schema": out}), json!({}))
}

/// 입력 필드 하나를 `binding` 으로 채우는 자리.
pub fn takes(id: &str, field: &str, schema: Value, binding: Value) -> Value {
    slot(
        id,
        json!({"input_schema": object(json!({ field: schema }))}),
        json!({"bindings": { field: binding }}),
    )
}
