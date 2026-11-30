//! child 그래프에 보이는 노드를 정하는 규칙. 지금 부르는 곳은 `terminal.tree` 뿐이다. 그래프 화면은 아직
//! 이 함수를 쓰지 않는다.
//! 뜻은 docs/features/child-terminal/index.md 의 "트리 조회" 절에 있다.
//!
//! - 전체 트리 꺼짐: 기준에서 root 까지의 조상과 기준의 모든 깊이 자손. 켜짐: 기준의 root 아래 전체.
//!   root 가 원격 출처 노드면 켜짐도 꺼짐과 같은 범위다.
//! - 부모 surface 가 어느 창에서도 살아 있지 않으면 그 자식을 root 로 둔다(registry 에만 남은 키).
//! - surface 가 아닌 부모(`codex:<thread>` 등)는 external 노드 하나이며 그 위로 따라가지 않는다.
//! - 원격 출처 부모(`attach:o<n>`)는 머신 경계 노드다. 경계 너머를 모으는 일은 이 함수가 하지 않는다.
//! - 조상 경로로 되돌아가는 부모 간선은 잘라 진단으로 남긴다.
//! - registry 두 표(부모 키 표·자식 목록)가 일치하는 관계만 그린다. 부모 키 표에만 있는 링크는 진단으로 남긴다.

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use crate::remote::agent_children::origin_of_parent;
use crate::runtime::child_terminal::{ChildEntry, ParentKey, Relations};

/// 그래프 노드의 종류와 식별자.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum NodeId {
    /// 이 Tasty 의 surface.
    Local(u32),
    /// surface 가 아닌 부모 키.
    External(String),
    /// 원격 출처 부모 키와 그 출처 번호.
    RemoteFrontier { origin: u64, key: String },
}

impl NodeId {
    /// 부모 키가 가리키는 노드. `attach:` 로 시작하지만 출처 번호를 읽지 못하면 그 키를 `Err` 로 돌려준다.
    pub(crate) fn of_key(key: &ParentKey) -> Result<Self, String> {
        match key {
            ParentKey::Surface(id) => Ok(Self::Local(*id)),
            ParentKey::External(key) => match origin_of_parent(key) {
                Some(origin) => Ok(Self::RemoteFrontier {
                    origin,
                    key: key.clone(),
                }),
                None if tasty_ipc::agent_child::is_attach_parent(key) => Err(key.clone()),
                None => Ok(Self::External(key.clone())),
            },
        }
    }

    fn key(&self) -> ParentKey {
        match self {
            Self::Local(id) => ParentKey::Surface(*id),
            Self::External(key) | Self::RemoteFrontier { key, .. } => {
                ParentKey::External(key.clone())
            }
        }
    }
}

/// 그래프에 그리지 않은 부모 간선과 그 사유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Diagnostic {
    /// 조상 경로로 되돌아가는 간선이라 잘랐다. child 가 root 가 된다.
    Cycle { child: u32, parent: u32 },
    /// 부모 surface 가 어느 창에서도 살아 있지 않다. child 가 root 가 된다.
    ParentClosed { child: u32, parent: u32 },
    /// `attach:` 로 시작하지만 출처 번호가 없는 부모 키. child 가 root 가 된다.
    MalformedParent { child: u32, parent: String },
    /// registry 의 부모 키 표에는 부모가 있지만 그 부모의 자식 목록에 없다. 두 표가 일치하는 관계만
    /// 그리므로 child 가 root 가 된다.
    RegistryMismatch { child: u32, parent: ParentKey },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) id: NodeId,
    /// 그래프에 그리는 부모. root 면 None.
    pub(crate) parent: Option<NodeId>,
    /// 부모 아래 등록된 자식 항목. 부모가 닫혀 root 가 된 자식에도 남는다.
    pub(crate) entry: Option<ChildEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChildGraph {
    pub(crate) base: NodeId,
    /// root 부터 깊이 우선 전위 순서. 형제는 surface id 순이다.
    pub(crate) nodes: Vec<Node>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// `live` 는 모든 창과 parked 세션에서 살아 있는 surface 다. 한 창의 것만 넘기면 다른 창의 부모를
/// 닫힌 것으로 본다.
pub(crate) fn visible(
    relations: &Relations,
    live: &HashSet<u32>,
    base: NodeId,
    full_tree: bool,
) -> ChildGraph {
    let mut walk = Walk {
        relations,
        live,
        cut: HashSet::new(),
        diagnostics: Vec::new(),
    };
    let path = walk.ancestors(&base);
    let mut nodes = Vec::new();
    // 원격 출처 노드는 client 연결마다 하나라 그 아래 형제가 원격 머신의 서로 다른 부모에 속할 수 있다.
    // 그래서 root 가 원격 출처면 켜짐 모드에서도 형제를 펼치지 않고 꺼짐 모드처럼 경로와 기준 아래만 싣는다.
    let expand_root = full_tree && !matches!(path[0], NodeId::RemoteFrontier { .. });
    let start = if expand_root {
        let root = path[0].clone();
        nodes.push(walk.node(root.clone(), None));
        root
    } else {
        let mut parent = None;
        for id in &path {
            nodes.push(walk.node(id.clone(), parent));
            parent = Some(id.clone());
        }
        base.clone()
    };
    walk.descend(&start, &mut nodes);
    ChildGraph {
        base,
        nodes,
        diagnostics: walk.diagnostics,
    }
}

struct Walk<'a> {
    relations: &'a Relations,
    live: &'a HashSet<u32>,
    /// 조상 경로로 되돌아가 부모 간선을 자른 자식.
    cut: HashSet<u32>,
    diagnostics: Vec<Diagnostic>,
}

impl Walk<'_> {
    /// 그래프에 그리는 부모. 그리지 않으면 None 이고 사유가 있으면 진단에 남긴다.
    fn parent(&mut self, node: &NodeId) -> Option<NodeId> {
        let NodeId::Local(child) = node else {
            return None;
        };
        if self.cut.contains(child) {
            return None;
        }
        let child = *child;
        let Some(key) = self.relations.parent_of(child) else {
            if let Some(parent) = self.relations.unmatched_parent_of(child) {
                let parent = parent.clone();
                self.note(Diagnostic::RegistryMismatch { child, parent });
            }
            return None;
        };
        match NodeId::of_key(key) {
            Ok(NodeId::Local(parent)) if !self.live.contains(&parent) => {
                self.note(Diagnostic::ParentClosed { child, parent });
                None
            }
            Ok(parent) => Some(parent),
            Err(parent) => {
                self.note(Diagnostic::MalformedParent { child, parent });
                None
            }
        }
    }

    /// 기준에서 root 까지를 root 부터 돌려준다.
    fn ancestors(&mut self, base: &NodeId) -> Vec<NodeId> {
        let mut path = vec![base.clone()];
        while let Some(parent) = self.parent(path.last().expect("path starts at the base")) {
            if path.contains(&parent) {
                // 부모가 있는 노드와 경로에 다시 닿는 부모는 모두 surface 다.
                if let (Some(NodeId::Local(child)), NodeId::Local(parent)) = (path.last(), parent) {
                    self.cut.insert(*child);
                    self.note(Diagnostic::Cycle {
                        child: *child,
                        parent,
                    });
                }
                break;
            }
            path.push(parent);
        }
        path.reverse();
        path
    }

    /// 살아 있고 간선을 자르지 않은 자식 항목. surface id 순이다.
    fn children(&self, node: &NodeId) -> Vec<ChildEntry> {
        let mut list: Vec<ChildEntry> = self
            .relations
            .children_of(&node.key())
            .iter()
            .filter(|entry| {
                self.live.contains(&entry.child_surface_id)
                    && !self.cut.contains(&entry.child_surface_id)
            })
            .cloned()
            .collect();
        list.sort_by_key(|entry| entry.child_surface_id);
        list
    }

    /// `start` 아래 모든 깊이 자손을 전위 순서로 더한다. 스냅샷에서 한 자식의 부모는 하나이고
    /// 되돌아가는 간선은 조상을 걸을 때 잘랐으므로 같은 노드에 두 번 닿지 않는다.
    fn descend(&self, start: &NodeId, nodes: &mut Vec<Node>) {
        let mut stack: Vec<(NodeId, ChildEntry)> = Vec::new();
        let push_children = |stack: &mut Vec<(NodeId, ChildEntry)>, parent: &NodeId| {
            for entry in self.children(parent).into_iter().rev() {
                stack.push((parent.clone(), entry));
            }
        };
        push_children(&mut stack, start);
        while let Some((parent, entry)) = stack.pop() {
            let id = NodeId::Local(entry.child_surface_id);
            push_children(&mut stack, &id);
            nodes.push(Node {
                id,
                parent: Some(parent),
                entry: Some(entry),
            });
        }
    }

    fn node(&self, id: NodeId, parent: Option<NodeId>) -> Node {
        let entry = match &id {
            NodeId::Local(surface) => self.relations.entry(*surface).cloned(),
            NodeId::External(_) | NodeId::RemoteFrontier { .. } => None,
        };
        Node { id, parent, entry }
    }

    fn note(&mut self, diagnostic: Diagnostic) {
        if !self.diagnostics.contains(&diagnostic) {
            self.diagnostics.push(diagnostic);
        }
    }
}
