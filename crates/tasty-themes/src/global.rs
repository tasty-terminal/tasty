//! 렌더러가 읽는 전역 Theme. 첫 접근 때 Mocha로 초기화한다.
//! 설정 적용과 명시적 변경은 set_theme 또는 mutate_theme를 사용한다.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, RwLock};

use tasty_type_appearance::theme::Theme;

use crate::fallback::mocha_fallback;

/// Global theme instance. Mutable at runtime via [`set_theme`].
static THEME: LazyLock<RwLock<Arc<Theme>>> =
    LazyLock::new(|| RwLock::new(Arc::new(mocha_fallback())));

thread_local! {
    /// [`pin_theme`]이 이 스레드에 고정한 테마.
    static PINNED: RefCell<Option<Arc<Theme>>> = const { RefCell::new(None) };
    /// 이 스레드에 살아 있는 [`ThemePin`]의 수. 0이 되면 [`PINNED`]를 비운다.
    static PIN_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// 렌더 중 poison으로 다시 패닉하지 않도록 값을 복구하고 최초 한 번 로그를 남긴다.
/// mutate_theme의 클로저가 중간에 패닉하면 일부 변경만 적용된 값이 남을 수 있다.
pub(crate) const THEME_WHAT: &str = "the global theme";
pub(crate) static THEME_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 읽은 시점의 테마. 락을 쥐지 않으므로 오래 들고 있어도 쓰기를 막지 않고, 뒤의 쓰기는 이 값을 바꾸지 않는다.
/// `Clone`을 구현하지 않아 `theme().clone()`은 고칠 수 있는 [`Theme`] 사본을 만든다.
#[derive(Debug)]
pub struct ThemeSnapshot(Arc<Theme>);

impl Deref for ThemeSnapshot {
    type Target = Theme;

    fn deref(&self) -> &Theme {
        &self.0
    }
}

/// 현재 테마. 이 스레드가 [`pin_theme`]으로 고정했으면 고정한 테마다. poison이면 남아 있는 값을 복구해 반환한다.
pub fn theme() -> ThemeSnapshot {
    ThemeSnapshot(
        PINNED
            .with_borrow(|pinned| pinned.clone())
            .unwrap_or_else(installed),
    )
}

fn installed() -> Arc<Theme> {
    Arc::clone(&tasty_utils::poison::recover_read(
        THEME.read(),
        THEME_WHAT,
        &THEME_POISON_REPORTED,
    ))
}

/// 반환값이 살아 있는 동안 이 스레드의 [`theme`]이 같은 테마를 돌려준다. egui 호출 한 번(다시 도는 패스 포함) 동안 다른
/// 스레드가 테마를 바꿔도 앞뒤 색이 섞이지 않게 한다. 바뀐 테마는 고정을 푼 뒤부터 보인다. 겹쳐 부르면 처음 고정한
/// 테마를 따르고, 놓는 순서와 상관없이 마지막 고정을 놓을 때 풀린다.
#[must_use = "the theme is pinned only while the returned value is alive"]
pub fn pin_theme() -> ThemePin {
    PINNED.with_borrow_mut(|pinned| {
        pinned.get_or_insert_with(installed);
    });
    PIN_COUNT.set(PIN_COUNT.get() + 1);
    ThemePin {
        _this_thread: PhantomData,
    }
}

/// [`pin_theme`]의 고정. 고정한 스레드에서 풀어야 하므로 다른 스레드로 옮길 수 없다.
pub struct ThemePin {
    _this_thread: PhantomData<*const ()>,
}

impl Drop for ThemePin {
    fn drop(&mut self) {
        let left = PIN_COUNT.get() - 1;
        PIN_COUNT.set(left);
        if left == 0 {
            PINNED.set(None);
        }
    }
}

/// Replace the current theme at runtime. `install_global()` 가 호출.
pub fn set_theme(new_theme: Theme) {
    let mut guard =
        tasty_utils::poison::recover_write(THEME.write(), THEME_WHAT, &THEME_POISON_REPORTED);
    *guard = Arc::new(new_theme);
}

/// 한 쓰기 락 안에서 여러 테마 변경을 처리한다. 이미 읽어 간 [`ThemeSnapshot`]은 바뀌지 않는다.
pub fn mutate_theme(f: impl FnOnce(&mut Theme)) {
    let mut guard =
        tasty_utils::poison::recover_write(THEME.write(), THEME_WHAT, &THEME_POISON_REPORTED);
    f(Arc::make_mut(&mut guard));
}

#[cfg(test)]
mod poison_tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// poison 뒤에도 값을 읽고 쓸 수 있으며 복구 보고 플래그가 설정되는지 확인한다.
    /// 이 검사 뒤에는 전역 락의 poison 상태가 같은 프로세스에 계속 남는다.
    #[test]
    fn a_poisoned_global_theme_still_renders_and_says_so() {
        // 전역 Theme을 바꾸는 다른 시험(plugin 경로의 잉크 재계산)과 직렬화한다.
        let _guard = crate::plugin_defaults::test_guard();
        let before = theme().is_light;

        let panicked = std::thread::spawn(|| {
            let _held = THEME.write().expect("not poisoned yet");
            panic!("poison the global theme");
        })
        .join();
        assert!(panicked.is_err());
        assert!(THEME.read().is_err(), "the theme lock must be poisoned now");

        assert_eq!(theme().is_light, before, "the theme value must survive");
        assert!(
            THEME_POISON_REPORTED.load(Ordering::Relaxed),
            "the poison must have been reported once"
        );

        mutate_theme(|t| t.is_light = !before);
        assert_eq!(
            theme().is_light,
            !before,
            "writes must land on a poisoned lock"
        );
        mutate_theme(|t| t.is_light = before);
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    fn write_from_another_thread(is_light: bool) {
        std::thread::spawn(move || mutate_theme(|t| t.is_light = is_light))
            .join()
            .expect("the writer thread");
    }

    /// 고정한 스레드는 안쪽 고정이 풀린 뒤에도 고정할 때의 테마를 읽고, 다른 스레드는 바뀐 테마를 읽는다. 고정을 풀면
    /// 바뀐 테마가 보인다.
    #[test]
    fn a_pinned_thread_keeps_its_theme_until_the_outer_pin_is_released() {
        let _guard = crate::plugin_defaults::test_guard();
        let before = theme().is_light;

        let pin = pin_theme();
        write_from_another_thread(!before);
        assert_eq!(theme().is_light, before, "pinned");
        drop(pin_theme());
        assert_eq!(theme().is_light, before, "after an inner pin");
        let elsewhere = std::thread::spawn(|| theme().is_light)
            .join()
            .expect("the reader thread");
        assert_eq!(elsewhere, !before, "another thread is not pinned");

        drop(pin);
        assert_eq!(theme().is_light, !before, "released");
        mutate_theme(|t| t.is_light = before);
    }

    /// 겹친 고정 가운데 바깥 것을 먼저 놓아도 안쪽이 살아 있는 동안 고정한 테마를 읽는다.
    #[test]
    fn releasing_the_outer_pin_first_keeps_the_theme_until_the_inner_pin_is_released() {
        let _guard = crate::plugin_defaults::test_guard();
        let before = theme().is_light;

        let outer = pin_theme();
        let inner = pin_theme();
        write_from_another_thread(!before);
        drop(outer);
        let while_inner_lives = theme().is_light;
        drop(inner);
        let released = theme().is_light;
        mutate_theme(|t| t.is_light = before);

        assert_eq!(while_inner_lives, before, "the inner pin is still alive");
        assert_eq!(released, !before, "released");
    }

    /// 그리다가 패닉해도 고정이 남지 않는다.
    #[test]
    fn a_panic_releases_the_pin() {
        let _guard = crate::plugin_defaults::test_guard();
        let before = theme().is_light;
        let panicked = std::panic::catch_unwind(|| {
            let _pin = pin_theme();
            panic!("stop drawing");
        });
        assert!(panicked.is_err());
        mutate_theme(|t| t.is_light = !before);
        assert_eq!(theme().is_light, !before);
        mutate_theme(|t| t.is_light = before);
    }
}
