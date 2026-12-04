use crate::FocusDirection;
use crate::SurfaceDescriptor;
use crate::SurfaceLeaf;
use crate::{
    BinaryTree, DividerInfo, PhysicalPx, PhysicalRect, SURFACE_BORDER_WIDTH, SplitDirection,
    SurfaceId,
};

/// A surface and its screen region, returned by `surface_regions()`.
pub struct SurfaceRegion<'a> {
    pub id: SurfaceId,
    pub rect: PhysicalRect,
    pub surface: &'a SurfaceDescriptor,
}

pub enum SurfaceLayout {
    /// A single surface leaf node. Can be any surface type (Terminal, Markdown, Explorer, etc.).
    /// The leaf carries its descriptor and the slot for the kind instance.
    Leaf(SurfaceLeaf),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<SurfaceLayout>,
        second: Box<SurfaceLayout>,
        /// The split's node key, stable only during this runtime, with its default-focus hint cell.
        /// Outside tasty-model read it with [`SurfaceLayout::split_node`].
        node_id: crate::SplitNode,
    },
}

impl BinaryTree for SurfaceLayout {
    type Id = SurfaceId;
    /// surface 간격은 물리 두께를 사용하므로 배율을 적용하지 않는다.
    fn border_width(_scale_factor: f32) -> PhysicalPx {
        SURFACE_BORDER_WIDTH
    }

    fn split_parts(&self) -> Option<(SplitDirection, f32, &Self, &Self)> {
        match self {
            SurfaceLayout::Leaf(_) => None,
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                ..
            } => Some((*direction, *ratio, first, second)),
        }
    }

    fn split_parts_mut(&mut self) -> Option<(SplitDirection, &mut f32, &mut Self, &mut Self)> {
        match self {
            SurfaceLayout::Leaf(_) => None,
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                ..
            } => Some((*direction, ratio, &mut **first, &mut **second)),
        }
    }

    fn leaf_id(&self) -> Option<SurfaceId> {
        match self {
            SurfaceLayout::Leaf(s) => s.surface_id(),
            _ => None,
        }
    }
}

impl SurfaceLayout {
    /// A new leaf with an empty instance slot.
    pub fn leaf(surface: impl Into<SurfaceLeaf>) -> Self {
        SurfaceLayout::Leaf(surface.into())
    }

    /// A split from its parts. Pass a moved [`crate::SplitNode`] to keep a split's key and hint, or
    /// [`crate::SplitNode::allocate`] for a new split.
    pub fn split(
        direction: SplitDirection,
        ratio: f32,
        first: SurfaceLayout,
        second: SurfaceLayout,
        node: crate::SplitNode,
    ) -> Self {
        SurfaceLayout::Split {
            direction,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
            node_id: node,
        }
    }

    /// The split node of this node, or None for a leaf.
    pub fn split_node(&self) -> Option<&crate::SplitNode> {
        match self {
            SurfaceLayout::Leaf(_) => None,
            SurfaceLayout::Split { node_id, .. } => Some(node_id),
        }
    }

    pub fn split_node_ids(&self, out: &mut Vec<crate::NodeKey>) {
        self.for_each_split(&mut |node| out.push(node.id()));
    }

    /// Visit every surface split node, in pre-order.
    pub fn for_each_split(&self, f: &mut dyn FnMut(&crate::SplitNode)) {
        if let Self::Split {
            node_id,
            first,
            second,
            ..
        } = self
        {
            f(node_id);
            first.for_each_split(f);
            second.for_each_split(f);
        }
    }

    /// Helper: get the surface ID of a Leaf node.
    fn leaf_surface_id(surface: &SurfaceDescriptor) -> SurfaceId {
        surface
            .surface_id()
            .expect("BUG: Leaf surface must have an ID")
    }

    /// Split a specific surface by taking ownership (infallible structural mutation).
    /// Accepts any Surface type (Terminal, Markdown, Explorer, Html, etc.). The new leaf keeps
    /// its instance slot, so a moved leaf brings its instance along.
    pub fn split_with_surface(
        self,
        target_id: SurfaceId,
        direction: SplitDirection,
        new_surface: SurfaceLeaf,
    ) -> (Self, Option<SurfaceLeaf>) {
        match self {
            SurfaceLayout::Leaf(surface) if Self::leaf_surface_id(&surface) == target_id => (
                SurfaceLayout::Split {
                    direction,
                    ratio: 0.5,
                    first: Box::new(SurfaceLayout::Leaf(surface)),
                    second: Box::new(SurfaceLayout::Leaf(new_surface)),
                    node_id: crate::SplitNode::allocate(),
                },
                None,
            ),
            SurfaceLayout::Leaf(surface) => (SurfaceLayout::Leaf(surface), Some(new_surface)),
            SurfaceLayout::Split {
                direction: d,
                ratio,
                first,
                second,
                node_id,
            } => {
                let (new_first, remaining) =
                    first.split_with_surface(target_id, direction, new_surface);
                if let Some(node) = remaining {
                    let (new_second, still_remaining) =
                        second.split_with_surface(target_id, direction, node);
                    (
                        SurfaceLayout::Split {
                            direction: d,
                            ratio,
                            first: Box::new(new_first),
                            second: Box::new(new_second),
                            node_id,
                        },
                        still_remaining,
                    )
                } else {
                    (
                        SurfaceLayout::Split {
                            direction: d,
                            ratio,
                            first: Box::new(new_first),
                            second,
                            node_id,
                        },
                        None,
                    )
                }
            }
        }
    }

    /// Remove a surface from the tree by promoting its sibling.
    pub fn close_surface(self, target_id: SurfaceId) -> (Self, bool) {
        match self {
            SurfaceLayout::Leaf(_) => (self, false),
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                node_id,
            } => {
                let first_is_target = matches!(first.as_ref(), SurfaceLayout::Leaf(s) if Self::leaf_surface_id(s) == target_id);
                let second_is_target = matches!(second.as_ref(), SurfaceLayout::Leaf(s) if Self::leaf_surface_id(s) == target_id);

                if first_is_target {
                    return (*second, true);
                }
                if second_is_target {
                    return (*first, true);
                }
                let (new_first, found_in_first) = first.close_surface(target_id);
                if found_in_first {
                    return (
                        SurfaceLayout::Split {
                            direction,
                            ratio,
                            first: Box::new(new_first),
                            second,
                            node_id,
                        },
                        true,
                    );
                }
                let (new_second, found_in_second) = second.close_surface(target_id);
                (
                    SurfaceLayout::Split {
                        direction,
                        ratio,
                        first: Box::new(new_first),
                        second: Box::new(new_second),
                        node_id,
                    },
                    found_in_second,
                )
            }
        }
    }

    /// Remove a surface from the tree by promoting its sibling, **returning the
    /// removed surface alive** (Box not dropped).
    ///
    /// Mirrors [`close_surface`] structurally but hands back the extracted
    /// leaf, with its instance slot, so the caller can re-attach it elsewhere (surface
    /// *move* / cut path). The surface keeps its `surface_id`, so for a terminal
    /// the `TerminalStore` entry (PTY/scrollback) stays attached automatically —
    /// **this method never touches the store, only the tree.**
    ///
    /// Returns `(self, None)` when `self` is a sole `Leaf` (the tab's only
    /// surface): there is no sibling to promote, so the caller must handle the
    /// tab/pane/workspace-level cascade instead.
    pub fn extract_surface(self, target_id: SurfaceId) -> (Self, Option<SurfaceLeaf>) {
        match self {
            SurfaceLayout::Leaf(_) => (self, None),
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                node_id,
            } => {
                let first_is_target = matches!(first.as_ref(), SurfaceLayout::Leaf(s) if Self::leaf_surface_id(s) == target_id);
                let second_is_target = matches!(second.as_ref(), SurfaceLayout::Leaf(s) if Self::leaf_surface_id(s) == target_id);

                if first_is_target {
                    let extracted = match *first {
                        SurfaceLayout::Leaf(s) => Some(s),
                        // `first_is_target` already proved this is a matching Leaf.
                        other => {
                            return (other.recombine(*second, direction, ratio, node_id), None);
                        }
                    };
                    return (*second, extracted);
                }
                if second_is_target {
                    let extracted = match *second {
                        SurfaceLayout::Leaf(s) => Some(s),
                        other => {
                            return ((*first).recombine(other, direction, ratio, node_id), None);
                        }
                    };
                    return (*first, extracted);
                }

                let (new_first, extracted_first) = first.extract_surface(target_id);
                if extracted_first.is_some() {
                    return (
                        SurfaceLayout::Split {
                            direction,
                            ratio,
                            first: Box::new(new_first),
                            second,
                            node_id,
                        },
                        extracted_first,
                    );
                }
                let (new_second, extracted_second) = second.extract_surface(target_id);
                (
                    SurfaceLayout::Split {
                        direction,
                        ratio,
                        first: Box::new(new_first),
                        second: Box::new(new_second),
                        node_id,
                    },
                    extracted_second,
                )
            }
        }
    }

    /// Rebuild a `Split` from two branches — used only on the (logically
    /// unreachable) fallback paths inside [`extract_surface`] to avoid dropping a
    /// subtree if the `matches!` guard and the moved value ever disagree.
    fn recombine(
        self,
        other: SurfaceLayout,
        direction: SplitDirection,
        ratio: f32,
        node_id: crate::SplitNode,
    ) -> SurfaceLayout {
        SurfaceLayout::Split {
            direction,
            ratio,
            first: Box::new(self),
            second: Box::new(other),
            node_id,
        }
    }

    /// Replace a leaf's descriptor by ID. The instance slot stays. Returns true if found and replaced.
    pub fn replace_surface(
        &mut self,
        target_id: SurfaceId,
        new_surface: SurfaceDescriptor,
    ) -> bool {
        match self {
            SurfaceLayout::Leaf(surface) => {
                if Self::leaf_surface_id(surface) == target_id {
                    *surface.descriptor_mut() = new_surface;
                    true
                } else {
                    false
                }
            }
            SurfaceLayout::Split { first, second, .. } => {
                if first.contains_surface(target_id) {
                    first.replace_surface(target_id, new_surface)
                } else {
                    second.replace_surface(target_id, new_surface)
                }
            }
        }
    }

    /// Check if a surface ID exists in this layout.
    pub fn contains_surface(&self, id: SurfaceId) -> bool {
        match self {
            SurfaceLayout::Leaf(surface) => surface.surface_id() == Some(id),
            SurfaceLayout::Split { first, second, .. } => {
                first.contains_surface(id) || second.contains_surface(id)
            }
        }
    }

    /// Find a leaf surface by ID (any type, not just Terminal).
    pub fn find_surface(&self, id: SurfaceId) -> Option<&SurfaceDescriptor> {
        match self {
            SurfaceLayout::Leaf(surface) => {
                if Self::leaf_surface_id(surface) == id {
                    Some(surface.descriptor())
                } else {
                    None
                }
            }
            SurfaceLayout::Split { first, second, .. } => {
                first.find_surface(id).or_else(|| second.find_surface(id))
            }
        }
    }

    /// Find a mutable reference to a leaf's descriptor by ID (any type). The instance slot
    /// cannot be reached through it.
    pub fn find_leaf_mut(&mut self, id: SurfaceId) -> Option<&mut SurfaceDescriptor> {
        self.find_surface_leaf_mut(id)
            .map(SurfaceLeaf::descriptor_mut)
    }

    /// The whole leaf (descriptor and instance slot) by ID.
    pub fn find_surface_leaf_mut(&mut self, id: SurfaceId) -> Option<&mut SurfaceLeaf> {
        match self {
            SurfaceLayout::Leaf(surface) => {
                if Self::leaf_surface_id(surface) == id {
                    Some(surface)
                } else {
                    None
                }
            }
            SurfaceLayout::Split { first, second, .. } => {
                if first.contains_surface(id) {
                    first.find_surface_leaf_mut(id)
                } else {
                    second.find_surface_leaf_mut(id)
                }
            }
        }
    }

    /// Geometry borrows logical descriptors; callers obtain kind instances from their engine.
    pub fn surface_regions(&self, rect: PhysicalRect) -> Vec<SurfaceRegion<'_>> {
        self.compute_rects(rect, 1.0)
            .into_iter()
            .filter_map(|(id, rect)| {
                self.find_surface(id)
                    .map(|surface| SurfaceRegion { id, rect, surface })
            })
            .collect()
    }

    /// 원격 mirror가 구조를 복원할 수 있도록 분할 방향·비율·포커스와 surface ID를 보낸다.
    pub fn to_tree_json_full(
        &self,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> serde_json::Value {
        match self {
            SurfaceLayout::Leaf(surface) => serde_json::json!({
                "type": "Leaf",
                "id": surface.surface_id(),
                "kind": surface.kind(),
            }),
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                node_id,
            } => serde_json::json!({
                "type": "Split",
                "direction": match direction {
                    SplitDirection::Horizontal => "horizontal",
                    SplitDirection::Vertical => "vertical",
                },
                "ratio": ratio,
                "focus_second": presentation.split_focus_second(node_id),
                "first": first.to_tree_json_full(presentation),
                "second": second.to_tree_json_full(presentation),
            }),
        }
    }

    /// Visit every leaf Surface (Terminal/Empty/Markdown/etc.) for read-only inspection.
    /// 닫기 경로에서 leaf 들의 `scrollback_persist_id` 를 추출해 디스크 정리하는 용도로
    /// 쓰인다.
    pub fn for_each_surface(&self, f: &mut dyn FnMut(&SurfaceDescriptor)) {
        self.for_each_leaf(&mut |leaf| f(leaf.descriptor()));
    }

    /// Visit every leaf with its instance slot, in pre-order.
    pub fn for_each_leaf(&self, f: &mut dyn FnMut(&SurfaceLeaf)) {
        match self {
            SurfaceLayout::Leaf(surface) => f(surface),
            SurfaceLayout::Split { first, second, .. } => {
                first.for_each_leaf(f);
                second.for_each_leaf(f);
            }
        }
    }

    /// Visit every leaf mutably, in pre-order. The tree shape cannot change through it.
    pub fn for_each_leaf_mut(&mut self, f: &mut dyn FnMut(&mut SurfaceLeaf)) {
        match self {
            SurfaceLayout::Leaf(surface) => f(surface),
            SurfaceLayout::Split { first, second, .. } => {
                first.for_each_leaf_mut(f);
                second.for_each_leaf_mut(f);
            }
        }
    }

    pub fn find_surface_at(&self, x: f32, y: f32, rect: PhysicalRect) -> Option<SurfaceId> {
        match self {
            SurfaceLayout::Leaf(surface) => {
                if rect.contains(PhysicalPx(x), PhysicalPx(y)) {
                    surface.surface_id()
                } else {
                    None
                }
            }
            SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                ..
            } => {
                let (r1, r2) = rect.split_with_gap(*direction, *ratio, SURFACE_BORDER_WIDTH);
                first
                    .find_surface_at(x, y, r1)
                    .or_else(|| second.find_surface_at(x, y, r2))
            }
        }
    }

    // trait import 없이 쓰는 inherent 메서드. 자기 재귀를 피하려 BinaryTree 구현을 명시해 위임한다.

    pub fn first_surface_id(&self) -> Option<SurfaceId> {
        <Self as BinaryTree>::first_id(self)
    }

    pub fn all_surface_ids(&self) -> Vec<SurfaceId> {
        <Self as BinaryTree>::all_ids(self)
    }

    pub fn compute_rects(
        &self,
        rect: PhysicalRect,
        scale_factor: f32,
    ) -> Vec<(SurfaceId, PhysicalRect)> {
        <Self as BinaryTree>::compute_rects(self, rect, scale_factor)
    }

    pub fn collect_dividers(&self, rect: PhysicalRect, scale_factor: f32) -> Vec<PhysicalRect> {
        <Self as BinaryTree>::collect_dividers(self, rect, scale_factor)
    }

    pub fn find_divider_at(
        &self,
        x: f32,
        y: f32,
        rect: PhysicalRect,
        threshold: f32,
        scale_factor: f32,
    ) -> Option<DividerInfo> {
        <Self as BinaryTree>::find_divider_at(self, x, y, rect, threshold, scale_factor)
    }

    pub fn update_ratio_for_rect(
        &mut self,
        split_rect: PhysicalRect,
        new_ratio: f32,
        current_rect: PhysicalRect,
        scale_factor: f32,
    ) -> bool {
        <Self as BinaryTree>::update_ratio_for_rect(
            self,
            split_rect,
            new_ratio,
            current_rect,
            scale_factor,
        )
    }

    pub fn directional_focus(
        &self,
        current_id: SurfaceId,
        direction: FocusDirection,
    ) -> Option<SurfaceId> {
        <Self as BinaryTree>::directional_focus(self, current_id, direction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(id: SurfaceId) -> SurfaceLayout {
        SurfaceLayout::leaf(SurfaceDescriptor::new(id, "terminal"))
    }

    fn split(first: SurfaceLayout, second: SurfaceLayout) -> SurfaceLayout {
        SurfaceLayout::Split {
            direction: SplitDirection::Horizontal,
            ratio: 0.5,
            first: Box::new(first),
            second: Box::new(second),
            node_id: crate::SplitNode::allocate(),
        }
    }

    #[test]
    fn extract_sole_leaf_returns_none() {
        let layout = leaf(1);
        let (layout, extracted) = layout.extract_surface(1);
        assert!(extracted.is_none(), "sole leaf 는 형제가 없어 None");
        assert_eq!(layout.all_surface_ids(), vec![1]);
    }

    #[test]
    fn extract_first_promotes_sibling_and_returns_box() {
        let layout = split(leaf(1), leaf(2));
        let (layout, extracted) = layout.extract_surface(1);
        let extracted = extracted.expect("first leaf 가 반환되어야 함");
        assert_eq!(
            extracted.surface_id(),
            Some(1),
            "반환된 surface 는 살아있는 id-1"
        );
        assert_eq!(layout.all_surface_ids(), vec![2], "남은 트리는 형제 2 만");
    }

    #[test]
    fn extract_second_promotes_sibling_and_returns_box() {
        let layout = split(leaf(1), leaf(2));
        let (layout, extracted) = layout.extract_surface(2);
        let extracted = extracted.expect("second leaf 가 반환되어야 함");
        assert_eq!(extracted.surface_id(), Some(2));
        assert_eq!(layout.all_surface_ids(), vec![1]);
    }

    #[test]
    fn extract_nested_leaf() {
        // split(1, split(2, 3))
        let layout = split(leaf(1), split(leaf(2), leaf(3)));
        let (layout, extracted) = layout.extract_surface(2);
        assert_eq!(extracted.expect("id-2").surface_id(), Some(2));
        // 2 가 빠지면 inner split 은 3 으로 붕괴 → split(1, 3)
        assert_eq!(layout.all_surface_ids(), vec![1, 3]);
    }

    #[test]
    fn extract_missing_id_is_noop() {
        let layout = split(leaf(1), leaf(2));
        let (layout, extracted) = layout.extract_surface(99);
        assert!(extracted.is_none());
        assert_eq!(layout.all_surface_ids(), vec![1, 2]);
    }
}
