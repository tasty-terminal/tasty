//! Decode control payloads into typed mirror events.

mod list_dir;
#[cfg(test)]
mod tests;

use crate::ipc::stream::{StreamControl, StreamTag};
use serde_json::Value;
use std::time::Instant;
use tasty_remote::client_session::{MirrorEvent, OutFrame, SharedFrameSender};

/// 제어 프레임을 mirror 이벤트로 변환한다. 어느 파서에서도 인식하지 못하면 무시한다.
pub(super) fn mirror_event_from_control(payload: &[u8]) -> Option<MirrorEvent> {
    match crate::ipc::stream::decode_control(payload) {
        Ok(StreamControl::MeshEditSupport {
            surface_id,
            enabled,
        }) => Some(MirrorEvent::MeshEditSupport(surface_id, enabled)),
        Ok(StreamControl::MeshEditOutcome {
            surface_id,
            edit_id,
            acted,
            index,
            last,
            copied,
        }) => Some(MirrorEvent::MeshEditOutcome {
            surface_id,
            edit_id,
            acted,
            index,
            last,
            copied,
        }),
        Ok(StreamControl::Resize {
            surface_id,
            cols,
            rows,
        }) => Some(MirrorEvent::Resize(surface_id, cols, rows, Instant::now())),
        Ok(StreamControl::ResizeRedraw { surface_id }) => {
            Some(MirrorEvent::ResizeRedraw(surface_id, Instant::now()))
        }
        Ok(StreamControl::ResizeRejected {
            surface_id,
            cols,
            rows,
        }) => Some(MirrorEvent::ResizeRejected(surface_id, cols, rows)),
        Ok(StreamControl::Activity { surface_id, busy }) => {
            Some(MirrorEvent::Activity(surface_id, busy))
        }
        Ok(StreamControl::Attention { surface_id, kind }) => {
            Some(MirrorEvent::Attention(surface_id, kind))
        }
        Ok(StreamControl::RequestOffer { request_id, action }) => {
            Some(MirrorEvent::OfferQuery(request_id, action))
        }
        Ok(StreamControl::NotificationSound { surface_id }) => {
            Some(MirrorEvent::NotificationSound(surface_id))
        }
        Ok(StreamControl::Cwd { surface_id, cwd }) => Some(MirrorEvent::Cwd(surface_id, cwd)),
        Ok(StreamControl::Foreground { surface_id, name }) => {
            Some(MirrorEvent::Foreground(surface_id, name))
        }
        // 무엇을 잃었는지 알 수 없는 연결 단위 통지라 세션 전체를 재동기화한다.
        Ok(StreamControl::Loss { frames }) => Some(MirrorEvent::Desynced { frames }),
        Ok(StreamControl::StructuralResult {
            ok: false,
            op_id,
            reason,
            ..
        }) => Some(MirrorEvent::StructuralFailed(op_id, reason)),
        Ok(StreamControl::StructuralResult {
            ok: true,
            op_id,
            created_workspace_id: Some(ws),
            ..
        }) => Some(MirrorEvent::WorkspaceCreated(op_id, ws)),
        Ok(StreamControl::StructuralResult {
            ok: true,
            op_id,
            created_surface_id,
            history_omitted,
            undo_save_failed,
            workspace_closed,
            ..
        }) => Some(MirrorEvent::StructuralSucceeded(
            op_id,
            created_surface_id,
            match (undo_save_failed, history_omitted) {
                (Some(true), _) => tasty_remote::client_session::CloseHistory::DiskFull,
                (_, Some(n)) if n > 0 => tasty_remote::client_session::CloseHistory::Omitted(n),
                _ => Default::default(),
            },
            workspace_closed.unwrap_or(false),
        )),
        Ok(StreamControl::StructuralDelta {
            workspace_id,
            tree,
            surfaces,
        }) => Some(MirrorEvent::StructuralDelta {
            workspace_id,
            tree,
            surfaces,
        }),
        Ok(_) | Err(_) => parse_reply(payload)
            .or_else(|| super::html::parse(payload))
            .or_else(|| crate::app::files::explorer_files::remote::mirror_event(payload))
            .or_else(|| {
                serde_json::from_slice::<tasty_ipc::agent_child::AgentServerMsg>(payload)
                    .ok()
                    .map(MirrorEvent::AgentChild)
            })
            .or_else(|| {
                tasty_ipc::graph_hop::GraphHopMsg::decode(payload).map(MirrorEvent::GraphHop)
            })
            .or_else(|| parse_terminal_read_result(payload))
            .or_else(|| parse_file_download_result(payload)),
    }
}

fn parse_file_download_result(payload: &[u8]) -> Option<MirrorEvent> {
    use tasty_ipc::file_download::FileDownloadMsg;
    match serde_json::from_slice::<FileDownloadMsg>(payload).ok()? {
        FileDownloadMsg::FileDownloadResult {
            request_id,
            outcome,
        } => Some(MirrorEvent::FileDownload {
            request_id,
            outcome,
        }),
        FileDownloadMsg::FileDownloadRequest { .. } => None,
    }
}

fn parse_terminal_read_result(payload: &[u8]) -> Option<MirrorEvent> {
    use tasty_ipc::terminal_read::TerminalReadMsg;
    match serde_json::from_slice::<TerminalReadMsg>(payload).ok()? {
        TerminalReadMsg::TerminalReadResult {
            request_id,
            outcome,
        } => Some(MirrorEvent::TerminalRead {
            request_id,
            outcome,
        }),
        TerminalReadMsg::TerminalReadRequest { .. } => None,
    }
}

fn parse_reply(payload: &[u8]) -> Option<MirrorEvent> {
    use crate::ipc::stream::reply::AttachReply;
    Some(match serde_json::from_slice(payload).ok()? {
        AttachReply::CaptureResult(wire) => MirrorEvent::CaptureResult {
            upload_id: wire.upload_id,
            ok: wire.ok,
            path: wire.path,
            reason: wire.reason,
            image: wire.image,
            image_reason: wire.image_reason,
        },
        AttachReply::GitQueryResult(wire) => {
            let truncated = wire.truncated_status || wire.truncated_log || wire.truncated_diff;
            // The former flattened payload included the event key in plugin data.
            let data = wire.ok.then(|| {
                let mut rest = wire.rest;
                rest.insert("event".into(), Value::from("git_query_result"));
                Value::Object(rest)
            });
            MirrorEvent::GitQueryResult {
                request_id: wire.request_id,
                ok: wire.ok,
                kind: wire.kind,
                data,
                truncated,
                reason: wire.reason,
            }
        }
        AttachReply::MarkdownContentResult(wire) => MirrorEvent::MarkdownContentResult {
            request_id: wire.request_id,
            surface_id: wire.surface_id,
            ok: wire.ok,
            file: wire.file,
            source: wire.source,
            truncated: wire.truncated,
            reason: wire.reason,
        },
        AttachReply::ListDirResult(wire) => list_dir::into_event(wire),
        AttachReply::MarkdownChanged { surface_id } => MirrorEvent::MarkdownChanged { surface_id },
        AttachReply::AttachError { .. } => return None, // handshake handles rejection
    })
}

pub(super) fn send_control_frame(
    frame_tx: &SharedFrameSender,
    msg: &serde_json::Value,
) -> anyhow::Result<()> {
    let payload = serde_json::to_vec(msg)?;
    frame_tx
        .send(OutFrame {
            tag: StreamTag::Control,
            payload,
        })
        .map_err(|_| anyhow::anyhow!("attach write queue closed (write thread gone)"))?;
    Ok(())
}
