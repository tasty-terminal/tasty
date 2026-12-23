//! 제출의 준비 — 정의를 읽고 검증하고 입력을 채운다. 실행 기록은 건드리지 않는다.

use std::collections::BTreeMap;

use serde_json::Value;
use tasty_contract::types::TypeDefs;

use crate::definition::Definition;
use crate::element::{run_elements, source_from_value};
use crate::entrust::{self, Planned};
use crate::error::Result;
use crate::extract::extract;
use crate::given::{self, Outcome};
use crate::graph::{JobGraph, Judge, Readiness};
use crate::network::{self, Shared};
use crate::plan::{Template, plan, run_input_schema};
use crate::ports::{ElementFrom, TaskRuns};
use crate::record::SlotRecord;
use crate::resolve::{RunInputs, run_inputs};

/// 검증을 마친 제출. [`crate::Engine::start`] 가 실행으로 만든다.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub(crate) template: Template,
    pub(crate) inputs: RunInputs,
    /// 결과만 받는 자리 가운데 이미 받은 것.
    pub(crate) given: BTreeMap<String, Outcome>,
    pub(crate) warnings: Vec<String>,
}

impl Prepared {
    /// 직접 적은 task 는 `tasks` 에 저장된다.
    pub fn read(definition: &Value, inputs: &Value, tasks: &dyn TaskRuns) -> Result<Self> {
        let definition = Definition::from_json(&extract(definition, tasks)?)?;
        let plan = plan(&definition, tasks)?;
        let inputs = run_inputs(&plan.template, inputs)?;
        network::check(&plan.template, &inputs.values, tasks)?;
        Ok(Self {
            template: plan.template,
            inputs,
            given: BTreeMap::new(),
            warnings: plan.warnings,
        })
    }

    /// 다른 곳의 실행이 맡긴 제출을 읽는다. 결과만 받는 자리([`crate::Given`])를 둘 수 있고, 그 자리의 끝난
    /// 모양은 자리 id 를 이름으로 `inputs` 에 넣는다. 빠진 것은 [`crate::Engine::fill`] 로 채운다. 맡은 머신에서
    /// 모두 돌므로 `local` 실행이 된다.
    pub fn entrusted(definition: &Value, inputs: &Value, tasks: &dyn TaskRuns) -> Result<Self> {
        let definition = Definition::entrusted(&extract(definition, tasks)?)?;
        let mut plan = plan(&definition, tasks)?;
        plan.template.local = true;
        let (given, inputs) = given::split(&plan.template.jobs, &plan.template.inputs, inputs)?;
        Ok(Self {
            inputs: run_inputs(&plan.template, &inputs)?,
            template: plan.template,
            given,
            warnings: plan.warnings,
        })
    }

    pub fn template(&self) -> &Template {
        &self.template
    }

    /// 거절할 일은 아니지만 알릴 것.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// 검증하고 기본값을 채운 실행 입력.
    pub fn inputs(&self) -> &Value {
        &self.inputs.values
    }

    /// 값을 받지 못한 필수 입력. 이것을 읽는 자리는 열리지 않는다.
    pub fn unfilled(&self) -> impl Iterator<Item = &str> {
        self.inputs.unfilled.iter().map(String::as_str)
    }

    /// 실행을 만들자마자 열리는 자리. 앞 자리가 이미 끝난 채로 온 자리도 든다. 값을 받지 못한 입력은 보지 않는다.
    pub fn opening(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for job in self.template.jobs.iter().filter(|j| j.needs.is_empty()) {
            let record = |id: &String| {
                let mut rec = SlotRecord::pending("", id);
                if let Some(outcome) = self.given.get(id) {
                    outcome.clone().write_to(&mut rec, 0);
                }
                (id.clone(), rec)
            };
            let graph = JobGraph::new(job.slots.iter());
            let slots = job.slots.iter().map(|s| record(&s.id)).collect();
            let judge = Judge {
                graph: &graph,
                slots: &slots,
            };
            let opens = job.slots.iter().filter(|slot| {
                !slot.is_given()
                    && !self.given.contains_key(&slot.id)
                    && judge.readiness(&slot.id) == Some(Readiness::Open)
            });
            out.extend(opens.map(|slot| slot.id.as_str()));
        }
        out
    }

    /// 머신을 골라 맡길 task 를, 한 머신에서 함께 도는 것끼리 모은 것. 하위 workflow 의 것도 든다.
    pub fn shared(&self, tasks: &dyn TaskRuns) -> Result<Vec<Shared>> {
        network::shared(&self.template, &self.inputs.values, tasks)
    }

    /// 자리가 둘 이상인 묶음을 맡길 요청. 하위 workflow 의 것도 든다. 실제 요청은 여기에 입력의 값이 더해진다.
    pub fn planned(&self, tasks: &dyn TaskRuns) -> Result<Vec<Planned>> {
        entrust::planned(&self.template, &self.inputs.values, tasks)
    }

    /// 실행 입력이 가리키는, 이미 누가 쥐고 있는 풀 요소의 (풀, 요소 id). 실행을 만들기 전에 확보해 두면
    /// 자리가 열릴 때까지 다른 쪽이 가져가지 않는다.
    pub fn held(&self) -> Result<Vec<(String, String)>> {
        let defs = TypeDefs::new(self.template.types.clone());
        let schema = run_input_schema(&defs, &self.template.inputs)?;
        Ok(run_elements(&defs, &schema)
            .into_iter()
            .filter_map(|(name, _)| self.inputs.values.get(&name))
            // 모양은 입력을 검증할 때 봤다.
            .filter_map(|value| source_from_value(value).ok())
            .filter_map(|source| match source {
                ElementFrom::Held { pool, id } => Some((pool, id)),
                _ => None,
            })
            .collect())
    }
}
