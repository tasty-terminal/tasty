//! 전역 테마를 읽는 쪽이 값을 쥐고 있어도 다른 스레드의 쓰기와 서로 기다리지 않는지 확인한다.
//! 실패하면 전역 락이 풀리지 않으므로 같은 프로세스에 다른 시험을 두지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use tasty_themes::{mutate_theme, theme};

/// 읽는 스레드가 첫 값을 쥔 채 쓰기가 끝날 때까지 다시 읽는다. 읽기가 쓰기를 막으면 둘 다 끝나지 않는다.
#[test]
fn reading_again_while_another_thread_writes_does_not_deadlock() {
    let (finished, result) = mpsc::channel();
    std::thread::spawn(move || {
        let held = theme();
        let before = held.is_light;
        let written = Arc::new(AtomicBool::new(false));
        let writer = std::thread::spawn({
            let written = Arc::clone(&written);
            move || {
                mutate_theme(|t| t.is_light = !before);
                written.store(true, Ordering::Release);
            }
        });
        while !written.load(Ordering::Acquire) {
            std::hint::black_box(theme().is_light);
            std::thread::yield_now();
        }
        writer.join().expect("the writer thread");
        finished
            .send((before, held.is_light, theme().is_light))
            .expect("the test is waiting");
    });

    let (before, held, after) = result
        .recv_timeout(Duration::from_secs(20))
        .expect("reading the theme again and writing it wait for each other");
    assert_eq!(held, before, "a value already read must not change");
    assert_eq!(after, !before, "a later read must see the write");
}
