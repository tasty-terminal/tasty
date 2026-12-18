//! Workspace grants stay independent of terminal streams and child registrations.
use super::*;

#[derive(Default)]
pub(super) struct SoftWorkspaces {
    grants: HashMap<WorkspaceId, Grant>,
    members: HashMap<SurfaceId, WorkspaceId>,
}

struct Grant {
    owner: String,
    seq: u64,
}

impl SoftWorkspaces {
    pub(super) fn get(&self, surface: SurfaceId) -> Option<Occupancy> {
        let grant = self.grants.get(self.members.get(&surface)?)?;
        Some(Occupancy {
            tier: OccupancyTier::Soft,
            holder: Holder::Subject {
                label: Some(grant.owner.clone()),
            },
            parent: None,
            granted_seq: grant.seq,
        })
    }
    pub(super) fn contains(&self, surface: SurfaceId) -> bool {
        self.members.contains_key(&surface)
    }
    pub(super) fn forget(&mut self, surface: SurfaceId) {
        self.members.remove(&surface);
    }
    #[cfg(any(feature = "gui", test))]
    pub(super) fn clear_member_scope(&mut self, surface: SurfaceId) -> bool {
        let Some(&workspace) = self.members.get(&surface) else {
            return false;
        };
        self.remove(workspace);
        true
    }
    fn remove(&mut self, workspace: WorkspaceId) {
        self.grants.remove(&workspace);
        self.members.retain(|_, ws| *ws != workspace);
    }
}

impl OccupancyRegistry {
    pub fn occupy_workspace_soft(
        &mut self,
        workspace: WorkspaceId,
        members: &[SurfaceId],
        owner: &str,
    ) -> Result<u64, AttachError> {
        if let Some(existing) = self.soft_workspaces.grants.get(&workspace) {
            return if existing.owner == owner {
                Ok(existing.seq)
            } else {
                Err(AttachError::SoftOccupied)
            };
        }
        if let Some(holder) = self.workspace_holder(workspace) {
            return Err(AttachError::AlreadyAttached { holder });
        }
        for &surface in members {
            if let Some(lock) = self.effective_lock(surface) {
                return Err(AttachError::AlreadyAttached {
                    holder: lock.holder,
                });
            }
            if self.soft.contains_key(&surface) || self.soft_workspaces.contains(surface) {
                return Err(AttachError::SoftOccupied);
            }
        }
        let sequence = self.hard.reserve_sequence();
        self.soft_workspaces.grants.insert(
            workspace,
            Grant {
                owner: owner.into(),
                seq: sequence,
            },
        );
        self.soft_workspaces
            .members
            .extend(members.iter().map(|&id| (id, workspace)));
        Ok(sequence)
    }

    pub fn release_workspace_soft(
        &mut self,
        workspace: WorkspaceId,
        owner: Option<&str>,
    ) -> Result<bool, AttachError> {
        let Some(grant) = self.soft_workspaces.grants.get(&workspace) else {
            return Ok(false);
        };
        if owner.is_some_and(|name| name != grant.owner) {
            return Err(AttachError::SoftOccupied);
        }
        self.soft_workspaces.remove(workspace);
        Ok(true)
    }

    pub fn soft_workspace_grants(&self) -> impl Iterator<Item = (WorkspaceId, &str, u64)> {
        self.soft_workspaces
            .grants
            .iter()
            .map(|(&ws, g)| (ws, g.owner.as_str(), g.seq))
    }

    /// A replacement moves the entire source subtree. Never shadow a grant
    /// on one of its members with the destination workspace grant.
    pub fn conflicts_on_entry(&self, destination: WorkspaceId, incoming: &[SurfaceId]) -> bool {
        if !self.soft_workspaces.grants.contains_key(&destination)
            && self.workspace_holder(destination).is_none()
        {
            return false;
        }
        incoming.iter().any(|id| {
            self.soft_workspaces.members.get(id) != Some(&destination)
                && self.workspace_of_surface(*id) != Some(destination)
                && self.occupancy_of(*id).is_some()
        })
    }

    pub fn update_soft_members(&mut self, members: &HashMap<WorkspaceId, Vec<SurfaceId>>) {
        let grants = &mut self.soft_workspaces;
        grants.grants.retain(|ws, _| members.contains_key(ws));
        grants.members.clear();
        for (&ws, ids) in members {
            if grants.grants.contains_key(&ws) {
                grants.members.extend(ids.iter().map(|&id| (id, ws)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_soft_workspace_follows_members_without_granting_terminal_input() {
        let mut r = OccupancyRegistry::default();
        let seq = r.occupy_workspace_soft(7, &[1, 2], "a").unwrap();
        assert_eq!(r.occupy_workspace_soft(7, &[1, 2], "a"), Ok(seq));
        assert!(r.occupy_workspace_soft(7, &[1, 2], "b").is_err());
        assert!(r.release_workspace_soft(7, Some("b")).is_err());
        assert!(r.acquire_workspace(7, &[], &[], 1).is_err());
        assert!(r.acquire_soft(1, 9.into(), None).is_err());
        assert!(r.acquire(2, 1).is_err());
        assert!(!r.is_hard_occupied(2));
        r.update_soft_members(&HashMap::from([(7, vec![2, 3])]));
        assert!(r.occupancy_of(1).is_none());
        assert_eq!(r.occupancy_of(3).unwrap().granted_seq, seq);
        r.forget_closed_surface(2);
        assert!(r.clear_soft(3));
        assert!(r.soft_workspace_grants().next().is_none());
    }

    #[test]
    fn one_occupied_descendant_blocks_the_entire_incoming_subtree() {
        let mut r = OccupancyRegistry::default();
        r.occupy_workspace_soft(7, &[1, 2], "a").unwrap();
        r.acquire_workspace(8, &[3], &[3], 42).unwrap();
        r.acquire_soft(4, 9.into(), None).unwrap();
        r.acquire(5, 43).unwrap();
        for (dest, own, other) in [(7, 1, 3), (8, 3, 1)] {
            assert!(!r.conflicts_on_entry(dest, &[own, 6]));
            for id in [other, 4, 5] {
                assert!(r.conflicts_on_entry(dest, &[6, id]));
                assert!(!r.conflicts_on_entry(10, &[6, id]));
            }
        }
    }
}
