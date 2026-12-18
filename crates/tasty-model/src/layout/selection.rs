//! Selection cells of tree nodes. A parent node remembers which child it shows: the workspace
//! forest root its workspace, a workspace its pane, a pane its tab, a tab its surface, and a
//! surface split whether the second branch takes default focus.
//!
//! The cells are not structure. They do not take part in node ids, parents, the tree index or the
//! canonical comparison, and writing one goes through a shared reference so readers that only
//! borrow the tree keep working. Only the selection operations of the owning View write them.

use std::cell::{Cell, RefCell};

/// The prior order is a repair baseline, not another selected index. It is used
/// only when the selected ID has disappeared, preserving the legacy next-slot
/// (or previous-last-slot) deletion policy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChildSelection {
    pub selected: Option<u32>,
    pub previous_order: Vec<u32>,
}

impl ChildSelection {
    pub fn resolve(&self, ids: &[u32]) -> Option<u32> {
        if let Some(id) = self.selected.filter(|id| ids.contains(id)) {
            return Some(id);
        }
        if let Some(index) = self
            .selected
            .and_then(|id| self.previous_order.iter().position(|old| *old == id))
        {
            // A snapshot may remove several siblings at once. Looking up the
            // old numeric slot in the new list would skip surviving neighbours.
            return self.previous_order[index + 1..]
                .iter()
                .find(|id| ids.contains(id))
                .or_else(|| {
                    self.previous_order[..index]
                        .iter()
                        .rev()
                        .find(|id| ids.contains(id))
                })
                .copied()
                .or_else(|| ids.first().copied());
        }
        ids.first().copied()
    }

    pub fn reconcile(&mut self, ids: Vec<u32>) {
        self.selected = self.resolve(&ids);
        self.previous_order = ids;
    }

    pub fn select(&mut self, id: u32, ids: Vec<u32>) -> bool {
        if !ids.contains(&id) {
            return false;
        }
        let changed = self.resolve(&ids) != Some(id);
        self.selected = Some(id);
        self.previous_order = ids;
        changed
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_none() && self.previous_order.is_empty()
    }
}

/// A selected child id without a repair order (workspace → pane, tab → surface).
#[derive(Debug, Default)]
pub struct IdCell(Cell<Option<u32>>);

impl IdCell {
    pub fn get(&self) -> Option<u32> {
        self.0.get()
    }
    pub fn write_selection(&self, value: Option<u32>) {
        self.0.set(value);
    }
}

/// A selected child id with its repair order at any level of the layout.
#[derive(Debug, Default)]
pub struct SelectionCell(RefCell<ChildSelection>);

impl SelectionCell {
    pub fn selected(&self) -> Option<u32> {
        self.0.borrow().selected
    }

    pub fn get(&self) -> ChildSelection {
        self.0.borrow().clone()
    }
    pub fn resolve(&self, ids: &[u32]) -> Option<u32> {
        self.0.borrow().resolve(ids)
    }
    pub fn write_selection(&self, value: ChildSelection) {
        *self.0.borrow_mut() = value;
    }
}

/// Default-focus hint of a surface split. Empty reads as the legacy `true`.
#[derive(Debug, Default)]
pub struct HintCell(Cell<Option<bool>>);

impl HintCell {
    pub fn get(&self) -> Option<bool> {
        self.0.get()
    }
    pub fn write_selection(&self, value: Option<bool>) {
        self.0.set(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_resolution_keeps_the_legacy_neighbour_policy() {
        let mut selection = ChildSelection::default();
        assert_eq!(selection.resolve(&[4, 5]), Some(4));
        assert!(selection.select(3, vec![1, 2, 3, 4, 5]));
        assert!(!selection.select(3, vec![1, 2, 3, 4, 5]));
        assert!(!selection.select(9, vec![1, 2, 3]));
        assert_eq!(selection.selected, Some(3));
        assert_eq!(selection.resolve(&[2, 4, 5]), Some(4));
        assert_eq!(selection.resolve(&[1, 2]), Some(2));
        assert_eq!(selection.resolve(&[]), None);
        selection.reconcile(vec![1, 2]);
        assert_eq!(selection.selected, Some(2));
        assert_eq!(selection.previous_order, [1, 2]);
    }

    #[test]
    fn cells_hold_one_value_written_through_a_shared_reference() {
        let id = IdCell::default();
        let selection = SelectionCell::default();
        let hint = HintCell::default();
        assert_eq!((id.get(), hint.get()), (None, None));
        assert!(selection.get().is_empty());
        let (id_ref, selection_ref, hint_ref) = (&id, &selection, &hint);
        id_ref.write_selection(Some(7));
        hint_ref.write_selection(Some(false));
        selection_ref.write_selection(ChildSelection {
            selected: Some(2),
            previous_order: vec![1, 2],
        });
        assert_eq!(id.get(), Some(7));
        assert_eq!(hint.get(), Some(false));
        assert_eq!(selection.resolve(&[1]), Some(1));
        assert_eq!(selection.get().selected, Some(2));
        id.write_selection(None);
        assert_eq!(id.get(), None);
    }
}
