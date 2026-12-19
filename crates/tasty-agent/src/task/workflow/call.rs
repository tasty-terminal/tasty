//! Local workflow calls use a persisted poll handle. Only the store creates child runs.
use crate::TaskCommand;
use crate::task::route::Condition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::num::NonZeroUsize;

pub const METHOD: &str = "workflow.call";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parent {
    pub run_id: String,
    pub task_id: String,
    pub attempt_id: String,
    pub index: usize,
}

/// 실행기가 기억하는 완료 위치. 재시작 때 저장된 자식 연결에서 다시 채운다.
#[derive(Clone, Default)]
pub struct Progress {
    pub(crate) attempt: String,
    pub(crate) done: std::collections::BTreeSet<usize>,
    pub started: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Call {
    pub definition: Value,
    pub job: String,
    pub repeat: Option<Repeat>,
    pub foreach: Option<Each>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repeat {
    pub until: Condition,
    pub max_iterations: NonZeroUsize,
    pub previous: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Each {
    pub field: String,
    pub item: String,
    pub concurrency: Option<NonZeroUsize>,
    #[serde(default)]
    pub collect: Collect,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Collect {
    #[default]
    Strict,
    Settled,
    References,
}

impl Call {
    pub fn read(command: &TaskCommand) -> Result<Option<Self>, String> {
        let TaskCommand::Custom {
            ipc_method, params, ..
        } = command
        else {
            return Ok(None);
        };
        if ipc_method != METHOD {
            return Ok(None);
        }
        let call: Self = serde_json::from_value(params.clone()).map_err(|e| e.to_string())?;
        if call.repeat.is_some() && call.foreach.is_some() {
            return Err("use a nested workflow to combine repeat and foreach".into());
        }
        Ok(Some(call))
    }
}

pub(crate) fn rewrite(workflow: &mut Value) -> Result<(), super::declared::Located> {
    for (i, job) in workflow
        .get_mut("jobs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .enumerate()
    {
        for (j, task) in job
            .pointer_mut("/graph/tasks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if task.pointer("/command/kind").and_then(Value::as_str) != Some("workflow") {
                continue;
            }
            let at = format!("/jobs/{i}/graph/tasks/{j}");
            if task.get("input_mapping").is_some() || task.get("postprocess").is_some() {
                return Err((
                    "workflow calls pass their inputs and job result directly".into(),
                    at,
                ));
            }
            let mut params = task["command"].take();
            params.as_object_mut().unwrap().remove("kind");
            task["command"] = json!({"kind":"custom","ipc_method":METHOD,"params":params});
        }
    }
    Ok(())
}
