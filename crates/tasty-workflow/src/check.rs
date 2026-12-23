//! 자리 사이의 연결 검증 — 참조가 있는지, 읽는 값의 타입이 맞는지, 값이 있을 수 있는지.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use tasty_contract::convert::Conversion;
use tasty_contract::pointer::schema_at;
use tasty_contract::types::{
    FieldSchema, TypeDefs, TypeError, TypeErrorKind, TypeKind, TypeSchema, check_assignable,
};

use crate::binding::{BindingSource, InputBinding, InputSource, SourceRead, escape};
use crate::definition::{OnFailure, SlotDef};
use crate::element;
use crate::error::DefinitionError;
use crate::graph::JobGraph;
use crate::plan::{Slot, Work};
use crate::slot_types::{SlotTypes, TypedSlot, fields_of, list, may_be_absent, record_schema};
use crate::transition;

type Checked<T> = Result<T, DefinitionError>;

/// 자리 밖에서 읽는 값의 타입.
pub(crate) struct JobTypes<'t> {
    /// `needs` 에 있는 job 의 결과 문서.
    pub docs: &'t BTreeMap<String, TypeSchema>,
    /// 실행 입력(object)과 그 이름 있는 타입.
    pub defs: &'t TypeDefs,
    pub inputs: &'t TypeSchema,
}

/// 자리가 이름으로 가리키는 자리가 같은 job 에 있는지 본다.
pub(crate) fn references(
    slot: &SlotDef,
    at: &str,
    find: impl Fn(&str) -> Result<(), String>,
) -> Checked<()> {
    let look = |what: &str, id: &str, loc: String| {
        find(id).map_err(|why| {
            DefinitionError::new(
                format!("task {}: {what} task {why}", slot.id),
                format!("{at}/{loc}"),
            )
        })
    };
    for (i, dep) in slot.depends_on.iter().enumerate() {
        look("depends_on", dep, format!("depends_on/{i}"))?;
    }
    if let Some(from) = &slot.same_machine_as {
        look("same_machine_as", from, "same_machine_as".into())?;
    }
    if let OnFailure::Fallback { task } = &slot.on_failure {
        look("fallback", task, "on_failure/task".into())?;
    }
    for (field, binding) in &slot.bindings {
        for id in binding.slots() {
            look("binding source", id, format!("bindings/{}", escape(field)))?;
        }
    }
    Ok(())
}

/// job 하나의 연결 전체를 검사한다. `at` 은 자리 목록의 위치다.
pub(crate) fn job(types: &SlotTypes<'_>, at: &str, outer: &JobTypes<'_>) -> Checked<()> {
    for (i, slot) in types.slots().enumerate() {
        let at = format!("{at}/{i}");
        inputs(slot, &at, types, outer)?;
        failure_policy(slot, &at, types)?;
        transition::check(slot, &at, types)?;
    }
    let slots: Vec<&Slot> = types.slots().map(|s| s.def).collect();
    let graph = JobGraph::new(slots.iter().copied());
    if let Some(cycle) = graph.cycle() {
        return Err(DefinitionError::new(
            format!("dependency cycle: {}", cycle.join(" -> ")),
            at,
        ));
    }
    same_machine(&slots, at, &graph)?;
    route_inputs(types, at, &graph)
}

/// 같은 머신에서 돌 자리는 앞 자리여야 하고, 머신을 고르는 자리끼리만 묶는다.
fn same_machine(slots: &[&Slot], at: &str, graph: &JobGraph<'_>) -> Checked<()> {
    let calls = |id: &str| {
        slots
            .iter()
            .any(|s| s.id == id && matches!(s.work, Work::Call(_)))
    };
    for (i, slot) in slots.iter().enumerate() {
        let Some(from) = slot.same_machine_as.as_deref() else {
            continue;
        };
        let id = slot.id.as_str();
        let why = if calls(id) || calls(from) {
            "a task that calls another workflow has no machine of its own".to_string()
        } else if !graph.precedes(from, id) {
            format!("task {from} does not come before it")
        } else {
            continue;
        };
        return Err(DefinitionError::new(
            format!("task {id}: same_machine_as {from}: {why}"),
            format!("{at}/{i}/same_machine_as"),
        ));
    }
    Ok(())
}

/// 자리에서 읽는 값의 타입.
pub(crate) fn source_schema(slot: &TypedSlot<'_>, read: SourceRead) -> Result<TypeSchema, String> {
    let id = &slot.def.id;
    match read {
        SourceRead::Output => Ok(slot.contract.output.clone()),
        SourceRead::Session => slot.contract.session.clone().ok_or_else(|| {
            format!("task {id} has no session to read: it uses none, or closes it when it ends")
        }),
        SourceRead::Element => element::element_schema(&slot.contract)
            .ok_or_else(|| format!("task {id} has no pool element input to hand on")),
    }
}

/// 연결한 입력 가운데 값이 없어도 되는 필드.
pub(crate) fn absent_fields(slot: &TypedSlot<'_>) -> BTreeSet<String> {
    let fields = fields_of(&slot.contract.types, &slot.contract.input);
    slot.def
        .bindings
        .keys()
        .filter(|name| fields.and_then(|f| f.get(*name)).is_some_and(may_be_absent))
        .cloned()
        .collect()
}

/// 뒤 자리가 넘겨받는 요소를 자리마다 모은다.
pub(crate) fn kept_fields(types: &SlotTypes<'_>) -> BTreeMap<String, BTreeSet<String>> {
    let mut kept: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for binding in types.slots().flat_map(|s| s.def.bindings.values()) {
        if let Some((from, field)) = element::handover(binding) {
            kept.entry(from.to_string()).or_default().insert(field);
        }
    }
    kept
}

fn failure_policy(slot: &TypedSlot<'_>, at: &str, types: &SlotTypes<'_>) -> Checked<()> {
    let sources: Vec<&str> = slot
        .def
        .bindings
        .values()
        .filter_map(|b| match b {
            InputBinding::FromTask { source, .. } => Some(source.from_task.as_str()),
            _ => None,
        })
        .collect();
    if !sources.is_empty() && slot.def.on_failure == OnFailure::ContinueDownstream {
        return Err(DefinitionError::new(
            "continue_downstream cannot run a task whose input producer failed; the input would \
             have no value",
            format!("{at}/on_failure"),
        ));
    }
    // 순서 의존은 대신한 자리의 성공으로 진행하지만, 원래 자리의 출력을 읽는 연결에는 값이 없다.
    for dep in &slot.def.depends_on {
        let fallback = types.get(dep).and_then(|main| match &main.def.on_failure {
            OnFailure::Fallback { task } => Some(task),
            _ => None,
        });
        if let Some(fallback) = fallback
            && sources.contains(&dep.as_str())
        {
            return Err(DefinitionError::new(
                format!(
                    "task {}: depends_on {dep} accepts its fallback {fallback}, but a binding \
                     reads {dep}'s own output, which does not exist when the fallback ran; bind \
                     with one_of [{dep}, {fallback}] instead",
                    slot.def.id
                ),
                format!("{at}/bindings"),
            ));
        }
    }
    Ok(())
}

// ── 입력 연결 ───────────────────────────────────────────────────────────────

fn inputs(
    slot: &TypedSlot<'_>,
    at: &str,
    types: &SlotTypes<'_>,
    outer: &JobTypes<'_>,
) -> Checked<()> {
    let id = &slot.def.id;
    let (defs, input) = (&slot.contract.types, &slot.contract.input);
    let bindings = &slot.def.bindings;
    let Some(fields) = fields_of(defs, input) else {
        if !bindings.is_empty() {
            return Err(DefinitionError::new(
                format!(
                    "task {id}: bindings fill object input fields; the task's input is {}",
                    input.describe()
                ),
                format!("{at}/bindings"),
            ));
        }
        // 연결이 없는 입력은 null 이다. unit 처럼 null 을 받는 입력이어야 한다.
        return defs.validate(input, &Value::Null).map(|_| ()).map_err(|e| {
            DefinitionError::new(format!("task {id}: input: {e}"), format!("{at}/bindings"))
        });
    };
    if let Some(name) = bindings.keys().find(|name| !fields.contains_key(*name)) {
        return Err(DefinitionError::new(
            format!("task {id}: binding for undeclared input field '{name}'"),
            format!("{at}/bindings/{}", escape(name)),
        ));
    }
    for (name, field) in fields {
        let at = format!("{at}/bindings/{}", escape(name));
        match bindings.get(name) {
            Some(b) => FieldCheck {
                slot,
                field,
                types,
                outer,
            }
            .binding(b, &at)?,
            None if may_be_absent(field) => {}
            None => {
                return Err(DefinitionError::new(
                    format!(
                        "task {id}: required input field '{name}' ({}) has no binding or default",
                        field.schema.describe()
                    ),
                    at,
                ));
            }
        }
    }
    Ok(())
}

/// 읽는 값의 타입과 위치.
struct SourceAt<'s> {
    defs: &'s TypeDefs,
    schema: &'s TypeSchema,
    pointer: &'s str,
    describe: String,
}

struct FieldCheck<'c> {
    slot: &'c TypedSlot<'c>,
    field: &'c FieldSchema,
    types: &'c SlotTypes<'c>,
    outer: &'c JobTypes<'c>,
}

impl FieldCheck<'_> {
    fn id(&self) -> &str {
        &self.slot.def.id
    }

    fn fail(&self, message: impl std::fmt::Display, location: String) -> DefinitionError {
        DefinitionError::new(format!("task {}: {message}", self.id()), location)
    }

    fn binding(&self, binding: &InputBinding, at: &str) -> Checked<()> {
        let defs = &self.slot.contract.types;
        element::check_binding(self.id(), defs, self.field, binding, at)?;
        match binding {
            InputBinding::Take { .. } => Ok(()),
            InputBinding::Literal(v) => defs
                .validate(&self.field.schema, v)
                .map(|_| ())
                .map_err(|e| self.fail(format!("literal: {e}"), at.to_string())),
            InputBinding::FromTask { source, convert } => self.slot_source(source, *convert, at),
            InputBinding::OneOf { sources, convert } => self.one_of(sources, *convert, at),
            InputBinding::RecordsOf { slots } => self.records(slots, at),
            InputBinding::FromInput { source, convert } => self.run_input(source, *convert, at),
            InputBinding::FromJob { source, convert } => {
                let Some(doc) = self.outer.docs.get(&source.from_job) else {
                    let message =
                        format!("from_job {} is not in this job's needs", source.from_job);
                    return Err(self.fail(message, format!("{at}/from_job")));
                };
                let source = SourceAt {
                    defs: &TypeDefs::default(),
                    schema: doc,
                    pointer: &source.pointer,
                    describe: format!("input from job {} at '{}'", source.from_job, source.pointer),
                };
                self.typed(source, *convert, at)
            }
        }
    }

    fn run_input(
        &self,
        source: &InputSource,
        convert: Option<Conversion>,
        at: &str,
    ) -> Checked<()> {
        let declared = fields_of(self.outer.defs, self.outer.inputs)
            .is_some_and(|f| f.contains_key(&source.from_input));
        if !declared {
            let message = format!("the workflow declares no input '{}'", source.from_input);
            return Err(self.fail(message, format!("{at}/from_input")));
        }
        let source = SourceAt {
            defs: self.outer.defs,
            schema: self.outer.inputs,
            pointer: &source.pointer_in_inputs(),
            describe: format!(
                "workflow input {} at '{}'",
                source.from_input, source.pointer
            ),
        };
        self.typed(source, convert, at)
    }

    fn one_of(
        &self,
        sources: &[BindingSource],
        convert: Option<Conversion>,
        at: &str,
    ) -> Checked<()> {
        if sources.len() < 2 {
            return Err(self.fail("one_of needs at least two sources", format!("{at}/one_of")));
        }
        for (i, s) in sources.iter().enumerate() {
            let at = format!("{at}/one_of/{i}");
            if sources[..i].iter().any(|p| p.from_task == s.from_task) {
                let message = format!("one_of lists task {} more than once", s.from_task);
                return Err(self.fail(message, at));
            }
            self.slot_source(s, convert, &at)?;
        }
        Ok(())
    }

    fn records(&self, slots: &[String], at: &str) -> Checked<()> {
        if slots.is_empty() {
            return Err(self.fail("records_of needs at least one task", at.to_string()));
        }
        for (i, id) in slots.iter().enumerate() {
            let at = format!("{at}/records_of/{i}");
            if slots[..i].contains(id) {
                return Err(self.fail(format!("records_of lists task {id} more than once"), at));
            }
            let source = self.other_slot(id, &at)?;
            let schema = list(record_schema(&source.contract.output));
            let source = SourceAt {
                defs: &source.contract.types,
                schema: &schema,
                pointer: "",
                describe: format!("record of task {id}"),
            };
            self.typed(source, None, &at)?;
        }
        Ok(())
    }

    fn other_slot(&self, id: &str, at: &str) -> Checked<&TypedSlot<'_>> {
        if id == self.id() {
            return Err(self.fail("a task cannot bind its own output", at.to_string()));
        }
        self.types
            .get(id)
            .ok_or_else(|| self.fail(format!("binding source task not found: {id}"), at.into()))
    }

    fn slot_source(
        &self,
        source: &BindingSource,
        convert: Option<Conversion>,
        at: &str,
    ) -> Checked<()> {
        let producer = self.other_slot(&source.from_task, &format!("{at}/from_task"))?;
        let schema =
            source_schema(producer, source.read).map_err(|m| self.fail(m, format!("{at}/read")))?;
        let source = SourceAt {
            defs: &producer.contract.types,
            schema: &schema,
            pointer: &source.pointer,
            describe: format!(
                "input from task {} at '{}'",
                source.from_task, source.pointer
            ),
        };
        self.typed(source, convert, at)
    }

    fn typed(&self, source: SourceAt<'_>, convert: Option<Conversion>, at: &str) -> Checked<()> {
        let describe = &source.describe;
        let pointer_at = format!("{at}/pointer");
        let (found, absent) = schema_at(source.defs, source.schema, source.pointer)
            .map_err(|e| self.fail(format!("{describe}: {e}"), pointer_at.clone()))?;
        if absent && !may_be_absent(self.field) {
            let message = format!(
                "{describe}: the source value may be absent (optional or nullable on the way); \
                 make the input field optional or give it a default"
            );
            return Err(self.fail(message, pointer_at));
        }
        self.convertible(source.defs, &found, convert)
            .map_err(|e| self.fail(format!("{describe}: {e}"), at.to_string()))
    }

    fn convertible(
        &self,
        source_defs: &TypeDefs,
        found: &TypeSchema,
        convert: Option<Conversion>,
    ) -> Result<(), TypeError> {
        let (defs, target) = (&self.slot.contract.types, &self.field.schema);
        let incompatible = |expected: &str, actual: String| {
            Err(TypeError {
                kind: TypeErrorKind::Incompatible,
                path: String::new(),
                expected: expected.to_string(),
                actual,
            })
        };
        match convert {
            None => check_assignable(source_defs, found, defs, target),
            Some(Conversion::Assert) => Ok(()),
            Some(Conversion::ToString) => {
                let r = source_defs.resolve(found)?;
                let ok = matches!(
                    r.kind,
                    TypeKind::String { .. }
                        | TypeKind::Enum { .. }
                        | TypeKind::Int64
                        | TypeKind::Boolean
                );
                if !ok || r.nullable {
                    return incompatible(
                        "string, enum, int64 or boolean for to_string",
                        found.describe(),
                    );
                }
                check_assignable(&TypeDefs::default(), &TypeSchema::string(), defs, target)
            }
            Some(Conversion::Int64ToFloat64) => {
                let r = source_defs.resolve(found)?;
                if !matches!(r.kind, TypeKind::Int64) || r.nullable {
                    return incompatible("int64 for int64_to_float64", found.describe());
                }
                if !matches!(defs.resolve(target)?.kind, TypeKind::Float64 { .. }) {
                    return incompatible(
                        "a float64 input field for int64_to_float64",
                        target.describe(),
                    );
                }
                Ok(())
            }
        }
    }
}

// ── 선택되지 않을 수 있는 자리의 값 ──────────────────────────────────────────

/// 선택되지 않을 수 있는 자리의 값을 필수 입력으로 읽는 연결을 거절한다. 그 자리가 선택되지 않아도
/// 이 자리가 다른 경로로 돌 수 있으면 값이 없기 때문이다. 들어오는 경로가 모두 그 자리에서 오면 받는다.
fn route_inputs(types: &SlotTypes<'_>, at: &str, graph: &JobGraph<'_>) -> Checked<()> {
    let maybe = graph.may_be_not_selected();
    for (i, slot) in types.slots().enumerate() {
        let id = slot.def.id.as_str();
        let incoming = graph.incoming(id);
        let absent = absent_fields(slot);
        for (field, binding) in &slot.def.bindings {
            let InputBinding::FromTask { source, .. } = binding else {
                continue;
            };
            let from = source.from_task.as_str();
            let only_from_there = incoming.iter().all(|s| *s == from);
            if !maybe.contains(from) || absent.contains(field) || only_from_there {
                continue;
            }
            return Err(DefinitionError::new(
                format!(
                    "task {id}: input field '{field}' requires the output of {from}, which may \
                     not be selected while {id} still runs through another path; bind it with \
                     one_of, or make the field optional or give it a default"
                ),
                format!("{at}/{i}/bindings/{}", escape(field)),
            ));
        }
    }
    Ok(())
}
