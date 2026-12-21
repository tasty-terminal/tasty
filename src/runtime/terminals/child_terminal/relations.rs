//! child 그래프가 읽는 부모·자식 관계 사본. registry 를 한 번 잠가 복사하므로 부모를 따라 여러 번
//! 조회하는 동안 관계가 바뀌지 않는다. 보이는 집합 규칙은 `runtime::child_graph` 에 있다.

use std::collections::HashMap;

use super::{ChildEntry, ChildTerminalRegistry, ParentKey, RegistryData};

/// 한 시점의 자식 → 부모 키와 부모 키 → 자식 항목.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Relations {
    parent_of: HashMap<u32, ParentKey>,
    children: HashMap<ParentKey, Vec<ChildEntry>>,
    /// 부모 키 표에는 있지만 그 부모 목록에 없어 간선으로 싣지 않은 자식 → 부모 키.
    unmatched: HashMap<u32, ParentKey>,
}

impl Relations {
    pub(crate) fn extend_owned(&mut self, source: Self, owned: &std::collections::HashSet<u32>) {
        self.parent_of.extend(
            source
                .parent_of
                .into_iter()
                .filter(|(id, _)| owned.contains(id)),
        );
        self.unmatched.extend(
            source
                .unmatched
                .into_iter()
                .filter(|(id, _)| owned.contains(id)),
        );
        for (key, entries) in source.children {
            self.children.entry(key).or_default().extend(
                entries
                    .into_iter()
                    .filter(|e| owned.contains(&e.child_surface_id)),
            );
        }
    }

    /// 부모 키 표와 자식 목록이 서로 가리키는 관계만 간선으로 싣는다. 자식 항목은 그 자식의 부모 키
    /// 아래에 있는 것만, 부모 키는 그 부모 목록에 실제로 있는 자식만 남기고, 한 목록 안에 같은 자식이
    /// 여럿이면 처음 것 하나만 남긴다. 그래서 한 자식은 많아야 한 간선이고, 조상 걷기(부모 키)와 자손
    /// 걷기(목록)가 같은 간선을 본다. 어긋난 기록은 registry 가 정리하지 못한 꼴(`unregister`가 목록에서
    /// 못 찾은 부모 키 등)이거나 손상된 파일이다.
    fn of(data: &RegistryData) -> Self {
        let mut recorded: HashMap<u32, ParentKey> = data
            .parent_of
            .iter()
            .map(|(child, parent)| (*child, ParentKey::Surface(*parent)))
            .collect();
        for (child, key) in &data.external_parent_of {
            recorded
                .entry(*child)
                .or_insert_with(|| ParentKey::External(key.clone()));
        }
        let surface_lists = data
            .children
            .iter()
            .map(|(parent, list)| (ParentKey::Surface(*parent), list));
        let external_lists = data
            .external_children
            .iter()
            .map(|(key, list)| (ParentKey::External(key.clone()), list));
        let mut parent_of = HashMap::new();
        let mut children = HashMap::new();
        for (parent, list) in surface_lists.chain(external_lists) {
            let mut kept: Vec<ChildEntry> = Vec::new();
            for entry in list {
                let child = entry.child_surface_id;
                if recorded.get(&child) == Some(&parent) && !parent_of.contains_key(&child) {
                    parent_of.insert(child, parent.clone());
                    kept.push(entry.clone());
                }
            }
            if !kept.is_empty() {
                children.insert(parent, kept);
            }
        }
        // 부모 키 표에만 있는 링크는 버리되 진단할 수 있게 남긴다. 다른 부모 목록에만 있는 항목은
        // 그 자식이 부모 키 쪽 목록 아래 그려지거나(키가 맞을 때) 이 표에 남으므로 따로 두지 않는다.
        let unmatched = recorded
            .into_iter()
            .filter(|(child, _)| !parent_of.contains_key(child))
            .collect();
        Self {
            parent_of,
            children,
            unmatched,
        }
    }

    /// 시험이 registry 없이 관계를 짓는다. 자식 항목의 index 는 부모마다 0부터 붙인다.
    #[cfg(test)]
    pub(crate) fn from_edges(edges: &[(ParentKey, u32)]) -> Self {
        let mut relations = Self::default();
        for (parent, child) in edges {
            relations.parent_of.insert(*child, parent.clone());
            let list = relations.children.entry(parent.clone()).or_default();
            let index = u32::try_from(list.len()).expect("test fixture size");
            list.push(ChildEntry {
                child_surface_id: *child,
                index,
                cwd: None,
                role: None,
                nickname: None,
            });
        }
        relations
    }

    pub(crate) fn parent_of(&self, child: u32) -> Option<&ParentKey> {
        self.parent_of.get(&child)
    }

    /// 부모 키 표에만 있어 간선으로 싣지 않은 부모 키.
    pub(crate) fn unmatched_parent_of(&self, child: u32) -> Option<&ParentKey> {
        self.unmatched.get(&child)
    }

    pub(crate) fn children_of(&self, parent: &ParentKey) -> &[ChildEntry] {
        self.children.get(parent).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 자식이 부모 아래에 등록된 항목.
    pub(crate) fn entry(&self, child: u32) -> Option<&ChildEntry> {
        self.children_of(self.parent_of(child)?)
            .iter()
            .find(|entry| entry.child_surface_id == child)
    }
}

impl ChildTerminalRegistry {
    /// 이 engine 사본의 관계 전체. 저장 병합으로 받은 다른 창의 관계도 들어 있다.
    pub(crate) fn relations(&self) -> Relations {
        self.read(Relations::of)
    }

    /// 시험이 부모 키 표는 두고 부모 목록에서만 자식을 빼, 두 표가 어긋난 기록을 만든다.
    #[cfg(test)]
    pub(crate) fn drop_list_entry_only(&mut self, parent: &ParentKey, child: u32) {
        self.edit(|data| {
            let list = match parent {
                ParentKey::Surface(surface) => data.children.get_mut(surface),
                ParentKey::External(key) => data.external_children.get_mut(key),
            };
            if let Some(list) = list {
                list.retain(|entry| entry.child_surface_id != child);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::files::file_writer;
    use crate::runtime::terminals::child_terminal::Hub;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tasty_utils::batch_writer::{Limits, SystemClock};
    use tasty_utils::local_path::LocalPathExt as _;

    fn entry(child: u32, index: u32) -> ChildEntry {
        ChildEntry {
            child_surface_id: child,
            index,
            cwd: None,
            role: None,
            nickname: Some(format!("n{child}")),
        }
    }

    /// Given surface 부모와 External 부모 아래 자식, When 사본을 뜨면, Then 두 종류 간선과 항목을 모두 싣는다.
    #[test]
    fn the_snapshot_carries_surface_and_external_edges_with_their_entries() {
        let mut registry = ChildTerminalRegistry::default();
        registry.register_child(10, entry(11, 0));
        registry.register_child(11, entry(12, 3));
        let codex = ParentKey::External("codex:t1".into());
        registry.register_child(codex.clone(), entry(20, 0));

        let relations = registry.relations();

        assert_eq!(relations.parent_of(11), Some(&ParentKey::Surface(10)));
        assert_eq!(relations.parent_of(12), Some(&ParentKey::Surface(11)));
        assert_eq!(relations.parent_of(20), Some(&codex));
        assert_eq!(relations.parent_of(10), None);
        assert_eq!(relations.children_of(&codex), &[entry(20, 0)]);
        assert_eq!(relations.entry(12), Some(&entry(12, 3)));
        assert!(relations.children_of(&ParentKey::Surface(12)).is_empty());
    }

    /// Given 두 부모 목록에 같은 자식이 있는 어긋난 기록, When 사본을 뜨면, Then 그 자식의 부모 키
    /// 아래에서만 간선이다. 그래서 그래프에서 한 자식은 한 자리에만 나온다.
    #[test]
    fn a_child_listed_under_two_parents_is_an_edge_only_under_its_recorded_parent() {
        let mut data = RegistryData::default();
        data.children.insert(1, vec![entry(5, 0)]);
        data.children.insert(2, vec![entry(5, 0)]);
        data.parent_of.insert(5, 1);
        let relations = Relations::of(&data);
        assert_eq!(
            relations.children_of(&ParentKey::Surface(1)),
            &[entry(5, 0)]
        );
        assert!(relations.children_of(&ParentKey::Surface(2)).is_empty());
        // 다른 부모 목록에만 있는 항목은 제 부모 아래 그려지므로 어긋난 링크로 남기지 않는다.
        assert_eq!(relations.unmatched_parent_of(5), None);
    }

    /// 기준 노드가 응답에 정확히 한 번 나오고, 꺼짐 모드의 간선이 켬 모드에도 같은 부모로 있다.
    fn assert_base_once_and_same_edges(data: &RegistryData, base: u32) {
        use crate::runtime::terminals::child_graph::{NodeId, visible};
        let relations = Relations::of(data);
        let live: std::collections::HashSet<u32> = (1..=9).collect();
        let off = visible(&relations, &live, NodeId::Local(base), false);
        let on = visible(&relations, &live, NodeId::Local(base), true);
        for graph in [&off, &on] {
            let times = graph
                .nodes
                .iter()
                .filter(|node| node.id == NodeId::Local(base))
                .count();
            assert_eq!(times, 1, "{graph:?}");
            let mut seen = std::collections::HashSet::new();
            assert!(
                graph.nodes.iter().all(|node| seen.insert(node.id.clone())),
                "{graph:?}"
            );
        }
        for node in &off.nodes {
            let same = on.nodes.iter().find(|other| other.id == node.id);
            assert_eq!(
                same.map(|other| &other.parent),
                Some(&node.parent),
                "{off:?} / {on:?}"
            );
        }
    }

    /// Given 부모 키 표에만 있고 부모 목록에는 없는 기준 3(`parent_of{3:2, 2:1}`, `children{1:[2]}`), When 두 모드로
    /// 보면, Then 3은 부모 없는 root 로 한 번 나오고 두 모드의 간선이 같다.
    #[test]
    fn a_base_only_in_the_parent_index_is_a_root_once_in_both_modes() {
        let mut data = RegistryData::default();
        data.parent_of.insert(3, 2);
        data.parent_of.insert(2, 1);
        data.children.insert(1, vec![entry(2, 0)]);
        let relations = Relations::of(&data);
        assert_eq!(relations.parent_of(3), None);
        assert_eq!(
            relations.unmatched_parent_of(3),
            Some(&ParentKey::Surface(2))
        );
        assert_eq!(relations.parent_of(2), Some(&ParentKey::Surface(1)));
        assert_eq!(relations.unmatched_parent_of(2), None);
        assert_base_once_and_same_edges(&data, 3);
    }

    /// Given 한 부모 목록에 같은 자식이 두 번 있는 기록(기준 자신이 중복, 기준의 자식이 중복 두 꼴), When 두
    /// 모드로 보면, Then 그 자식은 한 번만 나온다.
    #[test]
    fn a_child_listed_twice_under_one_parent_appears_once() {
        let mut base_twice = RegistryData::default();
        base_twice.parent_of.insert(3, 1);
        base_twice
            .children
            .insert(1, vec![entry(3, 0), entry(3, 1)]);
        assert_eq!(
            Relations::of(&base_twice).children_of(&ParentKey::Surface(1)),
            &[entry(3, 0)]
        );
        assert_base_once_and_same_edges(&base_twice, 3);

        let mut kid_twice = RegistryData::default();
        kid_twice.parent_of.insert(3, 1);
        kid_twice.parent_of.insert(4, 3);
        kid_twice.parent_of.insert(5, 4);
        kid_twice.children.insert(1, vec![entry(3, 0)]);
        kid_twice.children.insert(3, vec![entry(4, 0), entry(4, 1)]);
        kid_twice.children.insert(4, vec![entry(5, 0)]);
        assert_base_once_and_same_edges(&kid_twice, 3);
        let graph = crate::runtime::terminals::child_graph::visible(
            &Relations::of(&kid_twice),
            &(1..=9).collect(),
            crate::runtime::terminals::child_graph::NodeId::Local(3),
            false,
        );
        assert_eq!(graph.nodes.len(), 4, "1·3·4·5 한 번씩: {graph:?}");
    }

    /// Given 한 Hub 를 나눈 두 engine 사본, When 한쪽이 등록·저장하고 다른 쪽이 자기 저장으로 파일과 병합하면,
    /// Then 다른 쪽 사본의 관계에도 그 간선이 있다. 다른 창이 소유한 부모를 그래프가 따라갈 수 있는 근거다.
    #[test]
    fn another_engines_saved_relation_reaches_this_engines_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let hub = Hub::new(Some(root.path().join_local("registry.json")));
        let mut parts = file_writer::start(
            Arc::new(tasty_settings::FileSettingsStorage),
            Limits::default(),
            Arc::new(SystemClock),
            Arc::new(|| {}),
        )
        .unwrap();
        hub.attach(parts.writer.handle());
        until(|| hub.ready());
        let mut window_a = ChildTerminalRegistry::from_hub(&hub);
        window_a.bind_slot(Some(1));
        let mut window_b = ChildTerminalRegistry::from_hub(&hub);
        window_b.bind_slot(Some(2));

        window_a.register_child(30, entry(31, 0));
        let ticket = window_a.submit().unwrap();
        until(|| ticket.poll().is_some());
        assert_eq!(window_b.relations().parent_of(31), None, "병합 전에는 없다");
        let merge = window_b.submit().unwrap();
        until(|| merge.poll().is_some());

        let seen = window_b.relations();
        assert_eq!(seen.parent_of(31), Some(&ParentKey::Surface(30)));
        assert_eq!(seen.entry(31), Some(&entry(31, 0)));
        until(|| {
            hub.poll();
            hub.admission_drained()
        });
        drop((window_a, window_b));
        until(|| parts.writer.poll_shutdown() == 0);
    }

    /// holds_by 로 바꾸지 않는다. 조건(hub.ready, ticket.poll)이 안에서 hub.poll 로 진행한다.
    fn until(mut ready: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < end, "registry receipt deadline");
            std::thread::yield_now();
        }
    }
}
