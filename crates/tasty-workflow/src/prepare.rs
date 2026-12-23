//! 제출의 준비 — 정의를 읽고 검증하고 입력을 채운다. 실행 기록은 건드리지 않는다.

use serde_json::Value;
use tasty_contract::types::TypeDefs;

use crate::definition::Definition;
use crate::element::{run_elements, source_from_value};
use crate::error::Result;
use crate::extract::extract;
use crate::network;
use crate::plan::{Template, plan, run_input_schema};
use crate::ports::{ElementFrom, TaskRuns};
use crate::resolve::{RunInputs, run_inputs};

/// 검증을 마친 제출. [`crate::Engine::start`] 가 실행으로 만든다.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub(crate) template: Template,
    pub(crate) inputs: RunInputs,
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
