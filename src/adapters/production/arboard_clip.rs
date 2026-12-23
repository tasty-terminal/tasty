//! Application-owned clipboard; retain the selection owner across RPC/OSC52 requests.
//!
//! On a native Wayland start, a call on the event loop thread (OSC 52, IPC, a local capture, a
//! remote capture published there) writes the Wayland selection that the windows' data device owner
//! holds; arboard there speaks only X11. Other threads cannot reach that owner and keep arboard, so
//! the remote capture job leaves its publish to the event loop when [`publishes_on_this_thread`]
//! says the selection lives here.

use crate::clipboard::{
    ClipboardContext,
    error::{ClipboardError, DisplayBackend},
};
use crate::ports::clipboard::{ClipboardImage, ClipboardSystem, TextRead};
use std::sync::Mutex;

#[derive(Default)]
pub struct ArboardClipboard {
    clipboard: Mutex<Option<ClipboardContext>>,
    #[cfg(all(target_os = "linux", feature = "gui"))]
    x11_reads: x11_reads::Reads,
}

impl ArboardClipboard {
    fn with_clipboard<T>(
        &self,
        operation: impl FnOnce(&mut ClipboardContext) -> Result<T, ClipboardError>,
    ) -> anyhow::Result<T> {
        let mut slot = self.clipboard.lock().map_err(|_| {
            ClipboardError::BackendUnavailable("clipboard owner lock poisoned".into())
        })?;
        let clipboard = slot.get_or_insert_with(|| ClipboardContext::new(core_display()));
        Ok(operation(clipboard)?)
    }
}

/// Core calls have no window, so a failure is classified by how the process started: with no
/// Wayland selection owner a native Wayland start warns with its cause, as a terminal copy does.
fn core_display() -> DisplayBackend {
    #[cfg(feature = "gui")]
    return DisplayBackend::at_start();
    #[cfg(not(feature = "gui"))]
    DisplayBackend::Unknown
}

impl ClipboardSystem for ArboardClipboard {
    fn read_text(&self) -> anyhow::Result<String> {
        self.with_clipboard(|cb| cb.get_text())?
            .ok_or_else(|| anyhow::anyhow!("clipboard has no text"))
    }

    fn write_text(&self, text: &str) -> anyhow::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(mut selection) = crate::file::drag::TextSelection::on_this_thread() {
            return Ok(selection
                .copy_checked(text.to_string())
                .map_err(ClipboardError::TransferFailed)?);
        }
        self.with_clipboard(|cb| cb.set_text(text))
    }

    /// On the event loop of a native Wayland start, a foreign selection is read in the background:
    /// the handle waits in this thread's table until `finish_read_text` takes its result. An X11
    /// selection is read on a thread, because arboard waits up to 4 s for an owner that hangs.
    fn begin_read_text(&self) -> TextRead {
        #[cfg(target_os = "linux")]
        if let Some(selection) = crate::file::drag::TextSelection::on_this_thread() {
            return wayland_reads::begin(selection);
        }
        #[cfg(all(target_os = "linux", feature = "gui"))]
        if tasty_utils::loop_thread::is_marked() {
            // A context of its own: the shared one stays free for a copy during the wait.
            return self.x11_reads.begin(|| {
                ClipboardContext::new(core_display())
                    .get_text()?
                    .ok_or_else(|| anyhow::anyhow!("clipboard has no text"))
            });
        }
        Ok(self.read_text())
    }

    fn finish_read_text(&self, token: u64) -> Option<anyhow::Result<String>> {
        #[cfg(target_os = "linux")]
        {
            #[cfg(feature = "gui")]
            if x11_reads::owns(token) {
                return self.x11_reads.finish(token);
            }
            wayland_reads::finish(token)
        }
        #[cfg(not(target_os = "linux"))]
        Some(Err(anyhow::anyhow!("no pending clipboard read {token}")))
    }

    /// arboard 의 setter 는 매번 이전 형식을 지워 두 형식을 함께 올리지 못한다. 파일 클립보드와 같은
    /// 플랫폼 소유자로 한 번에 올린다. 이 소유자가 선택을 가져가면 arboard 의 이전 텍스트는 사라진다.
    fn write_text_and_image(&self, text: &str, image: &ClipboardImage) -> anyhow::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(mut selection) = crate::file::drag::TextSelection::on_this_thread() {
            return Ok(selection
                .copy_with_png(text.to_string(), image.png.clone())
                .map_err(ClipboardError::TransferFailed)?);
        }
        Ok(crate::clipboard::files::write_text_and_image(text, image)?)
    }
}

/// X11 reads running on their own threads, keyed by token.
#[cfg(all(target_os = "linux", feature = "gui"))]
mod x11_reads {
    use crate::ports::clipboard::TextRead;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

    /// Keeps these tokens apart from the Wayland ones, which count up from 1.
    const TOKEN_BASE: u64 = 1 << 63;

    pub(super) fn owns(token: u64) -> bool {
        token >= TOKEN_BASE
    }

    type Waiting = HashMap<u64, Receiver<anyhow::Result<String>>>;

    /// The lock covers only the table, never a read.
    #[derive(Default)]
    pub(super) struct Reads(Mutex<(u64, Waiting)>);

    impl Reads {
        pub(super) fn begin(
            &self,
            read: impl FnOnce() -> anyhow::Result<String> + Send + 'static,
        ) -> TextRead {
            let (tx, rx) = sync_channel(1);
            if let Err(error) = std::thread::Builder::new()
                .name("x11-clipboard-read".into())
                .spawn(move || {
                    if tx.send(read()).is_err() {
                        tracing::debug!("nobody waits for the clipboard text");
                    }
                })
            {
                return Ok(Err(error.into()));
            }
            let mut table = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            table.0 += 1;
            let token = TOKEN_BASE + table.0;
            table.1.insert(token, rx);
            Err(token)
        }

        pub(super) fn finish(&self, token: u64) -> Option<anyhow::Result<String>> {
            let mut table = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let outcome = match table.1.get(&token).map(Receiver::try_recv) {
                Some(Err(TryRecvError::Empty)) => return None,
                Some(Ok(result)) => result,
                Some(Err(TryRecvError::Disconnected)) => {
                    Err(anyhow::anyhow!("the clipboard read ended without a result"))
                }
                None => return Some(Err(anyhow::anyhow!("no pending clipboard read {token}"))),
            };
            table.1.remove(&token);
            Some(outcome)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_slow_read_is_waited_for_without_holding_the_caller() {
            let reads = Reads::default();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let token = reads
                .begin(move || {
                    wait.recv()?;
                    Ok("text".into())
                })
                .expect_err("the text is not there yet");
            assert!(owns(token));
            assert!(reads.finish(token).is_none());
            go.send(()).unwrap();
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut text = None;
            assert!(tasty_utils::test_wait::holds_by(limit, || {
                text = reads.finish(token);
                text.is_some()
            }));
            assert_eq!(text.unwrap().unwrap(), "text");
            assert!(reads.finish(token).unwrap().is_err(), "the token is spent");
        }
    }
}

/// Reads of a foreign Wayland selection still waiting, keyed by token. The selection handles are
/// not `Send`, so they stay on the event loop thread that started them.
#[cfg(target_os = "linux")]
mod wayland_reads {
    use crate::file::drag::{SelectionPaste, SelectionReceived, TextSelection};
    use crate::ports::clipboard::TextRead;
    use std::{cell::RefCell, collections::HashMap};

    thread_local! {
        static READS: RefCell<(u64, HashMap<u64, TextSelection>)> =
            RefCell::new((0, HashMap::new()));
    }

    pub(super) fn begin(mut selection: TextSelection) -> TextRead {
        let token = READS.with_borrow_mut(|(last, _)| {
            *last += 1;
            *last
        });
        match selection.request_text(token) {
            Ok(SelectionPaste::Ready(text)) => Ok(Ok(text)),
            Ok(SelectionPaste::Empty) => Ok(Err(anyhow::anyhow!("clipboard has no text"))),
            Ok(SelectionPaste::Pending) => {
                READS.with_borrow_mut(|(_, reads)| reads.insert(token, selection));
                Err(token)
            }
            Err(error) => Ok(Err(anyhow::anyhow!(error))),
        }
    }

    pub(super) fn finish(token: u64) -> Option<anyhow::Result<String>> {
        let outcome = READS.with_borrow_mut(|(_, reads)| {
            let Some(selection) = reads.get_mut(&token) else {
                return Some(Err(anyhow::anyhow!("no pending clipboard read {token}")));
            };
            let received = match selection.poll_received() {
                Ok(received) => received,
                Err(error) => return Some(Err(anyhow::anyhow!(error))),
            };
            settle(token, received, selection.waiting())
        });
        if outcome.is_some() {
            READS.with_borrow_mut(|(_, reads)| reads.remove(&token));
        }
        outcome
    }

    /// The result for `token` among the handle's finished reads; a read that no longer waits
    /// without one was replaced by a newer paste.
    pub(super) fn settle(
        token: u64,
        received: Vec<(u64, SelectionReceived)>,
        waiting: bool,
    ) -> Option<anyhow::Result<String>> {
        match received.into_iter().find(|(tag, _)| *tag == token) {
            Some((_, SelectionReceived::Text(text))) => Some(Ok(text)),
            Some((_, SelectionReceived::Failed(reason))) => Some(Err(anyhow::anyhow!(reason))),
            Some((_, SelectionReceived::Png(_))) => {
                Some(Err(anyhow::anyhow!("clipboard has no text")))
            }
            None if waiting => None,
            None => Some(Err(anyhow::anyhow!("replaced by a newer clipboard read"))),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use SelectionReceived as R;

        #[test]
        fn an_osc52_read_settles_only_with_its_own_result() {
            assert!(settle(2, vec![], true).is_none());
            assert!(settle(2, vec![(1, R::Text("old".into()))], true).is_none());
            assert_eq!(
                settle(2, vec![(2, R::Text("new".into()))], false).map(|r| r.unwrap()),
                Some("new".to_string())
            );
            assert!(
                settle(2, vec![(2, R::Failed("timeout".into()))], false)
                    .unwrap()
                    .is_err()
            );
            // Replaced by a newer paste: finished with an error, so the query is not kept forever.
            assert!(settle(2, vec![], false).unwrap().is_err());
        }

        #[test]
        fn an_unknown_token_is_finished_not_waited_for() {
            assert!(finish(999).unwrap().is_err());
        }
    }
}

/// The native Wayland selection lives on this thread, so a clipboard write must happen here rather
/// than on a worker. Always false off Linux and outside a native Wayland start.
pub(crate) fn publishes_on_this_thread() -> bool {
    #[cfg(target_os = "linux")]
    return crate::file::drag::TextSelection::on_this_thread().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}
