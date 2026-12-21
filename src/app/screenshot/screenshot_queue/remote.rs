//! Upload only to the connection selected before the batch. A saved file is not a PTY receipt.
use super::run::{Issue, PasteRejection, Ticket, TicketEnd, TicketOutcome};
use crate::app::App;
use crate::app::attach::attach_client::{BulkEndpoint, RemoteTarget, upload_file_over_bulk};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tasty_remote::outbound::AttemptToken;

#[derive(Clone)]
pub(crate) struct Destination {
    target: RemoteTarget,
    surface: u32,
    token: u64,
}

pub(super) enum Pending {
    Upload {
        ticket: Ticket,
        attempt: AttemptToken,
        result: mpsc::Receiver<anyhow::Result<String>>,
    },
    Receipt {
        ticket: Ticket,
        deadline: Instant,
        result: mpsc::Receiver<bool>,
    },
}

impl Pending {
    fn ticket(&self) -> Ticket {
        match self {
            Self::Upload { ticket, .. } | Self::Receipt { ticket, .. } => *ticket,
        }
    }
}

impl App {
    pub(crate) fn queue_destination(&self, workspace: u32, local: u32) -> Option<Destination> {
        let target = self.capture_remote_target(workspace, Some(local))?;
        let (_, surface, _) = target.surface?;
        let token = target.sender.paste_target(surface)?;
        Some(Destination {
            target,
            surface,
            token,
        })
    }

    fn can_send_queue_item(&self, dest: &Destination, issue: &Issue) -> bool {
        dest.target.engine == issue.engine
            && self.remote_target_is_current(&dest.target)
            && !super::run::origin_closed(&issue.origin_view)
            && self.engines.read(issue.engine).is_some_and(|read| {
                issue.target.current_in(&read)
                    && crate::app::files::image_jobs::paste::takes_finished_path(
                        read.live,
                        issue.target.surface_id(),
                    )
            })
            && dest.target.sender.paste_target(dest.surface) == Some(dest.token)
    }

    pub(super) fn upload_queue_item(
        &mut self,
        dest: Destination,
        issue: &Issue,
    ) -> Result<(), PasteRejection> {
        if !self.can_send_queue_item(&dest, issue) {
            return Err(PasteRejection::TargetRetired);
        }
        let attempt = self
            .remote
            .begin_attempt(None, None)
            .map_err(|_| PasteRejection::SaveRejected)?;
        let endpoint = BulkEndpoint {
            opener: dest.target.bulk,
            remote_ws: dest.target.remote_workspace,
        };
        let epoch = dest.target.sender.epoch();
        let source = issue.source.clone();
        let worker = attempt.clone();
        let proxy = self.view.proxy.clone();
        let (tx, result) = mpsc::sync_channel(1);
        self.remote
            .spawn_attempt(attempt.clone(), move || {
                let upload = read_capture(&source).and_then(|bytes| {
                    let name = source
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("capture.png");
                    upload_file_over_bulk(endpoint, name, &bytes, |_, _| {}, &epoch, &worker)
                });
                if tx.send(upload).is_ok()
                    && proxy.send_event(crate::AppEvent::ImageUploadReady).is_err()
                {
                    tracing::debug!("queue upload finished after event loop exit");
                }
            })
            .map_err(|_| PasteRejection::SaveRejected)?;
        self.screenshot_queue.remote_pending = Some(Pending::Upload {
            ticket: issue.ticket,
            attempt,
            result,
        });
        Ok(())
    }

    pub(crate) fn queue_receipt_deadline(&self) -> Option<Instant> {
        match &self.screenshot_queue.remote_pending {
            Some(Pending::Receipt { deadline, .. }) => Some(*deadline),
            _ => None,
        }
    }

    pub(super) fn poll_remote_paste(&mut self) {
        let Some(pending) = self.screenshot_queue.remote_pending.take() else {
            return;
        };
        let ticket = pending.ticket();
        let Some((issue, dest)) = self.screenshot_queue.remote_issue(ticket) else {
            if let Pending::Upload { attempt, .. } = pending {
                self.remote.cancel_attempt(&attempt);
            }
            return;
        };
        let outcome = match &pending {
            Pending::Upload {
                attempt, result, ..
            } => {
                let uploaded = match result.try_recv() {
                    Err(mpsc::TryRecvError::Empty) if self.can_send_queue_item(&dest, &issue) => {
                        self.screenshot_queue.remote_pending = Some(pending);
                        return;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        self.remote.cancel_attempt(attempt);
                        self.finish_queue_ticket(TicketEnd {
                            ticket,
                            outcome: TicketOutcome::Rejected(PasteRejection::TargetRetired),
                        });
                        return;
                    }
                    other => other,
                };
                if self.remote.finish_attempt(attempt).is_none()
                    || !self.can_send_queue_item(&dest, &issue)
                {
                    TicketOutcome::Rejected(PasteRejection::TargetRetired)
                } else if let Ok(Ok(path)) = uploaded {
                    if let Some(result) =
                        dest.target
                            .sender
                            .send_receipted_paste(dest.surface, dest.token, path)
                    {
                        self.screenshot_queue.remote_pending = Some(Pending::Receipt {
                            ticket,
                            deadline: Instant::now() + Duration::from_secs(30),
                            result,
                        });
                        return;
                    }
                    TicketOutcome::Rejected(PasteRejection::InputClosed)
                } else {
                    TicketOutcome::Rejected(PasteRejection::SaveFailed)
                }
            }
            Pending::Receipt {
                result, deadline, ..
            } => {
                let Some(outcome) = receipt(
                    result,
                    Instant::now() >= *deadline || !self.can_send_queue_item(&dest, &issue),
                ) else {
                    self.screenshot_queue.remote_pending = Some(pending);
                    return;
                };
                outcome
            }
        };
        self.finish_queue_ticket(TicketEnd { ticket, outcome });
    }
}

fn receipt(result: &mpsc::Receiver<bool>, ended: bool) -> Option<TicketOutcome> {
    match result.try_recv() {
        Ok(true) => Some(TicketOutcome::Accepted),
        Ok(false) => Some(TicketOutcome::Rejected(PasteRejection::InputClosed)),
        Err(mpsc::TryRecvError::Empty) if !ended => None,
        Err(_) => Some(TicketOutcome::Unknown),
    }
}

fn read_capture(path: &std::path::Path) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let metadata = path.symlink_metadata()?;
    anyhow::ensure!(metadata.is_file(), "invalid queue item");
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(metadata.len().saturating_add(1))
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 == metadata.len() && bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "changed capture"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_server_decides_acceptance_and_lost_replies_are_unknown() {
        let (sender, rx) = mpsc::channel();
        assert_eq!(receipt(&rx, false), None);
        assert_eq!(receipt(&rx, true), Some(TicketOutcome::Unknown));
        sender.send(false).unwrap();
        assert_eq!(
            receipt(&rx, false),
            Some(TicketOutcome::Rejected(PasteRejection::InputClosed))
        );
        sender.send(true).unwrap();
        drop(sender);
        assert_eq!(receipt(&rx, true), Some(TicketOutcome::Accepted));
        assert_eq!(receipt(&rx, false), Some(TicketOutcome::Unknown));
    }
}
