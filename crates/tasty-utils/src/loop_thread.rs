//! 메인 루프 스레드에서 오래 걸릴 수 있는 일을 기다리지 않게 하는 실행 중 단언.
//!
//! 창 이벤트 루프, 창이 쉬는 동안 세션을 넘겨받는 스레드, 헤드리스 메인 루프가 시작할 때 자신을
//! 표시한다. 외부 프로그램·크기가 정해지지 않은 파일 일처럼 끝나는 시간을 정할 수 없는 일을 하는
//! 함수는 첫머리에서 [`assert_may_wait`]를 부른다. 규칙은 `docs/dev-guide/main-loop-waits.md`에 있다.

thread_local! {
    static IS_LOOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 지금 스레드를 메인 루프 스레드로 표시한다. 되돌리지 않는다.
pub fn mark() {
    IS_LOOP.with(|flag| flag.set(true));
}

/// 지금 스레드가 메인 루프 스레드로 표시됐는가.
pub fn is_marked() -> bool {
    IS_LOOP.with(|flag| flag.get())
}

/// `what`은 끝나는 시간을 정할 수 없는 일이다. 표시한 스레드에서 부르면 오류 로그를 남기고 debug
/// 빌드에서는 panic한다. 그 경로가 실제로 실행돼야 잡힌다.
#[track_caller]
pub fn assert_may_wait(what: &'static str) {
    if is_marked() {
        tracing::error!(
            what,
            "a main loop thread started work that has no time bound"
        );
        debug_assert!(false, "{what} on a main loop thread");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_marked_thread_may_not_wait() {
        assert_may_wait("work");
        let marked = std::thread::spawn(|| {
            mark();
            assert_may_wait("work");
        })
        .join();
        assert_eq!(marked.is_err(), cfg!(debug_assertions));
        assert!(!is_marked(), "the mark leaked to another thread");
    }
}
