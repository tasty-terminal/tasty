//! 일반 메인 윈도우 사이의 순환과 수동 번호. 대상 판정만 하고 창·포커스는 건드리지 않는다.
//! 창 목록은 App이 채운다(`src/app/main_window_switch.rs`). 규칙: docs/architecture/multi-window.md "윈도우 전환".

use crate::app::engine_registry::WindowAttachment;

/// 사용자가 윈도우에 지정하는 번호 1~9. 생성 순서·레이아웃 슬롯·윈도우 ID와 관계없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct WindowNumber(u8);

impl WindowNumber {
    pub(crate) const MAX: u8 = tasty_settings::keybindings::WINDOW_SWITCH_SLOT_COUNT as u8;

    pub(crate) fn new(number: u8) -> Option<Self> {
        (1..=Self::MAX).contains(&number).then_some(Self(number))
    }

    /// 전환 키의 슬롯 index(0부터)가 가리키는 번호.
    pub(crate) fn from_slot(slot: usize) -> Option<Self> {
        Self::new(u8::try_from(slot).ok()?.checked_add(1)?)
    }

    pub(crate) fn all() -> impl Iterator<Item = Self> {
        (1..=Self::MAX).map(Self)
    }

    pub(crate) fn get(self) -> u8 {
        self.0
    }
}

/// 이 창의 번호와 App이 마지막으로 알려 준 창 목록.
#[derive(Debug, Clone, Default)]
pub(crate) struct WindowSwitch {
    /// 사용자가 지정한 번호. 새 창은 미지정이다. 레이아웃에 저장하지 않고 parked 복원에서만 남는다.
    pub(crate) number: Option<WindowNumber>,
    /// 전환에 참가하지 않는 창(디스플레이·플러그인)은 `None`이다.
    pub(crate) roster: Option<Roster>,
}

/// 키를 받은 창이 정하는 결과. 키를 소비할지는 창이 바로 정해야 한다(WebView는 그 답으로 페이지에 되돌린다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch<W = WindowAttachment> {
    /// 갈 곳이 없다. 키를 소비하지 않는다.
    Pass,
    /// 이미 그 창이다. 키만 소비한다.
    Consume,
    Focus(W),
}

/// 열려 있는 일반 메인 윈도우를 생성 순서로 담은 목록과 이 창의 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Roster<W = WindowAttachment> {
    windows: Vec<(W, Option<WindowNumber>)>,
    own: usize,
    /// 창 없이 보관된 메인 윈도우의 번호. 갈 수는 없지만 다른 창에 지정할 수도 없다.
    reserved: Vec<WindowNumber>,
}

impl<W: Copy + PartialEq> Roster<W> {
    /// `windows`는 생성 순서다. `own`이 목록에 없으면 참가하지 않는 창이라 `None`이다.
    pub(crate) fn new(
        windows: Vec<(W, Option<WindowNumber>)>,
        own: W,
        reserved: Vec<WindowNumber>,
    ) -> Option<Self> {
        let own = windows.iter().position(|(window, _)| *window == own)?;
        Some(Self {
            windows,
            own,
            reserved,
        })
    }

    /// 이 창.
    pub(crate) fn own(&self) -> W {
        self.windows[self.own].0
    }

    pub(crate) fn goto(&self, number: WindowNumber) -> Switch<W> {
        match self.windows.iter().position(|(_, n)| *n == Some(number)) {
            None => Switch::Pass,
            Some(at) if at == self.own => Switch::Consume,
            Some(at) => Switch::Focus(self.windows[at].0),
        }
    }

    pub(crate) fn step(&self, forward: bool) -> Switch<W> {
        let count = self.windows.len();
        if count < 2 {
            return Switch::Pass;
        }
        let delta = if forward { 1 } else { count - 1 };
        Switch::Focus(self.windows[(self.own + delta) % count].0)
    }

    /// 다른 메인 윈도우(보관된 것 포함)가 쓰는 번호인가.
    pub(crate) fn taken_by_other(&self, number: WindowNumber) -> bool {
        self.reserved.contains(&number)
            || self
                .windows
                .iter()
                .enumerate()
                .any(|(at, (_, n))| at != self.own && *n == Some(number))
    }
}

/// 다른 윈도우들이 쓰는 번호 `others`가 있을 때 `wanted`를 지정해도 되는가. 해제는 늘 된다.
pub(crate) fn assignable(
    wanted: Option<WindowNumber>,
    others: impl IntoIterator<Item = Option<WindowNumber>>,
) -> bool {
    wanted.is_none() || !others.into_iter().any(|number| number == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(number: u8) -> Option<WindowNumber> {
        Some(WindowNumber::new(number).expect("1..=9"))
    }

    fn roster(windows: &[(char, Option<WindowNumber>)], own: char) -> Roster<char> {
        Roster::new(windows.to_vec(), own, Vec::new()).expect("a member")
    }

    #[test]
    fn numbers_are_one_to_nine() {
        assert_eq!(WindowNumber::new(0), None);
        assert_eq!(WindowNumber::new(10), None);
        assert_eq!(WindowNumber::from_slot(0), n(1));
        assert_eq!(WindowNumber::from_slot(8), n(9));
        assert_eq!(WindowNumber::from_slot(9), None);
        assert_eq!(WindowNumber::from_slot(usize::MAX), None);
        assert_eq!(WindowNumber::all().count(), 9);
        assert_eq!(WindowSwitch::default().number, None);
    }

    /// A=7, B=미지정, C=2: 순환은 번호와 무관하게 생성 순서를 따르고 끝에서 이어진다.
    #[test]
    fn a_full_round_follows_the_creation_order_both_ways() {
        let windows = [('A', n(7)), ('B', None), ('C', n(2))];
        for (forward, order) in [(true, ['B', 'C', 'A']), (false, ['C', 'B', 'A'])] {
            let mut at = 'A';
            for want in order {
                assert_eq!(roster(&windows, at).step(forward), Switch::Focus(want));
                at = want;
            }
        }
        assert_eq!(
            roster(&windows, 'B').goto(n(7).unwrap()),
            Switch::Focus('A')
        );
        assert_eq!(
            roster(&windows, 'A').goto(n(2).unwrap()),
            Switch::Focus('C')
        );
    }

    #[test]
    fn one_window_passes_and_two_windows_alternate() {
        let one = roster(&[('A', n(1))], 'A');
        assert_eq!(
            (one.step(true), one.step(false)),
            (Switch::Pass, Switch::Pass)
        );
        let two = roster(&[('A', None), ('B', None)], 'B');
        assert_eq!(two.step(true), Switch::Focus('A'));
        assert_eq!(two.step(false), Switch::Focus('A'));
    }

    #[test]
    fn a_free_number_passes_and_the_own_number_is_consumed() {
        let r = roster(&[('A', n(7)), ('B', None)], 'A');
        assert_eq!(r.goto(n(7).unwrap()), Switch::Consume);
        assert_eq!(r.goto(n(3).unwrap()), Switch::Pass);
    }

    #[test]
    fn a_window_outside_the_list_has_no_roster() {
        assert_eq!(Roster::new(vec![('A', None)], 'D', Vec::new()), None);
    }

    #[test]
    fn a_hidden_window_keeps_its_number_taken_but_unreachable() {
        let seven = n(7).unwrap();
        let r = Roster::new(vec![('A', None), ('B', n(2))], 'A', vec![seven]).unwrap();
        assert!(r.taken_by_other(seven));
        assert_eq!(r.goto(seven), Switch::Pass);
        assert!(r.taken_by_other(n(2).unwrap()));
        assert!(!r.taken_by_other(n(3).unwrap()));
        // 자기 번호는 다른 창이 쓰는 번호가 아니다.
        assert!(!roster(&[('A', n(7))], 'A').taken_by_other(seven));
    }

    #[test]
    fn a_number_is_refused_only_while_another_window_uses_it() {
        assert!(!assignable(n(7), [n(7), None]));
        assert!(assignable(n(7), [None, n(2)]));
        assert!(assignable(None, [None, n(2)]));
    }
}
