//! 계정 창의 정렬·선택 유지·상태별 그리기와 페이지 입력.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2};
use tasty_plugin_protocol::{FocusExitWire, PopupSetContextParams, RawInputEventWire};

use super::*;
use crate::app::plugins::plugin_display::PluginDisplay;

fn row(plugin: &str, title: &str) -> AccountPageRow {
    AccountPageRow {
        key: AccountPageKey {
            plugin: plugin.into(),
            page: "main".into(),
        },
        title: title.into(),
        plugin_name: format!("Name of {plugin}"),
        popup: "accounts".into(),
    }
}

fn rows(plugins: &[&str]) -> Vec<AccountPageRow> {
    plugins.iter().map(|p| row(p, p)).collect()
}

fn page(instance: u64) -> PageSlot {
    PageSlot::Open(Box::new(MeshPage::new(instance, "a".into())))
}

/// 첫 프레임을 받은 페이지. 버퍼는 없어도 자리와 입력은 같다.
fn shown_page(instance: u64) -> PageSlot {
    let manager = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let mut page = MeshPage::new(instance, "a".into());
    page.set_frame(PluginDisplay::new(&manager).retain_frame(
        &tasty_host_plugin::EguiMeshFrame {
            plugin_id: "a".into(),
            buffer_id: tasty_plugin_protocol::SharedBufferId(1),
            generation: 1,
            frame_seq: 1,
            full_textures: true,
            byte_len: 0,
            ime_cursor: None,
            banner_body_cut: None,
        },
        "a",
    ));
    PageSlot::Open(Box::new(page))
}

fn selected(state: &AccountsState) -> Option<&str> {
    state.selected_row().map(|row| row.key.plugin.as_str())
}

#[test]
fn rows_sort_by_title_then_plugin() {
    let mut rows = vec![row("c", "B"), row("b", "A"), row("a", "B")];
    sort_rows(&mut rows);
    let order: Vec<_> = rows.iter().map(|r| r.key.plugin.as_str()).collect();
    assert_eq!(order, ["b", "a", "c"]);
}

#[test]
fn reopening_selects_the_last_page_or_the_first() {
    let last = |plugin: &str| row(plugin, "").key;
    let state = AccountsState::new(rows(&["a", "b"]), Some(&last("b")));
    assert_eq!(selected(&state), Some("b"));
    let state = AccountsState::new(rows(&["a", "b"]), Some(&last("gone")));
    assert_eq!(selected(&state), Some("a"));
}

/// 고른 페이지가 사라지면 그 자리로 온 다음 페이지, 마지막이었으면 앞 페이지를 고르고 옛 본문을 돌려준다.
#[test]
fn a_removed_selection_moves_to_its_neighbour() {
    let mut state = AccountsState::new(rows(&["a", "b", "c"]), Some(&row("b", "").key));
    state.slot = page(1);
    let change = state.set_rows(rows(&["a", "c"]));
    assert!(change.changed);
    assert_eq!(change.closed.map(|p| p.instance()), Some(1));
    assert_eq!(selected(&state), Some("c"));

    state.slot = page(2);
    let change = state.set_rows(rows(&["a"]));
    assert_eq!(change.closed.map(|p| p.instance()), Some(2));
    assert_eq!(selected(&state), Some("a"));

    state.slot = page(3);
    let change = state.set_rows(Vec::new());
    assert_eq!(change.closed.map(|p| p.instance()), Some(3));
    assert_eq!(selected(&state), None);
}

/// 다른 줄이 늘고 줄어도 보던 페이지의 본문은 그대로다. 멈춘 페이지도 멈춘 채다.
#[test]
fn an_unrelated_change_keeps_the_page() {
    let mut state = AccountsState::new(rows(&["b"]), None);
    state.slot = page(1);
    let change = state.set_rows(rows(&["a", "b"]));
    assert!(change.changed && change.closed.is_none());
    assert_eq!(selected(&state), Some("b"));
    assert_eq!(state.page().map(MeshPage::instance), Some(1));
    assert!(!state.set_rows(rows(&["a", "b"])).changed);

    state.slot = PageSlot::Stopped;
    state.set_rows(rows(&["b"]));
    assert!(matches!(state.slot, PageSlot::Stopped));
}

#[test]
fn picking_another_page_hands_back_the_old_one() {
    let mut state = AccountsState::new(rows(&["a", "b"]), None);
    state.slot = page(1);
    assert!(state.pick(0).is_none());
    assert_eq!(state.pick(1).map(|p| p.instance()), Some(1));
    assert!(matches!(state.slot, PageSlot::Unopened));
}

struct Window {
    ctx: egui::Context,
    state: AccountsState,
    os_close: bool,
}

impl Window {
    fn new(rows: Vec<AccountPageRow>, slot: PageSlot) -> Self {
        crate::i18n::init("en");
        let mut state = AccountsState::new(rows, None);
        state.slot = slot;
        Self {
            ctx: tasty_egui_theme::new_context(),
            state,
            os_close: false,
        }
    }

    fn page_focused(&self) -> bool {
        crate::plugin_bridge::popup_render::page::page_has_focus(&self.ctx)
    }

    /// 페이지가 끝을 지났다고 알린 뒤 egui 가 이동을 마치는 두 패스.
    fn leave(&mut self, exit: FocusExitWire) {
        self.state.page_mut().expect("an open page").leave(exit);
        self.pass(Vec::new());
        self.pass(Vec::new());
    }

    fn pass(&mut self, events: Vec<Event>) -> AccountsPanelOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 520.0))),
            events,
            ..Default::default()
        };
        let mut result = AccountsPanelOutput::default();
        self.ctx
            .run_pass(input, |ctx| {
                let out = draw_accounts_panel(ctx, &mut self.state, self.os_close);
                let context = result.context.take().or(out.context.clone());
                result = AccountsPanelOutput { context, ..out };
            })
            .textures_delta
            .clear();
        result
    }

    /// 이 창의 페이지 영역 안 한 점.
    fn inside(&self) -> Pos2 {
        pos2(600.0, 300.0)
    }
}

fn click(pos: Pos2) -> Vec<Event> {
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    vec![Event::PointerMoved(pos), button(true), button(false)]
}

fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn sent(context: &Option<PopupSetContextParams>) -> Vec<RawInputEventWire> {
    context
        .as_ref()
        .map(|c| c.raw_input.events.clone())
        .unwrap_or_default()
}

/// 첫 프레임 전에도 크기와 테마는 보내야 플러그인이 그린다. 그동안의 입력은 보내지 않는다.
#[test]
fn a_loading_page_gets_its_size_but_no_input() {
    let mut window = Window::new(rows(&["a", "b"]), page(7));
    let first = window.pass(Vec::new());
    let context = first.context.expect("the first context");
    assert_eq!(context.instance_id, 7);
    assert!(context.width_px < 760 && context.height_px < 520);
    assert!(first.region.is_none(), "nothing to compose yet");
    let inside = window.inside();
    let mut events = click(inside);
    events.push(Event::Text("x".into()));
    assert_eq!(sent(&window.pass(events).context), Vec::new());
}

/// 페이지를 누르기 전의 키와 목록의 화살표는 페이지에 가지 않는다. 누른 뒤의 키·글자는 페이지에만 간다.
#[test]
fn keys_reach_the_page_only_while_it_has_the_focus() {
    let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
    window.pass(Vec::new());
    let before = window.pass(vec![key(Key::A), Event::Text("a".into())]);
    assert_eq!(sent(&before.context), Vec::new());

    let inside = window.inside();
    window.pass(click(inside));
    let typed = window.pass(vec![key(Key::ArrowDown), Event::Text("a".into())]);
    let events = sent(&typed.context);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RawInputEventWire::Text { text } if text == "a")),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RawInputEventWire::Key { key, .. } if key == "Down")),
        "{events:?}"
    );
    assert_eq!(typed.picked, None, "the list must not move");
}

/// 목록을 누르면 그 줄을 고르고, 그 누름과 뒤의 키는 페이지에 가지 않는다.
#[test]
fn the_list_keeps_its_own_input() {
    let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
    window.pass(Vec::new());
    let inside = window.inside();
    window.pass(click(inside));
    let second_row = pos2(60.0, 48.0 + 45.0);
    let out = window.pass(click(second_row));
    assert_eq!(out.picked, Some(1));
    let events = sent(&out.context);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, RawInputEventWire::PointerButton { .. })),
        "{events:?}"
    );
    let out = window.pass(vec![Event::Text("a".into())]);
    assert_eq!(sent(&out.context), Vec::new());
}

fn tab(shift: bool) -> Event {
    Event::Key {
        key: Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Modifiers::NONE
        },
    }
}

/// 페이지로 간 Tab 누름의 Shift.
fn sent_tabs(out: &AccountsPanelOutput) -> Vec<bool> {
    sent(&out.context)
        .iter()
        .filter_map(|e| match e {
            RawInputEventWire::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if key == "Tab" => Some(modifiers.shift),
            _ => None,
        })
        .collect()
}

/// 페이지가 끝을 알리기 전에는 Tab 이 페이지에만 가고, 알리면 앞은 닫기 버튼, 뒤는 목록이 포커스를 받는다.
#[test]
fn an_exit_moves_to_the_close_button_or_the_list() {
    let focused = || {
        let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
        window.pass(Vec::new());
        let inside = window.inside();
        window.pass(click(inside));
        window.pass(Vec::new());
        assert_eq!(sent_tabs(&window.pass(vec![tab(false)])), [false]);
        assert!(window.page_focused());
        window
    };
    let mut window = focused();
    window.leave(FocusExitWire::Forward);
    assert!(!window.page_focused());
    assert!(window.pass(vec![key(Key::Enter)]).close);

    let mut window = focused();
    window.leave(FocusExitWire::Backward);
    assert!(!window.page_focused());
    assert_eq!(window.pass(vec![key(Key::ArrowDown)]).picked, Some(1));

    // 머리에 닫기 버튼이 없으면 앞으로 나가도 목록이다.
    let mut window = focused();
    window.os_close = true;
    window.leave(FocusExitWire::Forward);
    assert!(!window.page_focused());
    assert_eq!(window.pass(vec![key(Key::ArrowDown)]).picked, Some(1));
}

/// 목록에서 Tab, 닫기 버튼에서 Shift+Tab 으로 들어온 페이지는 그 Tab 을 한 번 받는다.
#[test]
fn entering_by_tab_hands_the_tab_to_the_page() {
    let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
    window.pass(Vec::new());
    // 목록, 페이지 순서다.
    let mut tabs = sent_tabs(&window.pass(vec![tab(false)]));
    assert!(!window.page_focused());
    window.pass(Vec::new());
    tabs.extend(sent_tabs(&window.pass(vec![tab(false)])));
    tabs.extend(sent_tabs(&window.pass(Vec::new())));
    assert!(window.page_focused());
    assert_eq!(tabs, [false]);

    window.leave(FocusExitWire::Forward);
    let mut tabs = sent_tabs(&window.pass(vec![tab(true)]));
    tabs.extend(sent_tabs(&window.pass(Vec::new())));
    tabs.extend(sent_tabs(&window.pass(Vec::new())));
    assert!(window.page_focused());
    assert_eq!(tabs, [true]);
}

/// Tab 을 누른 채 페이지를 나가면 반복은 창에서만 돌고, 뗌은 누름을 받은 페이지로 간다.
#[test]
fn a_held_tab_stops_reaching_the_page_once_it_is_left() {
    let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
    window.pass(Vec::new());
    let inside = window.inside();
    window.pass(click(inside));
    window.pass(Vec::new());
    assert_eq!(sent_tabs(&window.pass(vec![tab(false)])), [false]);
    window.leave(FocusExitWire::Forward);
    // 닫기 버튼에서 목록으로 돈다.
    let held = window.pass(vec![tab(false)]);
    assert_eq!(sent_tabs(&held), Vec::<bool>::new());
    let mut release = tab(false);
    if let Event::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    let released = sent(&window.pass(vec![release]).context);
    assert!(
        matches!(
            &released[..],
            [RawInputEventWire::Key { key, pressed: false, .. }] if key == "Tab"
        ),
        "{released:?}"
    );
    assert_eq!(window.pass(vec![key(Key::ArrowDown)]).picked, Some(1));
}

/// 알림이 오는 사이 포커스가 목록으로 옮겨 갔으면 목록에 남는다.
#[test]
fn a_late_exit_does_not_move_another_focus() {
    let mut window = Window::new(rows(&["a", "b"]), shown_page(7));
    window.pass(Vec::new());
    window.pass(vec![tab(false)]);
    window.leave(FocusExitWire::Forward);
    assert!(!window.page_focused());
    assert_eq!(window.pass(vec![key(Key::ArrowDown)]).picked, Some(1));
}

/// 좌표는 페이지 왼쪽 위가 원점이다.
#[test]
fn pointer_positions_are_local_to_the_page() {
    let mut window = Window::new(rows(&["a"]), shown_page(7));
    window.pass(Vec::new());
    let inside = window.inside();
    let out = window.pass(click(inside));
    let (_, region) = out.region.expect("a composed page");
    let events = sent(&out.context);
    let press = events.iter().find_map(|e| match e {
        RawInputEventWire::PointerButton {
            x,
            y,
            pressed: true,
            ..
        } => Some((*x, *y)),
        _ => None,
    });
    assert_eq!(
        press,
        Some((inside.x - region.x.value(), inside.y - region.y.value()))
    );
}

/// 멈춘 페이지는 context 를 보내지 않고 본문도 합성하지 않는다. 빈 목록도 같다.
#[test]
fn stopped_and_empty_windows_send_nothing() {
    for (rows, slot) in [
        (rows(&["a"]), PageSlot::Stopped),
        (Vec::new(), PageSlot::Unopened),
    ] {
        let mut window = Window::new(rows, slot);
        window.pass(Vec::new());
        let out = window.pass(Vec::new());
        assert!(out.context.is_none() && out.region.is_none() && out.ime.is_none());
        assert!(!out.retry && !out.close);
        assert!(out.close_rect.is_some());
    }
}
