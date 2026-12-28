//! 자리 사이의 관계와, 관계로 정해지는 판정: 열어도 되는가, 건너뛰는가, 기다리는가.

use std::collections::{BTreeMap, BTreeSet};

use crate::binding::InputBinding;
use crate::definition::OnFailure;
use crate::plan::Slot;
use crate::record::{SkipReason, SlotRecord, SlotState};

/// job 하나의 자리와 그 사이의 간선.
pub(crate) struct JobGraph<'a> {
    slots: BTreeMap<&'a str, &'a Slot>,
    /// 전이 대상 → 그 대상을 고를 수 있는 자리.
    controls: BTreeMap<String, Vec<&'a str>>,
    /// 대신할 자리 → 원래 자리.
    mains: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> JobGraph<'a> {
    pub fn new(slots: impl Iterator<Item = &'a Slot>) -> Self {
        let mut graph = Self {
            slots: BTreeMap::new(),
            controls: BTreeMap::new(),
            mains: BTreeMap::new(),
        };
        for slot in slots {
            graph.slots.insert(&slot.id, slot);
            for target in slot.selects() {
                graph.controls.entry(target).or_default().push(&slot.id);
            }
            if let OnFailure::Fallback { task } = &slot.on_failure {
                graph.mains.entry(task).or_default().push(&slot.id);
            }
        }
        graph
    }

    fn controls_of(&self, id: &str) -> &[&'a str] {
        self.controls.get(id).map_or(&[], Vec::as_slice)
    }

    fn mains_of(&self, id: &str) -> &[&'a str] {
        self.mains.get(id).map_or(&[], Vec::as_slice)
    }

    /// 자리가 실패하면 대신할 자리.
    fn fallback_of(&self, id: &str) -> Option<&'a str> {
        match &self.slots.get(id)?.on_failure {
            OnFailure::Fallback { task } => Some(task),
            _ => None,
        }
    }

    /// 순서나 값 때문에 먼저 끝나야 하는 자리.
    fn sources(&self, id: &str) -> Vec<&'a str> {
        let Some(slot) = self.slots.get(id) else {
            return Vec::new();
        };
        slot.depends_on
            .iter()
            .map(String::as_str)
            .chain(slot.bindings.values().flat_map(InputBinding::slots))
            .collect()
    }

    /// 순서·값·전이로 들어오는 자리.
    pub fn incoming(&self, id: &str) -> Vec<&'a str> {
        let mut out = self.sources(id);
        out.extend(self.controls_of(id));
        out
    }

    /// 간선으로 닿는 자리 전부. 순서로 기다리는 자리의 대신할 자리도 든다. 그 결과가 이 자리의 판정에 쓰인다.
    pub fn touching(&self, id: &str) -> BTreeSet<String> {
        let Some(slot) = self.slots.get(id) else {
            return BTreeSet::new();
        };
        let mut out: BTreeSet<String> = self.incoming(id).into_iter().map(String::from).collect();
        out.extend(self.mains_of(id).iter().map(|main| main.to_string()));
        out.extend(self.fallback_of(id).map(String::from));
        out.extend(slot.selects());
        let covers = slot.depends_on.iter().filter_map(|d| self.fallback_of(d));
        out.extend(covers.map(String::from));
        out
    }

    /// `from` 이 `id` 의 앞 자리인가. 순서·값·전이·fallback 간선을 거슬러 간다.
    pub fn precedes(&self, from: &str, id: &str) -> bool {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut left: Vec<&str> = vec![id];
        while let Some(at) = left.pop() {
            let before = self.incoming(at).into_iter();
            for source in before.chain(self.mains_of(at).iter().copied()) {
                if source == from {
                    return true;
                }
                if seen.insert(source) {
                    left.push(source);
                }
            }
        }
        false
    }

    /// 자리마다 끝나기를 기다리는 자리. 대신할 자리는 원래 자리가 끝나기를 기다리고, 원래 자리를 순서로 기다리는
    /// 자리는 그것이 실패하면 대신할 자리가 끝나기를 기다린다.
    fn waits(&self) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
        self.slots
            .iter()
            .map(|(id, slot)| {
                let mut on: BTreeSet<&str> = self.incoming(id).into_iter().collect();
                on.extend(self.mains_of(id));
                on.extend(
                    slot.depends_on
                        .iter()
                        .filter_map(|dep| self.fallback_of(dep)),
                );
                (*id, on)
            })
            .collect()
    }

    /// `from` 가운데 하나라도 끝나기를 기다리는 자리 전부. 사이에 다른 자리를 두고 기다리는 자리도 든다.
    pub fn following(&self, from: &BTreeSet<String>) -> BTreeSet<String> {
        let waits = self.waits();
        let mut out: BTreeSet<&str> = BTreeSet::new();
        loop {
            let before = out.len();
            for (id, on) in &waits {
                if on.iter().any(|s| from.contains(*s) || out.contains(s)) {
                    out.insert(id);
                }
            }
            if out.len() == before {
                return out.into_iter().map(String::from).collect();
            }
        }
    }

    /// 서로를 기다려 영영 돌지 못하는 자리의 고리.
    pub fn cycle(&self) -> Option<Vec<String>> {
        // 앞 자리가 모두 빠진 자리를 차례로 뺀다. 남은 것은 고리이거나 고리를 기다린다.
        let waits = self.waits();
        let mut waiters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, on) in &waits {
            for source in on {
                waiters.entry(source).or_default().push(id);
            }
        }
        let mut left: BTreeMap<&str, usize> =
            waits.iter().map(|(id, on)| (*id, on.len())).collect();
        let mut free: Vec<&str> = left
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(id, _)| *id)
            .collect();
        while let Some(id) = free.pop() {
            left.remove(id);
            for waiter in waiters.get(id).into_iter().flatten() {
                if let Some(n) = left.get_mut(waiter) {
                    *n -= 1;
                    if *n == 0 {
                        free.push(waiter);
                    }
                }
            }
        }
        // 남은 자리는 저마다 남은 자리를 기다리므로 따라가면 반드시 지나온 자리로 돌아온다.
        let mut path: Vec<&str> = Vec::new();
        let mut at = *left.keys().next()?;
        while !path.contains(&at) {
            path.push(at);
            at = waits[at].iter().find(|s| left.contains_key(**s))?;
        }
        let start = path.iter().position(|id| *id == at)?;
        Some(path[start..].iter().map(|id| id.to_string()).collect())
    }

    /// 선택되지 않아 끝날 수 있는 자리: 전이 대상이거나, 들어오는 경로가 모두 그런 자리에서만 온다.
    pub fn may_be_not_selected(&self) -> BTreeSet<&str> {
        let mut out: BTreeSet<&str> = self.controls.keys().map(String::as_str).collect();
        loop {
            let before = out.len();
            for id in self.slots.keys() {
                let sources = self.sources(id);
                if !sources.is_empty() && sources.iter().all(|s| out.contains(s)) {
                    out.insert(id);
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }
}

/// 기다리는 자리의 판정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Readiness {
    Open,
    Skip(SkipReason),
}

/// 앞 자리 하나에서 오는 간선의 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Edge {
    Pending,
    /// 성공했다. 전이 간선이면 이 자리를 골랐다.
    Available,
    /// 이 자리를 고르지 않았거나, 앞 자리 자신이 선택되지 않았다.
    NotSelected,
    /// 성공 결과를 내지 못했다.
    Unavailable(SkipReason),
}

fn unavailable(source: &str, state: impl Into<String>) -> SkipReason {
    SkipReason::UpstreamUnavailable {
        source: source.to_string(),
        source_state: state.into(),
    }
}

/// 자리들의 지금 상태로 하는 판정.
pub(crate) struct Judge<'a> {
    pub graph: &'a JobGraph<'a>,
    pub slots: &'a BTreeMap<String, SlotRecord>,
}

impl Judge<'_> {
    /// 자리를 열지 건너뛸지. 더 기다려야 하면 없다.
    pub fn readiness(&self, id: &str) -> Option<Readiness> {
        let slot = self.graph.slots.get(id)?;
        match self.path_readiness(slot)? {
            Err(reason)
                if reason != SkipReason::BranchNotSelected
                    && slot.on_failure == OnFailure::ContinueDownstream =>
            {
                Some(Readiness::Open)
            }
            Err(reason) => Some(Readiness::Skip(reason)),
            Ok(()) => Some(Readiness::Open),
        }
    }

    /// 결과만 받는 자리([`crate::Given`])를 기다리는 중이지만, 그 결과가 무엇이든 건너뛸 자리면 그 까닭. 성공해야 하는
    /// 앞 자리가 이미 성공하지 못했고, 아직 끝나지 않은 앞 자리가 모두 결과만 받는 자리일 때다. [`Self::open_ended`] 인
    /// 자리는 정하지 않는다.
    pub fn settled_skip(&self, id: &str) -> Option<SkipReason> {
        let slot = self.graph.slots.get(id)?;
        if self.open_ended(slot) {
            return None;
        }
        let given = |id: &str| self.graph.slots.get(id).is_some_and(|s| s.is_given());
        for source in self.graph.sources(id) {
            if self.edge(source)? == Edge::Pending && !given(source) {
                return None;
            }
        }
        for dep in &slot.depends_on {
            // 실패한 자리를 대신할 자리가 안에서 아직 돌 수 있다.
            let covering = self.lost(dep).is_some() && self.covered(dep).is_none();
            if covering && !self.graph.fallback_of(dep).is_some_and(given) {
                return None;
            }
        }
        self.required(slot).find_map(|source| self.lost(source))
    }

    /// `id` 를 건너뛰면 결과와 상관없이 열리지 않는 자리 전부. `id` 도 든다. 성공해야 하는 앞 자리가 이 가운데 있거나
    /// 이미 성공하지 못한 자리다. [`Self::open_ended`] 인 자리는 넣지 않는다.
    pub fn skipped_with(&self, id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::from([id.to_string()]);
        loop {
            let before = out.len();
            for (id, slot) in &self.graph.slots {
                let gone = |source: &str| out.contains(source) || self.lost(source).is_some();
                if !self.open_ended(slot) && self.required(slot).any(gone) {
                    out.insert(id.to_string());
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }

    /// 성공해야 하는 앞 자리가 성공하지 못한 것만으로 건너뛴다고 정할 수 없는 자리인가. 앞 자리가 실패해도 여는 자리와,
    /// 선택되지 않은 것으로 끝날 수도 있는 자리(전이 대상, 대신할 자리)다.
    fn open_ended(&self, slot: &Slot) -> bool {
        slot.on_failure == OnFailure::ContinueDownstream
            || !self.graph.controls_of(&slot.id).is_empty()
            || !self.graph.mains_of(&slot.id).is_empty()
    }

    /// 성공하지 못하면 이 자리를 열 수 없는 앞 자리. 대신할 자리가 성공했거나 아직 성공할 수 있는 앞 자리는 뺀다.
    fn required<'s>(&'s self, slot: &'s Slot) -> impl Iterator<Item = &'s str> {
        let ordered = slot.depends_on.iter().map(String::as_str);
        let read = slot.bindings.values().filter_map(|binding| match binding {
            InputBinding::FromTask { source, .. } => Some(source.from_task.as_str()),
            _ => None,
        });
        ordered
            .filter(|dep| self.covered(dep) == Some(false))
            .chain(read)
    }

    /// 성공하지 못하고 끝난 자리면 그 까닭.
    fn lost(&self, id: &str) -> Option<SkipReason> {
        match self.edge(id)? {
            Edge::Unavailable(reason) => Some(reason),
            Edge::Pending | Edge::Available | Edge::NotSelected => None,
        }
    }

    fn path_readiness(&self, slot: &Slot) -> Option<Result<(), SkipReason>> {
        if let Some(reason) = self.standby(&slot.id)? {
            return Some(Err(reason));
        }
        let controls = self.graph.controls_of(&slot.id);
        if !controls.is_empty()
            && let Err(reason) = self.selected(controls, &slot.id)?
        {
            return Some(Err(reason));
        }
        let mut paths = Paths::default();
        for dep in &slot.depends_on {
            let edge = match self.edge(dep)? {
                Edge::Unavailable(_) if self.covered(dep)? => Edge::Available,
                other => other,
            };
            paths.strict(edge)?;
        }
        for (field, binding) in &slot.bindings {
            self.binding(binding, slot.may_be_absent.contains(field), &mut paths)?;
        }
        Some(paths.decide(controls.is_empty()))
    }

    fn edge(&self, id: &str) -> Option<Edge> {
        let rec = self.slots.get(id)?;
        Some(match rec.state {
            SlotState::Succeeded => Edge::Available,
            SlotState::Skipped if rec.skip == Some(SkipReason::BranchNotSelected) => {
                Edge::NotSelected
            }
            s if s.is_terminal() => Edge::Unavailable(unavailable(id, s.name())),
            _ => Edge::Pending,
        })
    }

    /// 대신할 자리의 판정. 원래 자리가 모두 끝날 때까지 기다리고, 하나라도 실패가 아니면 돌지 않는다.
    /// 대신할 자리가 아니거나 원래 자리가 모두 실패했으면 안쪽이 없다. 선언 순서는 판정을 바꾸지 않는다.
    fn standby(&self, id: &str) -> Option<Option<SkipReason>> {
        let mut unneeded = false;
        let mut stopped: Option<(&str, SkipReason)> = None;
        for main in self.graph.mains_of(id) {
            match self.edge(main)? {
                Edge::Pending => return None,
                Edge::Available | Edge::NotSelected => unneeded = true,
                Edge::Unavailable(_) if self.slots.get(*main)?.state == SlotState::Failed => {}
                Edge::Unavailable(why) => {
                    if stopped.as_ref().is_none_or(|(first, _)| *main < *first) {
                        stopped = Some((*main, why));
                    }
                }
            }
        }
        Some(if unneeded {
            Some(SkipReason::BranchNotSelected)
        } else {
            stopped.map(|(_, why)| why)
        })
    }

    /// 전이 간선 가운데 하나라도 이 자리를 골랐는가.
    fn selected(&self, sources: &[&str], id: &str) -> Option<Result<(), SkipReason>> {
        let mut selected = false;
        let mut failed = None;
        for source in sources {
            match self.edge(source)? {
                Edge::Pending => return None,
                Edge::NotSelected => {}
                Edge::Unavailable(reason) => {
                    failed.get_or_insert(reason);
                }
                Edge::Available => {
                    let route = self.slots.get(*source)?.route.as_ref();
                    selected |= route.is_some_and(|r| r.selected.iter().any(|s| s == id));
                }
            }
        }
        Some(match failed {
            Some(reason) => Err(reason),
            None if selected => Ok(()),
            None => Err(SkipReason::BranchNotSelected),
        })
    }

    /// 실패한 자리를 대신한 자리가 성공했는가. 아직 끝나지 않았으면 기다린다.
    fn covered(&self, main: &str) -> Option<bool> {
        let Some(task) = self.graph.fallback_of(main) else {
            return Some(false);
        };
        match self.edge(task)? {
            Edge::Pending => None,
            edge => Some(edge == Edge::Available),
        }
    }

    fn binding(&self, binding: &InputBinding, optional: bool, paths: &mut Paths) -> Option<()> {
        match binding {
            InputBinding::FromTask { source, .. } => {
                let from = source.from_task.as_str();
                let edge = self.edge(from)?;
                // 선택되지 않은 자리에는 값이 없다. 빠져도 되는 필드만 없이 진행한다.
                if edge == Edge::NotSelected && !optional {
                    paths.fail(unavailable(from, "not_selected"));
                }
                paths.strict(edge)
            }
            InputBinding::OneOf { sources, .. } => {
                let mut succeeded = false;
                for s in sources {
                    let edge = self.edge(&s.from_task)?;
                    succeeded |= edge == Edge::Available;
                    paths.merge(edge)?;
                }
                if !succeeded && !optional {
                    let first = sources.first().map_or("", |s| s.from_task.as_str());
                    paths.fail(unavailable(first, "no one_of source succeeded"));
                }
                Some(())
            }
            InputBinding::RecordsOf { slots } => {
                slots.iter().try_for_each(|id| paths.merge(self.edge(id)?))
            }
            InputBinding::Literal(_)
            | InputBinding::FromJob { .. }
            | InputBinding::FromInput { .. }
            | InputBinding::Take { .. } => Some(()),
        }
    }
}

/// 순서·값 간선의 집계.
#[derive(Default)]
struct Paths {
    seen: bool,
    /// 선택된 앞 자리가 하나라도 있다.
    live: bool,
    failed: Option<SkipReason>,
}

impl Paths {
    /// 앞 자리가 성공해야 하는 간선. 기다려야 하면 없다.
    fn strict(&mut self, edge: Edge) -> Option<()> {
        if let Edge::Unavailable(reason) = &edge {
            self.fail(reason.clone());
        }
        self.merge(edge)
    }

    /// 앞 자리가 끝나기만 하면 되는 간선.
    fn merge(&mut self, edge: Edge) -> Option<()> {
        self.seen = true;
        match edge {
            Edge::Pending => return None,
            Edge::NotSelected => {}
            Edge::Available | Edge::Unavailable(_) => self.live = true,
        }
        Some(())
    }

    fn fail(&mut self, reason: SkipReason) {
        self.failed.get_or_insert(reason);
    }

    /// 전이로 고른 자리가 아니면서 들어오는 경로가 모두 선택되지 않았으면 이 자리도 선택되지 않는다.
    fn decide(self, no_controls: bool) -> Result<(), SkipReason> {
        if no_controls && self.seen && !self.live {
            return Err(SkipReason::BranchNotSelected);
        }
        self.failed.map_or(Ok(()), Err)
    }
}
