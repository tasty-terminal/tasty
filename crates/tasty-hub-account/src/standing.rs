//! Hub의 답을 이 기기의 기록과 비교한다. 여기 있는 것은 모두 값만 보는 함수다.
//!
//! 기록은 어떤 경우에도 낮추지 않는다. 낮추면 Hub가 옛 상태를 줄 때 알아챌 수 없다.

use serde_json::Value;
use tasty_account_envelope::{
    DeviceAlert, DeviceRecord, Error, Generation, KEY_STATE_VERSION, KeyEpoch, KeyState, Mode,
    SeenAccount,
};
use tasty_account_hub::{SettingsOverview, SlotId};

/// 계정의 저장 칸을 모두 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// 이 기기가 본 적이 있는 키 상태가 없다.
    KeyStateMissing,
    /// 키 상태가 더 새 형식이다. 새 Tasty로는 열 수 있으므로 비우자고 하지 않는다.
    KeyStateNewer,
    /// 키 상태를 해석할 수 없다.
    KeyStateBad,
    /// 이 기기가 본 것보다 옛 상태다.
    Stale,
    /// 암호화된 계정이 같은 키 세대에서 평문이 됐다. 받아들일 길이 없다.
    Refused,
}

/// Hub가 준 키 상태에서 비교할 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeenKeys {
    None,
    Known(Mode, KeyEpoch),
    Newer,
    Bad,
}

impl SeenKeys {
    pub(crate) fn read(value: Option<&Value>) -> (Self, Option<KeyState>) {
        let Some(value) = value else {
            return (Self::None, None);
        };
        match KeyState::from_json(&value.to_string()) {
            Ok(state) => (Self::Known(state.mode(), state.key_epoch()), Some(state)),
            Err(Error::UnsupportedKeyStateVersion(v)) if v > KEY_STATE_VERSION => {
                (Self::Newer, None)
            }
            Err(_) => (Self::Bad, None),
        }
    }
}

/// Hub가 준 계정의 상태에서 비교할 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub keys: SeenKeys,
    pub generations: [Generation; 3],
}

impl Seen {
    pub(crate) fn of(overview: &SettingsOverview) -> Self {
        Self {
            keys: SeenKeys::read(overview.key_state.as_ref()).0,
            generations: overview.slots.each_ref().map(|s| generation(s.generation)),
        }
    }
}

/// 비교한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Standing {
    pub block: Option<Block>,
    /// 기억보다 옛 세대인 칸. 그 칸만 막는다.
    pub older: [bool; 3],
}

impl Standing {
    pub(crate) fn blocks(&self, slot: SlotId) -> bool {
        self.block.is_some() || self.older[at(slot)]
    }

    /// 세 칸을 모두 바꾸는 작업을 막는지.
    pub(crate) fn blocks_any(&self) -> bool {
        self.block.is_some() || self.older.contains(&true)
    }
}

/// 위에서부터 처음 맞는 것 하나다.
pub(crate) fn judge(record: Option<&DeviceRecord>, seen: &Seen) -> Standing {
    let blocked = |block| Standing {
        block: Some(block),
        older: [false; 3],
    };
    let open = Standing {
        block: None,
        older: [false; 3],
    };
    let (mode, epoch) = match seen.keys {
        SeenKeys::None if record.is_some() => return blocked(Block::KeyStateMissing),
        SeenKeys::None => return open,
        SeenKeys::Newer => return blocked(Block::KeyStateNewer),
        SeenKeys::Bad => return blocked(Block::KeyStateBad),
        SeenKeys::Known(mode, epoch) => (mode, epoch),
    };
    let Some(record) = record else {
        return open;
    };
    let account = SeenAccount {
        key_state: Some((mode, epoch)),
        generations: seen.generations.map(Some),
    };
    match DeviceRecord::check(Some(record), &account) {
        Ok(_) => open,
        // 라이브러리는 첫 경고 하나만 준다. 키 상태가 바뀌면 세 칸의 세대가 모두 오르므로, 키 세대가 올랐는데 작은 칸이
        // 있으면 그 칸만의 일이 아니다.
        Err(DeviceAlert::SlotRollback { .. }) if epoch == record.key_epoch => Standing {
            block: None,
            older: std::array::from_fn(|at| {
                record.generations[at].is_some_and(|known| seen.generations[at] < known)
            }),
        },
        Err(DeviceAlert::SlotRollback { .. } | DeviceAlert::KeyEpochRollback { .. }) => {
            blocked(Block::Stale)
        }
        Err(DeviceAlert::KeyStateMissing) => blocked(Block::KeyStateMissing),
        // 모르는 경고도 기록을 지우고 넘어갈 수 없게 한다.
        Err(_) => blocked(Block::Refused),
    }
}

/// 칸 하나만 받은 답이 기억보다 옛 것인지. 키 세대와 그 칸의 세대만 본다.
pub(crate) fn slot_is_older(
    record: Option<&DeviceRecord>,
    slot: SlotId,
    key_epoch: u64,
    slot_generation: u64,
) -> bool {
    record.is_some_and(|record| {
        key_epoch < record.key_epoch.get()
            || record.generations[at(slot)].is_some_and(|known| slot_generation < known.get())
    })
}

/// 받아들인 상태로 올린 기록. 키 상태를 본 적이 없으면 `None`이다.
pub(crate) fn raise(
    record: Option<&DeviceRecord>,
    keys: Option<(Mode, KeyEpoch)>,
    generations: [Option<Generation>; 3],
) -> Option<DeviceRecord> {
    let mut raised = match (record, keys) {
        (Some(record), _) => *record,
        (None, Some((mode, key_epoch))) => DeviceRecord {
            mode,
            key_epoch,
            generations: [None; 3],
        },
        (None, None) => return None,
    };
    if let Some((mode, epoch)) = keys {
        // 같은 세대에서 암호화를 평문으로 바꾸면 거절할 상태를 받아들이게 된다.
        if epoch > raised.key_epoch || (epoch == raised.key_epoch && mode == Mode::Encrypted) {
            (raised.mode, raised.key_epoch) = (mode, epoch);
        }
    }
    for (known, new) in raised.generations.iter_mut().zip(generations) {
        *known = (*known).max(new);
    }
    Some(raised)
}

pub(crate) fn at(slot: SlotId) -> usize {
    usize::from(slot.get() - 1)
}

/// 한 칸에만 `value`가 든 배열.
pub(crate) fn only<T: Copy>(slot: SlotId, value: T) -> [Option<T>; 3] {
    std::array::from_fn(|index| (index == at(slot)).then_some(value))
}

pub(crate) fn generation(value: u64) -> Generation {
    Generation::new(value).expect("the Hub client has checked the range")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn epoch(value: u64) -> KeyEpoch {
        KeyEpoch::new(value).expect("an epoch")
    }

    fn record(mode: Mode, key_epoch: u64, generations: [u64; 3]) -> DeviceRecord {
        DeviceRecord {
            mode,
            key_epoch: epoch(key_epoch),
            generations: generations.map(|value| Some(generation(value))),
        }
    }

    fn seen(keys: SeenKeys, generations: [u64; 3]) -> Seen {
        Seen {
            keys,
            generations: generations.map(generation),
        }
    }

    /// 되돌림 표의 아홉 행. 뒤의 행에도 맞는 답은 앞의 행이 잡는다.
    #[test]
    fn an_answer_is_sorted_by_the_first_row_that_fits() {
        use Mode::{Encrypted, Plain};
        let known = |mode, value| SeenKeys::Known(mode, epoch(value));
        let remembered = record(Encrypted, 5, [5, 6, 7]);
        let blocked = |block| (Some(block), [false; 3]);
        let open = (None, [false; 3]);
        for (row, record, seen, expected) in [
            (
                1,
                Some(remembered),
                seen(SeenKeys::None, [0; 3]),
                blocked(Block::KeyStateMissing),
            ),
            (
                2,
                Some(remembered),
                seen(SeenKeys::Newer, [1; 3]),
                blocked(Block::KeyStateNewer),
            ),
            (
                2,
                None,
                seen(SeenKeys::Newer, [1; 3]),
                blocked(Block::KeyStateNewer),
            ),
            (
                3,
                Some(remembered),
                seen(SeenKeys::Bad, [1; 3]),
                blocked(Block::KeyStateBad),
            ),
            (
                3,
                None,
                seen(SeenKeys::Bad, [1; 3]),
                blocked(Block::KeyStateBad),
            ),
            (4, None, seen(SeenKeys::None, [0; 3]), open),
            (4, None, seen(known(Plain, 1), [1; 3]), open),
            (
                5,
                Some(remembered),
                seen(known(Encrypted, 4), [9; 3]),
                blocked(Block::Stale),
            ),
            (
                5,
                Some(remembered),
                seen(known(Plain, 4), [1; 3]),
                blocked(Block::Stale),
            ),
            (
                6,
                Some(remembered),
                seen(known(Plain, 5), [9; 3]),
                blocked(Block::Refused),
            ),
            (
                6,
                Some(remembered),
                seen(known(Plain, 5), [1; 3]),
                blocked(Block::Refused),
            ),
            (
                7,
                Some(remembered),
                seen(known(Encrypted, 6), [9, 5, 9]),
                blocked(Block::Stale),
            ),
            (
                7,
                Some(remembered),
                seen(known(Plain, 6), [9, 5, 9]),
                blocked(Block::Stale),
            ),
            (
                8,
                Some(remembered),
                seen(known(Encrypted, 5), [9, 5, 7]),
                (None, [false, true, false]),
            ),
            (
                8,
                Some(remembered),
                seen(known(Encrypted, 5), [4, 6, 6]),
                (None, [true, false, true]),
            ),
            (
                9,
                Some(remembered),
                seen(known(Encrypted, 5), [5, 6, 7]),
                open,
            ),
            (
                9,
                Some(remembered),
                seen(known(Encrypted, 6), [6, 7, 8]),
                open,
            ),
            (9, Some(remembered), seen(known(Plain, 6), [6, 7, 8]), open),
        ] {
            let standing = judge(record.as_ref(), &seen);
            assert_eq!((standing.block, standing.older), expected, "row {row}");
            let blocks = SlotId::ALL.map(|slot| standing.blocks(slot));
            let all = expected.0.is_some();
            assert_eq!(blocks, expected.1.map(|older| older || all), "row {row}");
            assert_eq!(standing.blocks_any(), blocks.contains(&true), "row {row}");
        }
    }

    #[test]
    fn a_single_slot_is_older_by_its_key_epoch_or_its_generation() {
        let remembered = record(Mode::Encrypted, 5, [5, 6, 7]);
        let [_, two, _] = SlotId::ALL;
        for (key_epoch, slot_generation, expected) in [
            (5, 6, false),
            (5, 5, true),
            (4, 9, true),
            (6, 5, true),
            (6, 7, false),
        ] {
            let older = slot_is_older(Some(&remembered), two, key_epoch, slot_generation);
            assert_eq!(older, expected, "{key_epoch} {slot_generation}");
        }
        assert!(!slot_is_older(None, two, 1, 1));
    }

    #[test]
    fn a_record_is_never_lowered() {
        use Mode::{Encrypted, Plain};
        let remembered = record(Encrypted, 5, [5, 6, 7]);
        let raised = |keys: Option<(Mode, u64)>, generations: [u64; 3]| {
            let keys = keys.map(|(mode, value)| (mode, epoch(value)));
            raise(
                Some(&remembered),
                keys,
                generations.map(|value| Some(generation(value))),
            )
        };
        for (keys, generations, expected) in [
            (
                Some((Encrypted, 5)),
                [9, 5, 8],
                record(Encrypted, 5, [9, 6, 8]),
            ),
            (Some((Plain, 6)), [6, 7, 8], record(Plain, 6, [6, 7, 8])),
            (Some((Plain, 5)), [6, 7, 8], record(Encrypted, 5, [6, 7, 8])),
            (Some((Plain, 4)), [1, 1, 1], remembered),
            (None, [9, 1, 1], record(Encrypted, 5, [9, 6, 7])),
        ] {
            assert_eq!(raised(keys, generations), Some(expected), "{keys:?}");
        }
        // 같은 세대에서 암호화된 것을 보면 그것을 기억한다.
        let plain = record(Plain, 5, [5, 6, 7]);
        let keys = Some((Encrypted, epoch(5)));
        let raised = raise(Some(&plain), keys, [None; 3]);
        assert_eq!(raised, Some(record(Encrypted, 5, [5, 6, 7])));
        assert_eq!(raise(None, None, [Some(generation(1)); 3]), None);
        let first = raise(None, Some((Plain, epoch(1))), [None; 3]);
        assert_eq!(first.map(|record| record.generations), Some([None; 3]));
    }

    #[test]
    fn a_key_state_of_an_unknown_version_is_newer_only_above_ours() {
        let read = |text: &str| {
            let value: Value = serde_json::from_str(text).expect("json");
            SeenKeys::read(Some(&value)).0
        };
        assert_eq!(read(r#"{"v":2,"key_epoch":3}"#), SeenKeys::Newer);
        for text in [
            r#"{"v":0,"mode":"plain","key_epoch":3}"#,
            r#"{"v":1,"mode":"other","key_epoch":3}"#,
            r#"{"v":1,"mode":"encrypted","key_epoch":3}"#,
            r#"{"key_epoch":3}"#,
        ] {
            assert_eq!(read(text), SeenKeys::Bad, "{text}");
        }
        let plain = SeenKeys::Known(Mode::Plain, epoch(3));
        assert_eq!(read(r#"{"v":1,"mode":"plain","key_epoch":3}"#), plain);
        assert_eq!(SeenKeys::read(None).0, SeenKeys::None);
    }
}
