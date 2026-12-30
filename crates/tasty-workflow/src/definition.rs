//! 정의의 형식과 읽기. 직접 적은 task 를 꺼낸 뒤의 모양이라 자리는 task id 나 하위 호출만 갖는다.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tasty_contract::types::TypeSchema;

use crate::binding::{InputBinding, SourceRead, escape};
use crate::call::CallDef;
use crate::error::DefinitionError;
use crate::given::Given;
use crate::transition::Transitions;

pub(crate) const CONTRACT_VERSION: u64 = 2;

/// 읽은 정의.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub name: Option<String>,
    /// 저장한 정의를 구분하는 이름표. 실행에는 쓰지 않는다.
    pub version: Option<String>,
    /// 제출받은 머신에서만 돈다. 그 머신에 묶인 값과 연결을 쓸 수 있다.
    pub local: bool,
    pub answerer: Option<String>,
    /// 실행 입력 선언이 참조하는 이름 있는 타입.
    pub types: BTreeMap<String, TypeSchema>,
    /// 실행 입력의 선언(이름 → object 필드 선언).
    pub inputs: Map<String, Value>,
    pub jobs: Vec<JobDef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobDef {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub slots: Vec<SlotDef>,
    pub result: BTreeMap<String, ResultSource>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDef {
    pub id: String,
    pub work: WorkDef,
    pub depends_on: Vec<String>,
    /// 이 자리와 같은 머신에서 돌아야 하는 앞 자리. 순서는 만들지 않는다.
    pub same_machine_as: Option<String>,
    pub on_failure: OnFailure,
    pub bindings: BTreeMap<String, InputBinding>,
    pub transitions: Option<Transitions>,
    /// 맡긴 쪽이 이 자리의 출력을 읽는다. 맡은 실행의 정의에만 있다.
    pub read_outside: bool,
}

/// 자리가 하는 일.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkDef {
    /// task id.
    Task(String),
    /// 다른 workflow 를 부른다.
    Call(Box<CallDef>),
    /// 여기서 돌지 않고 결과만 받는다. 맡은 실행의 정의에만 있다.
    Given(Given),
}

/// 뒤 job 의 시작 조건. `needs` 가 모두 끝난 뒤에 판정한다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartWhen {
    /// 모두 성공해야 연다.
    #[default]
    AllSucceeded,
    /// 결과와 관계없이 연다.
    AllFinished,
}

/// job 결과 하나를 채울 자리와 그 값의 위치.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultSource {
    pub from_task: String,
    #[serde(default, skip_serializing_if = "SourceRead::is_output")]
    pub read: SourceRead,
    #[serde(default)]
    pub pointer: String,
}

/// `abort`·`continue_downstream` 은 앞 자리가 실패했을 때 이 자리가 어떻게 할지이고, `fallback` 은 이
/// 자리 자신이 실패했을 때 대신할 자리다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OnFailure {
    /// 앞 자리가 실패하면 건너뛴다.
    #[default]
    Abort,
    /// 앞 자리가 실패해도 진행한다.
    ContinueDownstream,
    /// `task` 는 이 자리가 실패해야만 도는 자리의 id 다.
    Fallback { task: String },
}

const TOP_KEYS: &[&str] = &[
    "contract_version",
    "name",
    "version",
    "local",
    "answerer",
    "types",
    "inputs",
    "jobs",
];
const JOB_KEYS: &[&str] = &["id", "needs", "start_when", "graph", "result"];
const SLOT_KEYS: &[&str] = &[
    "id",
    "task",
    "call",
    "depends_on",
    "same_machine_as",
    "on_failure",
    "bindings",
    "transitions",
];

/// 맡은 실행의 정의에서만 받는 자리의 키.
const READ_OUTSIDE_KEY: &str = "read_outside";

/// 결과만 받는 자리의 키.
const GIVEN_KEYS: &[&str] = &["id", "given", "on_failure"];

type Parsed<T> = Result<T, DefinitionError>;

/// 정해진 키만 갖는 object. 값마다 자기 위치로 오류를 낸다.
struct Fields<'v> {
    map: &'v Map<String, Value>,
    at: String,
}

impl<'v> Fields<'v> {
    fn new(value: &'v Value, at: &str, what: &str, keys: &[&str]) -> Parsed<Self> {
        let Some(map) = value.as_object() else {
            return Err(DefinitionError::new(
                format!("{what} must be an object"),
                at,
            ));
        };
        if let Some(key) = map.keys().find(|k| !keys.contains(&k.as_str())) {
            return Err(DefinitionError::new(
                format!(
                    "unknown field `{key}` in {what}, expected one of {}",
                    keys.join(", ")
                ),
                format!("{at}/{}", escape(key)),
            ));
        }
        Ok(Self {
            map,
            at: at.to_string(),
        })
    }

    fn optional<T: DeserializeOwned>(&self, key: &str) -> Parsed<Option<T>> {
        self.map.get(key).map_or(Ok(None), |v| {
            read(v, &format!("{}/{}", self.at, escape(key))).map(Some)
        })
    }

    fn required<T: DeserializeOwned>(&self, key: &str) -> Parsed<T> {
        self.optional(key)?
            .ok_or_else(|| DefinitionError::new(format!("missing field `{key}`"), &self.at))
    }

    /// 이름 → 값 표. 값 하나가 틀리면 그 이름의 위치로 오류를 낸다.
    fn table<T: DeserializeOwned>(&self, key: &str) -> Parsed<BTreeMap<String, T>> {
        let at = format!("{}/{key}", self.at);
        match self.map.get(key) {
            None => Ok(BTreeMap::new()),
            Some(Value::Object(m)) => m
                .iter()
                .map(|(name, v)| Ok((name.clone(), read(v, &format!("{at}/{}", escape(name)))?)))
                .collect(),
            Some(_) => Err(DefinitionError::new(
                format!("'{key}' must be an object"),
                at,
            )),
        }
    }
}

pub(crate) fn read<T: DeserializeOwned>(value: &Value, at: &str) -> Parsed<T> {
    serde_json::from_value(value.clone()).map_err(|e| DefinitionError::new(e.to_string(), at))
}

impl Definition {
    /// 직접 적은 task 를 꺼낸 정의를 읽는다. 모르는 키는 그 위치와 함께 거절한다.
    pub fn from_json(value: &Value) -> Parsed<Self> {
        Self::read(value, read_slot)
    }

    /// 다른 곳의 실행이 맡긴 정의를 읽는다. 결과만 받는 자리([`Given`])와, 출력을 맡긴 쪽이 읽는다는 표지도
    /// 받는다. 하위 호출의 정의에는 둘 수 없다.
    pub(crate) fn entrusted(value: &Value) -> Parsed<Self> {
        Self::read(value, |slot, at| match slot.get("given") {
            Some(_) => read_given(slot, at),
            None => read_entrusted_slot(slot, at),
        })
    }

    fn read(value: &Value, slot: fn(&Value, &str) -> Parsed<SlotDef>) -> Parsed<Self> {
        let top = Fields::new(value, "", "a workflow", TOP_KEYS)?;
        let version: u64 = top.required("contract_version")?;
        if version != CONTRACT_VERSION {
            return Err(DefinitionError::new(
                format!("unsupported contract_version {version} (supported: {CONTRACT_VERSION})"),
                "/contract_version",
            ));
        }
        let answerer = top.optional::<String>("answerer")?;
        if let Some(role) = &answerer {
            crate::plan::check_answerer(role).map_err(|e| DefinitionError::new(e, "/answerer"))?;
        }
        let jobs: Vec<Value> = top.required("jobs")?;
        Ok(Self {
            name: top.optional("name")?.flatten(),
            version: top.optional("version")?.flatten(),
            answerer,
            local: top.optional("local")?.unwrap_or_default(),
            types: top.table("types")?,
            inputs: top.optional("inputs")?.unwrap_or_default(),
            jobs: jobs
                .iter()
                .enumerate()
                .map(|(i, j)| read_job(j, &format!("/jobs/{i}"), slot))
                .collect::<Parsed<_>>()?,
        })
    }
}

fn read_job(value: &Value, at: &str, slot: fn(&Value, &str) -> Parsed<SlotDef>) -> Parsed<JobDef> {
    let job = Fields::new(value, at, "a job", JOB_KEYS)?;
    let graph: Value = job.required("graph")?;
    let graph = Fields::new(&graph, &format!("{at}/graph"), "a job graph", &["tasks"])?;
    let slots: Vec<Value> = graph.required("tasks")?;
    Ok(JobDef {
        id: job.required("id")?,
        needs: job.optional("needs")?.unwrap_or_default(),
        start_when: job.optional("start_when")?.unwrap_or_default(),
        slots: slots
            .iter()
            .enumerate()
            .map(|(i, s)| slot(s, &format!("{at}/graph/tasks/{i}")))
            .collect::<Parsed<_>>()?,
        result: job.table("result")?,
    })
}

fn read_slot(value: &Value, at: &str) -> Parsed<SlotDef> {
    slot_def(&Fields::new(value, at, "a job task", SLOT_KEYS)?)
}

fn read_entrusted_slot(value: &Value, at: &str) -> Parsed<SlotDef> {
    let keys = [SLOT_KEYS, &[READ_OUTSIDE_KEY]].concat();
    let slot = Fields::new(value, at, "a job task", &keys)?;
    Ok(SlotDef {
        read_outside: slot.optional(READ_OUTSIDE_KEY)?.unwrap_or_default(),
        ..slot_def(&slot)?
    })
}

fn slot_def(slot: &Fields<'_>) -> Parsed<SlotDef> {
    let at = &slot.at;
    let task: Option<String> = slot.optional("task")?;
    let call = match slot.map.get("call") {
        None => None,
        Some(v) => Some(CallDef::from_json(v, &format!("{at}/call"))?),
    };
    let work = match (task, call) {
        (Some(id), None) => WorkDef::Task(id),
        (None, Some(call)) => WorkDef::Call(Box::new(call)),
        _ => {
            return Err(DefinitionError::new(
                "a job task names a stored task with 'task' or another workflow with 'call'",
                at,
            ));
        }
    };
    Ok(SlotDef {
        id: slot.required("id")?,
        work,
        depends_on: slot.optional("depends_on")?.unwrap_or_default(),
        same_machine_as: slot.optional("same_machine_as")?,
        on_failure: slot.optional("on_failure")?.unwrap_or_default(),
        bindings: slot.table("bindings")?,
        transitions: slot.optional("transitions")?.flatten(),
        read_outside: false,
    })
}

fn read_given(value: &Value, at: &str) -> Parsed<SlotDef> {
    let slot = Fields::new(value, at, "a given task", GIVEN_KEYS)?;
    Ok(SlotDef {
        id: slot.required("id")?,
        work: WorkDef::Given(slot.required("given")?),
        depends_on: Vec::new(),
        same_machine_as: None,
        on_failure: slot.optional("on_failure")?.unwrap_or_default(),
        bindings: BTreeMap::new(),
        transitions: None,
        read_outside: false,
    })
}
