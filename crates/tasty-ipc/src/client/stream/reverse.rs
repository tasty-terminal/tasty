//! A mirror requests a channel over its ordered stream. Only the dialer can open
//! it. Match once by a random request ID and the authenticated parent's grant.
use super::*;
use remote_link::{BulkChannel, BulkTarget};
use std::collections::HashMap;
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

type Waiters = HashMap<String, (BulkTarget, mpsc::SyncSender<BulkConnection>)>;
static WAITERS: LazyLock<Mutex<Waiters>> = LazyLock::new(Default::default);
fn waiters() -> std::sync::MutexGuard<'static, Waiters> {
    WAITERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
struct Pending(String);
impl Drop for Pending {
    fn drop(&mut self) {
        waiters().remove(&self.0);
    }
}
fn key(ext: Option<&str>) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(ext?).ok()?;
    let id = value.get("reverse_bulk")?.as_str()?;
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}
pub fn requested(ext: Option<&str>, target: BulkTarget) -> bool {
    key(ext).is_some_and(|id| waiters().get(&id).is_some_and(|(t, _)| *t == target))
}
pub fn deliver(channel: BulkChannel) {
    let Some(id) = key(channel.ext()) else { return };
    let Some((_, tx)) = waiters().remove(&id) else {
        return;
    };
    drop(tx.try_send(BulkConnection {
        // 요청 취소로 수신자가 사라졌으면 채널을 버린다.
        reader: channel.reader,
        writer: channel.writer,
        closer: channel.closer,
    }));
}
pub fn is_reply(ext: Option<&str>) -> bool {
    key(ext).is_some()
}
pub fn response_ext(payload: &[u8], target: BulkTarget) -> Option<String> {
    let id = key(Some(std::str::from_utf8(payload).ok()?))?;
    Some(serde_json::json!({"reverse_bulk":id,"bulk_workspace":target.workspace,"parent_client":target.parent}).to_string())
}
pub(super) fn request(
    writer: &StreamWriter,
    target: BulkTarget,
    cancel: &AttemptCancel,
    parent: &Weak<Mutex<Link>>,
) -> Result<BulkConnection> {
    if cancel.is_cancelled() {
        bail!("bulk cancelled")
    }
    let id = format!("{:032x}", rand::random::<u128>());
    let (tx, rx) = mpsc::sync_channel(1);
    {
        let mut pending = waiters();
        if pending.len() >= 64 || pending.contains_key(&id) {
            bail!("too many pending bulk requests")
        }
        pending.insert(id.clone(), (target, tx));
    }
    let pending = Pending(id);
    writer.send(
        StreamTag::Control,
        &serde_json::to_vec(&serde_json::json!({"reverse_bulk":pending.0}))?,
    )?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if cancel.is_cancelled() || parent.strong_count() == 0 {
            bail!("bulk cancelled")
        }
        if Instant::now() >= deadline {
            bail!("reverse bulk timeout")
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(connection) if !cancel.is_cancelled() => return Ok(connection),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => bail!("bulk cancelled"),
        }
    }
}
