//! 보낸 암호 변경이 되었는지를, 받아들인 키 상태와 견주어 정한다. 여기 있는 것은 모두 값만 보는 함수다.
//!
//! 키 상태에는 새로 만든 무작위 값이 들어 있으므로 보낸 것과 같으면 그 변경이 적용된 것이다. 다르면 키 세대와 계정 리비전이
//! 더 적용될 수 있는지를 말한다. Hub는 기대한 리비전과 다음 키 세대가 모두 맞을 때만 받는다.

use crate::local::KeyStateHash;

/// 새 복구 키를 만드는 변경을 보내기 전에 기록 파일에 적는 것. 키는 적지 않는다. 지문은 비밀이 아니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyNote {
    /// 보낸 키 상태의 지문.
    pub(crate) state: KeyStateHash,
    /// 바꾸려던 키 세대. 키 상태가 없던 계정이면 0이다.
    pub(crate) key_epoch: u64,
    /// 요청에 넣은 계정 리비전.
    pub(crate) revision: u64,
}

/// 받아들인 키 상태에서 견줄 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeysNow {
    /// 키 상태가 없으면 없다.
    pub(crate) state: Option<KeyStateHash>,
    pub(crate) key_epoch: u64,
    pub(crate) revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    /// 보낸 것과 같다.
    Made,
    /// 키 세대가 더 새것이다. 적용된 뒤에 또 바뀌었는지는 모르고, 더는 적용될 수 없다.
    Replaced,
    /// 키 세대는 그대로인데 리비전이 요청이 기대한 것보다 크다. 적용되지 않았고 더는 적용될 수 없다.
    NotMade,
    /// 늦게 적용될 수 있다. 읽은 것이 보낼 때보다 옛것일 때도 그렇다.
    Open,
}

impl KeyNote {
    pub(crate) fn fate(&self, now: &KeysNow) -> Fate {
        if now.state == Some(self.state) {
            Fate::Made
        } else if now.key_epoch > self.key_epoch {
            Fate::Replaced
        } else if now.key_epoch == self.key_epoch && now.revision > self.revision {
            Fate::NotMade
        } else {
            Fate::Open
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_settled_only_when_it_can_not_arrive_any_more() {
        let hash = |byte| KeyStateHash([byte; 32]);
        let note = KeyNote {
            state: hash(1),
            key_epoch: 5,
            revision: 20,
        };
        for (state, key_epoch, revision, expected) in [
            // 같은 키 상태면 번호를 보지 않는다. 그 뒤에 칸이 바뀌었을 수 있다.
            (Some(hash(1)), 6, 21, Fate::Made),
            (Some(hash(1)), 6, 40, Fate::Made),
            (Some(hash(2)), 6, 21, Fate::Replaced),
            (Some(hash(2)), 9, 19, Fate::Replaced),
            (Some(hash(2)), 5, 21, Fate::NotMade),
            (Some(hash(2)), 5, 20, Fate::Open),
            (Some(hash(2)), 5, 19, Fate::Open),
            (Some(hash(2)), 4, 30, Fate::Open),
            (None, 0, 30, Fate::Open),
        ] {
            let now = KeysNow {
                state,
                key_epoch,
                revision,
            };
            assert_eq!(note.fate(&now), expected, "{now:?}");
        }
        // 한 번도 저장하지 않은 계정에서 켠다.
        let first = KeyNote {
            key_epoch: 0,
            revision: 0,
            ..note
        };
        let now = |revision| KeysNow {
            state: None,
            key_epoch: 0,
            revision,
        };
        assert_eq!(first.fate(&now(0)), Fate::Open);
        assert_eq!(first.fate(&now(1)), Fate::NotMade);
    }
}
