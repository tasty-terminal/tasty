//! workflow 실행의 저장 레코드. 실행 머리 하나와 job 마다 job 레코드 하나다.
//!
//! 머리는 job 목록·`needs`·시작 조건·그래프 id 와 실행 상태만 싣는다(task 정의는 각 task 레코드에
//! 있다). job 레코드는 job 상태와 판정 결과(연 시각, 시작하지 않은 이유, 결과 문서)를 싣는다.
//! "그래프가 열렸다"의 정본은 그래프 활성화 레코드이고 job 레코드의 `active` 는 표시용 사본이다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_memory::{ListOpts, MemoryStorage, MemoryValue, Scope};
use tasty_utils::id::WorkspaceId;

use super::run::{
    JOB_KEY_PREFIX, JOB_RECORD_FORMAT, JobState, RUN_KEY_PREFIX, RUN_RECORD_FORMAT, ResultSource,
    StartWhen,
};
use crate::task::GraphDurability;
use crate::{AgentError, Result};

/// 실행 상태. 모든 job 이 종결이면 `finished` 다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Open,
    Finished,
}

/// 실행 머리 레코드.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunHead {
    pub record_format: String,
    pub run_id: String,
    /// 이 실행의 task 를 실행할 workspace. 기록은 workspace 밖에 있고 이 값은 지정일 뿐이다.
    pub workspace_id: WorkspaceId,
    pub name: Option<String>,
    pub created_at: u64,
    pub durability: GraphDurability,
    /// 제출 요청의 멱등 키. 응답을 잃은 호출자가 실행을 찾는 데 쓴다.
    pub request_key: Option<String>,
    /// 제출 때 검증한 workflow 입력 값(기본값 적용). 입력 선언이 없으면 싣지 않는다.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub inputs: serde_json::Value,
    pub state: RunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    pub jobs: Vec<HeadJob>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<super::call::Parent>,
    /// Attempt id to child runs, in item or iteration order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub children: BTreeMap<String, Vec<String>>,
}

/// 머리에 싣는 job 정의 요약. 모르는 필드는 버린다: 0.15.2 가 쓴 머리에는 지금은 없는
/// `resources` 가 있을 수 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadJob {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub graph_id: String,
    /// 결과 문서의 출력 이름과 그 source task 출력 위치.
    pub result: BTreeMap<String, ResultSource>,
}

/// job 레코드.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRecord {
    pub record_format: String,
    pub run_id: String,
    pub job_id: String,
    pub graph_id: String,
    pub state: JobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// 시작 조건이 거짓이라 열지 않았을 때 막은 job 과 그 상태.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_started: Option<NotStarted>,
    /// 종결 때 굳힌 결과 문서.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

/// 시작하지 않은 이유.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotStarted {
    pub blocking: Vec<Blocking>,
}

/// 시작 조건을 거짓으로 만든 선행 job 하나.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocking {
    pub job: String,
    pub state: JobState,
}

impl JobRecord {
    pub fn pending(run_id: &str, job_id: &str, graph_id: &str) -> Self {
        Self {
            record_format: JOB_RECORD_FORMAT.to_string(),
            run_id: run_id.to_string(),
            job_id: job_id.to_string(),
            graph_id: graph_id.to_string(),
            state: JobState::Pending,
            opened_at: None,
            finished_at: None,
            not_started: None,
            result: None,
        }
    }
}

pub fn run_key(run_id: &str) -> Result<String> {
    crate::component_key(RUN_KEY_PREFIX, "workflow run id", run_id)
}

pub fn job_key(run_id: &str, job_id: &str) -> Result<String> {
    crate::component_key(
        JOB_KEY_PREFIX,
        "workflow job",
        &format!("{run_id}.{job_id}"),
    )
}

fn decode<T: serde::de::DeserializeOwned>(
    value: MemoryValue,
    label: &str,
    format: &str,
) -> Result<T> {
    let MemoryValue::Json(v) = value else {
        return Err(AgentError::UnreadableRecord(format!("{label} is not json")));
    };
    let found = v.get("record_format").and_then(|f| f.as_str());
    if found != Some(format) {
        return Err(AgentError::UnreadableRecord(format!(
            "{label} has unsupported record_format {found:?} (supported: {format})"
        )));
    }
    Ok(serde_json::from_value(v)?)
}

pub fn read_head(
    mem: &dyn MemoryStorage,
    ws: WorkspaceId,
    run_id: &str,
) -> Result<Option<RunHead>> {
    Ok(locate_head(mem, run_id)?.filter(|head| head.workspace_id == ws))
}

/// 실행 id 만으로 머리를 찾는다. 실행 id 는 호스트 전체에서 하나다.
pub fn locate_head(mem: &dyn MemoryStorage, run_id: &str) -> Result<Option<RunHead>> {
    match mem.get(&Scope::Global, &run_key(run_id)?)? {
        Some(e) => decode(e.value, &e.key, RUN_RECORD_FORMAT).map(Some),
        None => Ok(None),
    }
}

pub fn read_job(mem: &dyn MemoryStorage, run_id: &str, job_id: &str) -> Result<Option<JobRecord>> {
    match mem.get(&Scope::Global, &job_key(run_id, job_id)?)? {
        Some(e) => decode(e.value, &e.key, JOB_RECORD_FORMAT).map(Some),
        None => Ok(None),
    }
}

/// workspace 의 실행 머리 목록. 머리 하나를 읽지 못해도 나머지는 그대로 돌려준다.
#[derive(Debug, Default)]
pub struct HeadList {
    /// 읽은 머리.
    pub heads: Vec<RunHead>,
    /// 읽지 못한 머리.
    pub broken: Vec<BrokenHead>,
}

/// 읽지 못한 실행 머리.
#[derive(Debug)]
pub struct BrokenHead {
    pub run_id: String,
    /// [`read_head`] 가 같은 머리에서 내는 것과 같은 오류.
    pub error: AgentError,
    /// 해석하지 못한 레코드에 남은 `request_key`. 바깥 `None` 은 알 수 없다는 뜻이다.
    request_key: Option<Option<String>>,
}

impl BrokenHead {
    /// 이 키로 접수한 실행일 수 있는가. 다른 키로 접수했거나 키 없이 접수한 것이 레코드에 남아 있으면 아니다.
    pub fn may_have_key(&self, key: &str) -> bool {
        self.request_key
            .as_ref()
            .is_none_or(|kept| kept.as_deref() == Some(key))
    }
}

/// 해석하지 못한 레코드의 `request_key`. 문자열이나 null 이 아니면 알 수 없다.
fn kept_request_key(value: &MemoryValue) -> Option<Option<String>> {
    let MemoryValue::Json(record) = value else {
        return None;
    };
    match record.get("request_key")? {
        serde_json::Value::Null => Some(None),
        serde_json::Value::String(key) => Some(Some(key.clone())),
        _ => None,
    }
}

/// 해석하지 못한 레코드에 남은 workspace 지정. 수가 아니면 알 수 없다.
fn kept_workspace(value: &MemoryValue) -> Option<WorkspaceId> {
    let MemoryValue::Json(record) = value else {
        return None;
    };
    WorkspaceId::try_from(record.get("workspace_id")?.as_u64()?).ok()
}

/// 그 workspace 를 지정한 실행 머리 전체. 깨진 머리는 [`HeadList::broken`] 에 따로 둬서 호출자가 그
/// 실행만의 오류로 다루고 다른 실행은 계속 처리하게 한다. 지정을 읽을 수 없는 깨진 머리는 어느
/// workspace 에서나 그 실행의 오류로 보인다.
pub fn list_heads(mem: &dyn MemoryStorage, ws: WorkspaceId) -> Result<HeadList> {
    list_heads_where(mem, |of| of.is_none_or(|of| of == ws))
}

/// 이 호스트의 실행 머리 전체.
pub fn list_all_heads(mem: &dyn MemoryStorage) -> Result<HeadList> {
    list_heads_where(mem, |_| true)
}

fn list_heads_where(
    mem: &dyn MemoryStorage,
    keep: impl Fn(Option<WorkspaceId>) -> bool,
) -> Result<HeadList> {
    let rows = mem.list(
        &Scope::Global,
        &ListOpts {
            prefix: Some(RUN_KEY_PREFIX.to_string()),
            ..Default::default()
        },
    )?;
    let mut out = HeadList::default();
    for e in rows {
        let run_id = e
            .key
            .strip_prefix(RUN_KEY_PREFIX)
            .unwrap_or(&e.key)
            .to_string();
        let request_key = kept_request_key(&e.value);
        let designated = kept_workspace(&e.value);
        match decode::<RunHead>(e.value, &e.key, RUN_RECORD_FORMAT) {
            Ok(head) if keep(Some(head.workspace_id)) => out.heads.push(head),
            Ok(_) => {}
            Err(_) if !keep(designated) => {}
            Err(error) => out.broken.push(BrokenHead {
                run_id,
                error,
                request_key,
            }),
        }
    }
    Ok(out)
}

pub fn put_record<T: Serialize>(
    mem: &mut dyn MemoryStorage,
    owner: &str,
    key: &str,
    record: &T,
) -> Result<()> {
    mem.put(
        owner,
        &Scope::Global,
        key,
        &MemoryValue::Json(serde_json::to_value(record)?),
        &Default::default(),
    )?;
    Ok(())
}
