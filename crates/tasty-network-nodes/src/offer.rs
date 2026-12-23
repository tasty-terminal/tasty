//! 가능 여부: 한 머신이 workflow 하나를 지금 받을 수 있는가와, 가중치 식에 쓰는 그 머신의 변수 값.
//!
//! 묻는 쪽은 workflow의 task마다 필요한 것을 싣고([`Needs`]), 답하는 머신은 자기 예산과 자원 풀의 조회로
//! 판정한다([`judge`]). 답은 자원을 잡아 두지 않는다. task마다 따로 판정하고 합을 보지 않는다. 한도와
//! 요소는 task가 돌 때 그 머신이 차지한다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 가능 여부를 묻는 요청. 요청 채널로만 받는다.
pub const OFFER_METHOD: &str = "network.offer";

/// task 하나가 도는 데 필요한 것.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskNeeds {
    /// 머신이 모두 가져야 하는 라벨.
    pub labels: Vec<String>,
    /// CPU(1/1000 코어).
    pub cpu_millis: u32,
    pub memory_mib: u32,
    /// 이름 붙인 한도와 쓰는 양.
    pub limits: BTreeMap<String, u32>,
    /// 새로 여는 agent 세션의 종류. 세션 하나의 몫은 머신마다 다르므로, 답하는 머신이 자기 몫을 `cpu_millis`와
    /// `memory_mib`에 더한 뒤 [`judge`]에 넘긴다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 요소를 받을 자원 풀.
    pub pools: Vec<String>,
    /// 맡기자마자 도는 task인가. 아니면 지금 자리가 없어도 맡을 수 있으므로 기다려도 받을 수 없는지만 본다.
    pub now: bool,
}

/// workflow 하나가 머신에 요구하는 것. 그 workflow의 모든 task를 만족하는 머신이 받는다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Needs {
    pub tasks: Vec<TaskNeeds>,
}

impl Needs {
    /// 모든 task의 라벨. 겹친 것은 하나다.
    pub fn labels(&self) -> Vec<&str> {
        let mut labels: Vec<&str> = self
            .tasks
            .iter()
            .flat_map(|task| task.labels.iter().map(String::as_str))
            .collect();
        labels.sort_unstable();
        labels.dedup();
        labels
    }

    /// 라벨이 `has`인 머신이 모든 task의 라벨을 갖췄는가.
    pub fn labels_fit(&self, has: &[String]) -> bool {
        self.labels()
            .iter()
            .all(|want| has.iter().any(|label| label == want))
    }

    /// 모든 task가 쓰는 풀. 겹친 것은 하나다.
    pub fn pools(&self) -> Vec<&str> {
        let mut pools: Vec<&str> = self
            .tasks
            .iter()
            .flat_map(|task| task.pools.iter().map(String::as_str))
            .collect();
        pools.sort_unstable();
        pools.dedup();
        pools
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Can {
    Now,
    /// 지금은 자리가 없다. 기다리면 받을 수 있다.
    Busy,
    /// 정의가 없거나 한도보다 많이 요구해 기다려도 받을 수 없다.
    Never,
}

/// 가능 여부의 답.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub can: Can,
    /// 지금 받을 수 없는 까닭.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// 가중치 식의 변수 값(`<이름>.<필드>`).
    pub values: BTreeMap<String, f64>,
}

/// 풀 하나의 조회. 실패는 기다려도 풀리지 않는 것과 다시 물으면 될 것을 가른다.
#[derive(Debug, Clone, PartialEq)]
pub enum PoolView {
    /// 풀 조회의 답에 실린 그 풀.
    Shown(Value),
    /// 그 머신에 없는 풀이다.
    Missing(String),
    /// 지금은 조회하지 못했다.
    Unread(String),
}

/// `needs`에는 새 세션의 몫이 이미 더해져 있어야 한다([`TaskNeeds::session`]). `budget`은 예산 조회의 답, `pools`는 [`Needs::pools`]마다의 조회다.
pub fn judge(needs: &Needs, budget: &Value, pools: &BTreeMap<String, PoolView>) -> Offer {
    let mut values = BTreeMap::new();
    let mut verdict = Verdict::default();
    // 예산은 task가 요구하지 않아도 판정에 든다. 이미 한도를 넘게 쓰는 머신은 받지 않는다.
    for (name, field, unit) in [("cpu", "cpu_millis", 1000.0), ("memory", "memory_mib", 1.0)] {
        let amount = |part: &str| budget[part][field].as_u64().unwrap_or(0);
        let taken = amount("used") + amount("direct");
        values.insert(format!("{name}.value"), taken as f64 / unit);
        let Some(limit) = budget["budget"][field].as_u64() else {
            continue;
        };
        values.insert(format!("{name}.limit"), limit as f64 / unit);
        for task in &needs.tasks {
            let want = u64::from(match name {
                "cpu" => task.cpu_millis,
                _ => task.memory_mib,
            });
            verdict.weigh(name, want, taken, limit, task.now);
        }
    }
    // 메모리 압박으로 새 승인을 보류하는 동안에는 맡겨도 승인되지 않는다. 요구가 없는 task는 보류에 걸리지 않는다.
    let held = |task: &TaskNeeds| {
        task.now && (task.cpu_millis > 0 || task.memory_mib > 0 || !task.limits.is_empty())
    };
    if budget["pressure"] == "hold" && needs.tasks.iter().any(held) {
        verdict.busy("the memory of this machine is low".into());
    }
    for task in &needs.tasks {
        for (name, want) in &task.limits {
            let limit = &budget["limits"][name];
            let (Some(total), Some(used)) = (limit["total"].as_u64(), limit["used"].as_u64())
            else {
                verdict.never(format!("limit '{name}' is not defined"));
                continue;
            };
            // `cpu`와 `memory`의 변수는 늘 예산의 값이다. 같은 이름의 한도는 판정에만 쓴다.
            if !matches!(name.as_str(), "cpu" | "memory") {
                values.insert(format!("{name}.value"), used as f64);
                values.insert(format!("{name}.limit"), total as f64);
            }
            verdict.weigh(name, u64::from(*want), used, total, task.now);
        }
    }
    for name in needs.pools() {
        let view = match pools.get(name) {
            Some(PoolView::Shown(view)) => view,
            Some(PoolView::Missing(why)) => {
                verdict.never(format!("pool '{name}': {why}"));
                continue;
            }
            Some(PoolView::Unread(why)) => {
                verdict.busy(format!("pool '{name}': {why}"));
                continue;
            }
            None => {
                verdict.busy(format!("pool '{name}' was not read"));
                continue;
            }
        };
        if let Some(error) = view["error"].as_str() {
            verdict.never(format!("pool '{name}': {error}"));
            continue;
        }
        let elements = view["elements"].as_array().map_or(&[][..], Vec::as_slice);
        let free = elements.iter().filter(|e| e["state"] == "free").count();
        values.insert(format!("{name}.total"), elements.len() as f64);
        values.insert(format!("{name}.free"), free as f64);
        let creates = view["scripts"]
            .as_array()
            .is_some_and(|scripts| scripts.iter().any(|script| script == "create"));
        let now = needs
            .tasks
            .iter()
            .any(|task| task.now && task.pools.iter().any(|pool| pool == name));
        if now && free == 0 && !creates {
            verdict.busy(format!("pool '{name}' has no free element"));
        }
    }
    let (can, why) = match (verdict.never, verdict.busy) {
        (Some(why), _) => (Can::Never, Some(why)),
        (None, Some(why)) => (Can::Busy, Some(why)),
        (None, None) => (Can::Now, None),
    };
    Offer { can, why, values }
}

/// 처음 만난 까닭을 하나씩 든다.
#[derive(Default)]
struct Verdict {
    never: Option<String>,
    busy: Option<String>,
}

impl Verdict {
    fn never(&mut self, why: String) {
        self.never.get_or_insert(why);
    }

    fn busy(&mut self, why: String) {
        self.busy.get_or_insert(why);
    }

    /// `now`가 아니면 지금 쓰는 양은 보지 않는다.
    fn weigh(&mut self, name: &str, want: u64, used: u64, limit: u64, now: bool) {
        if want > limit {
            self.never(format!(
                "limit '{name}' is smaller than what a task asks for"
            ));
        } else if now && used + want > limit {
            self.busy(format!("limit '{name}' is in use"));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn budget() -> Value {
        json!({
            "budget": {"cpu_millis": 8000},
            "used": {"cpu_millis": 3000, "memory_mib": 512},
            "direct": {"cpu_millis": 1000, "memory_mib": 0},
            "limits": {"gpu": {"total": 2, "used": 1}},
        })
    }

    fn needs(tasks: &[TaskNeeds]) -> Needs {
        Needs {
            tasks: tasks.to_vec(),
        }
    }

    fn cpu(cpu_millis: u32) -> TaskNeeds {
        TaskNeeds {
            cpu_millis,
            now: true,
            ..Default::default()
        }
    }

    fn gpu(want: u32) -> TaskNeeds {
        TaskNeeds {
            limits: [("gpu".to_string(), want)].into(),
            now: true,
            ..Default::default()
        }
    }

    fn asks(tasks: &[TaskNeeds]) -> Can {
        judge(&needs(tasks), &budget(), &BTreeMap::new()).can
    }

    #[test]
    fn labels_of_every_task_must_be_on_the_machine() {
        let labelled = |label: &str| TaskNeeds {
            labels: vec![label.into()],
            now: true,
            ..Default::default()
        };
        let both = needs(&[labelled("linux"), labelled("gpu"), labelled("linux")]);
        assert_eq!(both.labels(), ["gpu", "linux"]);
        assert!(both.labels_fit(&["linux".into(), "gpu".into(), "x".into()]));
        assert!(!both.labels_fit(&["linux".into()]));
        assert!(needs(&[TaskNeeds::default()]).labels_fit(&[]));
    }

    #[test]
    fn a_limit_named_like_the_budget_is_judged_but_its_variables_are_the_budget() {
        let mut budget = budget();
        budget["limits"] = json!({
            "cpu": {"total": 9, "used": 7}, "memory": {"total": 5, "used": 5},
        });
        let ask = |name: &str, want: u32| {
            let task = TaskNeeds {
                limits: [(name.to_string(), want)].into(),
                now: true,
                ..Default::default()
            };
            judge(&needs(&[task]), &budget, &BTreeMap::new())
        };
        let offer = ask("cpu", 2);
        assert_eq!(offer.can, Can::Now);
        assert_eq!(
            (offer.values["cpu.value"], offer.values["cpu.limit"]),
            (4.0, 8.0)
        );
        assert_eq!(ask("cpu", 3).can, Can::Busy);
        let offer = ask("memory", 1);
        assert_eq!(offer.can, Can::Busy);
        assert_eq!(offer.values["memory.value"], 512.0);
        assert!(!offer.values.contains_key("memory.limit"));
    }

    #[test]
    fn each_task_is_judged_on_its_own_and_the_sum_is_not_taken() {
        assert_eq!(asks(&[cpu(4000)]), Can::Now);
        assert_eq!(asks(&[cpu(4000), cpu(4000)]), Can::Now);
        assert_eq!(asks(&[cpu(0), cpu(4001)]), Can::Busy);
        assert_eq!(asks(&[cpu(4001), cpu(8001)]), Can::Never);
        assert_eq!(asks(&[gpu(1)]), Can::Now);
        assert_eq!(asks(&[gpu(2)]), Can::Busy);
        assert_eq!(asks(&[gpu(3)]), Can::Never);
    }

    #[test]
    fn a_machine_over_its_budget_takes_not_even_a_task_that_asks_for_nothing() {
        let mut over = budget();
        over["budget"]["cpu_millis"] = json!(3500);
        let offer = judge(&needs(&[cpu(0)]), &over, &BTreeMap::new());
        assert_eq!(offer.can, Can::Busy);
    }

    #[test]
    fn a_machine_low_on_memory_takes_only_tasks_that_ask_for_nothing_now() {
        let can = |pressure: &str, task: TaskNeeds| {
            let mut budget = budget();
            budget["pressure"] = json!(pressure);
            judge(&needs(&[task]), &budget, &BTreeMap::new()).can
        };
        assert_eq!(can("normal", cpu(500)), Can::Now);
        assert_eq!(can("hold", cpu(500)), Can::Busy);
        assert_eq!(can("hold", gpu(1)), Can::Busy);
        assert_eq!(can("hold", cpu(0)), Can::Now);
        let later = TaskNeeds {
            now: false,
            ..cpu(500)
        };
        assert_eq!(can("hold", later), Can::Now);
        assert_eq!(can("hold", cpu(9000)), Can::Never);
    }

    #[test]
    fn a_limit_the_machine_does_not_define_is_never_available() {
        let wants = TaskNeeds {
            limits: [("tokens".to_string(), 1)].into(),
            now: true,
            ..Default::default()
        };
        let offer = judge(&needs(&[wants]), &budget(), &BTreeMap::new());
        assert_eq!(offer.can, Can::Never);
        assert_eq!(offer.why.as_deref(), Some("limit 'tokens' is not defined"));
    }

    #[test]
    fn the_values_carry_the_budget_and_what_the_tasks_use() {
        let offer = judge(&needs(&[gpu(1)]), &budget(), &BTreeMap::new());
        let expected = [
            ("cpu.limit", 8.0),
            ("cpu.value", 4.0),
            ("gpu.limit", 2.0),
            ("gpu.value", 1.0),
            // 메모리에는 한도가 없다.
            ("memory.value", 512.0),
        ];
        let expected = expected.map(|(name, value)| (name.to_string(), value));
        assert_eq!(offer.values, BTreeMap::from(expected));
    }

    #[test]
    fn a_pool_needs_a_free_element_or_a_script_that_creates_one() {
        let wants = needs(&[TaskNeeds {
            pools: vec!["slots".into()],
            now: true,
            ..Default::default()
        }]);
        let judged = |view: PoolView| judge(&wants, &budget(), &[("slots".into(), view)].into());
        let shown = |elements: Value, scripts: Value| {
            judged(PoolView::Shown(
                json!({"elements": elements, "scripts": scripts}),
            ))
        };
        let free = shown(json!([{"state": "free"}, {"state": "held"}]), json!([]));
        assert_eq!(free.can, Can::Now);
        assert_eq!(free.values["slots.total"], 2.0);
        assert_eq!(free.values["slots.free"], 1.0);
        assert_eq!(shown(json!([{"state": "held"}]), json!([])).can, Can::Busy);
        assert_eq!(shown(json!([]), json!(["create"])).can, Can::Now);
        assert_eq!(judged(PoolView::Missing("gone".into())).can, Can::Never);
        assert_eq!(judged(PoolView::Unread("busy".into())).can, Can::Busy);
        let broken = PoolView::Shown(json!({"error": "bad definition"}));
        assert_eq!(judged(broken).can, Can::Never);
    }

    /// 바로 열리지 않는 task는 언젠가 돌 수 있는지만 본다.
    #[test]
    fn a_task_that_opens_later_does_not_need_what_is_in_use_now() {
        let later = |task: TaskNeeds| TaskNeeds { now: false, ..task };
        assert_eq!(asks(&[cpu(4001)]), Can::Busy);
        assert_eq!(asks(&[cpu(1), later(cpu(4001))]), Can::Now);
        assert_eq!(asks(&[cpu(1), later(cpu(8001))]), Can::Never);
        assert_eq!(asks(&[gpu(2)]), Can::Busy);
        assert_eq!(asks(&[cpu(1), later(gpu(2))]), Can::Now);
        assert_eq!(asks(&[cpu(1), later(gpu(3))]), Can::Never);

        let pooled = TaskNeeds {
            pools: vec!["slots".into()],
            now: true,
            ..Default::default()
        };
        let with = |task: TaskNeeds, view: PoolView| {
            let tasks = needs(&[cpu(1), task]);
            judge(&tasks, &budget(), &[("slots".into(), view)].into()).can
        };
        let held = || PoolView::Shown(json!({"elements": [{"state": "held"}], "scripts": []}));
        assert_eq!(with(pooled.clone(), held()), Can::Busy);
        assert_eq!(with(later(pooled.clone()), held()), Can::Now);
        let missing = PoolView::Missing("gone".into());
        assert_eq!(with(later(pooled.clone()), missing), Can::Never);
        assert_eq!(
            with(later(pooled), PoolView::Unread("busy".into())),
            Can::Busy
        );
    }
}
