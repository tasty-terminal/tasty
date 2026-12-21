//! The popup boundary sees the live tree even when publication fails after mutation.
use super::*;
use crate::runtime::journaling::journal_product::EngineBinding;
use crate::state::tests::{test_model, test_state_from_model, two_pane_events};
use std::collections::BTreeMap;
use tasty_core::{DomainEvent, JournalModel, RecordedEvent, StreamBatch};

fn bound(model: &JournalModel, stream: &str) -> EngineSession {
    let (_, mut session) = test_state_from_model(model.clone());
    session.journal_binding = Some(EngineBinding {
        journal_id: "layout-observer".into(),
        stream: stream.into(),
        incarnation: 1,
        runtime_epoch: 1,
        published_cut: model.applied.batch,
        revision: model.applied.revision,
    });
    session
}

fn publish(
    journal: &mut JournalApplication,
    batch_id: u64,
    streams: &[(&str, &JournalModel, &[DomainEvent])],
    sessions: &mut [&mut EngineSession],
) -> Result<(), String> {
    let mut predecessors = BTreeMap::new();
    let mut batch = StreamBatch {
        batch_id,
        streams: BTreeMap::new(),
    };
    for &(name, predecessor, events) in streams {
        predecessors.insert(name.to_string(), predecessor.clone());
        let start = predecessor.applied.revision.unwrap_or(0) + 1;
        batch.streams.insert(
            name.to_string(),
            (start..)
                .zip(events)
                .map(|(revision, event)| RecordedEvent {
                    revision,
                    event: event.clone(),
                })
                .collect(),
        );
    }
    journal.publish_batch(batch, predecessors, None, sessions, None)
}

#[test]
fn popup_publications_keep_acked_and_partially_applied_batches_in_order() {
    let home = tempfile::tempdir().unwrap();
    let mut journal =
        JournalApplication::open_at(home.path().into(), Arc::new(|| {}), None).unwrap();
    let initial = test_model(two_pane_events());
    let mut first = bound(&initial, "structure:slot-1");
    let mut second = bound(&initial, "structure:slot-2");
    let close_tab = DomainEvent::TabClosed { id: 102 };
    publish(
        &mut journal,
        2,
        &[(
            "structure:slot-1",
            &initial,
            std::slice::from_ref(&close_tab),
        )],
        &mut [&mut first, &mut second],
    )
    .unwrap();

    let mut events = two_pane_events();
    events.push(close_tab.clone());
    let after_first = test_model(events);
    let error = publish(
        &mut journal,
        3,
        &[
            (
                "structure:slot-1",
                &after_first,
                &[DomainEvent::PaneClosed { id: 20 }],
            ),
            // Metadata is accepted by evolve but has no structural writer. Its error follows a real removal.
            (
                "structure:slot-2",
                &initial,
                &[
                    close_tab,
                    DomainEvent::MetadataSet {
                        target: tasty_core::MetadataTarget::Workspace(1),
                        key: "example".into(),
                        value: "value".into(),
                    },
                ],
            ),
        ],
        &mut [&mut first, &mut second],
    )
    .unwrap_err();
    assert!(
        error.contains("service metadata has no structural writer"),
        "{error}"
    );

    let records = journal.take_popup_publications();
    assert_eq!(
        records
            .iter()
            .map(|r| (r.batch_id, r.engine, r.acknowledged))
            .collect::<Vec<_>>(),
        [
            (2, first.id, true),
            (3, first.id, false),
            (3, second.id, false)
        ]
    );
    assert!(records[0].index.node_of_tab(102).is_none());
    assert!(records[0].index.node_of_pane(20).is_some());
    assert!(records[1].index.node_of_pane(20).is_none());
    assert!(records[2].index.node_of_tab(102).is_none());
    assert!(journal.take_popup_publications().is_empty());
}

#[test]
fn popup_publications_remain_unacknowledged_when_the_ack_channel_is_closed() {
    let home = tempfile::tempdir().unwrap();
    let mut journal =
        JournalApplication::open_at(home.path().into(), Arc::new(|| {}), None).unwrap();
    let model = test_model(two_pane_events());
    let mut session = bound(&model, "structure:slot-1");
    journal.worker.stop();
    let error = publish(
        &mut journal,
        2,
        &[(
            "structure:slot-1",
            &model,
            &[DomainEvent::TabClosed { id: 102 }],
        )],
        &mut [&mut session],
    )
    .unwrap_err();
    assert!(
        error.contains("bootstrap publication ACK: Stopped"),
        "{error}"
    );
    let records = journal.take_popup_publications();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (
            records[0].batch_id,
            records[0].engine,
            records[0].acknowledged
        ),
        (2, session.id, false)
    );
    assert!(records[0].index.node_of_tab(102).is_none());
}
