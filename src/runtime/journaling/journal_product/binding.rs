//! Persistent stream selection is explicit. Runtime IDs, focus and file age never choose a journal.
use crate::runtime::journaling::layout_stream::{DisplayId, LayoutStream};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum EngineSelection {
    Slot {
        slot: u32,
        resume: bool,
    },
    /// 슬롯도 디스플레이 레이아웃도 없는 engine(플러그인 창). 열 때마다 새 stream을 발급받고 다음
    /// 실행이 이어 쓰지 않는다.
    Slotless,
    /// 디스플레이 윈도우 레이아웃. `resume`이 거짓이면 그 stream을 새 incarnation으로 비우고 시작한다.
    Display {
        id: DisplayId,
        resume: bool,
    },
    /// Explicit internal transfer; ordinary startup never selects another journal.
    ImportedSlot {
        source: crate::runtime::journaling::journal_payload::import::SourceImport,
    },
}

impl EngineSelection {
    /// 이 선택이 여는 영속 레이아웃. 슬롯 없는 engine은 그때 발급한 stream을 쓰므로 `None`이다.
    pub(crate) fn layout_stream(&self) -> Option<LayoutStream> {
        match self {
            Self::Slot { slot, .. } => Some(LayoutStream::Slot(*slot)),
            Self::ImportedSlot { source } => Some(LayoutStream::Slot(source.destination_slot)),
            Self::Display { id, .. } => Some(LayoutStream::Display(*id)),
            Self::Slotless => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EngineBinding {
    pub(crate) journal_id: String,
    pub(crate) stream: String,
    pub(crate) incarnation: u64,
    pub(crate) runtime_epoch: u64,
    pub(crate) published_cut: Option<u64>,
    pub(crate) revision: Option<u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct BoundEngine {
    pub(crate) binding: EngineBinding,
    /// One-use bootstrap source; consumed when the initial live projection is built.
    pub(crate) model: tasty_core::JournalModel,
    /// Successful legacy import in the original resumed incarnation; App owns memory cleanup.
    pub(crate) restore_legacy_metadata: bool,
    pub(crate) imported_view: Option<crate::core::layout_persistence::import::ImportedView>,
    /// 엔진은 열었지만 일부 복원 자료를 쓰지 못한 사실. App이 알림으로 옮긴다.
    pub(crate) issues: Vec<BindingIssue>,
}

/// 엔진을 열며 잃은 복원 자료. 원본은 그대로 두거나 `preserved`에 보존했다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BindingIssue {
    /// 저장된 View 선택을 읽지 못해 기본 선택을 쓴다.
    ViewUnreadable {
        layout: crate::runtime::journaling::layout_stream::LayoutStream,
        preserved: String,
        cause: String,
    },
    /// 이전 형식 슬롯 파일을 레이아웃으로 해석하지 못해 초기 상태로 시작했다.
    LegacyUnparsable { path: String, cause: String },
    /// 이전 형식 슬롯 파일을 읽지 못해 초기 상태로 시작했다.
    LegacyUnreadable {
        path: String,
        permission_denied: bool,
        cause: String,
    },
    /// 가져왔지만 터미널 일부의 scrollback 파일이 없거나 읽히지 않았다.
    MissingScrollback { count: usize, path: String },
}
