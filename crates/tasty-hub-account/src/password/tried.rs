//! 끝난 변경을 뒤에 읽은 상태나 앞의 변경과 견준다.

use super::PendingChange;
use crate::local::KeyStateHash;
use crate::snapshot::Snapshot;

/// 끝난 변경이 출발한 상태와 하려던 일. 뒤에 읽은 상태와 견주고, 같은 키 세대에서 출발한 앞의 변경이 된 것으로 밝혀졌을 때도
/// 견준다. 비밀은 없다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tried {
    /// 출발한 키 세대와 요청에 넣은 기대 리비전.
    pub(super) from: Option<(u64, u64)>,
    pub(super) same: Vec<KeyStateHash>,
}

/// 변경을 시도한 뒤에 계정이 어떻게 달라졌는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// 보내기 전 그대로이거나 그보다 앞의 상태다.
    Nothing,
    /// 저장 칸만 바뀌었다. 이 시도는 되지 않았고 더는 될 수 없다.
    Slots,
    /// 키 상태가 바뀌었다.
    Keys,
}

impl Tried {
    /// 이 상태를 보고 하려던 변경.
    pub fn on(snapshot: &Snapshot) -> Self {
        let now = snapshot.keys_now();
        Self {
            from: Some((now.key_epoch, now.revision)),
            same: Vec::new(),
        }
    }

    /// 저장 칸이 모두 막힌 상태로는 정하지 않는다. 출발한 상태를 모르는 시도도 그렇다.
    pub fn moved_in(&self, now: &Snapshot) -> Option<Moved> {
        let (key_epoch, revision) = self.from.filter(|_| now.block().is_none())?;
        let now = now.keys_now();
        Some(if now.key_epoch > key_epoch {
            Moved::Keys
        } else if now.key_epoch == key_epoch && now.revision > revision {
            Moved::Slots
        } else {
            Moved::Nothing
        })
    }

    /// 같은 키 세대에서 출발했다. 하나가 됐으면 다른 것은 되지 않은 것이다.
    pub fn started_with(&self, other: &PendingChange) -> bool {
        let epoch = self.from.map(|(epoch, _)| epoch);
        epoch == Some(other.sent.note.key_epoch)
    }

    /// `earlier`가 됐으면 이것으로 하려던 일도 된 것이다. 둘 다 암호가 켜진 채 끝나고 암호가 같다.
    pub fn wanted_the_same_as(&self, earlier: &PendingChange) -> bool {
        self.same.contains(&earlier.sent.note.state)
    }
}
