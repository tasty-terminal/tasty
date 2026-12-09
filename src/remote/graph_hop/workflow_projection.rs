//! Only fields used to draw workflows cross the holder stream. This data cannot dispatch or complete a task.
use serde_json::{Value, json};
use tasty_agent::{Task, TaskCommand};
use tasty_ipc::graph_hop::{Gap, MAX_BYTES, MAX_NODES};

fn card(task: &Task) -> Value {
    let cmd = match &task.command {
        TaskCommand::Run {
            command,
            workspace_id,
            ..
        } => json!({"kind":"run","command":command,"workspace_id":workspace_id}),
        TaskCommand::Custom { ipc_method, .. } => json!({"kind":"custom","ipc_method":ipc_method}),
        TaskCommand::Reduce { inputs, .. } => {
            json!({"kind":"reduce","inputs":inputs,"strategy":{"kind":"all"}})
        }
        TaskCommand::WaitBarrier { .. } => {
            json!({"kind":"wait_barrier","name":task.barrier_name()})
        }
        TaskCommand::Agent {
            provider,
            workspace_id,
            ..
        } => {
            json!({"kind":"agent","provider":provider,"workspace_id":workspace_id,"session":{"kind":"existing","surface_id":0},"instruction":""})
        }
    };
    let mut metadata = serde_json::Map::new();
    for k in ["workflow", "workflow_name", "fallback_of"] {
        if let Some(v) = task.metadata.get(k).and_then(Value::as_str) {
            metadata.insert(k.into(), v.into());
        }
    }
    let contract = task.contract.as_ref().map(|c| {
        let bindings = c
            .bindings
            .iter()
            .filter(|(_, b)| !b.sources().is_empty())
            .collect::<std::collections::BTreeMap<_, _>>();
        // Edge layout reads case targets and the chosen case indices, never the decision operands.
        let transitions = c.transitions.as_ref().map(|tr| {
            let mut tr = tr.clone();
            for case in &mut tr.cases {
                case.when = tasty_agent::task::route::Condition::All(Vec::new());
            }
            tr
        });
        json!({"contract_version":c.contract_version,"bindings":bindings,"transitions":transitions})
    });
    let attempt=task.attempt.as_ref().map(|a|{
        let post=a.postprocess.as_ref().map(|p|json!({"execution":{},"main_digest":"","phase":p.phase}));
        json!({"id":"","number":a.number,"started_at":a.started_at,"agent":a.agent,"postprocess":post})
    });
    json!({"id":task.id,"workspace_id":task.workspace_id,"name":task.name,"command":cmd,"depends_on":task.depends_on,
        "state":task.state,"created_at":task.created_at,"started_at":task.started_at,"finished_at":task.finished_at,"result":task.result,
        "on_failure":task.on_failure,"metadata":metadata,"reserved_for_fallback":task.reserved_for_fallback,"contract":contract,
        "graph_id":task.graph_id,"attempt":attempt,"route":task.route,"skip":task.skip,"created_by_surface":task.created_by_surface})
}
pub(super) fn tasks(tasks: &[Task]) -> Result<Value, Gap> {
    if tasks.len() > MAX_NODES {
        return Err(Gap::Limit);
    }
    let mut rows = Vec::with_capacity(tasks.len());
    let mut budget = MAX_BYTES;
    for t in tasks {
        let row = card(t);
        let bytes = serde_json::to_vec(&row).map_err(|_| Gap::Malformed)?.len();
        budget = budget.checked_sub(bytes).ok_or(Gap::Limit)?;
        rows.push(row);
    }
    Ok(Value::Array(rows))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_arguments_and_report_credentials_are_absent_from_remote_cards() {
        let task:Task=serde_json::from_value(json!({"id":"t-x","name":"test","workspace_id":7,"state":{"kind":"ready"},"created_at":1,"command":{"kind":"custom","ipc_method":"test.read","params":{"private":"internal-value"}},"metadata":{"workflow":"test","unrelated":"internal-value"}})).unwrap();
        let row = card(&task);
        assert!(!row.to_string().contains("internal-value"));
        assert!(row.get("report_token").is_none());
        let back: Task = serde_json::from_value(row).unwrap();
        assert_eq!(back.metadata["workflow"], "test");
        assert_eq!(
            tasty_agent::group_tasks_into_workflows(&[back])[0].id,
            "m:test"
        );
    }
}
