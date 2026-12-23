//! `local` 을 선언하지 않은 workflow 의 규칙. 자리의 묶음([`crate::bundles`])마다 다른 머신에서 돌 수
//! 있으므로, 한 머신 안에서만 이어지는데 묶음으로 모을 수 없는 연결과 다른 머신에 맡길 수 없는 task 를 거절한다.

use std::collections::BTreeMap;

use serde_json::Value;
use tasty_contract::pointer::pointer_tokens;

use crate::binding::{InputBinding, SourceRead, escape};
use crate::bundle::{Bundle, bundles};
use crate::element::{handover, source_from_value};
use crate::error::{DefinitionError, Error, Result};
use crate::plan::{Job, Slot, Template, Work};
use crate::ports::{ElementFrom, PinnedTask, Place, TaskRuns};

type Refusable = std::result::Result<(), (String, String)>;

/// 정의와 그 안의 하위 정의를 검사한다. `inputs` 는 실행 입력의 값이다.
pub(crate) fn check(template: &Template, inputs: &Value, tasks: &dyn TaskRuns) -> Result<()> {
    if template.local {
        return Ok(());
    }
    for (i, job) in template.jobs.iter().enumerate() {
        let at = format!("/jobs/{i}");
        let split = split(job, tasks).map_err(|e| match e {
            Error::Definition(e) => Error::Definition(e.under(&at)),
            other => other,
        })?;
        for (j, slot) in job.slots.iter().enumerate() {
            let at = format!("{at}/graph/tasks/{j}");
            for (field, binding) in &slot.bindings {
                connection(&slot.id, job, &split, binding, inputs).map_err(|(m, loc)| {
                    DefinitionError::new(m, format!("{at}/bindings/{}{loc}", escape(field)))
                })?;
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

/// 한 머신에서 함께 도는 task 들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    /// 첫 자리의, 정의 안의 위치.
    pub location: String,
    pub tasks: Vec<PinnedTask>,
}

/// 정의와 하위 정의의 묶음마다의 task. 이 머신에서만 도는 정의면 없다.
pub(crate) fn shared(template: &Template, tasks: &dyn TaskRuns) -> Result<Vec<Shared>> {
    let mut out = Vec::new();
    if template.local {
        return Ok(out);
    }
    for (i, job) in template.jobs.iter().enumerate() {
        let at = |j: usize| format!("/jobs/{i}/graph/tasks/{j}");
        for bundle in split(job, tasks)? {
            let inside = |(j, slot): (usize, &Slot)| match &slot.work {
                Work::Task(task) if bundle.slots.contains(&slot.id) => Some((j, task.clone())),
                _ => None,
            };
            let slots = job.slots.iter().enumerate();
            let (places, tasks): (Vec<usize>, Vec<PinnedTask>) = slots.filter_map(inside).unzip();
            let location = places.first().map(|j| at(*j)).unwrap_or_default();
            out.push(Shared { location, tasks });
        }
        for (j, slot) in job.slots.iter().enumerate() {
            if let Work::Call(call) = &slot.work {
                let within = format!("{}/call/definition", at(j));
                out.extend(shared(&call.template, tasks)?.into_iter().map(|s| Shared {
                    location: format!("{within}{}", s.location),
                    ..s
                }));
            }
        }
    }
    Ok(out)
}

/// job 하나를 묶음으로 나눈다. 맡길 수 없는 task 가 있으면 거절한다. 오류의 위치는 job 안의 위치다.
pub(crate) fn split(job: &Job, tasks: &dyn TaskRuns) -> Result<Vec<Bundle>> {
    let mut away: BTreeMap<&str, bool> = BTreeMap::new();
    for (j, slot) in job.slots.iter().enumerate() {
        let Work::Task(task) = &slot.work else {
            continue;
        };
        let refuse = |message: String, location: &str| {
            let at = format!("/graph/tasks/{j}/task{location}");
            Err(DefinitionError::new(format!("task {}: {message}", slot.id), at).into())
        };
        let place = match tasks.placeable(task)? {
            Ok(place) => place,
            Err(why) => return refuse(why.message, &why.location),
        };
        if let Place::Away {
            session: Some(pointer),
        } = &place
            && !continues_a_session(slot, pointer)
        {
            let message = "it continues a session that no earlier task of this job opened; bind \
                           that input with read \"session\", or use a workflow with \"local\": true";
            return refuse(message.into(), "/command/session");
        }
        away.insert(&slot.id, matches!(place, Place::Away { .. }));
    }
    let entrusted = |slot: &Slot| away.get(slot.id.as_str()) == Some(&true);
    Ok(bundles(job, &entrusted, &|_, _| false)?)
}

/// 입력의 그 위치가 앞 자리의 세션으로 이어졌는가.
fn continues_a_session(slot: &Slot, pointer: &str) -> bool {
    let field = pointer_tokens(pointer)
        .ok()
        .and_then(|t| t.into_iter().next());
    let Some(binding) = field.and_then(|field| slot.bindings.get(&field)) else {
        return false;
    };
    let sources = binding.sources();
    !sources.is_empty() && sources.iter().all(|s| s.read == SourceRead::Session)
}

fn session_stays(from: &str) -> String {
    format!(
        "the session of task {from} stays on the machine that ran it; only a workflow with \
         \"local\": true can read it"
    )
}

/// 연결 하나. 거절하면 까닭과 연결 안의 위치다.
fn connection(
    slot: &str,
    job: &Job,
    split: &[Bundle],
    binding: &InputBinding,
    inputs: &Value,
) -> Refusable {
    let Some((from, _)) = handover(binding) else {
        return Ok(());
    };
    let bundle_of = |id: &str| split.iter().find(|b| b.slots.iter().any(|s| s == id));
    let together = bundle_of(slot).is_some_and(|b| b.slots.iter().any(|s| s == from));
    let why = if from_pool(job, binding, inputs) {
        if together {
            return Ok(());
        }
        format!(
            "task {slot}: the pool element of task {from} goes back to the pool of the machine \
             that ran it; run both on one machine with \"same_machine_as\", or use a workflow \
             with \"local\": true"
        )
    } else {
        // 제출한 머신이 쥔 요소는 그 머신의 실행에서 실행으로 넘어간다. 여러 자리를 맡긴 실행은 끝날 때까지
        // 요소를 쥐므로 넘길 수 없다.
        let alone = |id: &str| bundle_of(id).is_none_or(|b| b.slots.len() == 1);
        if alone(slot) && alone(from) {
            return Ok(());
        }
        format!(
            "task {slot}: the pool element of task {from} came with the submission; it cannot be \
             handed on by or to a task that shares its machine with another; use a workflow with \
             \"local\": true"
        )
    };
    Err((why, "/read".into()))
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
