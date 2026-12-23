//! 계획한 종료의 기록(`shutdown.json`). 다시 켜진 노드는 이 기록으로 맡은 workflow마다 이어서 할지 새로
//! 시작할지 정한다. 기록이 없으면 갑자기 꺼진 것이다.
//!
//! 기록은 맡은 일을 멈추기 전에 남긴다. 표지 없이 끄면서 멈춘 workflow는 취소로 끝나는데, 그 끝을 위로 올리면
//! 마스터가 실패로 읽는다. 그래서 기록에 적힌 키가 취소로 끝난 보고는 담지 않는다. 멈추기 전에 스스로 끝난
//! 것은 결과가 있으므로 그대로 올린다.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use tasty_network_nodes::Report;
use tasty_utils::local_path::LocalPathExt as _;

use crate::store::{SHUTDOWN_FILE, now_ms, read_json, remove_json, save_kept};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 종료할 때 돌던 것. workflow는 요청 키로 가리킨다. 새 회차는 늘 새 키로 맡기므로 키 하나가 회차 하나다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShutdownRecord {
    /// 다시 켜진 뒤 이어서 한다는 표지.
    pub resume: bool,
    pub at_ms: u64,
    /// 네트워크로 맡았고 끝나지 않은 workflow: 요청 키 → 맡긴 마스터의 기기 ID.
    #[serde(default)]
    pub entrusted: BTreeMap<String, String>,
    /// 마스터가 맡겨 두고 기다리던 workflow: 요청 키 → 맡은 기기 ID.
    #[serde(default)]
    pub expected: BTreeMap<String, String>,
}

impl ShutdownRecord {
    /// 끄기 전에 멈출 workflow의 요청 키. 표지를 남겼으면 없다.
    pub fn to_stop(&self) -> Vec<String> {
        if self.resume {
            return Vec::new();
        }
        self.entrusted.keys().cloned().collect()
    }

    /// 이 종료로 멈춘 workflow의 끝인가.
    fn stopped(&self, report: &Report) -> bool {
        !self.resume && self.entrusted.contains_key(&report.key) && report.was_cancelled()
    }
}

/// 읽어 둔 종료 기록. 바깥이 비었으면 아직 읽지 않았다.
pub(crate) type Kept = Option<Option<Arc<ShutdownRecord>>>;

impl NetworkNodes {
    fn shutdown_path(&self) -> Result<PathBuf, Refusal> {
        Ok(self.dir()?.join_local(SHUTDOWN_FILE))
    }

    /// 계획한 종료를 적는다. `resume`은 다시 켜진 뒤 이어서 한다는 표지다. 돌려준 기록의
    /// [`ShutdownRecord::to_stop`]에 든 workflow는 적은 뒤에 멈춘다. 파일을 쓰므로 주 스레드에서 부르지 않는다.
    ///
    /// 적기 시작하면 새 workflow를 맡지 않고 가능 여부에는 지금 받을 수 없다고 답한다. 마스터는 다른 머신에 새로
    /// 맡기지도 않는다. 기록에 없는 것은 멈추지도 판정하지도 못하기 때문이다. 적지 못하면 다시 맡고 맡긴다.
    ///
    /// 돌려준 기록의 `resume`은 저장된 값이다. 앞 종료의 표지 없는 기록이 남아 있으면 `resume`을 줘도 거짓이다.
    pub fn record_shutdown(&self, resume: bool) -> Result<Arc<ShutdownRecord>, Refusal> {
        let before = self.inner.shutting_down.swap(true, Ordering::SeqCst);
        let recorded = self.write_shutdown(resume);
        if recorded.is_err() {
            self.inner.shutting_down.store(before, Ordering::SeqCst);
        }
        recorded
    }

    fn write_shutdown(&self, resume: bool) -> Result<Arc<ShutdownRecord>, Refusal> {
        let path = self.shutdown_path()?;
        // 앞 종료의 표지 없는 기록이 아직 판정되지 않았으면 그때 멈춘 것이 남아 있으므로 이어서 할 수 없다.
        let left = self
            .shutdown_record()
            .map_err(|refusal| Refusal::new("shutdown_unsaved", refusal.message))?;
        let resume = resume && left.is_none_or(|left| left.resume);
        let mut kept = lock_io(&self.inner.shutdown);
        let entrusted = self.with_outbox(|outbox| (outbox.entrusted.clone(), false))?;
        let expected = self.with_inbox(|inbox| {
            let open = inbox.expected.iter().filter(|(_, one)| !one.ended());
            let open = open.map(|(key, one)| (key.clone(), one.device_id.clone()));
            (open.collect(), false)
        })?;
        let record = Arc::new(ShutdownRecord {
            resume,
            at_ms: now_ms(),
            entrusted,
            expected,
        });
        save_kept(&path, &*record).map_err(|error| {
            Refusal::new("shutdown_unsaved", format!("{}: {error}", path.display()))
        })?;
        *kept = Some(Some(Arc::clone(&record)));
        Ok(record)
    }

    /// 앞 종료의 기록. 파일은 처음 한 번 읽는다. 기록의 모양이 아닌 파일은 다시 읽어도 같으므로 기록이 없는
    /// 것으로 본다.
    pub(crate) fn shutdown_record(&self) -> Result<Option<Arc<ShutdownRecord>>, Refusal> {
        let path = self.shutdown_path()?;
        let mut kept = lock_io(&self.inner.shutdown);
        if let Some(record) = kept.as_ref() {
            return Ok(record.clone());
        }
        let record = match read_json::<ShutdownRecord>(&path) {
            Ok(record) => record.map(Arc::new),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                tracing::warn!(%error, "{} is not a shutdown record; it is ignored", path.display());
                None
            }
            Err(error) => {
                let why = format!("{}: {error}", path.display());
                return Err(Refusal::new("shutdown_unreadable", why));
            }
        };
        *kept = Some(record.clone());
        Ok(record)
    }

    /// 종료 기록 `judged`를 지운다. 기록에 적힌 것을 모두 옮겨 적은 뒤에 부른다. 그 사이에 다시 종료하며 새로
    /// 남긴 기록은 다음에 켜질 때 판정할 것이므로 그대로 둔다.
    pub(crate) fn forget_shutdown(&self, judged: &Arc<ShutdownRecord>) -> Result<(), Refusal> {
        let path = self.shutdown_path()?;
        let mut kept = lock_io(&self.inner.shutdown);
        let current = kept.as_ref().and_then(Option::as_ref);
        if !current.is_some_and(|current| Arc::ptr_eq(current, judged)) {
            return Ok(());
        }
        remove_json(&path).map_err(|error| {
            Refusal::new("shutdown_unsaved", format!("{}: {error}", path.display()))
        })?;
        *kept = Some(None);
        Ok(())
    }

    /// 표지 없는 종료로 멈춘 workflow의 끝인가. 그 끝은 올리지 않는다.
    pub(crate) fn stopped_by_shutdown(&self, report: &Report) -> Result<bool, Refusal> {
        if !report.was_cancelled() {
            return Ok(false);
        }
        let record = self.shutdown_record()?;
        Ok(record.is_some_and(|record| record.stopped(report)))
    }
}
