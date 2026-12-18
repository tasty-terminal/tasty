//! Move the existing source node, including its instance and selection cells.
//! Both live predecessors and the exact committed cut are checked before detaching anything.
use super::*;

pub fn apply_transfer(
    from: (&mut CoreState, &JournalModel, &DomainBatch),
    to: (&mut CoreState, &JournalModel, &DomainBatch),
    retired: &mut Vec<Retired>,
) -> Result<()> {
    let (source, before, out) = from;
    let (target, previous, incoming) = to;
    preflight(source, before, out)?;
    if previous.engine_incarnation == 0
        && previous.applied.revision.is_none()
        && target.workspaces().is_empty()
    {
        bootstrap::initialize(target, previous)?;
    }
    preflight(target, previous, incoming)?;
    let sent = match out.events.as_slice() {
        [sent] => sent,
        [sent, created] if matches!(&created.event,DomainEvent::OperationPrepared{operation} if operation.creation.is_some()) => {
            sent
        }
        _ => return Err("unexpected transfer source facts".into()),
    };
    if let Some(DomainEvent::StructureReceived { tree }) = incoming.events.last().map(|e| &e.event)
        && let Some((root, parents)) = tree.pop_out()
    {
        let (expected, closing) =
            crate::TransferTree::capture(before, root).map_err(|e| e.to_string())?;
        if expected
            .into_display(root, parents)
            .map_err(|e| e.to_string())?
            != **tree
            || sent.event != closing
            || out.batch_id != incoming.batch_id
            || !target.workspaces().is_empty()
        {
            return Err("invalid pop-out pair".into());
        }
        let mut next = previous.clone();
        crate::evolve(&mut next, incoming).map_err(|e| e.to_string())?;
        bootstrap::initialize(target, &next)?;
        install_root(source, target, root)?;
        verify_after(source, before, out)?;
        return verify_after(target, previous, incoming);
    }
    let [received, prepared, replaced] = incoming.events.as_slice() else {
        return Err("unexpected transfer destination facts".into());
    };
    let DomainEvent::StructureReceived { tree } = &received.event else {
        return Err("transfer tree missing".into());
    };
    let DomainEvent::StructureReplaced {
        replacement: change,
        ..
    } = &replaced.event
    else {
        return Err("transfer target missing".into());
    };
    let (expected, closing) =
        crate::TransferTree::capture(before, change.source).map_err(|e| e.to_string())?;
    if expected != **tree
        || sent.event != closing
        || out.batch_id != incoming.batch_id
        || !matches!(&prepared.event,DomainEvent::OperationPrepared{operation} if operation.retirement.as_ref().and_then(|r|r.replacement)==Some(*change))
    {
        return Err("transfer facts do not describe the same move".into());
    }
    let id = tree.workspace_id();
    let at = source
        .find_workspace_index_for_id(id)
        .ok_or("transfer source workspace missing")?;
    if target.has_workspace(id) {
        return Err("transfer workspace already present".into());
    }
    let original = source.remove_workspace_at(at);
    target.push_local_workspace(original);
    replacement::apply(target, *change, retired)?;
    if change.source.kind != crate::IdKind::Workspace
        && let Some(index) = target.find_workspace_index_for_id(id)
    {
        source.insert_local_workspace(at, target.remove_workspace_at(index));
    }
    verify_after(source, before, out)?;
    verify_after(target, previous, incoming)
}

fn install_root(
    source: &mut CoreState,
    target: &mut CoreState,
    root: crate::EntityId,
) -> Result<()> {
    use crate::IdKind;
    let id = root.id;
    match root.kind {
        IdKind::Workspace => {
            let index = source
                .find_workspace_index_for_id(id)
                .ok_or("missing pop-out workspace")?;
            let mut ws = source.remove_workspace_at(index);
            ws.category = 0;
            target.replace_local_workspaces(vec![ws]);
        }
        IdKind::Pane => {
            let moved = replacement::take_pane(source, id)?;
            target
                .workspace_at_mut(0)
                .ok_or("missing display workspace")?
                .pane_layout_mut()
                .replace_pane(id, moved)
                .map_err(|_| "missing display pane")?;
        }
        IdKind::Tab => {
            *tab(target, id)? = replacement::take_tab(source, id)?;
        }
        IdKind::Surface => {
            let parent = target
                .find_tab_for_surface(id)
                .ok_or("missing display tab")?;
            *tab(target, parent)?
                .layout_mut()
                .find_surface_leaf_mut(id)
                .ok_or("missing display leaf")? = replacement::take_surface(source, id)?;
        }
        IdKind::Category => return Err("cannot pop out a category".into()),
    }
    Ok(())
}
