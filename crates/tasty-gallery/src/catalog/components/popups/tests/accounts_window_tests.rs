//! 계정 창 견본이 정본의 크기와 상태를 그리는지 본다.

use super::*;
use crate::catalog::components::primitives::painted::paint;

fn drawn(sample: Sample<'_>) -> (AccountsWindowOutput, Vec<String>) {
    let th = crate::host_shell::latte_theme();
    let mut out = None;
    let painted = paint(|ui| out = Some(window(ui, &th, sample)));
    let texts = painted.texts.iter().map(|t| t.text.clone()).collect();
    (out.expect("drawn"), texts)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t == wanted)
}

#[test]
fn the_default_window_lists_both_pages_and_leaves_the_rest_to_the_page() {
    let th = crate::host_shell::latte_theme();
    let (out, texts) = drawn(Sample::new("t"));
    for title in PROVIDERS {
        assert!(has(&texts, title), "{title} in {texts:?}");
    }
    let page = out.page.expect("a page area");
    let whole = size(&th, false);
    assert_eq!(
        page.width(),
        whole.x - th.accounts_list_width().value() - th.border_width.value()
    );
    assert_eq!(page.height(), whole.y - th.accounts_header_height().value());
    assert!(out.close_rect.is_some());
}

#[test]
fn the_smallest_window_leaves_the_page_440() {
    let (out, _) = drawn(Sample {
        min: true,
        titles: &MANY,
        ..Sample::new("t")
    });
    assert_eq!(out.page.expect("a page area").width(), 440.0);
}

#[test]
fn each_state_draws_its_own_words() {
    let (out, texts) = drawn(Sample {
        titles: &[],
        ..Sample::new("t")
    });
    assert!(out.page.is_none());
    assert!(has(&texts, t_lang("en", "accounts_window.empty_title")));

    let (_, texts) = drawn(Sample {
        state: State::Loading,
        ..Sample::new("t")
    });
    assert!(has(&texts, t_lang("en", "accounts_window.loading")));

    let (_, texts) = drawn(Sample {
        state: State::Stopped,
        ..Sample::new("t")
    });
    assert!(has(&texts, t_lang("en", "accounts_window.stopped_title")));
    assert!(has(&texts, t_lang("en", "accounts_window.retry")));
    assert!(has(&texts, PROVIDERS[0]), "the row stays: {texts:?}");
}

#[test]
fn an_os_close_button_removes_the_header_one() {
    let (out, _) = drawn(Sample {
        os_close: true,
        ..Sample::new("t")
    });
    assert!(out.close_rect.is_none());
}
