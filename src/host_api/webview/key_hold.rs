//! Windows·macOS에서 host가 가져간 키를 처리 결과가 올 때까지 붙잡아 두는 상태.
//!
//! native 키 콜백은 가져갈지를 동기로 정하고 실제 단축키 실행은 나중에 host 큐에서 일어난다. 그래서 가져간
//! key-down의 원래 이벤트를 host 큐 이벤트와 같은 일련번호로 두었다가, Tasty 단축키가 동작하지 않았다는 결과가
//! 오면 그 이벤트를 키를 받은 WebView에 다시 넘긴다(`docs/design/policies/key-mapping.md`의 웹 화면 키 원칙).
//! 자동 반복은 첫 누름의 결과를 따른다. 결과가 오기 전에 온 반복과 key-up은 첫 누름과 함께 붙잡았다가 결과가
//! 오면 순서대로 넘기거나(반복은 동작하지 않았을 때만) 버린다. 누름과 그 결정은 창의 누름 장부(`press_book`)가
//! view마다 물리 키로 짝짓고, 사본은 그 누름 ID로 찾는다. OS별 이벤트 형태는 `E`다.

use std::collections::VecDeque;

use super::press_book::{Decision, PressId};

/// 결과를 기다리는 누름의 상한. host 큐는 매 이벤트 루프에서 비워지므로 정상 입력은 여기에 닿지 않는다.
pub(crate) const HELD_LIMIT: usize = 64;
/// 결과 전에 한 누름에 붙잡는 반복의 상한. 넘친 반복은 붙잡지 않고 소비한다(결과가 와도 넘기지 않는다).
pub(crate) const REPEAT_LIMIT: usize = 64;
/// 결과를 기다리며 붙잡을 수 있는 이벤트 수의 상한(누름마다 첫 누름·반복·key-up). macOS 반송 표지와 Windows 다시
/// 보낸 메시지 목록의 상한이다.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) const HELD_EVENT_LIMIT: usize = HELD_LIMIT * (REPEAT_LIMIT + 2);

struct Held<E> {
    id: u64,
    press: PressId,
    down: E,
    repeats: Vec<E>,
    release: Option<E>,
}

/// 결과가 온 누름에서 넘길 이벤트.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Settled<E> {
    /// 다시 넘길 key-down(첫 누름과 그 뒤 반복). Tasty 단축키가 동작했으면 비어 있다.
    pub replay: Vec<E>,
    /// 붙잡았던 key-up. 결과와 관계없이 key-down 뒤에 넘긴다. key-up은 세 OS 모두 판정하지 않고 페이지로 보낸다
    /// (Linux는 key-release를 엔진에 그대로 둔다). 동작한 키의 페이지는 key-down 없이 key-up만 받는다.
    pub release: Option<E>,
}

/// 자동 반복 key-down을 어떻게 다룰지.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RepeatRoute<E> {
    /// 첫 누름이 결과를 기다리고 있어 붙잡았다. backend는 이 반복을 소비한다.
    Held,
    /// 첫 누름이 넘어갔다. backend는 반복을 그대로 엔진·페이지에 보낸다.
    Pass(E),
    /// 첫 누름이 동작했거나 입력 게이트에 막혔다. backend는 반복을 소비한다.
    Drop,
    /// 이 view에 그 물리 키의 열린 누름이 없거나 그 사본이 없다. backend는 기존 판정(`consumes_repeat`)을 쓴다.
    Unknown(E),
}

/// WebView 하나의 붙잡은 키. GUI 스레드에서만 쓴다. WebView를 다시 만들면 새 상태가 생기므로 옛 결과는
/// 짝이 없어 아무것도 넘기지 않는다.
pub(crate) struct KeyHold<E> {
    held: VecDeque<Held<E>>,
    limit: usize,
}

impl<E> Default for KeyHold<E> {
    fn default() -> Self {
        Self::with_limit(HELD_LIMIT)
    }
}

impl<E> KeyHold<E> {
    pub(crate) fn with_limit(limit: usize) -> Self {
        Self {
            held: VecDeque::new(),
            limit,
        }
    }

    /// host가 일련번호 `id`로 가져간 누름 `press`의 첫 key-down을 붙잡는다. 넘치면 가장 오래된 누름의 사본을 버리고
    /// 그 번호를 돌려준다. backend 는 그 번호를 누름 장부에 알리고(`PressBook::copy_evicted`), 장부가 그 누름을 버려
    /// 남은 반복·key-up 과 host 처리를 막는다.
    pub(crate) fn forwarded(&mut self, id: u64, press: PressId, down: E) -> Option<u64> {
        self.held.push_back(Held {
            id,
            press,
            down,
            repeats: Vec::new(),
            release: None,
        });
        if self.held.len() > self.limit {
            return self.held.pop_front().map(|h| h.id);
        }
        None
    }

    /// host 가 처리하지 않을 일련번호 `id` 의 사본을 지운다. 붙잡은 key-up 도 넘기지 않는다.
    pub(crate) fn discard(&mut self, id: u64) {
        self.held.retain(|h| h.id != id);
    }

    /// 그 누름의 사본. 뗀 뒤에는 뒤 사건을 받지 않는다.
    fn open_copy(&mut self, press: PressId) -> Option<&mut Held<E>> {
        (self.held.iter_mut()).find(|h| h.press == press && h.release.is_none())
    }

    /// 자동 반복 key-down의 처리를 정한다. `open` 은 이 view 에서 그 물리 키의 열린 누름과 결정이다
    /// (`PressBook::native_open`). 결과를 기다리는 누름이면 그 사본에 붙잡는다.
    pub(crate) fn repeat(&mut self, open: Option<(PressId, Decision)>, event: E) -> RepeatRoute<E> {
        match open {
            None => RepeatRoute::Unknown(event),
            Some((press, Decision::Pending(_))) => match self.open_copy(press) {
                Some(held) => {
                    if held.repeats.len() < REPEAT_LIMIT {
                        held.repeats.push(event);
                    }
                    RepeatRoute::Held
                }
                None => RepeatRoute::Unknown(event),
            },
            Some((_, Decision::Page(_))) => RepeatRoute::Pass(event),
            Some(_) => RepeatRoute::Drop,
        }
    }

    /// key-up이 왔다. `closed` 는 이 key-up 이 닫은 누름과 결정이다(`PressBook::native_released`). 그 누름이 결과를
    /// 기다리면 사본에 붙잡고 None이다. 버린 누름의 key-up 도 None 이고 backend 는 소비한다. 아니면 이벤트를 돌려주고
    /// backend가 그대로 보낸다.
    pub(crate) fn release(&mut self, closed: Option<(PressId, Decision)>, event: E) -> Option<E> {
        let press = match closed {
            Some((press, Decision::Pending(_))) => press,
            Some((_, Decision::Dropped)) => return None,
            _ => return Some(event),
        };
        match self.open_copy(press) {
            Some(held) => {
                held.release = Some(event);
                None
            }
            None => Some(event),
        }
    }

    /// 일련번호 `id`의 결과가 왔다. `pass`는 Tasty 단축키가 동작하지 않아 키를 넘길지다. 짝이 없으면 None이다.
    /// host는 한 창의 키를 가져간 순서대로 처리하므로 그보다 앞선 누름은 결과가 오지 않을 누름이라 버린다.
    pub(crate) fn finish(&mut self, id: u64, pass: bool) -> Option<Settled<E>> {
        let held = loop {
            let front = self.held.front()?;
            if front.id > id {
                return None;
            }
            let held = self.held.pop_front()?;
            if held.id == id {
                break held;
            }
            tracing::warn!(
                "webview key {} never got a result before key {id}; dropping it",
                held.id
            );
        };
        let replay = if pass {
            std::iter::once(held.down).chain(held.repeats).collect()
        } else {
            Vec::new()
        };
        Some(Settled {
            replay,
            release: held.release,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_api::webview::press_book::PressBook;

    const V: u32 = 3;

    /// view 하나: 창의 누름 장부가 누름과 결정을 짝짓고, 이 상태가 결과를 기다리는 누름의 사본을 붙잡는다. backend
    /// (`windows/key_replay.rs`, `macos/key_replay.rs`)와 같은 순서로 부른다.
    struct View<E> {
        book: PressBook,
        hold: KeyHold<E>,
    }

    impl<E> Default for View<E> {
        fn default() -> Self {
            Self::with_limit(HELD_LIMIT)
        }
    }

    impl<E> View<E> {
        fn with_limit(limit: usize) -> Self {
            Self {
                book: PressBook::default(),
                hold: KeyHold::with_limit(limit),
            }
        }

        /// 사본이 밀려나지 않았으면 true 다. 밀려난 번호는 장부에 알린다.
        fn forwarded(&mut self, id: u64, key: u64, down: E) -> bool {
            let press = self.book.native_forwarded(id, V, key);
            let evicted = self.hold.forwarded(id, press, down);
            if let Some(evicted) = evicted {
                self.book.copy_evicted(evicted);
            }
            evicted.is_none()
        }

        fn decide(&mut self, key: u64, pass: bool) {
            self.book.native_decided(V, key, pass);
        }

        fn repeat(&mut self, key: u64, event: E) -> RepeatRoute<E> {
            let open = self.book.native_open(V, key);
            self.hold.repeat(open, event)
        }

        fn release(&mut self, key: u64, event: E) -> Option<E> {
            let closed = self.book.native_released(V, key);
            self.hold.release(closed, event)
        }

        fn finish(&mut self, id: u64, pass: bool) -> Option<Settled<E>> {
            self.book.forward_settled(id, pass);
            self.hold.finish(id, pass)
        }
    }

    fn settled(replay: &[&'static str], release: Option<&'static str>) -> Settled<&'static str> {
        Settled {
            replay: replay.to_vec(),
            release,
        }
    }

    /// 넘침으로 버린 누름의 결과는 아무것도 넘기지 않고, 남은 누름은 자기 번호의 결과와 짝짓는다.
    #[test]
    fn results_pair_with_forwarded_keys_by_sequence_even_after_overflow() {
        let mut q = View::<&str>::with_limit(2);
        assert!(q.forwarded(1, 10, "a"));
        assert!(q.forwarded(2, 11, "b"));
        assert!(!q.forwarded(3, 12, "c"));
        assert_eq!(q.finish(1, true), None);
        assert_eq!(q.finish(2, true), Some(settled(&["b"], None)));
        assert_eq!(q.finish(3, false), Some(settled(&[], None)));
        assert_eq!(q.finish(3, true), None);
    }

    /// 결과가 오지 않은 앞선 누름은 뒤 번호의 결과가 올 때 버리고, 이미 지난 번호(다른 WebView·재생성 전)의
    /// 결과는 짝이 없다.
    #[test]
    fn earlier_keys_without_a_result_are_dropped_and_stale_results_do_nothing() {
        let mut q = View::<&str>::default();
        q.forwarded(5, 1, "a");
        q.forwarded(6, 2, "b");
        assert_eq!(q.finish(4, true), None);
        assert_eq!(q.finish(6, true), Some(settled(&["b"], None)));
        assert_eq!(q.finish(5, true), None);
    }

    /// 결과 전에 온 반복과 key-up은 붙잡았다가, 넘기면 누름·반복을 순서대로 넘기고 key-up은 뒤에 둔다.
    /// 동작했으면 누름·반복은 버리고 key-up만 돌려준다.
    #[test]
    fn repeats_and_release_before_the_result_follow_the_first_press() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "down");
        assert_eq!(q.repeat(7, "r1"), RepeatRoute::Held);
        assert_eq!(q.repeat(7, "r2"), RepeatRoute::Held);
        assert_eq!(q.release(7, "up"), None);
        assert_eq!(
            q.finish(1, true),
            Some(settled(&["down", "r1", "r2"], Some("up")))
        );

        q.forwarded(2, 7, "down");
        assert_eq!(q.repeat(7, "r1"), RepeatRoute::Held);
        assert_eq!(q.release(7, "up"), None);
        assert_eq!(q.finish(2, false), Some(settled(&[], Some("up"))));
    }

    /// 결과가 온 뒤의 반복은 첫 누름의 결과를 따른다. key-up·새 누름 뒤에는 기록이 없다.
    #[test]
    fn repeats_after_the_result_follow_it_until_release_or_press() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "down");
        q.forwarded(2, 8, "down8");
        q.finish(1, true);
        q.finish(2, false);
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Pass("r"));
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Drop);

        assert_eq!(q.release(7, "up"), Some("up"));
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Unknown("r"));

        q.forwarded(4, 8, "down8");
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Held);
    }

    /// 결과 전에 뗀 누름은 결과가 와도 기록을 남기지 않는다. 다음 누름의 반복이 옛 결과를 따르지 않는다.
    #[test]
    fn a_press_released_before_its_result_leaves_no_decision() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "down");
        assert_eq!(q.release(7, "up"), None);
        q.finish(1, true);
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Unknown("r"));
    }

    /// 같은 물리 키를 결과 전에 다시 누르면 반복과 key-up은 마지막 누름에 붙는다.
    #[test]
    fn a_second_press_of_the_same_key_gets_its_own_repeats() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "d1");
        assert_eq!(q.release(7, "u1"), None);
        q.forwarded(2, 7, "d2");
        assert_eq!(q.repeat(7, "r2"), RepeatRoute::Held);
        assert_eq!(q.finish(1, true), Some(settled(&["d1"], Some("u1"))));
        assert_eq!(q.finish(2, true), Some(settled(&["d2", "r2"], None)));
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Pass("r"));
    }

    /// 포커스는 이 상태에 들어오지 않는다. 판단 전에 포커스가 다른 곳으로 옮겨져도 기록과 붙잡은 키가 남고,
    /// 늦게 온 결과는 원래 웹 화면(이 상태를 가진 WebView)에 키를 다시 넘긴다.
    #[test]
    fn a_late_result_after_a_focus_move_still_replays_into_the_original_view() {
        // Given 결과를 기다리는 누름과 그 반복, When 포커스가 다른 곳으로 옮겨진 뒤 처리 안 됨 결과가 온다,
        // Then 누름과 반복을 그대로 넘기고 기록을 남겨 뒤 반복도 넘긴다.
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "down");
        assert_eq!(q.repeat(7, "r1"), RepeatRoute::Held);
        assert_eq!(q.finish(1, true), Some(settled(&["down", "r1"], None)));
        assert_eq!(q.repeat(7, "r2"), RepeatRoute::Pass("r2"));
        // Given 결과 전에 key-up까지 붙잡은 누름, When 포커스가 옮겨진 뒤 결과가 온다, Then key-down 뒤에
        // key-up을 넘기고, 뗀 누름이라 기록은 남기지 않는다.
        q.forwarded(2, 8, "down");
        assert_eq!(q.release(8, "up"), None);
        assert_eq!(q.finish(2, true), Some(settled(&["down"], Some("up"))));
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Unknown("r"));
    }

    /// Given 결과를 기다리는 누름의 key-up을 이 view가 보지 못했다(포커스 이동), When 같은 키를 새로 눌러 그
    /// 자리에서 소비했다, Then 새 누름의 반복은 새 판정을 따르고, 늦게 온 옛 결과는 옛 누름만 다시 넘기며 새
    /// 판정을 덮지 않는다.
    #[test]
    fn a_new_press_decided_on_the_spot_is_kept_apart_from_an_old_held_press() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "d1");
        q.decide(7, false);
        assert_eq!(q.repeat(7, "r2"), RepeatRoute::Drop);
        assert_eq!(q.finish(1, true), Some(settled(&["d1"], None)));
        assert_eq!(q.repeat(7, "r3"), RepeatRoute::Drop);
    }

    /// Given 결과를 기다리는 누름의 key-up을 보지 못했다, When 같은 키를 새로 눌러 host로 가져가고 그 key-up이
    /// 결과 전에 온다, Then key-up은 새 누름에 붙고, 옛 결과는 기록을 남기지 않아 새 누름의 key-up 뒤 기록이 없다.
    #[test]
    fn an_old_result_leaves_no_decision_after_a_new_press_is_released() {
        let mut q = View::<&str>::default();
        q.forwarded(1, 7, "d1");
        q.forwarded(2, 7, "d2");
        assert_eq!(q.release(7, "u2"), None);
        assert_eq!(q.finish(1, false), Some(settled(&[], None)));
        assert_eq!(q.finish(2, true), Some(settled(&["d2"], Some("u2"))));
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Unknown("r"));
    }

    /// 그 자리에서 정한 첫 누름도 반복이 그 결과를 따른다. 수식키를 뗀 뒤의 반복이 다시 판정되지 않는다.
    #[test]
    fn repeats_follow_a_first_press_decided_on_the_spot() {
        // Given 편집 명령으로 실행해 소비한 첫 누름, When 반복이 온다, Then 반복도 소비한다.
        let mut q = View::<&str>::default();
        q.decide(7, false);
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Drop);
        // Given 엔진·페이지로 넘긴 첫 누름, When 반복이 온다, Then 반복도 넘긴다.
        q.decide(8, true);
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Pass("r"));
        // Given 같은 키를 다시 누르고 이번에는 소비했다, Then 앞 결과가 아니라 새 결과를 따른다.
        q.decide(8, false);
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Drop);
        // Given 앞서 넘긴 키를 다시 누르고 host로 가져갔다, Then 결과 전 반복은 붙잡는다.
        q.forwarded(1, 7, "down");
        assert_eq!(q.repeat(7, "r"), RepeatRoute::Held);
        // Given key-up, Then 기록이 지워진다.
        assert_eq!(q.release(8, "up"), Some("up"));
        assert_eq!(q.repeat(8, "r"), RepeatRoute::Unknown("r"));
    }

    /// 결과 전 반복은 상한까지만 붙잡고, 넘친 반복은 소비만 한다.
    #[test]
    fn repeats_before_the_result_are_held_up_to_the_limit() {
        let mut q = View::<u32>::default();
        q.forwarded(1, 7, 0);
        for i in 1..=REPEAT_LIMIT as u32 + 3 {
            assert_eq!(q.repeat(7, i), RepeatRoute::Held);
        }
        let settled = q.finish(1, true).expect("paired result");
        assert_eq!(settled.replay.len(), 1 + REPEAT_LIMIT);
        assert_eq!(settled.replay.last(), Some(&(REPEAT_LIMIT as u32)));
    }

    /// 결정이 난 채 열린 누름이 많아도(develop 은 물리 키 16개까지만 기억해 가장 오래된 결정을 잊었다) 각 누름의 반복은
    /// 그 누름을 뗄 때까지 결정을 따른다. 동시에 17개 넘게 쥔 경우에만 develop 과 다르다.
    #[test]
    fn windows_decided_limit_is_not_kept() {
        let mut q = View::<&str>::default();
        q.decide(100, false);
        for key in 0..17 {
            q.decide(key, true);
        }
        assert_eq!(q.repeat(100, "r"), RepeatRoute::Drop);
        assert_eq!(q.repeat(0, "r"), RepeatRoute::Pass("r"));
    }

    /// Given 사본 상한 1, 첫 키(7)를 쥔 채 다른 키(8)를 host 가 가져가 첫 사본이 밀려난다, Then 밀려난 번호를 돌려주고
    /// 장부가 그 누름을 버린다: 첫 키의 반복은 소비하고, key-up 도 페이지로 넘기지 않으며, 늦은 결과는 아무것도 넘기지
    /// 않고, host 는 그 번호를 처리하지 않는다(`forward_blocked`). 대조: 밀려나지 않은 키 8은 key-up 을 붙잡았다가
    /// 결과와 함께 넘긴다.
    #[test]
    fn evicted_first_down_copy_reports_its_press() {
        let mut q = View::<&str>::with_limit(1);
        let first = q.book.native_forwarded(1, V, 7);
        assert_eq!(q.hold.forwarded(1, first, "d7"), None);
        let second = q.book.native_forwarded(2, V, 8);
        assert_eq!(q.hold.forwarded(2, second, "d8"), Some(1));
        q.book.copy_evicted(1);
        assert_eq!(q.book.decision(first), Some(Decision::Dropped));
        assert!(q.book.forward_blocked(1));
        assert!(!q.book.forward_blocked(2));
        assert_eq!(q.repeat(7, "r7"), RepeatRoute::Drop);
        assert_eq!(q.release(7, "u7"), None, "버린 누름의 key-up 은 소비");
        assert_eq!(q.finish(1, true), None);
        assert_eq!(q.release(8, "u8"), None);
        assert_eq!(q.finish(2, true), Some(settled(&["d8"], Some("u8"))));
    }

    /// 버림은 사본과 붙잡은 key-up 을 지우고 아무것도 넘기지 않는다. 대조: 처리됨 결과(`finish(false)`)는 붙잡은 key-up 을
    /// 넘긴다.
    #[test]
    fn discard_drops_the_held_release() {
        for discard in [true, false] {
            let mut q = View::<&str>::default();
            q.forwarded(1, 7, "down");
            assert_eq!(q.release(7, "up"), None);
            if discard {
                q.hold.discard(1);
                assert_eq!(q.finish(1, false), None, "버린 뒤 남은 것이 없다");
            } else {
                assert_eq!(q.finish(1, false), Some(settled(&[], Some("up"))));
            }
        }
    }

    /// 붙잡은 누름이 없는 key-up은 그대로 돌려준다.
    #[test]
    fn a_release_without_a_held_press_passes() {
        let mut q = View::<&str>::default();
        assert_eq!(q.release(3, "up"), Some("up"));
    }
}
