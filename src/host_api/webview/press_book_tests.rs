use super::*;

const B: u32 = 1;
const C: u32 = 2;
const X: u16 = 53;
const Y: u16 = 29;

fn route(
    book: &mut PressBook,
    surface: u32,
    keycode: u16,
    press: bool,
    to_page: bool,
) -> StrayRoute {
    book.gtk_key(surface, keycode, press, to_page).route
}

/// 운반을 보내고 그 번호를 돌려준다.
fn carry(book: &mut PressBook, press: Option<PressId>) -> u32 {
    let n = book.reserve_carry(press).expect("번호");
    book.carry_sent(n, press, true);
    n
}

fn pump(book: &mut PressBook) {
    book.begin_gtk_pump();
    book.end_gtk_pump();
}

/// GTK 입구 판정은 develop 행선 표와 같다: 창으로 보낸 누름은 어느 페이지에 와도 창, 페이지가 받은 누름은 그
/// 페이지, 다른 페이지가 받은 누름의 사건은 새 판정이고 결정을 옮긴다. 뗌은 누름을 닫는다.
#[test]
fn gtk_keys_follow_the_press_decision() {
    let mut book = PressBook::default();
    let first = book.gtk_key(B, X, true, false);
    assert_eq!((first.route, first.follows), (StrayRoute::Window, false));
    let repeat = book.gtk_key(C, X, true, true);
    assert_eq!(
        (repeat.route, repeat.follows, repeat.press),
        (StrayRoute::Window, true, first.press)
    );
    let release = book.gtk_key(C, X, false, true);
    assert_eq!(
        (release.route, release.follows, release.press),
        (StrayRoute::Window, true, first.press)
    );
    assert_eq!(book.records(), 1, "창으로 갈 뗌의 송신 결과를 기다린다");
    book.send_settled(first.press.unwrap());
    assert_eq!(book.records(), 0, "닫힌 누름의 기록을 지운다");

    let page = book.gtk_key(B, X, true, true);
    assert_eq!(page.route, StrayRoute::Page);
    assert_eq!(
        route(&mut book, B, X, true, false),
        StrayRoute::Page,
        "같은 페이지 반복"
    );
    let moved = book.gtk_key(C, X, true, false);
    assert_eq!(
        (moved.route, moved.follows, moved.press),
        (StrayRoute::Window, false, page.press)
    );
    assert_eq!(
        book.decision(page.press.unwrap()),
        Some(Decision::Window),
        "결정을 옮김"
    );
    assert_eq!(route(&mut book, B, X, false, true), StrayRoute::Window);

    let orphan = book.gtk_key(C, X, false, false);
    assert_eq!(
        (orphan.route, orphan.follows, orphan.press),
        (StrayRoute::Window, false, None)
    );
}

/// 같은 물리 키의 앞·뒤 누름은 다른 ID 다. 뗌 뒤 새 누름은 새 ID 를 받는다.
#[test]
fn each_press_of_a_key_gets_its_own_id() {
    let mut book = PressBook::default();
    let a = book.gtk_key(B, X, true, false).press.unwrap();
    book.gtk_key(B, X, false, false);
    let b = book.gtk_key(B, X, true, false).press.unwrap();
    assert_ne!(a, b);
    assert!(a < b);
}

/// 보내지 못한 누름의 GTK 반복·뗌은 버리고, 뗌 뒤 새 누름은 새로 판정한다.
#[test]
fn a_dropped_press_drops_its_gtk_repeat_and_release() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    book.drop_press(id);
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Drop);
    assert_eq!(route(&mut book, C, X, false, true), StrayRoute::Drop);
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Page);
}

/// 실제 창 뗌은 열린 누름을 닫는다. 대조: 닫지 않으면 같은 키의 다음 GTK 누름을 반복으로 본다.
#[test]
fn a_real_window_release_closes_the_press() {
    for real_release in [true, false] {
        let mut book = PressBook::default();
        book.gtk_key(B, X, true, false);
        assert!(book.holds_window_key());
        if real_release {
            assert_eq!(
                book.window_key(X, false, WindowOrigin::Real),
                WindowKey::Pass
            );
            assert!(!book.holds_window_key());
        }
        let expected = if real_release {
            StrayRoute::Page
        } else {
            StrayRoute::Window
        };
        assert_eq!(
            route(&mut book, C, X, true, true),
            expected,
            "{real_release}"
        );
    }
}

/// 버린 누름의 창 입구 사건(실제 반복·뗌, 그 누름의 운반)은 삼킨다(D-4). 실제 뗌은 그 누름을 닫는다.
#[test]
fn window_events_of_a_dropped_press_are_swallowed() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    let n = carry(&mut book, Some(id));
    book.drop_press(id);
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Swallow,
        "운반"
    );
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Real),
        WindowKey::Swallow,
        "실제 반복"
    );
    assert_eq!(
        book.window_key(X, false, WindowOrigin::Real),
        WindowKey::Swallow,
        "실제 뗌"
    );
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Real),
        WindowKey::Pass,
        "닫힌 뒤"
    );
    assert_eq!(book.records(), 0);
}

/// 운반 사건은 운반 표의 번호로 누름을 찾고 색인을 바꾸지 않는다. 앞 누름의 운반 뗌이 늦게 와도 그 뒤 연 같은
/// 키의 누름은 그대로다. 대조: 같은 뗌이 실제 사건이면 뒤 누름을 닫는다.
#[test]
fn a_late_carried_release_leaves_the_next_press_open() {
    for carried in [true, false] {
        let mut book = PressBook::default();
        let first = book.gtk_key(B, X, true, false).press.unwrap();
        carry(&mut book, Some(first));
        let up = book.gtk_key(B, X, false, false);
        let n = carry(&mut book, up.press);
        let second = book.gtk_key(B, X, true, false).press.unwrap();
        book.drop_press(second);
        let origin = if carried {
            WindowOrigin::Carry(n)
        } else {
            WindowOrigin::Real
        };
        let effect = book.window_key(X, false, origin);
        if carried {
            assert_eq!(effect, WindowKey::Pass, "앞 누름의 결정");
            assert_eq!(
                route(&mut book, C, X, true, true),
                StrayRoute::Drop,
                "뒤 누름은 열려 있다"
            );
        } else {
            assert_eq!(effect, WindowKey::Swallow, "뒤 누름의 뗌으로 본다");
            assert_eq!(
                route(&mut book, C, X, true, true),
                StrayRoute::Page,
                "뒤 누름을 닫았다"
            );
        }
    }
}

/// 표에 없는 운반 번호, 다른 클라이언트의 합성, 출처를 모르는 사건은 장부를 바꾸지 않고 창 경로로 간다. 열린 버린
/// 누름이 있어도 소비하지 않는다.
#[test]
fn events_without_a_known_press_never_change_the_book() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    book.drop_press(id);
    for origin in [
        WindowOrigin::Carry(12345),
        WindowOrigin::Foreign,
        WindowOrigin::Unknown,
    ] {
        assert_eq!(
            book.window_key(X, true, origin),
            WindowKey::Pass,
            "{origin:?}"
        );
        assert_eq!(
            book.window_key(X, false, origin),
            WindowKey::Pass,
            "{origin:?}"
        );
    }
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Drop,
        "누름은 열려 있다"
    );
}

/// 운반 번호는 한 번만 귀속한다. 누름 없는 운반은 귀속할 누름이 없다.
#[test]
fn a_carry_number_resolves_once() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    let n = carry(&mut book, Some(id));
    book.drop_press(id);
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Swallow
    );
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Pass,
        "두 번째"
    );
    let none = carry(&mut book, None);
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(none)),
        WindowKey::Pass
    );
    assert!(book.carries.is_empty());
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Drop,
        "누름 없는 운반은 그 키의 열린 누름을 닫지 않는다"
    );
}

/// 운반 번호는 창마다 따로 세지 않는다: 한 창이 보낸 번호가 다른 창에 도착해도 그 창의 운반으로 귀속하지 않는다.
#[test]
fn carry_numbers_are_unique_across_windows() {
    let mut sender = PressBook::default();
    let mut receiver = PressBook::default();
    let sent = sender.gtk_key(B, X, true, false).press;
    let n = carry(&mut sender, sent);
    let held = receiver.gtk_key(B, X, true, false).press.unwrap();
    let own = carry(&mut receiver, Some(held));
    receiver.drop_press(held);
    assert_ne!(n, own);
    assert_eq!(
        receiver.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Pass,
        "다른 창의 번호"
    );
    assert_eq!(
        receiver.window_key(X, true, WindowOrigin::Carry(own)),
        WindowKey::Swallow
    );
}

/// E-6: 긴 사건 열(누름·뗌·버림·운반·미도착 운반·표본·펌프·창 입구 사건·소유 상실을 섞음) 동안 장부 기록은 열린 누름과
/// 운반이 가리키는 누름뿐이고, 운반 표는 상한 안이며, 누름마다의 운반 참조 수는 운반 표와 맞는다.
#[test]
fn the_press_book_stays_bounded_over_a_long_sequence() {
    let mut book = PressBook::default();
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % bound
    };
    let keys = [X, Y, 30, 31, 32];
    let mut sent = Vec::new();
    for _ in 0..20_000 {
        let key = keys[next(keys.len() as u64) as usize];
        match next(10) {
            0..=2 => {
                let surface = if next(2) == 0 { B } else { C };
                let press = next(3) != 0;
                let decision = book.gtk_key(surface, key, press, next(2) == 0);
                if decision.route == StrayRoute::Window {
                    if let Some(n) = book.reserve_carry(decision.press) {
                        let ok = next(4) != 0;
                        book.carry_sent(n, decision.press, ok);
                        if ok && next(3) != 0 {
                            sent.push(n);
                        }
                    }
                    if press
                        && !decision.follows
                        && next(5) == 0
                        && let Some(id) = decision.press
                    {
                        book.drop_press(id);
                    }
                    if let Some(id) = decision.press {
                        book.send_settled(id);
                    }
                }
            }
            3 => {
                if !sent.is_empty() {
                    let n = sent.swap_remove(next(sent.len() as u64) as usize);
                    book.window_key(key, next(2) == 0, WindowOrigin::Carry(n));
                }
            }
            4 => {
                let origin = match next(3) {
                    0 => WindowOrigin::Real,
                    1 => WindowOrigin::Foreign,
                    _ => WindowOrigin::Unknown,
                };
                book.window_key(key, next(2) == 0, origin);
            }
            5 => {
                let map = match next(3) {
                    0 => None,
                    1 => Some(KeyMap::default()),
                    _ => Some(KeyMap::pressed(&[key])),
                };
                book.sample(map.as_ref());
            }
            6 | 7 => pump(&mut book),
            8 if next(50) == 0 => book.owner_lost(),
            _ => {}
        }
        assert!(book.carries.len() <= CARRY_LIMIT);
        assert!(book.open.len() <= keys.len());
        for (id, press) in &book.presses {
            let refs = book.carries.iter().filter(|(_, p)| *p == Some(*id)).count();
            assert_eq!(press.carries as usize, refs, "운반 참조 수");
            assert!(press.open || refs > 0, "닫혔고 참조 없는 기록");
            let Slot::Shared(keycode) = press.slot else {
                panic!("Linux 누름은 창 단위 색인");
            };
            assert_eq!(press.open, book.open.get(&keycode) == Some(id), "색인");
        }
    }
}

/// 창으로 보낼 GTK 뗌은 그 누름의 다른 운반이 남지 않았어도(down 운반이 이미 도착함) 송신 결과까지 기록을 남긴다.
/// 보냈으면 그 뗌 운반이 누름을 가리켜, 도착할 때 그 누름의 결정으로 귀속한 뒤 기록을 지운다. 보내지 못했으면 결과가
/// 나올 때 지운다.
#[test]
fn a_carried_gtk_release_keeps_its_press_until_sent() {
    for sent in [true, false] {
        let mut book = PressBook::default();
        let id = book.gtk_key(B, X, true, false).press.unwrap();
        let down = carry(&mut book, Some(id));
        assert_eq!(book.carry_arrived(down), Some(Decision::Window));
        let up = book.gtk_key(B, X, false, false);
        assert_eq!((up.route, up.press), (StrayRoute::Window, Some(id)));
        assert_eq!(book.records(), 1, "송신 결과를 기다린다");
        let n = book.reserve_carry(up.press).expect("번호");
        book.carry_sent(n, up.press, sent);
        book.send_settled(id);
        if sent {
            assert_eq!(book.records(), 1, "뗌 운반의 참조");
            assert_eq!(
                book.carry_arrived(n),
                Some(Decision::Window),
                "뗌 운반은 그 누름에 귀속"
            );
        } else {
            assert_eq!(book.carry_arrived(n), None, "적지 않은 번호");
        }
        assert_eq!(book.records(), 0, "sent={sent}");
        assert_eq!(
            route(&mut book, C, X, true, true),
            StrayRoute::Page,
            "다음 누름은 새 누름"
        );
    }
}

/// 버림은 그 누름 ID 에만 적는다. 같은 키의 앞 누름이 뗌 송신을 기다리는 사이 뒤 누름이 열려도, 앞 누름의 버림은 뒤
/// 누름의 결정을 바꾸지 않는다.
#[test]
fn a_drop_marks_only_its_own_press() {
    let mut book = PressBook::default();
    let first = book.gtk_key(B, X, true, false).press.unwrap();
    assert_eq!(book.gtk_key(B, X, false, false).press, Some(first));
    let second = book.gtk_key(B, X, true, false).press.unwrap();
    assert_ne!(first, second);
    book.drop_press(first);
    book.send_settled(first);
    assert_eq!(book.decision(second), Some(Decision::Window));
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Window,
        "뒤 누름의 반복"
    );
}

/// 표본 표시는 그 누름 ID 에 남는다. 표시된 앞 누름이 펌프 뒤 새 누름으로 바뀌면 운반 참조로 남은 앞 기록의 표시를 뒤
/// 누름이 물려받지 않아, 다음 펌프 뒤에도 뒤 누름의 누름은 반복이다.
#[test]
fn a_sample_mark_stays_with_its_press() {
    let mut book = PressBook::default();
    let first = book.gtk_key(B, X, true, false).press.unwrap();
    carry(&mut book, Some(first));
    book.sample(Some(&KeyMap::default()));
    pump(&mut book);
    let second = book.gtk_key(B, X, true, false);
    assert!(!second.follows, "표시 뒤 펌프가 끝나 새 누름");
    assert_eq!(book.records(), 2, "앞 기록은 운반 참조로 남는다");
    pump(&mut book);
    assert!(book.holds_window_key(), "뒤 누름은 표시 없음");
    let repeat = book.gtk_key(B, X, true, false);
    assert_eq!(
        (repeat.follows, repeat.press),
        (true, second.press),
        "뒤 누름의 반복"
    );
}

/// 운반이 가리키는 닫힌 누름의 기록은 운반이 도착할 때까지 남고, 도착하면 지운다.
#[test]
fn a_closed_press_lives_until_its_carries_arrive() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    let n = carry(&mut book, Some(id));
    book.drop_press(id);
    assert_eq!(route(&mut book, C, X, false, true), StrayRoute::Drop);
    assert_eq!(book.records(), 1, "운반 참조");
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Swallow,
        "닫힌 뒤 도착"
    );
    assert_eq!(book.records(), 0);
}

/// 보내지 못한 운반은 표에 적지 않는다. 버린 누름에는 번호를 주지 않는다.
#[test]
fn an_unsent_carry_is_not_recorded() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    let n = book.reserve_carry(Some(id)).unwrap();
    book.carry_sent(n, Some(id), false);
    assert!(book.carries.is_empty());
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Pass
    );
    book.drop_press(id);
    assert_eq!(book.reserve_carry(Some(id)), None);
}

/// 운반 표는 상한을 넘으면 가장 오래된 항목을 회수한다. 회수한 번호는 귀속하지 않고, 그 참조가 마지막이던 닫힌
/// 누름은 지운다.
#[test]
fn the_carry_table_reclaims_the_oldest_entry_past_its_limit() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    let oldest = carry(&mut book, Some(id));
    book.drop_press(id);
    book.gtk_key(C, X, false, true);
    for _ in 0..CARRY_LIMIT {
        carry(&mut book, None);
    }
    assert_eq!(book.carries.len(), CARRY_LIMIT);
    assert_eq!(book.records(), 0, "회수한 참조");
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(oldest)),
        WindowKey::Pass
    );
}

/// 운반 번호는 31비트를 넘지 않는다. 다 쓰면 예약하지 못한다.
#[test]
fn carry_numbers_run_out_at_31_bits() {
    assert_eq!(carry_tag(5), 0x8000_0005);
    assert_eq!(carry_of_tag(0x8000_0005), Some(5));
    assert_eq!(carry_of_tag(0x0040_0001), None, "X 자원 ID");
    assert_eq!(carry_of_tag(0), None);
    let book = PressBook::default();
    set_next_carry_number(CARRY_TAG - 1);
    assert_eq!(book.reserve_carry(None), Some(CARRY_TAG - 1));
    assert_eq!(book.reserve_carry(None), None, "고갈");
    assert_eq!(book.reserve_carry(None), None);
    set_next_carry_number(0);
}

/// 서버 키 상태 표본은 눌려 있지 않은 창 누름만 표시한다. 표시한 누름은 그 뒤 시작한 GTK 펌프가 끝날 때까지
/// 눌린 것으로 세고, 그동안의 GTK 누름은 반복이다. 펌프가 끝나면 다음 누름이 새 누름을 연다. 페이지 누름은 표시하지
/// 않고, 눌려 있는 버린 누름은 그대로다.
#[test]
fn a_sample_lets_the_next_press_replace_a_window_press_after_a_pump() {
    const Z: u16 = 30;
    const W: u16 = 31;
    let mut book = PressBook::default();
    let x = book.gtk_key(B, X, true, false).press.unwrap();
    book.gtk_key(B, Y, true, false);
    book.gtk_key(B, Z, true, true);
    let w = book.gtk_key(B, W, true, false).press.unwrap();
    book.drop_press(w);
    book.sample(Some(&KeyMap::pressed(&[Y, W])));
    assert!(book.holds_window_key() && book.awaits_gtk_pump());
    let repeat = book.gtk_key(C, X, true, true);
    assert_eq!(
        (repeat.route, repeat.press),
        (StrayRoute::Window, Some(x)),
        "펌프 전 반복"
    );
    pump(&mut book);
    assert!(book.holds_window_key(), "Y 는 눌려 있다");
    assert!(!book.awaits_gtk_pump());
    let next = book.gtk_key(C, X, true, true);
    assert_eq!(
        (next.route, next.follows),
        (StrayRoute::Page, false),
        "펌프 뒤 새 누름"
    );
    assert_ne!(next.press, Some(x));
    assert_eq!(
        route(&mut book, B, Z, true, false),
        StrayRoute::Page,
        "페이지 누름"
    );
    assert_eq!(
        route(&mut book, B, W, true, true),
        StrayRoute::Drop,
        "버린 누름"
    );
}

/// 표본 전에 시작한 펌프의 끝은 세지 않는다. 표본으로 뗀 것이 보인 누름의 늦은 뗌도 창으로 간다.
#[test]
fn a_sample_waits_for_a_pump_begun_after_it() {
    let mut book = PressBook::default();
    book.gtk_key(B, X, true, false);
    book.begin_gtk_pump();
    book.sample(Some(&KeyMap::default()));
    book.end_gtk_pump();
    assert!(book.holds_window_key(), "표본 전에 시작한 펌프");
    book.begin_gtk_pump();
    assert!(book.holds_window_key(), "펌프 중");
    book.end_gtk_pump();
    assert!(!book.holds_window_key() && !book.awaits_gtk_pump());
    assert_eq!(
        route(&mut book, C, X, false, true),
        StrayRoute::Window,
        "늦은 뗌"
    );
}

/// 조회 실패 표본은 모든 창 누름을 표시한다. 먼저 생긴 표시를 둔다.
#[test]
fn a_failed_lookup_marks_every_window_press() {
    let mut book = PressBook::default();
    book.gtk_key(B, X, true, false);
    book.sample(None);
    pump(&mut book);
    book.sample(Some(&KeyMap::pressed(&[X])));
    assert!(!book.holds_window_key(), "앞 표시");
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Page);
}

/// 표본으로 뗀 것이 보이고 펌프가 끝난 누름에 실제 창 누름이 오면 그 누름을 닫고 장부에 적지 않는다. 펌프 전이면
/// 반복이다.
#[test]
fn a_real_window_press_replaces_a_sampled_press_after_a_pump() {
    let mut book = PressBook::default();
    let id = book.gtk_key(B, X, true, false).press.unwrap();
    book.sample(Some(&KeyMap::default()));
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Real),
        WindowKey::Pass
    );
    assert_eq!(book.decision(id), Some(Decision::Window), "펌프 전 반복");
    pump(&mut book);
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Real),
        WindowKey::Pass
    );
    assert_eq!(book.records(), 0, "닫았다");
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Page);
}

/// 창이 OS 키 소유를 잃으면 열린 누름을 모두 닫는다. 운반 참조가 남은 기록은 도착까지 남는다.
#[test]
fn losing_the_window_closes_every_open_press() {
    let mut book = PressBook::default();
    let x = book.gtk_key(B, X, true, false).press.unwrap();
    let n = carry(&mut book, Some(x));
    book.drop_press(x);
    book.gtk_key(B, Y, true, true);
    book.owner_lost();
    assert!(!book.holds_window_key());
    assert_eq!(route(&mut book, B, X, true, true), StrayRoute::Page);
    assert_eq!(route(&mut book, C, Y, true, false), StrayRoute::Window);
    assert_eq!(
        book.window_key(X, true, WindowOrigin::Carry(n)),
        WindowKey::Swallow,
        "도착 순간의 결정"
    );
}

/// 조회 실패 표본은 창 누름에만 표시한다. 버린 누름은 근거 없이 끝내지 않는다.
#[test]
fn book_sample_failure_marks_only_window_presses() {
    let mut book = PressBook::default();
    book.gtk_key(B, X, true, false);
    let y = book.gtk_key(B, Y, true, false).press.unwrap();
    book.drop_press(y);
    book.sample(None);
    assert!(book.needs_sample(), "버린 누름은 성공 표본을 기다린다");
    pump(&mut book);
    assert!(!book.holds_window_key());
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Page,
        "창 누름은 끝났다"
    );
    assert_eq!(
        route(&mut book, C, Y, true, true),
        StrayRoute::Drop,
        "버린 누름은 남는다"
    );
}

/// 성공 표본이 뗀 것으로 보인 버린 누름은 그 뒤 시작한 GTK 펌프가 끝나면 끝난다: 같은 키의 다음 누름은 새로
/// 판정한다. 그 펌프 전의 누름은 반복이라 버린다. 눌려 있으면 표시하지 않는다.
#[test]
fn book_sample_success_ends_a_dropped_press() {
    let mut book = PressBook::default();
    let x = book.gtk_key(B, X, true, false).press.unwrap();
    book.drop_press(x);
    book.sample(Some(&KeyMap::pressed(&[X])));
    pump(&mut book);
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Drop,
        "눌려 있다"
    );
    book.sample(Some(&KeyMap::default()));
    assert!(!book.needs_sample());
    assert_eq!(
        route(&mut book, C, X, true, true),
        StrayRoute::Drop,
        "펌프 전 반복"
    );
    pump(&mut book);
    let next = book.gtk_key(C, X, true, true);
    assert_eq!(
        (next.route, next.follows),
        (StrayRoute::Page, false),
        "새 누름"
    );
    assert_ne!(next.press, Some(x));
}

/// 표본으로 뗀 것이 보인 버린 누름은 표시 뒤 시작한 펌프를 기다린다: 그동안 펌프 앞 GDK 동기화와 폴링이 이어지고,
/// 표시 전에 시작한 펌프의 끝은 세지 않는다. 미룸(창 누름만)에는 세지 않는다.
#[test]
fn book_dropped_press_waits_for_a_synced_pump() {
    let mut book = PressBook::default();
    let x = book.gtk_key(B, X, true, false).press.unwrap();
    book.drop_press(x);
    book.begin_gtk_pump();
    book.sample(Some(&KeyMap::default()));
    assert!(book.awaits_gtk_pump() && book.wakes());
    assert!(!book.holds_window_key(), "버린 누름은 미루지 않는다");
    book.end_gtk_pump();
    assert!(book.awaits_gtk_pump(), "표시 전에 시작한 펌프");
    pump(&mut book);
    assert!(!book.awaits_gtk_pump() && !book.wakes());
}

/// 표시한 창 누름은 표시 뒤 시작한 펌프가 끝나면 열려 있어도 미룸에 세지 않고, 폴링도 깨우지 않는다.
#[test]
fn a_marked_window_press_after_its_pump_is_not_held() {
    let mut book = PressBook::default();
    book.gtk_key(B, X, true, false);
    assert!(book.holds_window_key() && book.needs_sample() && book.wakes());
    book.sample(Some(&KeyMap::default()));
    assert!(book.holds_window_key() && !book.needs_sample() && book.wakes());
    pump(&mut book);
    assert!(!book.holds_window_key() && !book.wakes());
    assert!(book.open.contains_key(&X), "열려 있다");
}

/// 다리: 보내지 못한 누름이 성공 표본을 받기 전까지 폴링을 이어 가고, 그 표본의 펌프가 끝나면 멈춘다. 페이지
/// 누름은 폴링을 깨우지 않는다.
#[test]
fn a_dropped_press_keeps_the_poll_timer_until_sampled() {
    use crate::webview::WebViewKeyBridge;
    use crate::webview::keys::WebViewKeySink;
    let bridge = WebViewKeyBridge::new();
    bridge.set_key_holder(Some(C));
    assert_eq!(bridge.stray_route(C, Y, true), StrayRoute::Page);
    assert!(!bridge.stray_wakes(), "페이지 누름");
    let press = bridge.stray_decision(B, X, true);
    bridge.note_stray_dropped(press.press.unwrap());
    assert!(bridge.stray_wakes() && !bridge.window_key_held());
    bridge.sample_before_pump(|| Some(KeyMap::pressed(&[X])));
    bridge.begin_gtk_pump();
    bridge.end_gtk_pump();
    assert!(bridge.stray_wakes(), "눌려 있다");
    bridge.sample_before_pump(|| Some(KeyMap::default()));
    bridge.begin_gtk_pump();
    bridge.end_gtk_pump();
    assert!(!bridge.stray_wakes());
}

/// 다리: 펌프 앞 표본은 표본을 기다리는 누름이 있을 때만 키 상태를 묻는다. 버린 누름 하나만 있어도 묻는다(창 누름이
/// 없어 주기 판정 경로의 표본이 오지 않는다).
#[test]
fn a_dropped_press_alone_is_sampled_at_the_pump() {
    use crate::webview::WebViewKeyBridge;
    use crate::webview::keys::WebViewKeySink;
    let bridge = WebViewKeyBridge::new();
    let asked = std::cell::Cell::new(0);
    let ask = || {
        asked.set(asked.get() + 1);
        Some(KeyMap::default())
    };
    bridge.sample_before_pump(ask);
    assert_eq!(asked.get(), 0, "열린 누름 없음");
    let press = bridge.stray_decision(B, X, true);
    bridge.note_stray_dropped(press.press.unwrap());
    bridge.sample_before_pump(ask);
    assert_eq!(asked.get(), 1);
    bridge.sample_before_pump(ask);
    assert_eq!(asked.get(), 1, "이미 표시");
    bridge.begin_gtk_pump();
    bridge.end_gtk_pump();
    assert_eq!(
        bridge.stray_route(C, X, true),
        StrayRoute::Window,
        "새 판정"
    );
}

/// 다리: 창의 마지막 WebView 가 사라지면 열린 누름을 모두 닫는다. 대기할 것이 남지 않는다.
#[test]
fn the_last_webview_gone_closes_the_open_presses() {
    use crate::webview::WebViewKeyBridge;
    use crate::webview::keys::WebViewKeySink;
    let bridge = WebViewKeyBridge::new();
    bridge.stray_decision(B, X, true);
    let y = bridge.stray_decision(B, Y, true);
    bridge.note_stray_dropped(y.press.unwrap());
    assert!(bridge.window_key_held() && bridge.stray_wakes());
    bridge.webviews_gone();
    assert!(!bridge.window_key_held() && !bridge.stray_wakes());
    assert_eq!(
        bridge.stray_route(C, Y, true),
        StrayRoute::Window,
        "새 판정"
    );
}

/// D-1: 보내지 못한 누름은 X 서버가 그 키를 뗀 것으로 보인 표본과 그 뒤 GTK 펌프로 끝난다. 그 키의 다음 실제
/// 누름을 버리지 않는다. develop 은 뗌·소유 상실 전까지 버렸다.
#[test]
fn a_dropped_press_ends_when_the_server_shows_the_key_up() {
    use crate::webview::WebViewKeyBridge;
    use crate::webview::keys::WebViewKeySink;
    let bridge = WebViewKeyBridge::new();
    let press = bridge.stray_decision(B, X, true);
    bridge.note_stray_dropped(press.press.unwrap());
    assert_eq!(bridge.stray_route(B, X, true), StrayRoute::Drop, "반복");
    bridge.settle_window_keys(Some(KeyMap::default()));
    bridge.begin_gtk_pump();
    bridge.end_gtk_pump();
    assert_eq!(
        bridge.stray_route(B, X, true),
        StrayRoute::Window,
        "다음 누름"
    );
}

/// Windows·macOS 물리 키(장부 색인 값).
const K: u64 = 0x1_0021;

/// 반복 표시 없는 down 은 그 view 에서 같은 키의 열린 누름을 닫고 새 누름을 연다. 앞 누름은 결과가 올 때까지 기록이
/// 남고, 그 결과는 새 누름의 결정을 바꾸지 않는다. 대조: 반복 표시 있는 down 은 새 누름을 열지 않고 열린 누름을 본다.
#[test]
fn book_native_new_down_supersedes_the_open_press() {
    let mut book = PressBook::default();
    let first = book.native_forwarded(1, B, K);
    assert_eq!(book.native_open(B, K), Some((first, Decision::Pending(B))));
    let second = book.native_decided(B, K, false);
    assert_ne!(first, second);
    assert_eq!(book.native_open(B, K), Some((second, Decision::Acted(B))));
    assert_eq!(book.records(), 2, "앞 누름은 결과를 기다린다");
    book.forward_settled(1, true);
    assert_eq!(book.native_open(B, K), Some((second, Decision::Acted(B))));
    assert_eq!(book.records(), 1, "결과가 온 닫힌 누름은 지운다");
    assert_eq!(
        book.native_released(B, K),
        Some((second, Decision::Acted(B)))
    );
    assert_eq!(book.native_open(B, K), None);
    assert_eq!(book.records(), 0);
}

/// 닫힌 누름은 결과를 기다려 기록이 남아도 view 색인에서 빠진다: 뗌, 같은 키의 새 down, view 철거 모두. 그래서
/// 그 view 의 반복과 뗌은 닫힌 누름을 다시 찾지 않는다. 대조: 닫히기 전에는 색인이 그 누름을 가리킨다.
#[test]
fn a_closed_native_press_leaves_the_view_index() {
    for close in ["release", "new down", "retire"] {
        let mut book = PressBook::default();
        let press = book.native_forwarded(1, B, K);
        assert_eq!(book.views.get(&(B, K)), Some(&press));
        match close {
            "release" => assert_eq!(book.native_released(B, K).map(|(p, _)| p), Some(press)),
            "new down" => {
                book.native_decided(B, K, true);
            }
            _ => book.view_retired(B),
        }
        assert!(
            !book.views.values().any(|p| *p == press),
            "{close}: 닫힌 누름이 색인에 남았다"
        );
        if close != "retire" {
            assert_eq!(
                book.decision(press),
                Some(Decision::Pending(B)),
                "{close}: 결과를 기다리는 기록은 남는다"
            );
        }
        assert_ne!(
            book.native_open(B, K).map(|(p, _)| p),
            Some(press),
            "{close}"
        );
        assert_eq!(book.native_released(B, K + 1), None);
    }
}

/// host 결과가 결과를 기다리던 누름의 결정이 된다: 넘김은 `Page`, 처리는 `Acted`. 결과 전에 뗀 누름은 닫힌 채 결과를
/// 받고 지워진다.
#[test]
fn book_native_results_become_the_decision() {
    let mut book = PressBook::default();
    let passed = book.native_forwarded(1, B, K);
    let acted = book.native_forwarded(2, B, K + 1);
    book.forward_settled(1, true);
    book.forward_settled(2, false);
    assert_eq!(book.native_open(B, K), Some((passed, Decision::Page(B))));
    assert_eq!(
        book.native_open(B, K + 1),
        Some((acted, Decision::Acted(B)))
    );
    let released = book.native_forwarded(3, B, K + 2);
    assert_eq!(
        book.native_released(B, K + 2),
        Some((released, Decision::Pending(B)))
    );
    assert_eq!(book.records(), 3, "결과를 기다리는 닫힌 누름");
    book.forward_settled(3, true);
    assert_eq!(book.records(), 2);
    assert_eq!(book.forward_refs(), 0);
}

/// 색인은 처음 입구 view 마다 따로다. B 가 가져간 키를 C 에서 새로 눌러도 B 의 누름과 결과는 그대로이고, C 에는 C 의
/// 누름이 열린다. 결과는 각 view 의 순서로 온다: C 의 결과가 먼저 와도 B 의 번호는 건너뛴 번호가 아니다. B 누름의 반복
/// 표시 down 이 C 에 오면 C 에는 열린 누름이 없다(C 의 기존 판정).
#[test]
fn a_new_down_on_c_keeps_b_copy_and_order() {
    let mut book = PressBook::default();
    let on_b = book.native_forwarded(1, B, K);
    assert_eq!(book.native_open(C, K), None, "C 에는 B 의 누름이 없다");
    let on_c = book.native_forwarded(2, C, K);
    book.forward_settled(2, false);
    assert_eq!(book.native_open(B, K), Some((on_b, Decision::Pending(B))));
    assert_eq!(book.forward_refs(), 1, "B 의 번호는 남는다");
    book.forward_settled(1, true);
    assert_eq!(book.native_open(B, K), Some((on_b, Decision::Page(B))));
    assert_eq!(book.native_open(C, K), Some((on_c, Decision::Acted(C))));
}

/// 결과 없이 건너뛴 번호: 한 view 의 뒤 번호 결과가 오면 그보다 앞선 그 view 의 번호는 결과가 오지 않을 번호라 참조를
/// 지운다. 그 누름의 결정은 그대로다(결과를 기다림). 다른 view 의 번호는 그대로다.
#[test]
fn a_later_result_ends_the_skipped_forwards_of_its_view() {
    let mut book = PressBook::default();
    let skipped = book.native_forwarded(1, B, K);
    book.native_released(B, K);
    book.native_forwarded(2, C, K);
    book.native_forwarded(3, B, K + 1);
    book.forward_settled(3, true);
    assert_eq!(book.decision(skipped), None, "닫히고 참조가 없어 지움");
    assert_eq!(book.forward_refs(), 1, "C 의 번호");
    let open = book.native_forwarded(4, B, K);
    book.native_forwarded(5, B, K + 2);
    book.forward_settled(5, false);
    assert_eq!(book.native_open(B, K), Some((open, Decision::Pending(B))));
}

/// view 철거(T19): 그 view 가 넘긴 번호의 참조를 지우고 그 view 의 열린 누름을 닫는다. 늦은 결과는 아무것도 바꾸지
/// 않고, 같은 surface 의 새 view 는 빈 색인에서 시작한다. 다른 view 와 Linux 창 단위 누름은 그대로다.
#[test]
fn book_retired_view_drops_its_forwards_and_index() {
    let mut book = PressBook::default();
    book.native_forwarded(1, B, K);
    let on_c = book.native_forwarded(2, C, K);
    let shared = book.gtk_key(B, X, true, true).press.expect("누름");
    book.forward_bound(3, B, Some(shared), true);
    book.view_retired(B);
    assert_eq!(book.forward_refs(), 1);
    assert_eq!(book.native_open(B, K), None);
    book.forward_settled(1, true);
    assert_eq!(book.native_open(B, K), None, "늦은 결과");
    assert_eq!(book.native_open(C, K), Some((on_c, Decision::Pending(C))));
    assert_eq!(book.decision(shared), Some(Decision::Page(B)));
    assert_eq!(book.records(), 2);
}

/// 사본 상한 퇴출(T20). 첫 down 사본이 밀려나면 그 누름을 버린다: 그 번호와 같은 누름의 다른 번호는 막히고, 다른
/// 누름은 그대로다. Linux 반복 사본이 밀려나면 그 사건만 막고 누름은 그대로라 뒤 반복은 지금처럼 페이지로 간다.
#[test]
fn a_copy_eviction_drops_its_press_or_only_its_event() {
    let mut book = PressBook::default();
    let native = book.native_forwarded(1, B, K);
    book.native_forwarded(2, B, K + 1);
    book.copy_evicted(1);
    assert_eq!(book.decision(native), Some(Decision::Dropped));
    assert!(book.forward_blocked(1));
    assert!(!book.forward_blocked(2));
    book.forward_discarded(1);
    assert_eq!(
        book.native_released(B, K),
        Some((native, Decision::Dropped))
    );

    let down = book.gtk_key(C, X, true, true);
    assert!(down.opened);
    let press = down.press.expect("새 누름");
    book.forward_bound(3, C, Some(press), true);
    let repeat = book.gtk_key(C, X, true, true);
    assert!(!repeat.opened && repeat.follows);
    book.forward_bound(4, C, Some(press), false);
    book.copy_evicted(4);
    assert!(book.forward_blocked(4));
    assert!(!book.forward_blocked(3));
    assert_eq!(book.decision(press), Some(Decision::Page(C)));
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Page);
    book.copy_evicted(3);
    assert_eq!(book.decision(press), Some(Decision::Dropped));
    assert_eq!(route(&mut book, C, X, true, true), StrayRoute::Drop);
}
