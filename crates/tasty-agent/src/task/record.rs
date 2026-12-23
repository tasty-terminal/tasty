//! [`Task`] 의 역직렬화 표현.
//!
//! 결과의 typed 값은 wire 형식만으로 int64 와 string 을 구별할 수 없어 스키마가 있어야
//! 읽을 수 있다. 같은 레코드의 계약에서 출력 스키마를 얻어 [`TypedResult::from_wire`] 로
//! 읽는다. 직렬화는 [`Task`] 의 필드 그대로다. 필드와 serde 속성은 [`Task`] 와 1:1 이며,
//! 변환이 모든 필드를 구조 분해와 리터럴로 나열하므로 한쪽에만 필드를 추가하면
//! 컴파일되지 않는다.

use serde::Deserialize;

use super::binding::{InputSnapshot, InputSnapshotWire};
use super::contract::TypedResultWire;
use super::{
    Task, TaskAttempt, TaskCommand, TaskContract, TaskId, TaskResult, TaskState, TypedResult,
    WorkspaceId,
};

#[derive(Deserialize)]
pub(crate) struct TaskWire {
    id: TaskId,
    workspace_id: WorkspaceId,
    name: String,
    command: TaskCommand,
    state: TaskState,
    created_at: u64,
    #[serde(default)]
    started_at: Option<u64>,
    #[serde(default)]
    finished_at: Option<u64>,
    #[serde(default)]
    result: Option<TaskResult>,
    #[serde(default)]
    metadata: serde_json::Value,
    contract: TaskContract,
    #[serde(default)]
    typed_result: Option<TypedResultWire>,
    #[serde(default)]
    input_snapshot: Option<InputSnapshotWire>,
    #[serde(default)]
    accepted: Option<super::contract::AcceptedResponse>,
    #[serde(default)]
    report_token: Option<super::report::ReportToken>,
    #[serde(default)]
    attempt: Option<TaskAttempt>,
    #[serde(default)]
    unconfirmed: Vec<super::UnconfirmedAttempt>,
    run: Box<super::task_run::RunOrigin>,
}

impl TryFrom<TaskWire> for Task {
    type Error = String;

    fn try_from(wire: TaskWire) -> Result<Self, String> {
        let TaskWire {
            id,
            workspace_id,
            name,
            command,
            state,
            created_at,
            started_at,
            finished_at,
            result,
            metadata,
            contract,
            typed_result,
            input_snapshot,
            accepted,
            report_token,
            attempt,
            unconfirmed,
            run,
        } = wire;
        let input_snapshot = input_snapshot
            .map(|s| InputSnapshot::from_wire(s, &contract.defs(), &contract.input_schema()))
            .transpose()
            .map_err(|e| format!("task {id}: stored input: {e}"))?;
        let typed_result = typed_result
            .map(|r| TypedResult::from_wire(r, &contract.defs(), &contract.output_schema(&command)))
            .transpose()
            .map_err(|e| format!("task {id}: stored output: {e}"))?;
        Ok(Task {
            id,
            workspace_id,
            name,
            command,
            state,
            created_at,
            started_at,
            finished_at,
            result,
            metadata,
            contract,
            typed_result,
            input_snapshot,
            accepted,
            report_token,
            attempt,
            unconfirmed,
            run,
        })
    }
}
