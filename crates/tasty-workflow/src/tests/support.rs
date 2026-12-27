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
    /// 맡은 머신의 실행. 맡긴 요청이 아니면 없다.
    pub entrusted: Option<Entrusted>,
}

/// 다른 머신에 맡긴 묶음.
#[derive(Debug, Clone)]
pub struct Entrusted {
    pub asked: BundleRequest,
    /// 그 머신의 엔진이 돌리는 실행.
    pub run_id: String,
    /// 새 회차를 열기 전의 실행들.
    pub before: Vec<String>,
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
    /// 끝났지만 프로세스의 종료가 아직 확인되지 않은 실행.
    pub lingering: RefCell<BTreeSet<String>>,
    /// 새 회차를 열기 직전에 그 실행의 기록이 지워진다.
    pub vanish_on_retry: Cell<bool>,
    /// 묶음을 맡는 머신. 자기 엔진과 저장소가 있다.
    pub far: Option<Box<RefCell<World>>>,
    /// 맡긴 묶음을 아직 어느 머신도 맡지 않았다.
    pub unplaced: Cell<bool>,
    /// 맡은 머신에 닿지 않는다.
    pub far_down: Cell<bool>,
    /// 받은 채우기 수. 같은 값을 다시 채운 것도 센다.
    pub fills: Cell<usize>,
}

fn fresh_report() -> TaskRunReport {
    TaskRunReport {
        state: TaskRunState::Running,
        attempt_id: None,
        exit_code: None,
        output: None,
        session: None,
        error: None,
        slots: BTreeMap::new(),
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

    /// 기록이 남은 실행. 없으면 실제 task 쪽처럼 답하지 못한다.
    fn known(&self, id: &str) -> Result<Run, Unavailable> {
        let run = self.runs.borrow().get(id).cloned();
        run.ok_or_else(|| Unavailable(format!("no task run {id}")))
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

/// 묶음을 맡는 쪽.
impl Tasks {
    pub fn far(&self) -> &RefCell<World> {
        self.far.as_deref().expect("a machine that takes bundles")
    }

    fn reached(&self, task_run: &str) -> Result<String, Unavailable> {
        self.up()?;
        if self.far_down.get() {
            return Err(Unavailable("the machine is not reached".into()));
        }
        let runs = self.runs.borrow();
        let entrusted = runs[task_run].entrusted.as_ref().expect("entrusted");
        Ok(entrusted.run_id.clone())
    }

    /// 요청을 맡은 머신의 실행으로 만든다. 자리의 task 는 내용으로 바꿔 보낸다.
    fn hand_over(&self, asked: &BundleRequest) -> String {
        let mut definition = asked.definition.clone();
        let slots = definition["jobs"][0]["graph"]["tasks"].as_array_mut();
        for slot in slots.expect("tasks") {
            let id = slot["id"].as_str().expect("id").to_string();
            let Some(task) = asked.tasks.get(&id) else {
                continue;
            };
            assert_eq!(slot["task"], json!(task.task.task_id));
            let mut content = self.contents.borrow()[&task.task.task_id].clone();
            for field in &task.values {
                content["input_schema"]["fields"][field] = json!({"type": "json"});
            }
            slot["task"] = content;
        }
        let mut inputs = asked.inputs.clone();
        for (name, from) in &asked.elements {
            inputs[name] = json!({"element": from});
        }
        let mut far = self.far().borrow_mut();
        let prepared = Prepared::entrusted(&definition, &inputs, &far.tasks);
        let prepared = prepared.unwrap_or_else(|e| panic!("{e}: {definition}"));
        let started = far.engine().start(prepared, StartOptions::default());
        let started = started.expect("start");
        assert_eq!(started.report.errors, []);
        started.run_id
    }

    /// 맡은 실행을 확인할 수 없어 새 회차를 연다. 요청은 처음 그대로다.
    pub fn place_again(&self, task_run: &str) {
        let asked = self.runs.borrow()[task_run].entrusted.clone();
        let next = self.hand_over(&asked.expect("entrusted").asked);
        self.change(task_run, |run| {
            run.attempts += 1;
            run.report.attempt_id = Some(run.attempts.to_string());
            let far = run.entrusted.as_mut().expect("entrusted");
            far.before.push(std::mem::replace(&mut far.run_id, next));
        });
    }

    /// 맡은 쪽의 보고를 싣는다. 시험이 정해 둔 보고가 있으면 그것이다.
    fn with_slots(&self, run: Run) -> TaskRunReport {
        let mut report = run.report;
        let Some(entrusted) = run.entrusted.filter(|_| report.slots.is_empty()) else {
            return report;
        };
        if self.far_down.get() {
            return report;
        }
        let view = self.far().borrow_mut().view(&entrusted.run_id);
        report.slots = entrusted
            .asked
            .tasks
            .keys()
            .map(|id| (id.clone(), SlotReport::of(&view.slots[id])))
            .collect();
        if report.state == TaskRunState::Running && view.run.state == RunState::Finished {
            report.state = TaskRunState::Succeeded;
        }
        report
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

    fn placeable(&self, task: &PinnedTask) -> Result<Result<Place, Refused>, Unavailable> {
        self.up()?;
        let contents = self.contents.borrow();
        // 내용이 스스로 밝힌 자리로 거절한다. 실제 판정은 task 쪽이 시험한다.
        let content = &contents[&task.task_id];
        let text = |key: &str| content.get(key).and_then(Value::as_str).map(str::to_string);
        Ok(match content.get("stays") {
            Some(at) => Err(Refused {
                message: "it stays here".into(),
                location: at.as_str().expect("a location").into(),
            }),
            None if content.get("here").is_some() => Ok(Place::Here),
            None => Ok(Place::Away {
                session: text("continues"),
            }),
        })
    }

    fn entrust(&self, asked: &BundleRequest) -> Result<String, Unavailable> {
        self.up()?;
        if self.refuse_requests.get() {
            return Err(Unavailable("request did not arrive".into()));
        }
        self.requests.set(self.requests.get() + 1);
        let known = self.find(&asked.key).ok().flatten();
        let id = match known {
            Some(id) => id,
            None => {
                let mut report = fresh_report();
                report.attempt_id = Some("1".into());
                let run_id = self.hand_over(asked);
                let mut runs = self.runs.borrow_mut();
                let id = format!("r-{}", runs.len());
                let run = Run {
                    request: serde_json::to_value(asked).expect("request"),
                    key: asked.key.clone(),
                    elements: asked.elements.clone(),
                    keep: Vec::new(),
                    report,
                    attempts: 1,
                    entrusted: Some(Entrusted {
                        asked: asked.clone(),
                        run_id,
                        before: Vec::new(),
                    }),
                };
                runs.insert(id.clone(), run);
                id
            }
        };
        if self.lose_reply.get() {
            return Err(Unavailable("reply lost".into()));
        }
        Ok(id)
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
                entrusted: None,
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
        Ok(self.with_slots(self.known(task_run)?))
    }

    fn exists(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.up()?;
        Ok(self.runs.borrow().contains_key(task_run))
    }

    fn processes_ended(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.up()?;
        Ok(!self.lingering.borrow().contains(task_run))
    }

    fn cancel(&self, task_run: &str) -> Result<(), Unavailable> {
        self.up()?;
        self.cancels.borrow_mut().push(task_run.to_string());
        if let Some(far) = self.runs.borrow()[task_run].entrusted.clone() {
            self.far().borrow_mut().cancel_all(&far.run_id);
        }
        self.change(task_run, |run| {
            if !run.report.state.is_terminal() && !self.slow_cancel.get() {
                run.report.state = TaskRunState::Cancelled;
            }
        });
        Ok(())
    }

    fn fill(&self, task_run: &str, inputs: &Value) -> Result<(), Unavailable> {
        let far = self.reached(task_run)?;
        self.fills.set(self.fills.get() + 1);
        let mut world = self.far().borrow_mut();
        let filled = world.engine().fill(&far, inputs);
        filled.map(drop).map_err(|e| Unavailable(e.to_string()))
    }

    fn withdraw(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.up()?;
        if self.unplaced.get() {
            self.change(task_run, |run| run.report.state = TaskRunState::Cancelled);
        }
        Ok(self.unplaced.get())
    }

    fn cancel_slot(&self, task_run: &str, slot: &str) -> Result<(), Unavailable> {
        let far = self.reached(task_run)?;
        let mut world = self.far().borrow_mut();
        if world.state(&far, slot).is_terminal() {
            return Ok(());
        }
        let cancelled = world.cancel(&far, slot);
        cancelled.map(drop).map_err(|e| Unavailable(e.to_string()))
    }

    fn retry(&self, task_run: &str) -> Result<(), Unavailable> {
        self.up()?;
        if self.vanish_on_retry.get() {
            self.runs.borrow_mut().remove(task_run);
        }
        self.known(task_run)?;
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

    /// 묶음을 맡을 머신이 있는 마스터.
    pub fn with_a_machine() -> Self {
        let mut world = Self::new();
        world.tasks.far = Some(Box::new(RefCell::new(Self::new())));
        world
    }

    /// 묶음을 맡은 실행의 id.
    pub fn far_run(&mut self, run: &str, slot: &str) -> String {
        let task_run = self.view(run).bundles[slot].task_run.clone();
        let runs = self.tasks.runs.borrow();
        let entrusted = runs[&task_run.expect("entrusted")].entrusted.clone();
        entrusted.expect("entrusted").run_id
    }

    /// 끝나지 않은 자리를 모두 취소한다.
    fn cancel_all(&mut self, run: &str) {
        for (id, rec) in self.view(run).slots {
            let given = self.view(run).slot(&id).is_some_and(Slot::is_given);
            if !given && !rec.state.is_terminal() && !self.state(run, &id).is_terminal() {
                self.cancel_for(run, &id, CancelCause::Stopped)
                    .expect("cancel");
            }
        }
    }

    /// 자리를 취소한다. 다른 머신에 맡긴 자리면 그 머신에서 취소하고 보고를 옮긴다.
    pub fn cancel(&mut self, run: &str, slot: &str) -> Result<Report, Error> {
        self.cancel_for(run, slot, CancelCause::Requested)
    }

    pub fn cancel_for(
        &mut self,
        run: &str,
        slot: &str,
        cause: CancelCause,
    ) -> Result<Report, Error> {
        match self.engine().cancel_slot(run, slot, cause)? {
            Cancel::Done(report) => Ok(report),
            Cancel::There(task_run) => {
                self.tasks.cancel_slot(&task_run, slot)?;
                self.engine().run_finished(&task_run)
            }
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

    /// 자리의 task 실행이 취소로 끝난다.
    pub fn stopped(&mut self, run: &str, slot: &str) -> Report {
        self.end(run, slot, TaskRunState::Cancelled, None)
    }

    pub fn fail(&mut self, run: &str, slot: &str) -> Report {
        self.end(run, slot, TaskRunState::Failed, None)
    }

    pub fn retry(&mut self, run: &str, slot: &str) -> Result<Report, Error> {
        self.retry_with(run, slot, json!({}))
    }

    /// 앞 자리의 출력을 손으로 넣어 다시 돌린다.
    pub fn retry_with(&mut self, run: &str, slot: &str, outputs: Value) -> Result<Report, Error> {
        let outputs = outputs.as_object().expect("outputs");
        let mut report = Report::default();
        let retried = self.engine().retry_slot(run, slot, outputs, &mut report);
        retried.map(|()| report)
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
