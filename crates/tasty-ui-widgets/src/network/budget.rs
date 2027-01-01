//! 한 인스턴스의 장부. 승인 예약과 직접 실행만 더한다.
use std::collections::HashMap;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Axis {
    pub budget: Option<u64>,
    pub used: u64,
    pub direct: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetValues {
    pub at: String,
    pub cpu: Axis,
    pub memory: Axis,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BudgetRead {
    Loading(Option<BudgetValues>),
    Ready(BudgetValues),
    Failed {
        reason: String,
        previous: Option<BudgetValues>,
    },
}
pub type BudgetMap = HashMap<String, BudgetRead>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetState {
    Loading,
    Refreshing,
    Ok,
    Stale,
    Failed,
}
impl BudgetRead {
    pub fn values(&self) -> Option<&BudgetValues> {
        match self {
            Self::Loading(v) | Self::Failed { previous: v, .. } => v.as_ref(),
            Self::Ready(v) => Some(v),
        }
    }
}
pub fn budget_state(b: Option<&BudgetRead>) -> BudgetState {
    match b {
        None | Some(BudgetRead::Loading(None)) => BudgetState::Loading,
        Some(BudgetRead::Loading(Some(_))) => BudgetState::Refreshing,
        Some(BudgetRead::Ready(_)) => BudgetState::Ok,
        Some(BudgetRead::Failed {
            previous: Some(_), ..
        }) => BudgetState::Stale,
        Some(BudgetRead::Failed { .. }) => BudgetState::Failed,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    Cpu,
    Memory,
}
#[derive(Debug)]
pub struct AxisUse {
    pub used: u64,
    pub budget: Option<u64>,
    pub ratio: Option<f32>,
    pub over: Option<String>,
    pub reserved: String,
    pub direct: String,
    pub amount: String,
    pub unit: Option<&'static str>,
    pub one: bool,
}
fn trim(n: u64, div: f64, digits: i32) -> String {
    let scale = 10f64.powi(digits);
    let value = n as f64 / div;
    let rounded = (value * scale).round() / scale;
    if rounded == 0.0 && n != 0 {
        value.to_string()
    } else {
        rounded.to_string()
    }
}
pub fn axis_use(resource: Resource, a: Axis) -> AxisUse {
    let used = a.used.saturating_add(a.direct);
    let budget = a.budget;
    let ratio = budget
        .filter(|b| *b > 0)
        .map(|b| (used as f32 / b as f32).min(1.0));
    let unit = |v| match resource {
        Resource::Cpu => "cores",
        Resource::Memory if v >= 1024 => "GiB",
        _ => "MiB",
    };
    let number = |v, u: &str| match u {
        "cores" => trim(v, 1000., 2),
        "GiB" => trim(v, 1024., 1),
        _ => v.to_string(),
    };
    let each = |v| {
        let s = number(v, unit(v));
        if resource == Resource::Cpu {
            s
        } else {
            format!("{s} {}", unit(v))
        }
    };
    let bu = unit(budget.filter(|b| *b > 0).unwrap_or(used));
    let uu = if used == 0 { bu } else { unit(used) };
    let amount = match budget {
        None => number(used, uu),
        Some(b) if uu != bu => format!("{} / {}", each(used), each(b)),
        Some(b) => format!("{} / {}", number(used, bu), number(b, bu)),
    };
    AxisUse {
        used,
        budget,
        ratio,
        amount,
        one: resource == Resource::Cpu && budget.unwrap_or(used) == 1000,
        unit: (uu == bu).then_some(bu),
        over: budget.filter(|b| *b < used).map(|b| each(used - b)),
        reserved: each(a.used),
        direct: each(a.direct),
    }
}
