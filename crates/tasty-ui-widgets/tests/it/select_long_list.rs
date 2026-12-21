//! 옵션이 창보다 많은 Select: 열린 목록은 창 아래 끝을 넘지 않고 스크롤한다. 마지막 옵션을 포인터(휠로 내린 뒤 누름)와
//! 키보드(↓로 옮긴 활성 행, Enter)로 고를 수 있다(설정 창 Toolbars의 도구 모음 수십 개). 스크롤 트랙을 눌러도 목록은
//! 남고, 목록 틀과 스크롤 막대는 Tab 순서에 들지 않으며, 포인터로 다룬 뒤에도 Tab은 트리거 옆 컨트롤로 간다. 비활성이
//! 된 Select는 열린 목록을 닫고, 열린 동안 옵션이 바뀌면 활성 옵션을 글자로 다시 찾는다.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::select;

const SCREEN: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(600.0, 400.0),
};
const INSIDE: Pos2 = pos2(60.0, 20.0);
const COUNT: usize = 40;

fn theme() -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
}

struct Window {
    ctx: egui::Context,
    th: Theme,
    ids: Option<Vec<String>>,
    options: Vec<String>,
    selected: usize,
    enabled: bool,
    popup: egui::Id,
}

impl Window {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            th: theme(),
            ids: None,
            options: (1..=COUNT)
                .map(|n| format!("Toolbar {n} · Top bar"))
                .collect(),
            selected: 0,
            enabled: true,
            popup: egui::Id::NULL,
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Self {
            ctx,
            th,
            ids,
            options,
            selected,
            enabled,
            popup,
        } = self;
        let refs: Vec<&str> = options.iter().map(String::as_str).collect();
        ctx.run_pass(
            RawInput {
                screen_rect: Some(SCREEN),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        *popup = ui.make_persistent_id(("tasty_select", "t"));
                        if let Some(ids) = ids {
                            let opts: Vec<_> = ids
                                .iter()
                                .zip(&refs)
                                .map(|(id, label)| tasty_ui_widgets::SelectOption { id, label })
                                .collect();
                            tasty_ui_widgets::select_by_id(
                                ui, th, "t", selected, &opts, 200.0, *enabled,
                            );
                        } else {
                            select(ui, th, "t", selected, &refs, 200.0, *enabled);
                        }
                    })
                });
            },
        )
        .textures_delta
        .clear();
    }

    fn click(&mut self, at: Pos2) {
        let press = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at), press(true), press(false)]);
        self.frame(Vec::new());
    }

    fn key(&mut self, key: Key) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![event(true), event(false)]);
    }

    /// 열린 목록 영역.
    fn list(&self) -> Option<Rect> {
        egui::Popup::is_id_open(&self.ctx, self.popup)
            .then(|| self.ctx.memory(|m| m.area_rect(self.popup)))
            .flatten()
    }

    fn open(&mut self) -> Rect {
        self.frame(Vec::new());
        self.click(INSIDE);
        self.frame(Vec::new());
        self.list().expect("the list opened")
    }
}

#[test]
fn a_long_list_stays_inside_the_window_and_its_last_option_takes_a_press() {
    let mut w = Window::new();
    let list = w.open();
    assert!(
        list.bottom() <= SCREEN.bottom() + 0.5,
        "the list {list:?} runs past the window {SCREEN:?}"
    );
    let rows = w.th.menu_item_height().value() * COUNT as f32;
    assert!(
        list.height() < rows,
        "the list is cut, not as tall as its {COUNT} rows"
    );
    let over = list.center();
    w.frame(vec![
        Event::PointerMoved(over),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -100_000.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        },
    ]);
    for _ in 0..30 {
        w.frame(Vec::new());
    }
    let last = pos2(
        list.center().x,
        list.bottom()
            - w.th.popup_content_margin().value()
            - w.th.border_width.value()
            - w.th.menu_item_height().value() / 2.0,
    );
    w.click(last);
    assert_eq!(w.selected, COUNT - 1, "the press picks the last option");
}

/// 목록 안 마지막 행 한가운데. 목록 틀의 안쪽 둘레와 테두리 안이다.
fn last_row(w: &Window, list: Rect) -> Pos2 {
    pos2(
        list.center().x,
        list.bottom()
            - w.th.popup_content_margin().value()
            - w.th.border_width.value()
            - w.th.menu_item_height().value() / 2.0,
    )
}

/// ↓로 마지막 옵션까지 옮기면 그 행이 목록 아래 끝에 보인다(그 자리를 누르면 마지막 옵션이 골라진다). Enter는
/// 활성 행을 고르고 목록을 닫는다.
#[test]
fn the_arrow_keys_bring_the_last_option_into_view() {
    for by_enter in [true, false] {
        let mut w = Window::new();
        let list = w.open();
        for _ in 0..COUNT {
            w.key(Key::ArrowDown);
        }
        for _ in 0..30 {
            w.frame(Vec::new());
        }
        assert_eq!(w.selected, 0, "the arrow keys alone pick nothing");
        if by_enter {
            w.key(Key::Enter);
        } else {
            let at = last_row(&w, list);
            w.click(at);
        }
        assert_eq!(w.selected, COUNT - 1, "enter={by_enter}");
        assert!(w.list().is_none(), "the pick closes the list");
    }
}

/// 스크롤 트랙의 아래 끝을 누르면 목록은 열린 채 끝으로 내려간다(그 뒤 마지막 행 자리를 누르면 마지막 옵션).
#[test]
fn pressing_the_scroll_track_keeps_the_list_open() {
    let mut w = Window::new();
    let list = w.open();
    let inset = w.th.popup_content_margin().value() + w.th.border_width.value();
    let track = pos2(list.right() - inset - 3.0, list.bottom() - inset - 2.0);
    // 떠 있는 스크롤 막대는 포인터가 오면 넓어진다. 넓어질 때까지 포인터를 둔다.
    w.frame(vec![Event::PointerMoved(track)]);
    for _ in 0..30 {
        w.frame(Vec::new());
    }
    w.click(track);
    for _ in 0..30 {
        w.frame(Vec::new());
    }
    assert!(
        w.list().is_some(),
        "a press on the track keeps the list open"
    );
    assert_eq!(w.selected, 0);
    let at = last_row(&w, list);
    w.click(at);
    assert_eq!(w.selected, COUNT - 1, "the track press scrolled to the end");
}

/// 열린 목록이 있는 동안 Select가 비활성이 되면 목록이 닫히고 옵션을 받지 않는다.
#[test]
fn a_disabled_select_drops_its_open_list() {
    let mut w = Window::new();
    let list = w.open();
    w.enabled = false;
    w.frame(Vec::new());
    assert!(w.list().is_none(), "the disabled select closed its list");
    let first = pos2(
        list.center().x,
        list.top()
            + w.th.popup_content_margin().value()
            + w.th.border_width.value()
            + w.th.menu_item_height().value() * 1.5,
    );
    w.click(first);
    w.key(Key::Enter);
    assert_eq!(w.selected, 0, "no option reached the disabled select");
}

/// 옵션 목록이 열린 동안 바뀌는 경우. 활성 행의 글자가 사라지면 목록이 닫히고 Enter가 아무것도 고르지 않는다(줄어든
/// 목록의 범위 밖 위치도, 같은 위치의 다른 옵션도 아니다). 글자가 다른 위치로 옮겨졌으면 그 위치를 고른다.
#[test]
fn an_open_list_follows_its_active_option_when_the_options_change() {
    // 마지막 옵션이 활성인 채 목록이 줄어든다.
    let mut w = Window::new();
    w.open();
    for _ in 0..COUNT {
        w.key(Key::ArrowDown);
    }
    w.options.truncate(COUNT - 1);
    w.frame(Vec::new());
    assert!(w.list().is_none(), "the active option left the list");
    w.key(Key::Enter);
    assert_eq!(w.selected, 0, "Enter picks nothing past the shorter list");

    // 같은 위치(셋째)의 옵션이 다른 옵션으로 바뀐다.
    let mut w = Window::new();
    w.open();
    w.key(Key::ArrowDown);
    w.key(Key::ArrowDown);
    w.options[2] = "Match monitor".to_string();
    w.frame(Vec::new());
    assert!(w.list().is_none(), "the active option left the list");
    w.key(Key::Enter);
    assert_eq!(
        w.selected, 0,
        "Enter does not pick the option now at that place"
    );

    // 앞 옵션이 빠져 활성 옵션이 한 칸 앞으로 온다.
    let mut w = Window::new();
    w.open();
    w.key(Key::ArrowDown);
    w.key(Key::ArrowDown);
    w.options.remove(0);
    w.key(Key::Enter);
    assert_eq!(w.options[w.selected], "Toolbar 3 · Top bar");
    assert!(w.list().is_none(), "Enter closes the list");
}

/// 버튼·Select·버튼이 놓인 폼.
struct Form {
    ctx: egui::Context,
    th: Theme,
    options: Vec<String>,
    selected: usize,
    before: egui::Id,
    after: egui::Id,
    popup: egui::Id,
    /// 트리거 한가운데.
    trigger: Pos2,
}

impl Form {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            th: theme(),
            options: (1..=COUNT).map(|n| format!("Option {n}")).collect(),
            selected: 0,
            before: egui::Id::NULL,
            after: egui::Id::NULL,
            popup: egui::Id::NULL,
            trigger: Pos2::ZERO,
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Self {
            ctx,
            th,
            options,
            selected,
            before,
            after,
            popup,
            trigger,
        } = self;
        let refs: Vec<&str> = options.iter().map(String::as_str).collect();
        ctx.run_pass(
            RawInput {
                screen_rect: Some(SCREEN),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        *before = ui.button("before").id;
                        *popup = ui.make_persistent_id(("tasty_select", "form"));
                        let at = ui.cursor().min;
                        *trigger = at + vec2(100.0, th.select_height().value() / 2.0);
                        select(ui, th, "form", selected, &refs, 200.0, true);
                        *after = ui.button("after").id;
                    })
                });
            },
        )
        .textures_delta
        .clear();
    }

    fn key(&mut self, key: Key, shift: bool) {
        let modifiers = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true), event(false)]);
        self.frame(Vec::new());
    }

    fn click(&mut self, at: Pos2) {
        let press = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at), press(true), press(false)]);
        self.frame(Vec::new());
    }

    fn focused(&self) -> Option<egui::Id> {
        self.ctx.memory(|m| m.focused())
    }

    fn open(&self) -> bool {
        egui::Popup::is_id_open(&self.ctx, self.popup)
    }

    fn list(&self) -> Rect {
        self.ctx
            .memory(|m| m.area_rect(self.popup))
            .expect("the list is drawn")
    }
}

/// Tab 순서는 목록이 닫혔을 때와 열렸을 때 모두 버튼 → 트리거 → 버튼이다. 열린 목록에서 Tab·Shift+Tab은 목록을 닫고
/// 다음·앞 컨트롤로 간다(목록 틀·스크롤 막대·옵션 행에 머물지 않는다).
#[test]
fn a_form_keeps_its_tab_order_around_an_open_list() {
    let mut f = Form::new();
    f.frame(Vec::new());
    f.key(Key::Tab, false);
    assert_eq!(f.focused(), Some(f.before));
    f.key(Key::Tab, false);
    let trigger = f.focused().expect("the trigger takes the focus");
    assert!(trigger != f.before && trigger != f.after);
    for shift in [false, true] {
        f.key(Key::Enter, false);
        assert!(f.open(), "Enter on the trigger opens the list");
        assert_eq!(f.focused(), Some(trigger));
        f.key(Key::Tab, shift);
        assert!(!f.open(), "Tab closes the list");
        let next = if shift { f.before } else { f.after };
        assert_eq!(f.focused(), Some(next), "shift={shift}");
        // 트리거로 돌아온다.
        f.key(Key::Tab, !shift);
        assert_eq!(f.focused(), Some(trigger));
    }
    assert_eq!(f.selected, 0);
}

/// 포인터로 연 목록과 스크롤 트랙을 누른 목록에서도 Tab·Shift+Tab은 목록을 닫고 트리거 바로 옆 컨트롤로 간다(폼의 첫
/// 위젯으로 가지 않는다).
#[test]
fn tab_after_the_pointer_reaches_the_triggers_neighbours() {
    for track in [false, true] {
        for shift in [false, true] {
            let mut f = Form::new();
            f.frame(Vec::new());
            let at = f.trigger;
            f.click(at);
            assert!(f.open(), "the press opens the list");
            if track {
                let list = f.list();
                let inset = f.th.popup_content_margin().value() + f.th.border_width.value();
                let bar = pos2(list.right() - inset - 3.0, list.bottom() - inset - 2.0);
                // 떠 있는 스크롤 막대는 포인터가 오면 넓어진다. 넓어질 때까지 포인터를 둔다.
                f.frame(vec![Event::PointerMoved(bar)]);
                for _ in 0..30 {
                    f.frame(Vec::new());
                }
                f.click(bar);
                assert!(f.open(), "the track press keeps the list open");
            }
            f.key(Key::Tab, shift);
            assert!(!f.open(), "Tab closes the list");
            let next = if shift { f.before } else { f.after };
            assert_eq!(f.focused(), Some(next), "track={track} shift={shift}");
            assert_eq!(f.selected, 0);
        }
    }
}

#[test]
fn disappearing_value_does_not_select_a_namesake_or_reopen_the_list() {
    for key in [Key::Enter, Key::Space] {
        let mut w = Window::new();
        w.options = vec!["A".into(), "B".into(), "B".into()];
        w.ids = Some(vec!["one".into(), "two".into(), "three".into()]);
        w.open();
        w.key(Key::ArrowDown);
        w.key(Key::ArrowDown);
        w.ids.as_mut().unwrap().pop();
        w.options.pop();
        w.key(key);
        assert!(w.list().is_none());
        assert_eq!(w.selected, 0);
    }
}
