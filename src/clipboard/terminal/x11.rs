//! A foreign X selection owner can stall an arboard read. Keep one read in flight per
//! window and replace queued requests, including any error from a superseded read.
use super::{ClipboardContext, ClipboardError, DisplayBackend, PasteContent};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

type Content = Result<Option<PasteContent>, ClipboardError>;
type Image = Result<Option<arboard::ImageData<'static>>, ClipboardError>;
type Job = Box<dyn FnOnce() -> (Content, Image) + Send>;

#[derive(Default)]
pub(super) struct Reader {
    active: Option<Receiver<(Content, Image)>>,
    next: Option<Job>,
    image: Option<Image>,
}

impl Reader {
    pub(super) fn start(&mut self, mirror: bool) -> Result<(), ClipboardError> {
        let captures = mirror
            .then(tasty_utils::path::tasty_home)
            .flatten()
            .map(|home| home.join_local("screenshots"));
        self.submit(Box::new(move || {
            let mut host = ClipboardContext::new(DisplayBackend::Other);
            let started = Instant::now();
            let mut content = host.read_paste();
            // arboard 3.6 abandons the first X11 target after four seconds. A late
            // SelectionNotify can then be consumed by the next format request.
            // Retry once with a fresh request window, only after an empty timed-out read.
            if matches!(content, Ok(None)) && started.elapsed() >= Duration::from_secs(4) {
                content = host.read_paste();
            }
            let image = match (&content, captures) {
                (Ok(Some(PasteContent::Text(text))), Some(dir))
                    if std::path::Path::new(text).parent() == Some(dir.as_path()) =>
                {
                    host.get_image()
                }
                _ => Ok(None),
            };
            (content, image)
        }))
    }

    fn submit(&mut self, job: Job) -> Result<(), ClipboardError> {
        self.image = None;
        if self.active.is_some() {
            self.next = Some(job);
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("x11-paste".into())
            .spawn(move || {
                // The window may have closed while the X server was replying.
                drop(tx.send(job()));
            })
            .map_err(|e| ClipboardError::TransferFailed(e.to_string()))?;
        self.active = Some(rx);
        Ok(())
    }

    pub(super) fn pending(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn poll(&mut self) -> Option<Content> {
        let result = match self.active.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            other => other,
        };
        self.active = None;
        if let Some(job) = self.next.take() {
            return self.submit(job).err().map(Err);
        }
        match result {
            Ok((content, image)) => {
                self.image = Some(image);
                Some(content)
            }
            Err(_) => Some(Err(ClipboardError::TransferFailed(
                "X11 clipboard worker stopped".into(),
            ))),
        }
    }

    pub(super) fn take_image(&mut self) -> Image {
        self.image.take().unwrap_or(Ok(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_owner_does_not_block_polling_or_deliver_a_replaced_error() {
        let mut reader = Reader::default();
        let (release, blocked) = mpsc::channel();
        reader
            .submit(Box::new(move || {
                blocked
                    .recv_timeout(std::time::Duration::from_secs(3))
                    .unwrap();
                (
                    Err(ClipboardError::TransferFailed("stale".into())),
                    Ok(None),
                )
            }))
            .unwrap();
        assert!(reader.poll().is_none());
        reader
            .submit(Box::new(|| panic!("superseded request ran")))
            .unwrap();
        reader
            .submit(Box::new(|| {
                (Ok(Some(PasteContent::Text("latest".into()))), Ok(None))
            }))
            .unwrap();
        assert!(reader.poll().is_none());
        release.send(()).unwrap();
        let mut value = None;
        assert!(tasty_utils::test_wait::holds_by(
            std::time::Instant::now() + std::time::Duration::from_secs(3),
            || {
                value = reader.poll();
                value.is_some()
            }
        ));
        assert!(matches!(value, Some(Ok(Some(PasteContent::Text(s)))) if s == "latest"));
        assert!(!reader.pending());
        assert!(reader.poll().is_none());
    }
}
