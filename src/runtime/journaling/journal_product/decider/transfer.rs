//! A stale side rejects the entire request before either stream can publish.
use super::*;
use tasty_core::{JournalModel, StructuralDecision, TransferTree};

pub(super) enum Payload {
    Local(Box<TransferTree>),
    Mirror(u32, Box<tasty_core::RemoteRow>),
}
pub(super) fn prepare(
    state: &StructureModels,
    changes: &[StreamCommand],
) -> Result<Option<(DomainEvent, Payload)>, Rejection> {
    let Some(first) = changes.first() else {
        return Ok(None);
    };
    let StructuralCommand::TransferFrom {
        source_incarnation,
        source_revision,
        target_incarnation,
        target_revision,
    } = first.command
    else {
        return Ok(None);
    };
    let (source, target) = match changes {
        [a, b] => (a, b),
        [a, b, c]
            if c.stream == a.stream
                && matches!(c.command, StructuralCommand::PrepareCreation { .. }) =>
        {
            (a, b)
        }
        _ => return Err(Rejection("expected one transfer pair".into())),
    };
    if source.stream == target.stream {
        return Err(Rejection("transfer requires distinct streams".into()));
    }
    let check = |name: &str, incarnation, revision| {
        state
            .streams
            .get(name)
            .filter(|m| {
                !m.engine_retired
                    && m.engine_incarnation == incarnation
                    && m.applied.revision == revision
            })
            .ok_or_else(|| Rejection("transfer owner or revision changed".into()))
    };
    let src = check(&source.stream, source_incarnation, source_revision)?;
    if let StructuralCommand::PopOut { root, parents } = &target.command {
        if target_incarnation != 0
            || target_revision.is_some()
            || state.streams.contains_key(&target.stream)
            || !matches!(
                crate::runtime::journaling::layout_stream::LayoutStream::parse(&target.stream),
                Some(crate::runtime::journaling::layout_stream::LayoutStream::Display(_))
            )
        {
            return Err(Rejection("pop-out requires an unused display".into()));
        }
        if root.kind == tasty_core::IdKind::Workspace
            && let Some(row) = src.remote_rows.get(&root.id)
        {
            if !parents.is_empty() {
                return Err(Rejection("remote workspace cannot have new parents".into()));
            }
            return Ok(Some((
                DomainEvent::RemoteRowRemoved { id: root.id },
                Payload::Mirror(root.id, Box::new(row.clone())),
            )));
        }
        let (tree, out) = TransferTree::capture(src, *root)?;
        return Ok(Some((
            out,
            Payload::Local(Box::new(tree.into_display(*root, parents)?)),
        )));
    }
    let StructuralCommand::Replace { replacement, .. } = target.command else {
        return Err(Rejection("missing replacement for transfer".into()));
    };
    let dst = check(&target.stream, target_incarnation, target_revision)?;
    if replacement.surfaces(dst, replacement.target).is_none() {
        return Err(Rejection("transfer target disappeared".into()));
    }
    let (tree, out) = TransferTree::capture(src, replacement.source)?;
    Ok(Some((out, Payload::Local(Box::new(tree)))))
}

pub(super) fn receive(
    model: &JournalModel,
    payload: &Payload,
    cmd: &StructuralCommand,
) -> Result<StructuralDecision, Rejection> {
    if matches!(cmd, StructuralCommand::PopOut { .. }) {
        let mut opened = decide_structure(
            model,
            &StructuralCommand::OpenEngine {
                expected_incarnation: 0,
                reset_structure: false,
                normal_category_name: "General".into(),
            },
        )?;
        opened.events.push(match payload {
            Payload::Local(tree) => DomainEvent::StructureReceived { tree: tree.clone() },
            Payload::Mirror(id, row) => DomainEvent::RemoteRowSet {
                id: *id,
                row: tasty_core::RemoteRow {
                    after: None,
                    rank: 0,
                    category: 0,
                    ..(**row).clone()
                },
            },
        });
        opened.result = tasty_core::StructuralResult::Moved { moved: true };
        return Ok(opened);
    }
    let Payload::Local(tree) = payload else {
        return Err(Rejection("expected local transfer".into()));
    };
    let mut combined = model.clone();
    tree.attach(&mut combined)?;
    let mut decision = decide_structure(&combined, cmd)?;
    if !matches!(decision.result, StructuralResult::Pending { .. }) {
        return Err(Rejection("transfer destination refused replacement".into()));
    }
    decision
        .events
        .insert(0, DomainEvent::StructureReceived { tree: tree.clone() });
    Ok(decision)
}
