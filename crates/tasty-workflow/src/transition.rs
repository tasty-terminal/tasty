//! 성공한 자리의 출력으로 뒤 자리를 고르는 선언과 그 선택.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::condition::{self, Condition};
use crate::definition::OnFailure;
use crate::error::{DefinitionError, Failure, STAGE_ROUTE};
use crate::plan::Work;
use crate::slot_types::{SlotTypes, TypedSlot};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transitions {
    #[serde(default)]
    pub mode: TransitionMode,
    pub cases: Vec<TransitionCase>,
    /// 맞는 case 가 없을 때 고를 자리. `no_match` 와 둘 중 하나만 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otherwise: Option<Vec<String>>,
    /// 맞는 case 가 없을 때 아무 경로도 고르지 않고 끝낸다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_match: Option<NoMatch>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionMode {
    /// 둘 이상이 참이면 오류다.
    #[default]
    Exclusive,
    /// 참인 case 를 모두 고른다.
    AllMatches,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionCase {
    pub when: Condition,
    pub to: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoMatch {
    Finish,
}

/// 자리가 고른 경로.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteDecision {
    /// 참이 된 case 의 순번(0부터).
    pub matched: Vec<usize>,
    /// 맞는 case 가 없어 `otherwise` 를 골랐다.
    pub otherwise: bool,
    /// 고른 자리. 선언 순서이며 중복이 없다.
    pub selected: Vec<String>,
}

fn unique<'a>(ids: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

impl Transitions {
    /// 고를 수 있는 자리 전체. 중복이 없다.
    pub fn targets(&self) -> Vec<String> {
        unique(
            self.cases
                .iter()
                .flat_map(|c| c.to.iter())
                .chain(self.otherwise.iter().flatten()),
        )
    }
}

/// 자리 하나의 전이를 검사한다. 대상은 같은 job 의 자리여야 한다. `at` 은 자리의 위치다.
pub(crate) fn check(
    slot: &TypedSlot<'_>,
    at: &str,
    types: &SlotTypes<'_>,
) -> Result<(), DefinitionError> {
    if let Work::Given(given) = &slot.def.work {
        for (j, id) in given.selects.iter().enumerate() {
            check_target(slot, id, types, format!("{at}/given/selects/{j}"))?;
        }
    }
    let Some(t) = &slot.def.transitions else {
        return Ok(());
    };
    let at = format!("{at}/transitions");
    check_no_match(t, &slot.def.id, &at)?;
    for (i, case) in t.cases.iter().enumerate() {
        if case.to.is_empty() {
            return Err(DefinitionError::new(
                format!("task {}: a case needs at least one target", slot.def.id),
                format!("{at}/cases/{i}/to"),
            ));
        }
        for (j, id) in case.to.iter().enumerate() {
            check_target(slot, id, types, format!("{at}/cases/{i}/to/{j}"))?;
        }
        condition::check(slot, &case.when, &format!("{at}/cases/{i}/when"), types)?;
    }
    for (j, id) in t.otherwise.iter().flatten().enumerate() {
        check_target(slot, id, types, format!("{at}/otherwise/{j}"))?;
    }
    if t.mode == TransitionMode::Exclusive {
        check_overlap(slot, t, &at, types)?;
    }
    Ok(())
}

fn check_no_match(t: &Transitions, id: &str, at: &str) -> Result<(), DefinitionError> {
    let fail = |m: &str, loc: &str| {
        Err(DefinitionError::new(
            format!("task {id}: {m}"),
            format!("{at}{loc}"),
        ))
    };
    if t.cases.is_empty() {
        return fail("transitions need at least one case", "/cases");
    }
    match (&t.otherwise, t.no_match) {
        (Some(_), Some(_)) => fail("set either otherwise or no_match, not both", ""),
        (None, None) => fail(
            "say what happens when no case holds: otherwise [targets] or no_match \"finish\"",
            "",
        ),
        (Some(o), None) if o.is_empty() => fail(
            "otherwise needs at least one target; use no_match \"finish\" to select nothing",
            "/otherwise",
        ),
        _ => Ok(()),
    }
}

fn check_target(
    slot: &TypedSlot<'_>,
    id: &str,
    types: &SlotTypes<'_>,
    location: String,
) -> Result<(), DefinitionError> {
    let own = &slot.def.id;
    let fail = |m: String| {
        Err(DefinitionError::new(
            format!("task {own}: {m}"),
            location.clone(),
        ))
    };
    let Some(target) = types.get(id) else {
        return fail(format!("transition target {id} is not a task of this job"));
    };
    if target.def.id == *own {
        return fail("a task cannot select itself".into());
    }
    if target.def.on_failure == OnFailure::ContinueDownstream {
        return fail(format!(
            "transition target {id} uses continue_downstream, which would run it when the route \
             is unknown; a target runs only when selected"
        ));
    }
    let main = types
        .slots()
        .find(|s| matches!(&s.def.on_failure, OnFailure::Fallback { task } if task == id));
    if let Some(main) = main {
        return fail(format!(
            "transition target {id} is the fallback of {}; a fallback runs only when its main fails",
            main.def.id
        ));
    }
    Ok(())
}

/// 두 case 가 함께 참일 수 있음을 미리 알 수 있는 경우를 거절한다. 나머지는 실행 뒤에 찾는다.
fn check_overlap(
    slot: &TypedSlot<'_>,
    t: &Transitions,
    at: &str,
    types: &SlotTypes<'_>,
) -> Result<(), DefinitionError> {
    for (j, b) in t.cases.iter().enumerate() {
        for (i, a) in t.cases[..j].iter().enumerate() {
            if condition::can_both_hold(slot, &a.when, &b.when, types) {
                return Err(DefinitionError::new(
                    format!(
                        "task {}: exclusive cases {i} and {j} can both hold; make them disjoint \
                         or use mode all_matches",
                        slot.def.id
                    ),
                    format!("{at}/cases/{j}/when"),
                ));
            }
        }
    }
    Ok(())
}

/// 성공한 출력으로 경로를 고른다.
pub(crate) fn decide(
    t: &Transitions,
    slot: &TypedSlot<'_>,
    output: &Value,
    types: &SlotTypes<'_>,
) -> Result<RouteDecision, Failure> {
    let fail = |m: String| Failure::new(STAGE_ROUTE, format!("task {}: {m}", slot.def.id));
    let mut matched = Vec::new();
    for (i, case) in t.cases.iter().enumerate() {
        if condition::eval(slot, output, &case.when, types).map_err(fail)? {
            matched.push(i);
        }
    }
    if t.mode == TransitionMode::Exclusive && matched.len() > 1 {
        return Err(fail(format!(
            "exclusive transition cases {matched:?} all hold; exactly one may hold"
        )));
    }
    let otherwise = matched.is_empty() && t.otherwise.is_some();
    let selected = if otherwise {
        unique(t.otherwise.iter().flatten())
    } else {
        unique(matched.iter().flat_map(|&i| t.cases[i].to.iter()))
    };
    Ok(RouteDecision {
        matched,
        otherwise,
        selected,
    })
}
