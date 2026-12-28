//! 계정 창 내용: 자리, 키 이동, Tab 순서, 상태별 동작.

use super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};

const COPY: AccountsWindowCopy<'static> = AccountsWindowCopy {
    title: "Accounts",
    empty_title: "none",
    empty_body: "none body",
    loading: "loading",
    stopped_title: "stopped",
    retry: "retry",
    close: "close",
};

struct Window {
    ctx: egui::Context,
    theme: Theme,
    titles: Vec<&'static str>,
    selected: usize,
    page: AccountsPageState<'static>,
    os_close: bool,
    page_focused: bool,
    /// 가운데로 맞추는 가로 줄 안에 그린다.
    in_row: bool,
}

impl Window {
    fn new(titles: &[&'static str]) -> Self {
        let mut window = Self {
            ctx: tasty_egui_theme::new_context(),
            theme: tasty_themes::mocha_fallback(),
            titles: titles.to_vec(),
            selected: 0,
            page: AccountsPageState::Ready,
            os_close: false,
            page_focused: false,
            in_row: false,
        };
        window.frame(Vec::new());
        window
    }

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(760.0, 520.0))
    }

    fn frame(&mut self, events: Vec<Event>) -> AccountsWindowOutput {
        let raw = egui::RawInput {
            screen_rect: Some(Self::rect()),
            events,
            ..Default::default()
        };
        let mut out = AccountsWindowOutput::default();
        let view = AccountsWindow {
            copy: COPY,
            titles: &self.titles,
            selected: self.selected,
            page: self.page,
            os_close: self.os_close,
            list_focused: false,
        };
        let page_focused = &mut self.page_focused;
        let layout = if self.in_row {
            egui::Layout::left_to_right(egui::Align::Center)
        } else {
            egui::Layout::top_down(egui::Align::Min)
        };
        self.ctx
            .run_pass(raw, |ctx| {
                ctx.root_ui(|ui| {
                    ui.with_layout(layout, |ui| {
                        out = accounts_window(ui, &self.theme, Self::rect(), view, |ui, area| {
                            *page_focused = ui
                                .interact(area, ui.scope_id().with("page"), egui::Sense::FOCUSABLE)
                                .has_focus();
                        });
                    });
                });
            })
            .textures_delta
            .clear();
        if let Some(i) = out.picked {
            self.selected = i;
        }
        out
    }

    fn key(&mut self, key: Key) -> AccountsWindowOutput {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }])
    }

    fn click(&mut self, pos: Pos2) -> AccountsWindowOutput {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)])
    }

    /// `n`번째 행의 가운데.
    fn row(&self, n: usize) -> Pos2 {
        let h = self.theme.listctrl_row_min_height().value();
        let top = self.theme.accounts_header_height().value();
        egui::pos2(100.0, top + h * (n as f32 + 0.5))
    }
}

#[test]
fn the_page_area_fills_what_the_header_and_the_list_leave() {
    let mut window = Window::new(&["A", "B"]);
    let area = window.frame(Vec::new()).page.expect("page area");
    let left = page_left(&window.theme).value();
    let top = window.theme.accounts_header_height().value();
    assert_eq!(area.min, egui::pos2(left, top));
    assert_eq!(area.max, Window::rect().max);
    assert_eq!((left, top), (201.0, 48.0));
}

#[test]
fn a_press_on_a_row_picks_it() {
    let mut window = Window::new(&["A", "B"]);
    assert_eq!(window.click(window.row(1)).picked, Some(1));
    assert_eq!(window.click(window.row(1)).picked, None, "already chosen");
}

#[test]
fn the_rows_start_at_the_top_inside_a_centered_row() {
    let mut window = Window::new(&["A", "B"]);
    window.in_row = true;
    window.frame(Vec::new());
    assert_eq!(window.click(window.row(1)).picked, Some(1));
}

#[test]
fn list_keys_choose_as_they_move_and_stop_at_the_ends() {
    let mut window = Window::new(&["A", "B", "C"]);
    assert_eq!(window.key(Key::ArrowDown).picked, None, "no focus yet");
    window.key(Key::Tab);
    assert!(window.frame(Vec::new()).list_has_focus);
    assert_eq!(window.key(Key::ArrowUp).picked, None, "first row");
    assert_eq!(window.key(Key::ArrowDown).picked, Some(1));
    assert_eq!(window.key(Key::End).picked, Some(2));
    assert_eq!(window.key(Key::ArrowDown).picked, None, "last row");
    assert_eq!(window.key(Key::Home).picked, Some(0));
    assert!(window.frame(Vec::new()).list_has_focus, "arrows keep it");
}

/// 목록은 정지점 하나이고, 그다음이 페이지, 머리의 닫기 버튼이다.
#[test]
fn tab_goes_list_page_close() {
    let mut window = Window::new(&["A", "B", "C"]);
    window.key(Key::Tab);
    assert!(window.frame(Vec::new()).list_has_focus);
    window.key(Key::Tab);
    window.frame(Vec::new());
    assert!(window.page_focused);
    window.key(Key::Tab);
    let out = window.frame(Vec::new());
    assert!(!window.page_focused && !out.list_has_focus);
    assert!(window.key(Key::Enter).close);
}

#[test]
fn the_header_button_closes_unless_the_os_has_one() {
    let mut window = Window::new(&[]);
    let at = window.frame(Vec::new()).close_rect.expect("button");
    assert!(window.click(at.center()).close, "closes without a provider");
    window.os_close = true;
    let out = window.click(at.center());
    assert!(!out.close && out.close_rect.is_none());
}

#[test]
fn a_stopped_page_offers_try_again_and_keeps_its_area() {
    let mut window = Window::new(&["A"]);
    window.page = AccountsPageState::Stopped { body: "x stopped" };
    window.key(Key::Tab);
    assert!(window.frame(Vec::new()).page.is_some());
    window.key(Key::Tab);
    assert!(window.key(Key::Enter).retry);
}

#[test]
fn no_provider_leaves_no_page_area() {
    let mut window = Window::new(&[]);
    assert!(window.frame(Vec::new()).page.is_none());
}
