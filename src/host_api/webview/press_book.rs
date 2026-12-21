//! 창 하나의 누름 장부. 물리 키 한 번의 누름부터 그 뗌까지(누름)마다 ID 를 주고, Linux X11 엇나간 키의 행선 결정,
//! X 서버 키 상태 표본, 창으로 다시 보낸 키(운반), host 가 가져간 키의 일련번호를 그 ID 로 기록한다. 같은 물리 키의
//! 앞·뒤 누름, 다른 입구에 온 뗌, 운반, host 결과가 서로의 기록을 덮지 않는다. 창의 모든 WebView 가 함께 쓴다.
//! 계약: `docs/design/systems/webview.md`.

#[cfg(any(target_os = "linux", test))]
use std::cell::Cell;
#[cfg(any(target_os = "linux", test))]
use std::collections::VecDeque;
use std::collections::{BTreeMap, HashMap};

#[cfg(any(target_os = "linux", test))]
use super::{KeyMap, StrayDecision, StrayRoute};

/// 누름 ID. 장부 하나 안에서 단조 증가한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PressId(u64);

/// 누름의 결정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// 창으로 다시 보냈다.
    #[cfg(any(target_os = "linux", test))]
    Window,
    /// 그 surface 의 페이지가 받았다.
    Page(u32),
    /// Windows·macOS: 그 surface 가 host 로 가져가 결과를 기다린다.
    #[cfg(any(windows, target_os = "macos", test))]
    Pending(u32),
    /// Windows·macOS: 그 surface 에서 Tasty 가 처리했다(그 자리의 소비, host 단축키 동작). 그 페이지는 반복을 받지
    /// 않는다.
    #[cfg(any(windows, target_os = "macos", test))]
    Acted(u32),
    /// 버렸다: Linux 는 창으로 보내야 했지만 보내지 못했다. 세 OS 모두 결과를 기다리던 첫 down 사본이 상한에 밀려
    /// 났다. 그 누름의 남은 사건은 어느 입구에 와도 버리고, host 는 그 키를 처리하지 않는다.
    Dropped,
}

/// 누름이 열린 동안 차지하는 색인 칸.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    /// Linux: 창 하나의 X keycode. GTK 와 창 입구가 함께 본다.
    #[cfg(any(target_os = "linux", test))]
    Shared(u16),
    /// Windows·macOS: 처음 입구 view(surface)와 그 view 의 물리 키. view 마다 따로 짝짓는다.
    #[cfg(any(windows, target_os = "macos", test))]
    View(u32, u64),
}

/// host 가 가져간 키 사건 한 건(일련번호)의 참조.
#[derive(Debug, Clone, Copy)]
struct Forward {
    surface: u32,
    /// 그 사건이 속한 누름. GTK 외부 합성은 누름 없이 사건 단위로만 적는다.
    press: Option<PressId>,
    /// 그 누름의 첫 down 이다. 그 사본이 밀려나면 누름을 버린다.
    first: bool,
    /// 이 사건만 버렸다(첫 down 이 아닌 사본이 밀려남).
    blocked: bool,
}

/// 누름 하나의 기록.
#[derive(Debug, Clone)]
struct Press {
    slot: Slot,
    open: bool,
    decision: Decision,
    /// 이 누름을 가리키는 host 전달 번호 수. 결과가 오거나 그 view 가 사라질 때까지 기록을 남긴다.
    forwards: u32,
    /// X 서버 키 상태가 이 키를 뗀 것으로 보인 첫 표본의 펌프 번호(그때까지 시작한 GTK 펌프 수).
    #[cfg(any(target_os = "linux", test))]
    sampled: Option<u64>,
    /// 키 상태 조회가 실패한 첫 표본의 펌프 번호. `Window` 누름에만 붙는다.
    #[cfg(any(target_os = "linux", test))]
    lookup_failed: Option<u64>,
    /// 이 누름을 가리키는 운반 표 항목 수.
    #[cfg(any(target_os = "linux", test))]
    carries: u32,
    /// 창으로 보낼 GTK 뗌의 송신 결과를 기다린다. 결과가 나올 때까지 닫혀도 기록을 지우지 않는다([`PressBook::send_settled`]).
    #[cfg(any(target_os = "linux", test))]
    sending: bool,
}

impl Press {
    /// 닫힌 뒤에도 기록을 남겨야 하는지: 이 누름을 가리키는 host 전달·운반이 있거나 송신 결과를 기다린다.
    fn referenced(&self) -> bool {
        #[cfg(any(target_os = "linux", test))]
        if self.carries > 0 || self.sending {
            return true;
        }
        self.forwards > 0
    }
}

#[cfg(any(target_os = "linux", test))]
impl Press {
    /// 먼저 생긴 표시(성공 표본 또는 조회 실패)의 펌프 번호.
    fn mark(&self) -> Option<u64> {
        match (self.sampled, self.lookup_failed) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// 펌프를 기다리게 하는 표시: 창 누름은 먼저 생긴 표시, 버린 누름은 성공 표본이다. 페이지 누름은 없다.
    fn pump_mark(&self) -> Option<u64> {
        match self.decision {
            Decision::Window => self.mark(),
            Decision::Dropped => self.sampled,
            _ => None,
        }
    }

    /// 표본을 기다리는지: 성공 표본이 없는 버린 누름, 표시가 없는 창 누름.
    fn waits_for_sample(&self) -> bool {
        match self.decision {
            Decision::Window => self.mark().is_none(),
            Decision::Dropped => self.sampled.is_none(),
            _ => false,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
/// 창 입구(winit 창)에 온 키 사건의 출처.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowOrigin {
    /// X 서버가 보낸 실제 사건.
    Real,
    /// Tasty 가 그 번호로 창에 다시 보낸 사건.
    Carry(u32),
    /// 다른 클라이언트가 보낸 합성 사건.
    Foreign,
    /// 출처를 알 수 없다(XIM 서버가 돌려준 사건).
    Unknown,
}

#[cfg(any(target_os = "linux", test))]
/// 창 입구 사건의 효과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowKey {
    /// 창 키 경로가 처리한다.
    Pass,
    /// 버린 누름의 사건이라 창 키 경로에 보내지 않는다.
    Swallow,
}

#[cfg(any(target_os = "linux", test))]
/// 운반 번호의 최상위 비트. X 자원 ID 는 위 3비트를 쓰지 않으므로 이 비트가 선 `subwindow` 는 운반 표지다.
pub(crate) const CARRY_TAG: u32 = 0x8000_0000;

#[cfg(any(target_os = "linux", test))]
/// 운반 표의 크기 상한. 넘치면 가장 오래된 항목을 회수한다(도착하지 않는 운반: XIM 서버가 삼킨 키, 다른 창에 간
/// 키).
pub(crate) const CARRY_LIMIT: usize = 64;

#[cfg(any(target_os = "linux", test))]
thread_local! {
    /// 이 GUI 스레드에서 다음에 줄 운반 번호. 창마다 따로 세지 않아 다른 창에 도착한 번호를 그 창 표가 찾지 못한다.
    static NEXT_CARRY: Cell<u32> = const { Cell::new(0) };
}

#[cfg(any(target_os = "linux", test))]
/// 운반 번호의 표지(`subwindow` 값).
pub(crate) fn carry_tag(number: u32) -> u32 {
    CARRY_TAG | number
}

#[cfg(any(target_os = "linux", test))]
/// `subwindow` 값이 운반 표지면 그 번호.
pub(crate) fn carry_of_tag(subwindow: u32) -> Option<u32> {
    (subwindow & CARRY_TAG != 0).then_some(subwindow & !CARRY_TAG)
}

#[cfg(any(target_os = "linux", test))]
/// 운반 번호를 예약한다. 31비트를 다 썼으면 None 이고 그 운반은 송신 실패로 본다. 반납한 번호는 다시 쓰지 않는다.
fn reserve_number() -> Option<u32> {
    NEXT_CARRY.with(|next| {
        let n = next.get();
        (n < CARRY_TAG).then(|| {
            next.set(n + 1);
            n
        })
    })
}

#[cfg(test)]
pub(crate) fn set_next_carry_number(n: u32) {
    NEXT_CARRY.with(|next| next.set(n));
}

/// 창 하나의 누름 장부.
#[derive(Debug, Default)]
pub(crate) struct PressBook {
    next_id: u64,
    presses: HashMap<PressId, Press>,
    /// Linux: 물리 키(X keycode) → 그 키의 열린 실제 누름(최대 하나).
    #[cfg(any(target_os = "linux", test))]
    open: HashMap<u16, PressId>,
    /// Windows·macOS: (처음 입구 surface, 물리 키) → 그 view 에서 그 키의 열린 누름(최대 하나).
    #[cfg(any(windows, target_os = "macos", test))]
    views: HashMap<(u32, u64), PressId>,
    /// host 가 가져간 키 사건의 일련번호 → 그 참조. 결과가 오거나(`forward_settled`) 그 view 가 사라질 때 지운다.
    forwards: BTreeMap<u64, Forward>,
    /// 보낸 운반: 번호와 그 사건이 속한 누름(없으면 누름 없는 운반). 오래된 것이 앞이다.
    #[cfg(any(target_os = "linux", test))]
    carries: VecDeque<(u32, Option<PressId>)>,
    /// 시작한 GTK 펌프 수.
    #[cfg(any(target_os = "linux", test))]
    pumps_begun: u64,
    /// 끝난 GTK 펌프 가운데 마지막 것의 번호.
    #[cfg(any(target_os = "linux", test))]
    pumps_done: u64,
    /// 진행 중인 GTK 펌프의 번호.
    #[cfg(any(target_os = "linux", test))]
    pump_in_progress: Option<u64>,
}

impl PressBook {
    fn open_press(&mut self, slot: Slot, decision: Decision) -> PressId {
        self.next_id += 1;
        let id = PressId(self.next_id);
        let press = Press {
            slot,
            open: true,
            decision,
            forwards: 0,
            #[cfg(any(target_os = "linux", test))]
            sampled: None,
            #[cfg(any(target_os = "linux", test))]
            lookup_failed: None,
            #[cfg(any(target_os = "linux", test))]
            carries: 0,
            #[cfg(any(target_os = "linux", test))]
            sending: false,
        };
        self.presses.insert(id, press);
        match slot {
            #[cfg(any(target_os = "linux", test))]
            Slot::Shared(keycode) => self.open.insert(keycode, id),
            #[cfg(any(windows, target_os = "macos", test))]
            Slot::View(surface, key) => self.views.insert((surface, key), id),
        };
        id
    }

    /// 누름을 닫는다. 참조가 없으면 기록을 지운다.
    fn close(&mut self, id: PressId) {
        let Some(press) = self.presses.get_mut(&id) else {
            return;
        };
        press.open = false;
        match press.slot {
            #[cfg(any(target_os = "linux", test))]
            Slot::Shared(keycode) => {
                if self.open.get(&keycode) == Some(&id) {
                    self.open.remove(&keycode);
                }
            }
            #[cfg(any(windows, target_os = "macos", test))]
            Slot::View(surface, key) => {
                if self.views.get(&(surface, key)) == Some(&id) {
                    self.views.remove(&(surface, key));
                }
            }
        }
        self.collect(id);
    }

    /// 닫혔고 참조가 없는 기록을 지운다.
    fn collect(&mut self, id: PressId) {
        if self
            .presses
            .get(&id)
            .is_some_and(|p| !p.open && !p.referenced())
        {
            self.presses.remove(&id);
        }
    }

    /// 그 누름의 결정.
    pub(crate) fn decision(&self, id: PressId) -> Option<Decision> {
        self.presses.get(&id).map(|p| p.decision)
    }

    /// 페이지 입구 `surface` 가 그 누름(`press`)의 사건을 일련번호 `id` 로 host 에 넘겼다. `first` 는 그 누름의 첫
    /// down 이다. 결과가 오거나 그 view 가 사라질 때까지 그 누름의 기록을 남긴다. 누름 없는 사건(GTK 외부 합성)은
    /// 사건 단위로만 적는다.
    pub(crate) fn forward_bound(
        &mut self,
        id: u64,
        surface: u32,
        press: Option<PressId>,
        first: bool,
    ) {
        let press = press.filter(|p| self.presses.contains_key(p));
        if let Some(p) = press.and_then(|p| self.presses.get_mut(&p)) {
            p.forwards += 1;
        }
        let forward = Forward {
            surface,
            press,
            first,
            blocked: false,
        };
        if let Some(old) = self.forwards.insert(id, forward) {
            self.unref(old);
        }
    }

    /// 참조 하나를 지우고, 그 누름이 닫혔고 다른 참조가 없으면 기록을 지운다.
    fn unref(&mut self, forward: Forward) {
        let Some(id) = forward.press else {
            return;
        };
        if let Some(p) = self.presses.get_mut(&id) {
            p.forwards -= 1;
        }
        self.collect(id);
    }

    /// 그 surface 의 번호 가운데 `keep` 이 거절한 참조를 지운다.
    fn drop_forwards(&mut self, surface: u32, keep: impl Fn(u64) -> bool) {
        let gone: Vec<u64> = (self.forwards.iter())
            .filter(|(n, f)| f.surface == surface && !keep(**n))
            .map(|(n, _)| *n)
            .collect();
        for n in gone {
            if let Some(f) = self.forwards.remove(&n) {
                self.unref(f);
            }
        }
    }

    /// 결과를 기다리는 사본이 상한에 밀려났다(그 view 가 일련번호 `id` 의 사본을 버림). 첫 down 사본이면 그 누름을
    /// 버린다: 남은 반복·뗌을 버리고 host 는 그 키를 처리하지 않는다. 반복 사본(Linux)이면 그 사건만 버린다.
    pub(crate) fn copy_evicted(&mut self, id: u64) {
        let Some(forward) = self.forwards.get_mut(&id) else {
            return;
        };
        match forward.press.filter(|_| forward.first) {
            Some(press) => {
                if let Some(p) = self.presses.get_mut(&press) {
                    p.decision = Decision::Dropped;
                }
            }
            None => forward.blocked = true,
        }
    }

    /// 일련번호 `id` 를 처리하지 않고 끝낼지: 그 사건을 버렸거나 그 누름을 버렸다. 소비자는 처리 콜백을 부르지 않고
    /// 사본만 지운다([`Self::forward_discarded`]).
    pub(crate) fn forward_blocked(&self, id: u64) -> bool {
        self.forwards.get(&id).is_some_and(|f| {
            f.blocked || f.press.and_then(|p| self.decision(p)) == Some(Decision::Dropped)
        })
    }

    /// 막힌 일련번호 `id` 를 처리 없이 끝냈다. 결정은 그대로 두고 참조만 지운다.
    pub(crate) fn forward_discarded(&mut self, id: u64) {
        self.end_forward(id);
    }

    /// 일련번호 `id` 의 참조를 지운다. host 는 한 view 의 키를 가져간 순서대로 처리하므로 그 surface 의 더
    /// 앞 번호는 결과가 오지 않을 번호라 참조를 함께 지운다.
    fn end_forward(&mut self, id: u64) {
        let Some(forward) = self.forwards.get(&id).copied() else {
            return;
        };
        self.drop_forwards(forward.surface, |n| n >= id);
        self.forwards.remove(&id);
        self.unref(forward);
    }

    /// 일련번호 `id` 의 host 결과가 나왔다(`pass` = Tasty 가 처리하지 않아 페이지로 넘김). 결과를 기다리던 누름이면
    /// 그 결과가 결정이 된다(Windows·macOS `Pending` → `Page` 또는 `Acted`). Linux 누름은 GTK 판정이 정한 결정을
    /// 그대로 두고 반복은 host 로 따로 간다. 앞선 번호의 참조도 함께 지운다([`Self::end_forward`]).
    pub(crate) fn forward_settled(
        &mut self,
        id: u64,
        // Linux 누름은 결과로 결정을 바꾸지 않는다.
        #[cfg_attr(not(any(windows, target_os = "macos", test)), allow(unused_variables))]
        pass: bool,
    ) {
        #[cfg(any(windows, target_os = "macos", test))]
        self.settle_pending(id, pass);
        self.end_forward(id);
    }

    /// Windows·macOS: 결과를 기다리던 누름의 결정을 그 결과로 정한다.
    #[cfg(any(windows, target_os = "macos", test))]
    fn settle_pending(&mut self, id: u64, pass: bool) {
        let press = self.forwards.get(&id).and_then(|f| f.press);
        if let Some(p) = press.and_then(|p| self.presses.get_mut(&p))
            && let Decision::Pending(surface) = p.decision
        {
            p.decision = if pass {
                Decision::Page(surface)
            } else {
                Decision::Acted(surface)
            };
        }
    }

    /// 그 surface 의 view 가 사라졌다. 그 view 가 넘긴 번호의 참조를 지운다(대기열에서 지운 것, 꺼내 처리 중이라 결과가
    /// 아직 오지 않은 것 모두. 늦은 결과는 참조가 없어 아무것도 바꾸지 않는다). Windows·macOS 는 그 view 의 열린
    /// 누름을 닫는다(결정은 그대로). 같은 surface 의 새 view 는 빈 색인에서 시작한다. Linux 누름은 창 단위라 그대로다.
    pub(crate) fn view_retired(&mut self, surface: u32) {
        self.drop_forwards(surface, |_| false);
        #[cfg(any(windows, target_os = "macos", test))]
        {
            let open: Vec<PressId> = (self.views.iter())
                .filter(|((s, _), _)| *s == surface)
                .map(|(_, id)| *id)
                .collect();
            for id in open {
                self.close(id);
            }
        }
    }

    /// 남은 host 전달 참조 수.
    #[cfg(test)]
    pub(crate) fn forward_refs(&self) -> usize {
        self.forwards.len()
    }

    /// 남은 기록 수(열린 누름, 운반 표·host 전달 번호가 가리키거나 송신 결과를 기다리는 닫힌 누름).
    #[cfg(test)]
    pub(crate) fn records(&self) -> usize {
        self.presses.len()
    }
}

/// Windows·macOS 페이지 입구. 색인은 처음 입구 view 마다 따로다.
#[cfg(any(windows, target_os = "macos", test))]
impl PressBook {
    /// view `surface` 에서 그 물리 키의 반복 표시 없는 down: 열린 누름이 있으면 닫고(앞 뗌을 이 view 가 보지 못함) 새
    /// 누름을 연다.
    fn native_down(&mut self, surface: u32, key: u64, decision: Decision) -> PressId {
        if let Some(old) = self.views.get(&(surface, key)).copied() {
            self.close(old);
        }
        self.open_press(Slot::View(surface, key), decision)
    }

    /// 그 자리에서 정한 첫 누름(`pass` = 페이지로 넘김, 거짓 = Tasty 가 소비).
    pub(crate) fn native_decided(&mut self, surface: u32, key: u64, pass: bool) -> PressId {
        let decision = if pass {
            Decision::Page(surface)
        } else {
            Decision::Acted(surface)
        };
        self.native_down(surface, key, decision)
    }

    /// host 가 일련번호 `id` 로 가져간 첫 누름. 결과가 올 때까지 `Pending` 이다.
    pub(crate) fn native_forwarded(&mut self, id: u64, surface: u32, key: u64) -> PressId {
        let press = self.native_down(surface, key, Decision::Pending(surface));
        self.forward_bound(id, surface, Some(press), true);
        press
    }

    /// view `surface` 에서 그 물리 키의 열린 누름과 그 결정(반복 표시 있는 down 의 귀속).
    pub(crate) fn native_open(&self, surface: u32, key: u64) -> Option<(PressId, Decision)> {
        let id = self.views.get(&(surface, key)).copied()?;
        Some((id, self.presses.get(&id)?.decision))
    }

    /// view `surface` 에서 그 물리 키의 뗌: 열린 누름을 닫고 그 누름과 결정을 돌려준다.
    pub(crate) fn native_released(
        &mut self,
        surface: u32,
        key: u64,
    ) -> Option<(PressId, Decision)> {
        let open = self.native_open(surface, key)?;
        self.close(open.0);
        Some(open)
    }
}

/// Linux X11 엇나간 키와 창 입구. 색인은 창 하나에 물리 키마다 하나다.
#[cfg(any(target_os = "linux", test))]
impl PressBook {
    fn open_shared(&mut self, keycode: u16, decision: Decision) -> PressId {
        self.open_press(Slot::Shared(keycode), decision)
    }

    /// 표시 뒤 시작한 펌프가 아직 끝나지 않았는지.
    fn awaits_pump_after(&self, mark: u64) -> bool {
        self.pumps_done <= mark
    }

    /// 열린 누름의 다음 GTK 누름이 새 누름인지: 표시가 있고, 그 뒤 시작한 GTK 펌프가 끝났다. 표시 뒤 펌프를 기다리는
    /// 동안 온 누름은 반복으로 본다(뗌이 그 펌프에 와 있을 수 있다).
    fn replaceable(&self, press: &Press) -> bool {
        press
            .pump_mark()
            .is_some_and(|m| !self.awaits_pump_after(m))
    }

    /// surface 가 받은 GTK 키 사건(X `keycode`, 누름이면 `press`)의 판정. `routes_to_page` 는 그 surface 가 다음 키가
    /// 볼 키 쥘 곳인지다. 열린 누름의 반복·뗌은 그 누름의 결정을 따른다: 창으로 보낸 누름은 어느 페이지에 와도 창,
    /// 보내지 못한 누름은 버림, 페이지가 받은 누름은 그 페이지에 오면 그 페이지다. 다른 페이지가 받은 누름의 사건은
    /// 그 surface 가 새로 판정하고 그 누름의 결정을 옮긴다. GTK 누름에는 반복 표시가 없어 열린 누름의 누름을 반복으로
    /// 본다. 다만 X 표본이 뗀 것으로 보인 누름은 그 뒤 시작한 GTK 펌프가 끝나면 닫고 새 누름을 연다. 뗌은 누름을 닫는다.
    /// 창으로 갈 뗌이면 그 송신 결과가 나올 때까지([`Self::send_settled`]) 기록을 남겨 그 운반이 이 누름을 가리키게 한다.
    pub(crate) fn gtk_key(
        &mut self,
        surface_id: u32,
        keycode: u16,
        press: bool,
        routes_to_page: bool,
    ) -> StrayDecision {
        let fresh = if routes_to_page {
            StrayRoute::Page
        } else {
            StrayRoute::Window
        };
        let mut open = self.open.get(&keycode).copied();
        if press
            && let Some(id) = open
            && self.replaceable(&self.presses[&id])
        {
            self.close(id);
            open = None;
        }
        let Some(id) = open else {
            if !press {
                return StrayDecision {
                    route: fresh,
                    follows: false,
                    press: None,
                    opened: false,
                };
            }
            let decision = match fresh {
                StrayRoute::Window => Decision::Window,
                _ => Decision::Page(surface_id),
            };
            let id = self.open_shared(keycode, decision);
            return StrayDecision {
                route: fresh,
                follows: false,
                press: Some(id),
                opened: true,
            };
        };
        let decision = self.presses[&id].decision;
        let follows = match decision {
            Decision::Window => Some(StrayRoute::Window),
            Decision::Dropped => Some(StrayRoute::Drop),
            Decision::Page(sid) if sid == surface_id => Some(StrayRoute::Page),
            _ => None,
        };
        if follows.is_none() && press {
            let moved = match fresh {
                StrayRoute::Window => Decision::Window,
                _ => Decision::Page(surface_id),
            };
            if let Some(p) = self.presses.get_mut(&id) {
                p.decision = moved;
            }
        }
        let route = follows.unwrap_or(fresh);
        if !press {
            if route == StrayRoute::Window
                && let Some(p) = self.presses.get_mut(&id)
            {
                p.sending = true;
            }
            self.close(id);
        }
        StrayDecision {
            route,
            follows: follows.is_some(),
            press: Some(id),
            opened: false,
        }
    }

    /// 창으로 보낼 GTK 사건의 송신 결과가 나왔다(보냈으면 [`Self::carry_sent`] 가 먼저 운반 참조를 적었다). 송신을
    /// 기다리던 닫힌 누름은 참조가 없으면 이제 지운다.
    pub(crate) fn send_settled(&mut self, id: PressId) {
        if let Some(p) = self.presses.get_mut(&id) {
            p.sending = false;
        }
        self.collect(id);
    }

    /// 창으로 보내야 했던 누름의 첫 사건을 보내지 못했다. 그 누름의 남은 사건은 버린다.
    pub(crate) fn drop_press(&mut self, id: PressId) {
        if let Some(press) = self.presses.get_mut(&id) {
            press.decision = Decision::Dropped;
        }
    }

    /// 창 입구(winit 창)가 받은 키 사건을 그 누름에 귀속하고 효과를 정한다. 실제 누름은 그 키의 열린 누름의 반복이고
    /// (표본으로 뗀 것이 확인된 누름이면 그 누름을 닫고 기록하지 않는다), 실제 뗌은 그 누름을 닫는다. 운반 사건은 운반
    /// 표의 번호로 누름을 찾고 색인을 바꾸지 않는다. 표에 없는 번호, 다른 클라이언트의 합성, 출처를 모르는 사건은
    /// 장부를 바꾸지 않고 창 키 경로로 간다. 버린 누름의 사건은 삼킨다.
    pub(crate) fn window_key(
        &mut self,
        keycode: u16,
        press: bool,
        origin: WindowOrigin,
    ) -> WindowKey {
        match origin {
            WindowOrigin::Real => {
                let Some(id) = self.open.get(&keycode).copied() else {
                    return WindowKey::Pass;
                };
                let decision = self.presses[&id].decision;
                if press && self.replaceable(&self.presses[&id]) {
                    self.close(id);
                    return WindowKey::Pass;
                }
                if !press {
                    self.close(id);
                }
                effect(decision)
            }
            WindowOrigin::Carry(n) => self.carry_arrived(n).map_or(WindowKey::Pass, effect),
            WindowOrigin::Foreign | WindowOrigin::Unknown => WindowKey::Pass,
        }
    }

    /// 운반 번호 `n` 이 창에 도착했다. 표에 있으면 그 항목을 지우고 도착 순간 그 운반의 누름의 결정을 돌려준다(누름
    /// 없는 운반은 None). 표에 없으면(회수 뒤, 이미 받은 번호, 다른 창이 보낸 번호, 위조) None 이다. 색인은 바꾸지
    /// 않는다.
    fn carry_arrived(&mut self, n: u32) -> Option<Decision> {
        let at = self.carries.iter().position(|(m, _)| *m == n)?;
        let (_, press) = self.carries.remove(at)?;
        let id = press?;
        let press = self.presses.get_mut(&id)?;
        press.carries -= 1;
        let decision = press.decision;
        self.collect(id);
        Some(decision)
    }

    /// 운반 번호를 예약한다. 그 누름이 버림이거나 번호를 다 썼으면 None 이고 보내지 않는다.
    pub(crate) fn reserve_carry(&self, press: Option<PressId>) -> Option<u32> {
        if press.is_some_and(|id| self.decision(id) == Some(Decision::Dropped)) {
            return None;
        }
        reserve_number()
    }

    /// 예약한 운반 번호의 송신 결과. 보냈으면 운반 표에 적고, 상한을 넘으면 가장 오래된 항목을 회수한다. 보내지
    /// 못했으면 적지 않는다(그 번호는 다시 쓰지 않는다).
    pub(crate) fn carry_sent(&mut self, n: u32, press: Option<PressId>, sent: bool) {
        if !sent {
            return;
        }
        if let Some(p) = press.and_then(|id| self.presses.get_mut(&id)) {
            p.carries += 1;
        }
        self.carries.push_back((n, press));
        while self.carries.len() > CARRY_LIMIT {
            if let Some((_, Some(id))) = self.carries.pop_front() {
                if let Some(p) = self.presses.get_mut(&id) {
                    p.carries -= 1;
                }
                self.collect(id);
            }
        }
    }

    /// X 서버의 키 상태(`None` 은 조회 실패)를 표본을 기다리는 열린 누름(표시 없는 `Window`, 성공 표본 없는
    /// `Dropped`)에 표시한다. 눌려 있지 않은 키는 뗀 것으로 표시한다. 조회 실패는 `Window` 누름에만 표시한다. 버린
    /// 누름은 근거 없이 끝내지 않는다. 먼저 생긴 표시를 둔다. 표시된 누름은 그 뒤 시작한 GTK 펌프가 끝날 때까지 열린
    /// 것으로 센다(그 뗌이 페이지 창에 와 있을 수 있다). 그 뒤 같은 키의 다음 누름은 새 누름이다.
    pub(crate) fn sample(&mut self, map: Option<&KeyMap>) {
        let begun = self.pumps_begun;
        for (keycode, id) in &self.open {
            let Some(press) = self.presses.get_mut(id) else {
                continue;
            };
            if !press.waits_for_sample() {
                continue;
            }
            match map {
                Some(map) if !map.is_down(*keycode) => press.sampled = Some(begun),
                Some(_) => {}
                None if press.decision == Decision::Window => press.lookup_failed = Some(begun),
                None => {}
            }
        }
    }

    /// 표본을 기다리는 열린 누름이 있는지. 그러면 GTK 펌프 앞에서 표본을 한 번 한다.
    pub(crate) fn needs_sample(&self) -> bool {
        self.open_presses().any(Press::waits_for_sample)
    }

    /// 폴링을 이어 가야 하는지: 표본을 기다리는 누름이 있거나, 표시 뒤 시작한 GTK 펌프를 기다리는 창·버린 누름이
    /// 있다. 폴링이 멈추면 표본도 펌프도 오지 않아 그 누름이 끝나지 않는다.
    pub(crate) fn wakes(&self) -> bool {
        self.needs_sample() || self.awaits_gtk_pump()
    }

    /// 창으로 보낸 열린 누름 가운데 눌린 것으로 세는 것이 있는지: 표시가 없거나, 표시 뒤 시작한 GTK 펌프가 아직 끝나지
    /// 않았다.
    pub(crate) fn holds_window_key(&self) -> bool {
        self.open_presses().any(|p| {
            p.decision == Decision::Window && p.mark().is_none_or(|m| self.awaits_pump_after(m))
        })
    }

    /// 표시 뒤 시작할 GTK 펌프를 기다리는 창·버린 누름이 있는지. 그러면 펌프 앞에서 GDK 연결을 서버와 맞춰 서버가
    /// 이미 처리한 그 키의 뗌을 그 펌프가 받게 한다.
    pub(crate) fn awaits_gtk_pump(&self) -> bool {
        self.open_presses()
            .any(|p| p.pump_mark().is_some_and(|m| self.awaits_pump_after(m)))
    }

    fn open_presses(&self) -> impl Iterator<Item = &Press> {
        self.open.values().filter_map(|id| self.presses.get(id))
    }

    /// GTK 펌프(서버와 맞춘 GDK 대기 사건을 모두 처리하는 한 번)를 시작한다.
    pub(crate) fn begin_gtk_pump(&mut self) {
        self.pumps_begun += 1;
        self.pump_in_progress = Some(self.pumps_begun);
    }

    /// 시작한 GTK 펌프가 끝났다.
    pub(crate) fn end_gtk_pump(&mut self) {
        if let Some(pump) = self.pump_in_progress.take() {
            self.pumps_done = pump;
        }
    }

    /// 창이 OS 키 소유를 잃었거나 창의 마지막 WebView 가 사라졌다. 눌린 키의 뗌이 오지 않을 수 있고, WebView 가
    /// 없으면 키 상태를 물을 곳도 폴링도 없어 열린 누름을 모두 닫는다. 운반 참조는 남는다.
    pub(crate) fn owner_lost(&mut self) {
        let open: Vec<PressId> = self.open.values().copied().collect();
        for id in open {
            self.close(id);
        }
    }
}

#[cfg(any(target_os = "linux", test))]
/// 창 입구 사건의 효과: 버린 누름의 사건은 삼키고 나머지는 창 키 경로다.
fn effect(decision: Decision) -> WindowKey {
    if decision == Decision::Dropped {
        WindowKey::Swallow
    } else {
        WindowKey::Pass
    }
}

#[cfg(test)]
#[path = "tests/press_book_tests.rs"]
mod tests;
