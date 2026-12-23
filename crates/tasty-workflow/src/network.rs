//! `local` 을 선언하지 않은 workflow 의 규칙. 자리가 서로 다른 머신에서 돌 수 있으므로, 한 머신 안에서만
//! 이어지는 연결과 다른 머신에 맡길 수 없는 task 를 거절한다.

use serde_json::Value;

use crate::binding::{BindingSource, InputBinding, SourceRead, escape};
use crate::element::{handover, source_from_value};
use crate::error::{DefinitionError, Error, Result};
use crate::plan::{Job, Template, Work};
use crate::ports::{ElementFrom, TaskRuns};

type Refusable = std::result::Result<(), (String, String)>;

/// 정의와 그 안의 하위 정의를 검사한다. `inputs` 는 실행 입력의 값이다.
pub(crate) fn check(template: &Template, inputs: &Value, tasks: &dyn TaskRuns) -> Result<()> {
    if template.local {
        return Ok(());
    }
    for (i, job) in template.jobs.iter().enumerate() {
        let at = format!("/jobs/{i}");
        for (j, slot) in job.slots.iter().enumerate() {
            let at = format!("{at}/graph/tasks/{j}");
            for (field, binding) in &slot.bindings {
                connection(&slot.id, job, binding, inputs).map_err(|(m, loc)| {
                    DefinitionError::new(m, format!("{at}/bindings/{}{loc}", escape(field)))
                })?;
            }
            if let Work::Task(task) = &slot.work
                && let Err(why) = tasks.placeable(task)?
            {
                let message = format!("task {}: {}", slot.id, why.message);
                let at = format!("{at}/task{}", why.location);
                return Err(DefinitionError::new(message, at).into());
            }
            if let Work::Call(call) = &slot.work {
                let at = format!("{at}/call/definition");
                if call.template.local {
                    let message = format!(
                        "task {}: a local workflow can be called only from a workflow with \
                         \"local\": true",
                        slot.id
                    );
                    return Err(DefinitionError::new(message, format!("{at}/local")).into());
                }
                // 하위 정의는 요소 타입 입력을 받지 못하므로 볼 값이 없다.
                check(&call.template, &Value::Null, tasks).map_err(|e| match e {
                    Error::Definition(e) => Error::Definition(e.under(&at)),
                    other => other,
                })?;
            }
        }
        for (name, source) in &job.result {
            if source.read == SourceRead::Session {
                return Err(DefinitionError::new(
                    format!("result {name}: {}", session_stays(&source.from_task)),
                    format!("{at}/result/{name}/read"),
                )
                .into());
            }
        }
    }
    Ok(())
}

fn session_stays(from: &str) -> String {
    format!(
        "the session of task {from} stays on the machine that ran it; only a workflow with \
         \"local\": true can read it"
    )
}

/// 연결 하나. 거절하면 까닭과 연결 안의 위치다.
fn connection(slot: &str, job: &Job, binding: &InputBinding, inputs: &Value) -> Refusable {
    let read = |s: &BindingSource, loc: String| match s.read {
        SourceRead::Session => Err((format!("task {slot}: {}", session_stays(&s.from_task)), loc)),
        _ => Ok(()),
    };
    match binding {
        InputBinding::FromTask { source, .. } => read(source, "/read".into())?,
        InputBinding::OneOf { sources, .. } => {
            for (i, source) in sources.iter().enumerate() {
                read(source, format!("/one_of/{i}/read"))?;
            }
        }
        _ => {}
    }
    match handover(binding) {
        Some((from, _)) if from_pool(job, binding, inputs) => Err((
            format!(
                "task {slot}: the pool element of task {from} goes back to the pool of the \
                 machine that ran it; only a workflow with \"local\": true can hand it on"
            ),
            "/read".into(),
        )),
        _ => Ok(()),
    }
}

/// 연결을 거슬러 올라가면 풀에서 새로 받은 요소인가. 값이 아직 없는 실행 입력이면 아니라고 본다.
fn from_pool(job: &Job, binding: &InputBinding, inputs: &Value) -> bool {
    let mut binding = binding;
    // 연결에는 순환이 없으므로 자리 수를 넘지 않는다.
    for _ in 0..=job.slots.len() {
        match binding {
            InputBinding::Take { .. } => return true,
            InputBinding::FromInput { source, .. } => {
                return inputs.get(&source.from_input).is_some_and(|value| {
                    matches!(source_from_value(value), Ok(ElementFrom::Take { .. }))
                });
            }
            other => {
                let next = handover(other).and_then(|(from, field)| {
                    let slot = job.slots.iter().find(|s| s.id == from)?;
                    slot.bindings.get(&field)
                });
                match next {
                    Some(next) => binding = next,
                    None => return false,
                }
            }
        }
    }
    false
}
