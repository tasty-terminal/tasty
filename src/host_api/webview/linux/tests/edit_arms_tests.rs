//! 확장의 무장 상태(`edit_arms.h`)를 WebKit 없이 돌리는 실행 파일로 확인한다. 실행 파일은 build.rs가
//! 확장과 같은 머리말로 만든다. 입력과 출력 줄의 형식은 `edit_arms_probe.c` 머리 주석에 있다.

use std::io::Write as _;
use std::process::{Command, Stdio};

use super::{ArmKey, REOPEN_SPAN, become_reopen_key, is_reopen_key, reopen_keyval, reopen_state};

const PROBE: &str = concat!(env!("OUT_DIR"), "/tasty-edit-arms-probe");
/// Ctrl+V: WebKitGTK keyCode V와 Ctrl 비트.
const PASTE: &str = "86 1";
/// Ctrl+C.
const COPY: &str = "67 1";

/// 명령 줄을 넣고 출력 줄을 돌려준다.
fn run(lines: &[String]) -> Vec<String> {
    let mut child = Command::new(PROBE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run the edit arm probe");
    let mut input = child.stdin.take().expect("stdin");
    for line in lines {
        writeln!(input, "{line}").expect("write");
    }
    drop(input);
    let out = child.wait_with_output().expect("probe output");
    assert!(out.status.success(), "probe failed: {:?}", out.status);
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn arms(nonces: std::ops::RangeInclusive<u64>, key: &str) -> Vec<String> {
    nonces.map(|n| format!("arm {n} {key}")).collect()
}

fn keys(count: usize, key: &str) -> Vec<String> {
    vec![format!("key {key}"); count]
}

fn count(out: &[String], line: &str) -> usize {
    out.iter().filter(|l| *l == line).count()
}

/// Given 페이지가 멈춘 동안 Paste 70개를 무장했다(64개 대기, 65번째에서 넘침, 뒤 5개 거절),
/// When 재개 뒤 옛 키가 오는 도중에 새 Paste를 무장하고, 그 뒤 UI가 넣은 다시 여는 키가 온다,
/// Then 옛 키와 그 새 키는 어떤 무장도 가져가지 않고, 다시 여는 키 뒤의 새 무장은 자기 키가 가져간다.
#[test]
fn an_overflow_reopens_at_the_reopen_key_behind_every_old_key() {
    let mut script = arms(1..=70, PASTE);
    script.extend(keys(9, PASTE));
    script.push(format!("arm 71 {PASTE}"));
    script.extend(keys(62, PASTE));
    script.push("reopen 1".to_owned());
    script.push(format!("arm 72 {PASTE}"));
    script.extend(keys(1, PASTE));
    let out = run(&script);

    let accepted: Vec<_> = (1..=64).map(|n| format!("arm {n} accepted")).collect();
    assert_eq!(&out[..64], &accepted[..], "64개까지 기다린다");
    for n in 65..=70 {
        assert_eq!(out[n - 1], format!("arm {n} refused 1"), "넘친 뒤 거절");
    }
    assert_eq!(
        out[79], "arm 71 refused 1",
        "닫힌 동안의 새 무장은 거절한다"
    );
    let before_reopen = [&out[70..79], &out[80..142]].concat();
    assert_eq!(
        count(&before_reopen, "key cancelled blocked"),
        71,
        "다시 여는 키 전의 소유 키는 모두 명령 없이 막는다"
    );
    assert_eq!(out[142], "key reopened blocked");
    assert_eq!(out[143], "arm 72 accepted", "다시 연 뒤 새 무장을 받는다");
    assert_eq!(
        out[144], "key taken 72 blocked",
        "새 무장은 자기 키가 가져간다"
    );
    assert_eq!(out.len(), 145);
}

/// 다시 여는 키가 오지 않으면 그 page는 계속 닫혀 있다. 소유 키가 몇 개 지나가도 같다.
#[test]
fn a_page_stays_closed_until_its_reopen_key_arrives() {
    let mut script = arms(1..=65, PASTE);
    script.extend(keys(200, PASTE));
    script.push(format!("arm 66 {PASTE}"));
    let out = run(&script);
    assert_eq!(out[64], "arm 65 refused 1");
    assert_eq!(count(&out, "key cancelled blocked"), 200);
    assert_eq!(
        out.iter().filter(|l| l.starts_with("key reopened")).count(),
        0
    );
    assert_eq!(out.last().map(String::as_str), Some("arm 66 refused 1"));
}

/// 앞선 닫힘의 다시 여는 키가 큐에 남은 채 다시 넘치면, 그 키는 새 닫힘을 열지 않는다. 열린 page에 온
/// 다시 여는 키도 아무 무장도 가져가지 않는다.
#[test]
fn a_reopen_key_of_an_earlier_closure_does_not_reopen_a_later_one() {
    let mut script = arms(1..=65, PASTE);
    script.push("reopen 1".to_owned());
    script.push(format!("arm 66 {PASTE}"));
    script.push("reopen 1".to_owned());
    script.extend(keys(1, PASTE));
    script.extend(arms(67..=131, PASTE));
    script.push("reopen 1".to_owned());
    script.push(format!("arm 132 {PASTE}"));
    script.push("reopen 2".to_owned());
    script.push(format!("arm 133 {PASTE}"));
    let out = run(&script);
    assert_eq!(out[64], "arm 65 refused 1");
    assert_eq!(out[65], "key reopened blocked");
    assert_eq!(out[66], "arm 66 accepted");
    assert_eq!(
        out[67], "key cancelled blocked",
        "열린 page의 다시 여는 키는 막기만 한다"
    );
    assert_eq!(out[68], "key taken 66 blocked");
    assert_eq!(out[133], "arm 131 refused 2", "두 번째 닫힘");
    assert_eq!(
        out[134], "key cancelled blocked",
        "첫 닫힘의 다시 여는 키는 두 번째 닫힘을 열지 않는다"
    );
    assert_eq!(out[135], "arm 132 refused 2");
    assert_eq!(out[136], "key reopened blocked");
    assert_eq!(out[137], "arm 133 accepted");
}

/// 넘치지 않으면 무장은 입력 순서대로 답하고, 맞은 무장보다 앞선 무장(페이지가 멈춘 키)은 버린다.
#[test]
fn arms_are_taken_in_input_order_and_skipped_arms_are_dropped() {
    let script = [
        format!("arm 1 {COPY}"),
        format!("arm 2 {PASTE}"),
        format!("arm 3 {COPY}"),
        format!("key {PASTE}"),
        format!("key {COPY}"),
        format!("key {COPY}"),
        "key 65 1".to_owned(),
    ];
    let out = run(&script);
    assert_eq!(
        out,
        [
            "arm 1 accepted",
            "arm 2 accepted",
            "arm 3 accepted",
            "key taken 2 blocked",
            "key taken 3 blocked",
            "key cancelled blocked",
            "key unclaimed passes",
        ]
    );
}

/// UI가 넣는 다시 여는 키는 확장이 그 회차의 키로 알아보는 키다(keyCode가 없는 사용 영역 문자를 keyIdentifier
/// code point로 맞추고 Ctrl·Shift·Alt·Meta). 다른 회차의 키는 열지 않는다.
#[test]
fn the_reopen_key_the_ui_sends_is_the_key_the_extension_expects() {
    let ui_key = |closure: u32| {
        let keyval = gtk::gdk::keys::Key::from(reopen_keyval(closure));
        let key = ArmKey::from_gdk(keyval, reopen_state()).expect("the reopen key has a key code");
        format!("key {} {}", key.code, key.mods)
    };
    let closed = || arms(1..=65, PASTE);
    for (closure, expected) in [
        (2, "key cancelled blocked"),
        (0, "key cancelled blocked"),
        (1, "key reopened blocked"),
    ] {
        let mut script = closed();
        script.push(ui_key(closure));
        let out = run(&script);
        assert_eq!(
            out.last().map(String::as_str),
            Some(expected),
            "closure {closure}"
        );
    }
}

/// 넘침 회복 때 페이지 capture 처리기는 다시 여는 keydown을 볼 수 있지만, 리스너는 그 keydown의 기본 동작과
/// 이후 전파를 늘 막는다. 지금 회차·지난 회차·닫히지 않은 page·무장이 없는 page 모두 같다. 범위가 필요한 Copy
/// 무장은 범위가 없으면 keydown을 막지 않고, 범위가 필요 없는 무장은 막는다.
#[test]
fn a_reopen_keydown_never_has_a_default_action_or_later_propagation() {
    let mut closed_twice = arms(1..=65, PASTE);
    closed_twice.push("reopen 1".to_owned());
    closed_twice.extend(arms(66..=130, PASTE));
    for (script, expected) in [
        (vec!["reopen 1".to_owned()], "key cancelled blocked"),
        (arms(1..=3, PASTE), "key cancelled blocked"),
        (arms(1..=65, PASTE), "key reopened blocked"),
        (closed_twice.clone(), "key cancelled blocked"),
    ] {
        let mut script = script;
        script.push("reopen 1".to_owned());
        let out = run(&script);
        assert_eq!(out.last().map(String::as_str), Some(expected), "{script:?}");
    }
    closed_twice.push("reopen 2".to_owned());
    let out = run(&closed_twice);
    assert_eq!(out.last().map(String::as_str), Some("key reopened blocked"));

    let out = run(&[
        format!("arm 1 {COPY} range"),
        format!("arm 2 {PASTE}"),
        format!("key {COPY}"),
        format!("key {PASTE}"),
    ]);
    assert_eq!(
        out,
        [
            "arm 1 accepted",
            "arm 2 accepted",
            "key taken 1 passes",
            "key taken 2 blocked",
        ]
    );
}

/// UI가 판정 없이 확장으로 보내는 키는 UI가 넣은 다시 여는 키(X keycode 0, Ctrl·Shift·Alt·Meta)뿐이다. 같은 문자를
/// 내는 실제 키와 수정자가 모자란 키는 평소 판정으로 간다.
#[test]
fn only_the_injected_reopen_key_skips_the_key_judgment() {
    use gtk::gdk::ModifierType as M;
    let keyval = reopen_keyval(1);
    assert!(is_reopen_key(keyval, reopen_state(), 0));
    assert!(is_reopen_key(keyval, reopen_state() | M::LOCK_MASK, 0));
    assert!(is_reopen_key(reopen_keyval(0x0FFF), reopen_state(), 0));
    assert!(!is_reopen_key(keyval, reopen_state(), 38), "실제 키");
    assert!(
        !is_reopen_key(keyval, M::CONTROL_MASK, 0),
        "수정자가 모자람"
    );
    assert!(
        !is_reopen_key(0x0100_0000 | 0xF000, reopen_state(), 0),
        "범위 밖 문자"
    );
    assert!(
        !is_reopen_key(0x0100_0000 | 0xDFFF, reopen_state(), 0),
        "범위 밖 문자"
    );
}

/// UI의 다시 여는 키 code(Rust `REOPEN_BASE`·`REOPEN_SPAN`)와 확장의 code(`edit_arms_reopen_code`)가 회차 0·1·2와
/// 되풀이 경계(SPAN-1·SPAN·SPAN+1)에서 같다.
#[test]
fn the_reopen_code_matches_the_extension_across_the_span() {
    let closures = [0, 1, 2, REOPEN_SPAN - 1, REOPEN_SPAN, REOPEN_SPAN + 1];
    let script: Vec<String> = closures.iter().map(|c| format!("code {c}")).collect();
    let expected: Vec<String> = closures
        .iter()
        .map(|&c| {
            let keyval = gtk::gdk::keys::Key::from(reopen_keyval(c));
            let key =
                ArmKey::from_gdk(keyval, reopen_state()).expect("the reopen key has a key code");
            format!("code {c} {}", key.code)
        })
        .collect();
    assert_eq!(run(&script), expected);
}

/// `send_reopen_key`가 넣는 이벤트는 그 회차의 다시 여는 키다: keyval·수정자 넷·X keycode 0, 수정자 키 아님, 시각은
/// 빌린 누름의 것. UI는 그 키를 판정 없이 넘기고, 확장은 그 회차의 닫힘만 그 키로 다시 연다.
#[test]
fn the_injected_event_is_the_reopen_key_of_its_closure() {
    use gtk::gdk;
    for closure in [1, 2] {
        // SAFETY: 정수와 포인터만 든 C 구조체라 0으로 채운 값도 올바르다. 포인터는 읽지 않는다.
        let mut key: gdk::ffi::GdkEventKey = unsafe { std::mem::zeroed() };
        // 실제 Ctrl+V 누름처럼 정수 필드만 채운다.
        key.type_ = gdk::ffi::GDK_KEY_PRESS;
        key.keyval = 0x76;
        key.state = gdk::ModifierType::CONTROL_MASK.bits();
        key.hardware_keycode = 55;
        key.time = 1234;
        become_reopen_key(&mut key, closure);
        let state = gdk::ModifierType::from_bits_truncate(key.state);
        assert_eq!(key.keyval, reopen_keyval(closure));
        assert_eq!(state, reopen_state());
        assert_eq!(key.hardware_keycode, 0);
        assert_eq!(key.is_modifier, 0);
        assert_eq!(key.type_, gdk::ffi::GDK_KEY_PRESS, "누름은 누름으로 남는다");
        assert_eq!(key.time, 1234, "시각은 빌린 누름의 것");
        assert!(is_reopen_key(key.keyval, state, key.hardware_keycode));
        let arm = ArmKey::from_gdk(gdk::keys::Key::from(key.keyval), state)
            .expect("the reopen key has a key code");
        let mut script = arms(1..=65, PASTE);
        script.push(format!("key {} {}", arm.code, arm.mods));
        let expected = if closure == 1 {
            "key reopened blocked"
        } else {
            "key cancelled blocked"
        };
        assert_eq!(
            run(&script).last().map(String::as_str),
            Some(expected),
            "closure {closure}"
        );
    }
}

#[test]
fn a_paste_without_an_editor_passes_the_original_press() {
    let result = run(&["arm 12 86 1 editor".to_owned(), "key 86 1".to_owned()]);
    assert_eq!(result, ["arm 12 accepted", "key taken 12 passes"]);
}
