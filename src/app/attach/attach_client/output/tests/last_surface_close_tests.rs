//! A saved remote row ends on a surface close only when the server marks that this request closed
//! the workspace (`workspace_closed`), on the transport that sent it.
use super::*;
use crate::app::attach::attach_client::forward::{CloseClass, close_class, close_refusal};
use crate::app::attach::attach_client::tests::test_session;
use crate::app::attach::attach_client::workspace_close::{CloseRefusal, note_sent};
use crate::ipc::stream::StructuralOp;
use std::collections::HashMap;
use tasty_remote::client_session::{ObservedEnd, WorkspaceClose};
use tasty_remote::transport_end::EndReason;

const SAVED_ROW: u32 = 5;

/// A saved row session. `sent` are the surface closes this transport sent; `awaited` is the close
/// reply the session waits for, as the send step records them.
fn saved_row(sent: &[u64], awaited: Option<u64>) -> AttachClientSession {
    let mut sess = test_session(9_000, HashMap::from([(42, 9_003)]));
    sess.state.saved_row = Some(SAVED_ROW);
    for op_id in sent {
        sess.state.sent_surface_closes.insert(*op_id);
    }
    if let Some(op_id) = awaited {
        note_sent(&mut sess, op_id);
    }
    sess
}

fn succeeded(op_id: u64, workspace_closed: bool) -> MirrorEvent {
    MirrorEvent::StructuralSucceeded(op_id, None, Default::default(), workspace_closed)
}

/// Applies `events` through the real event dispatcher.
fn apply(sess: &mut AttachClientSession, events: Vec<MirrorEvent>) {
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let mut plugin_manager: Option<crate::plugin::PluginManager> = None;
    let mut host = MirrorHost::parked(&mut state, &mut engine);
    apply_mirror_events(sess, &mut host, &mut plugin_manager, events);
}

/// Routes the session like the output loop; `eof` records a settled loss first.
fn route(sess: &mut AttachClientSession, eof: bool) -> (DisconnectDisposition, bool) {
    if eof {
        crate::app::attach::attach_client::tests::settle_transport_end(sess, EndReason::Lost);
        sess.state.observed_end = Some(ObservedEnd {
            epoch: sess.transport.frame_tx.epoch(),
            reason: EndReason::Lost,
            routed: false,
            resync_discarded: false,
        });
    }
    let phase = sess.state.phase;
    route_session_end(sess, phase, false, false)
}

/// Only a confirmed surface close of a saved row waits for the server close; every surface close of a
/// saved row is recorded. An agent mirror records nothing, and other requests are not closes.
#[test]
fn a_confirmed_surface_close_of_a_saved_row_waits_and_every_saved_surface_close_is_recorded() {
    let surface = StructuralOp::CloseSurface { surface_id: 1 };
    let workspace = StructuralOp::CloseWorkspace {
        anchor_surface_id: 1,
    };
    let tab = StructuralOp::CloseTab {
        anchor_surface_id: 1,
    };
    let class = |closes_workspace, saved_surface_close| CloseClass {
        closes_workspace,
        saved_surface_close,
    };
    assert_eq!(close_class(&surface, true, true), class(true, true));
    assert_eq!(close_class(&surface, true, false), class(false, true));
    assert_eq!(close_class(&surface, false, true), class(false, false));
    assert_eq!(close_class(&surface, false, false), class(false, false));
    assert_eq!(close_class(&workspace, true, false), class(true, false));
    assert_eq!(close_class(&workspace, false, false), class(true, false));
    assert_eq!(close_class(&tab, true, true), class(false, false));
}

/// A confirmed last surface close is sent to a server without the workspace close capability. While a
/// close reply is awaited a second confirmed close is refused; an unconfirmed surface close is not.
#[test]
fn a_last_surface_close_skips_the_capability_and_refuses_only_a_second_close() {
    let surface = StructuralOp::CloseSurface { surface_id: 1 };
    let mut sess = saved_row(&[], None);
    sess.transport.workspace_close = false;
    let last = close_class(&surface, true, true);
    assert_eq!(close_refusal(&sess, &surface, last), None);
    assert_eq!(
        close_refusal(
            &sess,
            &StructuralOp::CloseWorkspace {
                anchor_surface_id: 1
            },
            close_class(
                &StructuralOp::CloseWorkspace {
                    anchor_surface_id: 1
                },
                true,
                false
            )
        ),
        Some(CloseRefusal::Unsupported)
    );
    note_sent(&mut sess, 3);
    assert_eq!(
        close_refusal(&sess, &surface, last),
        Some(CloseRefusal::Pending)
    );
    assert_eq!(
        close_refusal(&sess, &surface, close_class(&surface, true, false)),
        None,
        "a surface close that is not the last is sent as before"
    );
}

/// The confirmed last surface close ends the saved row on its marked success, whether the EOF comes in
/// the same round or later.
#[test]
fn a_marked_success_of_the_last_surface_close_ends_the_saved_row() {
    for eof in [true, false] {
        let mut sess = saved_row(&[3], Some(3));
        apply(&mut sess, vec![succeeded(3, true)]);
        assert_eq!(sess.state.workspace_close, WorkspaceClose::Closed);
        assert!(sess.state.sent_surface_closes.is_empty());
        assert_eq!(
            route(&mut sess, eof),
            (DisconnectDisposition::ServerClosed, false),
            "eof in the same round: {eof}"
        );
    }
}

/// Two surface closes sent without a confirm from the same projection: the later one turned out to be the
/// last on the server and its marked success ends the row. The first, unmarked, does not.
#[test]
fn an_unconfirmed_surface_close_that_became_the_last_ends_the_row_by_its_mark() {
    let mut sess = saved_row(&[3, 4], None);
    apply(&mut sess, vec![succeeded(3, false)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
    apply(&mut sess, vec![succeeded(4, true)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Closed);
    assert_eq!(
        route(&mut sess, true),
        (DisconnectDisposition::ServerClosed, false)
    );
}

/// An explicit workspace close still ends the row on an unmarked success (an older server).
#[test]
fn an_explicit_close_ends_the_row_on_an_unmarked_success() {
    let mut sess = saved_row(&[], Some(3));
    apply(&mut sess, vec![succeeded(3, false)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Closed);
}

/// A mark for a request this transport did not send as a saved surface close, a refusal, an unmarked
/// success of the confirmed last surface close, and a mark repeated for a settled request leave the row.
#[test]
fn a_mark_for_another_request_or_an_unmarked_last_close_keeps_the_row() {
    // Not sent (or not a surface close) on this transport.
    let mut sess = saved_row(&[3], None);
    apply(&mut sess, vec![succeeded(5, true)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
    assert_eq!(
        sess.state.sent_surface_closes,
        std::collections::HashSet::from([3])
    );

    // Refused.
    let mut sess = saved_row(&[3], Some(3));
    apply(
        &mut sess,
        vec![MirrorEvent::StructuralFailed(3, Some("refused".into()))],
    );
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
    assert!(sess.state.sent_surface_closes.is_empty());

    // The confirmed last close succeeded without the mark: the server did not close the workspace.
    let mut sess = saved_row(&[3], Some(3));
    apply(&mut sess, vec![succeeded(3, false)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
    assert!(sess.state.sent_surface_closes.is_empty());
    assert_eq!(
        route(&mut sess, true),
        (DisconnectDisposition::Reconnect, false)
    );

    // A mark repeated for a request already settled.
    let mut sess = saved_row(&[3], None);
    apply(&mut sess, vec![succeeded(3, false), succeeded(3, true)]);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
}

/// A confirmed last surface close whose transport ends before any reply is reported once as an unknown
/// result, like an explicit close.
#[test]
fn a_last_surface_close_without_a_reply_is_unknown() {
    let mut sess = saved_row(&[3], Some(3));
    assert_eq!(
        route(&mut sess, true),
        (DisconnectDisposition::Reconnect, true)
    );
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Unanswered(3));
}

/// After a reconnect the new transport counts op ids from zero again. The old transport's sent closes are
/// forgotten and its outbox refuses late results, so the same op id on the new transport is settled only
/// by the new transport's own reply.
#[test]
fn a_new_transport_settles_only_its_own_close_of_the_same_op_id() {
    let mut sess = saved_row(&[0], Some(0));
    let old_outbox = sess.transport.output.clone();
    let fresh = test_session(9_000, HashMap::new()).transport;
    crate::app::attach::attach_client::connection::adopt_reconnected_transport(
        &mut sess,
        tasty_remote::client_session::InstallGuard::new(fresh),
    );
    assert!(sess.state.sent_surface_closes.is_empty());
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);
    assert!(
        !old_outbox.push(succeeded(0, true)),
        "the old outbox refuses a late result"
    );
    let late = sess_drain(&sess);
    assert!(late.is_empty());
    apply(&mut sess, late);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Idle);

    // The new transport sends its own op 0 as a saved surface close; its marked result ends the row.
    sess.state.sent_surface_closes.insert(0);
    assert!(sess.transport.output.push(succeeded(0, true)));
    let events = sess_drain(&sess);
    apply(&mut sess, events);
    assert_eq!(sess.state.workspace_close, WorkspaceClose::Closed);
}

fn sess_drain(sess: &AttachClientSession) -> Vec<MirrorEvent> {
    sess.transport.output.drain()
}
