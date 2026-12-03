//! 화면 트리의 선택 칸을 한꺼번에 읽고 쓰는 길. View의 선택 연산은 모든 노드의 칸을 id 키 작업판으로
//! 불러오고, 작업판의 값을 같은 id의 모든 노드에 다시 쓴다. 그래서 도메인 id가 겹치는 노드는 한 선택을
//! 함께 든다. 순회는 화면 반복자가 내지 않는 저장 노드까지 모두 돈다(local → mirror, 전위 순서).
//! 칸은 구조가 아니므로 이 순회와 칸 쓰기는 색인을 비우지 않는다.

use tasty_model::{Pane, PaneNode, SelectionCell, SplitNode, SurfaceLayout, Tab, Workspace};

use super::workspaces::WorkspaceRead;

/// 선택 칸을 든 저장 노드 전부. 층마다 저장 순서다.
#[derive(Default)]
pub struct SelectionNodes<'a> {
    pub workspaces: Vec<&'a Workspace>,
    pub panes: Vec<&'a Pane>,
    pub tabs: Vec<&'a Tab>,
    pub splits: Vec<&'a SplitNode>,
}

impl<'a> WorkspaceRead<'a> {
    /// workspace 숲의 선택 칸. 트리 뿌리(`CoreState`)가 든다.
    pub fn workspace_selection(self) -> &'a SelectionCell {
        self.selection
    }

    /// 선택 칸을 든 모든 저장 노드.
    pub fn selection_nodes(self) -> SelectionNodes<'a> {
        let mut nodes = SelectionNodes::default();
        for workspace in self.stored() {
            nodes.workspaces.push(workspace);
            panes(workspace.pane_layout(), &mut nodes);
        }
        nodes
    }
}

fn panes<'a>(node: &'a PaneNode, nodes: &mut SelectionNodes<'a>) {
    match node {
        PaneNode::Leaf(pane) => {
            nodes.panes.push(pane);
            for tab in &pane.tabs {
                nodes.tabs.push(tab);
                if let Some(layout) = tab.layout_if_initialized() {
                    splits(layout, nodes);
                }
            }
        }
        PaneNode::Split { first, second, .. } => {
            panes(first, nodes);
            panes(second, nodes);
        }
    }
}

fn splits<'a>(layout: &'a SurfaceLayout, nodes: &mut SelectionNodes<'a>) {
    if let SurfaceLayout::Split {
        node_id,
        first,
        second,
        ..
    } = layout
    {
        nodes.splits.push(node_id);
        splits(first, nodes);
        splits(second, nodes);
    }
}

#[cfg(test)]
mod tests {
    use tasty_model::{ChildSelection, PaneNode, SplitDirection, SurfaceDescriptor, Workspace};

    use crate::CoreState;

    fn mirror(id: u32, layout: PaneNode) -> Workspace {
        let mut workspace = Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
        workspace.mirror = true;
        workspace
    }

    #[test]
    fn selection_nodes_cover_every_stored_node_and_writes_keep_the_index() {
        let mut core = CoreState::new_base();
        let mut local = Workspace::new_with_terminal_marker(1, "l1".into(), 10, 100, 1000);
        local.pane_layout_mut().find_pane_mut(10).unwrap().tabs[0].split_surface_by_id_generic(
            1000,
            SplitDirection::Horizontal,
            SurfaceDescriptor::new(1001, "empty"),
        );
        core.push_local_workspace(local);
        // 같은 id(20)의 pane 둘과 같은 id(2)의 workspace 둘. 화면 반복자는 id 2마다 첫 workspace를 내므로
        // 두 번째 workspace 2(pane 30)는 화면에 나오지 않는다.
        core.push_mirror_workspace(mirror(
            2,
            PaneNode::split(
                SplitDirection::Vertical,
                0.5,
                PaneNode::Leaf(tasty_model::Pane::new(20, vec![])),
                PaneNode::Leaf(tasty_model::Pane::new_with_terminal_marker(20, 200, 2000)),
            ),
        ));
        core.push_mirror_workspace(mirror(
            2,
            PaneNode::Leaf(tasty_model::Pane::new_with_terminal_marker(30, 300, 3000)),
        ));
        let read = core.workspaces();
        assert!(read.iter().all(|w| w.pane_layout().find_pane(30).is_none()));
        let nodes = read.selection_nodes();
        assert_eq!(
            nodes.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            [1, 2, 2]
        );
        assert_eq!(
            nodes.panes.iter().map(|p| p.id).collect::<Vec<_>>(),
            [10, 20, 20, 30]
        );
        assert_eq!(
            nodes.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
            [100, 200, 300]
        );
        assert_eq!(nodes.splits.len(), 1);

        let built = core.node_of_pane(20);
        assert!(built.is_some());
        let read = core.workspaces();
        let nodes = read.selection_nodes();
        nodes.panes[1]
            .tab_selection()
            .write_selection(ChildSelection {
                selected: Some(7),
                previous_order: vec![7],
            });
        nodes.splits[0].hint().write_selection(Some(false));
        read.workspace_selection().write_selection(ChildSelection {
            selected: Some(2),
            previous_order: vec![1, 2],
        });
        assert!(
            core.index.get().is_some(),
            "cell writes keep the tree index"
        );
        assert_eq!(core.node_of_pane(20), built);
        assert_eq!(
            core.workspaces().workspace_selection().get().selected,
            Some(2)
        );
    }
}
