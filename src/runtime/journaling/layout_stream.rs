//! 레이아웃 stream 이름. 엔진 하나의 구조 stream(`structure:…`), 그 View 기록의 restore manifest 키
//! (`view:…`)와 View 파일 폴더(`structure/views/…`)는 이 타입만 만들고 해석한다.

use tasty_core::STRUCTURE_STREAM_PREFIX;
use tasty_event_store::StreamId;

const SLOT: &str = "slot-";
const DISPLAY: &str = "display-";
const VIEW_KEY_PREFIX: &str = "view:";

/// 디스플레이 윈도우 레이아웃의 영속 번호. 은퇴하거나 손상된 번호도 다시 쓰지 않는다.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub(crate) struct DisplayId(pub(crate) u32);

impl DisplayId {
    /// workflow workspace 를 담는 디스플레이 레이아웃. 새 번호는 1부터 발급하므로 0은 이 레이아웃만 쓴다.
    pub(crate) const WORKFLOW: Self = Self(0);

    pub(crate) fn is_workflow(self) -> bool {
        self == Self::WORKFLOW
    }
}

impl std::fmt::Display for DisplayId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// 영속 레이아웃 하나의 식별. 메인 창 레이아웃은 슬롯 번호로, 디스플레이 윈도우 레이아웃은
/// [`DisplayId`]로 가린다. 두 줄은 이름이 겹치지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub(crate) enum LayoutStream {
    Slot(u32),
    Display(DisplayId),
}

impl LayoutStream {
    /// 이름의 `structure:`·`view:` 뒤 부분. View 파일 폴더 이름이기도 하다.
    fn local_name(self) -> String {
        match self {
            Self::Slot(slot) => format!("{SLOT}{slot}"),
            Self::Display(id) => format!("{DISPLAY}{id}"),
        }
    }

    fn parse_local(name: &str) -> Option<Self> {
        if let Some(slot) = name.strip_prefix(SLOT) {
            return slot.parse::<u32>().ok().map(Self::Slot);
        }
        name.strip_prefix(DISPLAY)
            .and_then(|id| id.parse::<u32>().ok())
            .map(|id| Self::Display(DisplayId(id)))
    }

    /// 구조 stream 이름.
    pub(crate) fn stream_name(self) -> String {
        format!("{STRUCTURE_STREAM_PREFIX}{}", self.local_name())
    }

    pub(crate) fn to_stream(self) -> StreamId {
        StreamId::new(self.stream_name())
    }

    /// 구조 stream 이름을 해석한다. 레이아웃 stream이 아니면(headless 등) `None`이다.
    pub(crate) fn parse(stream: &str) -> Option<Self> {
        stream
            .strip_prefix(STRUCTURE_STREAM_PREFIX)
            .and_then(Self::parse_local)
    }

    /// View 기록의 restore manifest 키.
    pub(crate) fn view_key(self) -> String {
        format!("{VIEW_KEY_PREFIX}{}", self.local_name())
    }

    pub(crate) fn parse_view_key(key: &str) -> Option<Self> {
        key.strip_prefix(VIEW_KEY_PREFIX)
            .and_then(Self::parse_local)
    }

    /// `structure/views` 아래 View 파일 폴더 이름.
    pub(crate) fn view_folder(self) -> String {
        self.local_name()
    }

    /// 메인 창 레이아웃이면 그 슬롯 번호.
    pub(crate) fn slot(self) -> Option<u32> {
        match self {
            Self::Slot(slot) => Some(slot),
            Self::Display(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayId, LayoutStream};

    #[test]
    fn layout_stream_round_trips() {
        let slot = LayoutStream::Slot(7);
        assert_eq!(slot.stream_name(), "structure:slot-7");
        assert_eq!(slot.view_key(), "view:slot-7");
        assert_eq!(slot.view_folder(), "slot-7");
        assert_eq!(LayoutStream::parse(&slot.stream_name()), Some(slot));
        assert_eq!(LayoutStream::parse_view_key(&slot.view_key()), Some(slot));
        assert_eq!(LayoutStream::parse("structure:headless-3"), None);
        assert_eq!(LayoutStream::parse("structure:slot-x"), None);
        assert_eq!(LayoutStream::parse("view:slot-7"), None);
        assert_eq!(LayoutStream::parse_view_key("structure:slot-7"), None);

        let display = LayoutStream::Display(DisplayId(7));
        assert_eq!(display.stream_name(), "structure:display-7");
        assert_eq!(display.view_key(), "view:display-7");
        assert_eq!(display.view_folder(), "display-7");
        assert_eq!(LayoutStream::parse(&display.stream_name()), Some(display));
        assert_eq!(
            LayoutStream::parse_view_key(&display.view_key()),
            Some(display)
        );
        assert_ne!(display.stream_name(), slot.stream_name());
        assert_eq!(display.slot(), None);
    }
}
