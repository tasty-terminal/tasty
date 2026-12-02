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
/// 눌린 것으로 세고, 그동안의 GTK 누름은 반복이다. 펌프가 끝나면 다음 누름이 새 누름을 연다. 페이지·버린 누름은
/// 표시하지 않는다.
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
    book.sample(Some(&KeyMap::pressed(&[Y])));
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
