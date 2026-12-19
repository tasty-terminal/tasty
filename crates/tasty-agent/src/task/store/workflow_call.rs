//! Resolve a child definition once for type checking. At runtime only a persisted parent
//! attempt can start a child. The child and both links are written as one atomic batch.
use super::{
    TaskStore,
    workflow_submit::{result_types, workflow_error},
};
use crate::task::types::{FieldSchema, TypeDefs, TypeKind, TypeSchema};
use crate::task::workflow::{
    call::{Call, Collect, Parent, Progress},
    record::{self, RunHead, RunState},
    run::{self, JobState, WorkflowSpec},
    staged::StagedMemory,
};
use crate::task::{Task, TaskGraphSpec, TaskId, TaskState, binding, route};
use crate::{AgentError, Result};
use serde_json::{Value, json};

fn child_item_schema(mut doc: TypeSchema, mode: Collect) -> TypeSchema {
    let TypeKind::Object { fields } = &mut doc.kind else {
        unreachable!("job document")
    };
    let required = |schema| FieldSchema {
        schema,
        optional: false,
        default: None,
    };
    fields.insert("index".into(), required(TypeSchema::int64()));
    for key in ["run_id", "job_id", "job_state"] {
        fields.insert(key.into(), required(TypeSchema::string()));
    }
    fields.insert(
        "errors".into(),
        required(TypeSchema::new(TypeKind::List {
            items: Box::new(TypeSchema::json()),
            max_len: None,
        })),
    );
    if mode == Collect::References {
        fields.remove("outputs");
    }
    doc
}

fn nested_error(error: AgentError, loc: &str) -> AgentError {
    match error {
        AgentError::TypeContract(mut failure) => {
            let path = failure.location.take().unwrap_or_default();
            failure.location = Some(format!("{loc}/definition{path}"));
            AgentError::TypeContract(failure)
        }
        other => workflow_error(other.to_string(), format!("{loc}/definition")),
    }
}

fn invalid(msg: impl Into<String>) -> AgentError {
    AgentError::InvalidArgument(msg.into())
}

// A child can give its local type names different meanings from the parent's.
fn inline_types(schema: &mut TypeSchema, defs: &TypeDefs) -> Result<()> {
    if matches!(schema.kind, TypeKind::Ref(_)) {
        let resolved = defs.resolve(schema).map_err(|e| invalid(e.to_string()))?;
        *schema = TypeSchema {
            kind: resolved.kind.clone(),
            nullable: resolved.nullable,
        };
    }
    // Job fields can be absent. JSON and unit already admit null, and their wire
    // schema rejects a redundant nullable flag (including through a local ref).
    if matches!(schema.kind, TypeKind::Json | TypeKind::Unit) {
        schema.nullable = false;
    }
    match &mut schema.kind {
        TypeKind::Object { fields } => {
            for f in fields.values_mut() {
                inline_types(&mut f.schema, defs)?
            }
        }
        TypeKind::List { items, .. } => inline_types(items, defs)?,
        _ => {}
    }
    Ok(())
}

pub(super) fn check_repeat_conditions(tasks: &[Task], at: &str) -> Result<()> {
    for (i, task) in tasks.iter().enumerate() {
        if let Some(repeat) = Call::read(&task.command)
            .map_err(invalid)?
            .and_then(|c| c.repeat)
        {
            route::check_condition(
                task,
                &repeat.until,
                &format!("{at}/graph/tasks/{i}/command/repeat/until"),
                &|_| None,
            )
            .map_err(|e| AgentError::TypeContract(Box::new(e)))?;
        }
    }
    Ok(())
}

fn check_call_inputs(
    call: &Call,
    source: Option<&TypeSchema>,
    parent: &TypeDefs,
    child: &WorkflowSpec,
) -> std::result::Result<(), String> {
    let mut fields = match source {
        None => Default::default(),
        Some(input) => match parent.resolve(input).map_err(|e| e.to_string())?.kind {
            TypeKind::Object { fields } => fields.clone(),
            TypeKind::Unit => Default::default(),
            _ => return Err("workflow input must be an object".into()),
        },
    };
    if let Some(each) = &call.foreach {
        let list = fields
            .remove(&each.field)
            .ok_or_else(|| format!("unknown foreach field {}", each.field))?;
        let TypeKind::List { items, .. } = parent
            .resolve(&list.schema)
            .map_err(|e| e.to_string())?
            .kind
        else {
            return Err(format!("foreach field {} must be a list", each.field));
        };
        fields.insert(
            each.item.clone(),
            FieldSchema {
                schema: *items.clone(),
                optional: false,
                default: None,
            },
        );
    }
    let target = TypeSchema::from_json(&json!({"type":"object","fields":child.inputs}))
        .map_err(|e| e.to_string())?;
    let child_defs = TypeDefs::new(child.types.clone());
    crate::task::types::check_assignable(
        parent,
        &TypeSchema::new(TypeKind::Object { fields }),
        &child_defs,
        &target,
    )
    .map_err(|e| e.to_string())?;
    if let Some(previous) = call.repeat.as_ref().and_then(|r| r.previous.as_ref())
        && !child.inputs.contains_key(previous)
    {
        return Err(format!("unknown previous result input {previous}"));
    }
    Ok(())
}

impl TaskStore<'_> {
    pub(super) fn prepare_calls(
        &self,
        ws: u32,
        now: u64,
        graph: &mut TaskGraphSpec,
        at: &str,
        existing: &[Task],
    ) -> Result<()> {
        for (i, task) in graph.tasks.iter_mut().enumerate() {
            let loc = format!("{at}/graph/tasks/{i}/command");
            let Some(call) = Call::read(&task.command).map_err(|e| workflow_error(e, &loc))? else {
                continue;
            };
            let spec =
                WorkflowSpec::from_json(&call.definition).map_err(|e| nested_error(e, &loc))?;
            check_call_inputs(
                &call,
                task.input_schema.as_ref(),
                &TypeDefs::new(graph.types.clone()),
                &spec,
            )
            .map_err(|e| {
                workflow_error(
                    format!("child input: {e}"),
                    format!("{at}/graph/tasks/{i}/input_schema"),
                )
            })?;
            let defs = TypeDefs::new(spec.types.clone());
            let plan = self
                .plan_definition(ws, spec, now, true, existing)
                .map_err(|e| nested_error(e, &loc))?;
            let job = plan.jobs.iter().find(|j| j.id == call.job).ok_or_else(|| {
                workflow_error(
                    format!("no such child job: {}", call.job),
                    format!("{loc}/job"),
                )
            })?;
            let mut schema =
                run::result_doc_type(result_types(&job.graph.tasks, &job.result, &loc)?);
            inline_types(&mut schema, &defs)?;
            if call.repeat.is_some()
                && let TypeKind::Object { fields } = &mut schema.kind
            {
                fields.insert(
                    "exhausted".into(),
                    FieldSchema {
                        schema: TypeSchema::new(TypeKind::Boolean),
                        optional: false,
                        default: None,
                    },
                );
            }
            if let Some(each) = &call.foreach {
                if each.collect != Collect::Strict {
                    schema = child_item_schema(schema, each.collect);
                }
                schema = TypeSchema::new(TypeKind::List {
                    items: Box::new(schema),
                    max_len: None,
                });
            }
            if task.output_schema.is_some() {
                return Err(workflow_error(
                    "workflow calls derive their output schema from the child job",
                    format!("{at}/graph/tasks/{i}/output_schema"),
                ));
            }
            task.output_schema = Some(schema);
        }
        Ok(())
    }

    pub fn poll_workflow_call(
        &mut self,
        ws: u32,
        id: &TaskId,
        attempt: &str,
        now: u64,
    ) -> Result<Option<Value>> {
        self.advance_workflow_call(ws, id, attempt, now, &mut Progress::default())
    }

    pub fn advance_workflow_call(
        &mut self,
        ws: u32,
        id: &TaskId,
        attempt: &str,
        now: u64,
        progress: &mut Progress,
    ) -> Result<Option<Value>> {
        if progress.attempt != attempt {
            *progress = Progress {
                attempt: attempt.into(),
                ..Progress::default()
            };
        }
        progress.started = false;
        let task = self
            .get(ws, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        if task.state != TaskState::Running || task.attempt.as_ref().is_none_or(|a| a.id != attempt)
        {
            return Err(invalid("workflow call is no longer running"));
        }
        let call = Call::read(&task.command)
            .map_err(invalid)?
            .ok_or_else(|| invalid("expected a workflow call"))?;
        let run =
            run::run_of(&task).ok_or_else(|| invalid("workflow call requires a stored run"))?;
        let mut head =
            record::read_head(self.mem, ws, run)?.ok_or_else(|| invalid("missing parent run"))?;
        let children = head
            .children
            .get(attempt)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let first = if call.repeat.is_some() {
            children.len().saturating_sub(1)
        } else {
            0
        };
        let mut pending = 0;
        for (i, child) in children.iter().enumerate().skip(first) {
            if progress.done.contains(&i) {
                continue;
            }
            let h = record::read_head(self.mem, ws, child)?
                .ok_or_else(|| invalid(format!("missing child {child}")))?;
            if h.state == RunState::Open {
                pending += 1;
            } else {
                progress.done.insert(i);
            }
        }
        if pending > 0
            && call
                .foreach
                .as_ref()
                .is_none_or(|each| each.concurrency.is_none_or(|limit| pending >= limit.get()))
        {
            return Ok(None);
        }
        let input = task
            .input_snapshot
            .as_ref()
            .map(|s| s.value.to_wire())
            .unwrap_or_else(|| json!({}));
        let mut next = Vec::new();
        if let Some(each) = &call.foreach {
            let mut common = input;
            let items = common
                .as_object_mut()
                .and_then(|m| m.remove(&each.field))
                .ok_or_else(|| invalid(format!("missing foreach field {}", each.field)))?;
            let items = items
                .as_array()
                .ok_or_else(|| invalid("foreach requires a list"))?;
            let free = each
                .concurrency
                .map_or(items.len(), |n| n.get().saturating_sub(pending));
            for item in items.iter().skip(children.len()).take(free) {
                let mut values = common.clone();
                values[&each.item] = item.clone();
                next.push(values);
            }
            if children.len() == items.len() && pending == 0 {
                let mut results = Vec::with_capacity(children.len());
                let mut failed = Vec::new();
                for (i, child) in children.iter().enumerate() {
                    let h = record::read_head(self.mem, ws, child)?
                        .ok_or_else(|| invalid(format!("missing child {child}")))?;
                    if each.collect != Collect::Strict {
                        results.push(self.child_item(ws, &h, &call, i, each.collect)?);
                        continue;
                    }
                    match self.child_result(ws, &h, &call.job)? {
                        Ok(value) => results.push(value),
                        Err(reason) => failed.push(format!("{i} ({child}): {reason}")),
                    }
                }
                return if failed.is_empty() {
                    Ok(Some(Value::Array(results)))
                } else {
                    Err(invalid(format!(
                        "failed child items: {}",
                        failed.join(", ")
                    )))
                };
            }
        } else if let Some(child) = children.last() {
            let h = record::read_head(self.mem, ws, child)?
                .ok_or_else(|| invalid(format!("missing child {child}")))?;
            let mut output = self
                .child_result(ws, &h, &call.job)?
                .map_err(|reason| invalid(format!("child {first} ({child}): {reason}")))?;
            let Some(repeat) = call.repeat else {
                return Ok(Some(output));
            };
            output["exhausted"] = json!(false);
            let (defs, schema) = binding::output_schema_of(&task);
            let typed = defs
                .validate_typed(&schema, &output)
                .map_err(|e| invalid(e.to_string()))?;
            let done = route::eval(&task, &typed, &repeat.until, &|_| None)
                .map_err(|e| AgentError::TypeContract(Box::new(e)))?;
            if done || children.len() >= repeat.max_iterations.get() {
                output["exhausted"] = json!(!done);
                return Ok(Some(output));
            }
            let mut values = input;
            if let Some(name) = repeat.previous {
                values[&name] = output;
            }
            next.push(values);
        } else {
            next.push(input)
        }
        if !next.is_empty() {
            self.start_children(&task, &mut head, attempt, &call.definition, next, now)?;
            progress.started = true;
        }
        Ok(None)
    }

    /// 조회에서는 출력 본문을 복제하지 않는다. 실행 id와 잡 id로 원본 결과를 찾는다.
    pub fn child_summaries(&self, task: &Task, ids: &[String]) -> Result<Vec<Value>> {
        let Some(call) = Call::read(&task.command).map_err(invalid)? else {
            return Ok(Vec::new());
        };
        let ws = task.workspace_id;
        ids.iter()
            .enumerate()
            .map(|(i, id)| match record::read_head(self.mem, ws, id)? {
                Some(h) => self.child_item(ws, &h, &call, i, Collect::References),
                None => Ok(json!({"index":i,"run_id":id,"job_id":call.job,"state":"missing"})),
            })
            .collect()
    }

    fn child_item(
        &self,
        ws: u32,
        head: &RunHead,
        call: &Call,
        index: usize,
        collect: Collect,
    ) -> Result<Value> {
        let job = call.job.as_str();
        let mut selected = None;
        let mut failed = false;
        let mut cancelled = false;
        for j in &head.jobs {
            let rec = record::read_job(self.mem, ws, &head.run_id, &j.id)?
                .ok_or_else(|| invalid(format!("missing child job {}.{}", head.run_id, j.id)))?;
            failed |= rec.state == JobState::Failed;
            cancelled |= rec.state == JobState::Cancelled;
            if j.id == job {
                selected = Some(rec);
            }
        }
        let rec = selected.ok_or_else(|| invalid(format!("missing child job {job}")))?;
        let state = if head.state == RunState::Open {
            "running"
        } else if failed {
            "failed"
        } else if cancelled {
            "cancelled"
        } else {
            rec.state.name()
        };
        let mut errors = Vec::new();
        if failed || cancelled {
            for task in self.run_tasks(ws, &head.run_id)? {
                if !matches!(task.state, TaskState::Failed { .. } | TaskState::Cancelled) {
                    continue;
                }
                let typed = task.typed_result.as_ref();
                let failure = typed.and_then(|t| t.error.as_ref());
                let code = typed
                    .and_then(|t| t.raw.postprocess.as_ref().map(|p| p.exit_code))
                    .unwrap_or_else(|| task.result.as_ref().and_then(|r| r.exit_code));
                let location = failure.and_then(|e| e.location.clone()).or_else(|| {
                    let local = task.id.strip_prefix(&head.run_id)?.strip_prefix('.')?;
                    let (j, job) = call.definition["jobs"]
                        .as_array()?
                        .iter()
                        .enumerate()
                        .find(|(_, j)| j["id"].as_str() == run::job_of(&task))?;
                    let i = job
                        .pointer("/graph/tasks")?
                        .as_array()?
                        .iter()
                        .position(|t| t["id"] == local)?;
                    Some(format!("/jobs/{j}/graph/tasks/{i}/command"))
                });
                errors.push(json!({
                    "job_id":run::job_of(&task),"task_id":task.id,
                    "attempt_id":task.attempt.as_ref().map(|a|&a.id),"state":task.state.name(),
                    "stage":failure.map(|e|e.stage),"location":location,
                    "code":failure.and_then(|e|e.code),"exit_code":code
                }));
            }
        }
        let mut item = json!({"index":index,"run_id":head.run_id,"job_id":job,"state":state,
            "job_state":rec.state,"errors":errors});
        if let Some(mut result) = rec.result {
            item["output_missing"] = result["output_missing"].take();
            if collect == Collect::Settled {
                item["outputs"] = result["outputs"].take();
            }
        } else if head.state == RunState::Finished {
            return Err(invalid(format!(
                "child {} job {job} has no result document",
                head.run_id
            )));
        }
        Ok(item)
    }

    fn child_result(
        &self,
        ws: u32,
        head: &RunHead,
        job: &str,
    ) -> Result<std::result::Result<Value, String>> {
        let mut output = None;
        for j in &head.jobs {
            let rec = record::read_job(self.mem, ws, &head.run_id, &j.id)?
                .ok_or_else(|| invalid("missing child job record"))?;
            if matches!(rec.state, JobState::Failed | JobState::Cancelled) {
                return Ok(Err(format!("job {} {}", j.id, rec.state.name())));
            }
            if j.id == job && rec.state == JobState::Succeeded {
                output = rec.result;
            }
        }
        Ok(output.ok_or_else(|| format!("job {job} produced no result")))
    }

    fn start_children(
        &mut self,
        task: &Task,
        head: &mut RunHead,
        attempt: &str,
        definition: &Value,
        values: Vec<Value>,
        now: u64,
    ) -> Result<()> {
        let ws = task.workspace_id;
        let mut staged = StagedMemory::new(self.mem);
        let mut store = TaskStore::new(&mut staged, self.owner.clone(), self.seq);
        let children = head.children.entry(attempt.to_owned()).or_default();
        let template = WorkflowSpec::from_json(definition)?;
        // 같은 묶음의 형제는 각자 고유한 실행 id를 받고 서로의 작업을 참조할 수 없다.
        let existing = store.list(ws)?;
        for inputs in values {
            let mut spec = template.clone();
            spec.input_values = Some(inputs);
            spec.created_by_surface = task.created_by_surface;
            let plan = store.plan_definition(ws, spec, now, false, &existing)?;
            store.submit_workflow(&plan)?;
            let mut child = record::read_head(store.mem, ws, &plan.run_id)?
                .ok_or_else(|| invalid("child record missing"))?;
            child.parent = Some(Parent {
                run_id: head.run_id.clone(),
                task_id: task.id.clone(),
                attempt_id: attempt.into(),
                index: children.len(),
            });
            record::put_record(
                store.mem,
                &store.owner,
                ws,
                &record::run_key(&child.run_id)?,
                &child,
            )?;
            children.push(plan.run_id.clone());
            store.judge_in_memory(ws, &plan.run_id, now)?;
        }
        record::put_record(
            store.mem,
            &store.owner,
            ws,
            &record::run_key(&head.run_id)?,
            head,
        )?;
        staged.commit().map_err(|e| AgentError::from(e.error))?;
        Ok(())
    }
}

impl TaskStore<'_> {
    pub(super) fn parent_waits(&self, ws: u32, head: &RunHead) -> Result<bool> {
        let Some(p) = &head.parent else {
            return Ok(false);
        };
        Ok(self.get(ws, &p.task_id)?.is_some_and(|t| {
            !t.state.is_terminal() && t.attempt.is_some_and(|a| a.id == p.attempt_id)
        }))
    }

    pub(super) fn cancel_call(&mut self, task: &Task, now: u64) -> Result<(Task, Vec<Task>)> {
        let mut staged = StagedMemory::new(self.mem);
        let mut store = TaskStore::new(&mut staged, self.owner.clone(), self.seq);
        let (cancelled, mut changes) =
            store.set_state(task.workspace_id, &task.id, TaskState::Cancelled, now)?;
        store.cancel_children(task, now, &mut changes)?;
        staged.commit().map_err(|e| AgentError::from(e.error))?;
        Ok((cancelled, changes))
    }

    fn cancel_children(&mut self, task: &Task, now: u64, changes: &mut Vec<Task>) -> Result<()> {
        let ws = task.workspace_id;
        let (Some(run), Some(attempt)) = (run::run_of(task), &task.attempt) else {
            return Ok(());
        };
        let Some(head) = record::read_head(self.mem, ws, run)? else {
            return Ok(());
        };
        for child in head.children.get(&attempt.id).into_iter().flatten() {
            let Some(h) = record::read_head(self.mem, ws, child)? else {
                continue;
            };
            if h.state == RunState::Finished {
                continue;
            }
            // A job with all_finished may open after cancellation. Close those tasks
            // in the same transaction, before the runner can observe them as ready.
            for _ in 0..=h.jobs.len() {
                self.judge_in_memory(ws, child, now)?;
                let mut progress = false;
                for t in self
                    .list(ws)?
                    .into_iter()
                    .filter(|t| run::run_of(t) == Some(child))
                {
                    if self.get(ws, &t.id)?.is_none_or(|v| v.state.is_terminal()) {
                        continue;
                    }
                    let Some(job) = run::job_of(&t) else { continue };
                    if !record::read_job(self.mem, ws, child, job)?
                        .is_some_and(|r| r.state == JobState::Active)
                    {
                        continue;
                    }
                    let (closed, more) = self.set_state(ws, &t.id, TaskState::Cancelled, now)?;
                    changes.push(closed);
                    changes.extend(more);
                    self.cancel_children(&t, now, changes)?;
                    progress = true;
                }
                if !progress {
                    break;
                }
            }
        }
        Ok(())
    }
}
