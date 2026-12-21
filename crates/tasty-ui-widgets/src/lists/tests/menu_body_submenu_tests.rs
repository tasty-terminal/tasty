//! 하위 메뉴의 시험. 시계와 포인터를 직접 움직이며 앱처럼 패스를 돌린다.

use super::*;

const SCREEN: egui::Vec2 = egui::vec2(800.0, 600.0);
/// 최상위 상자의 바깥 왼쪽 위.
const AT: egui::Pos2 = egui::pos2(20.0, 30.0);
/// 한 패스의 시간.
const STEP: f64 = 0.01;
/// 하위 메뉴가 열리기까지의 시간(`motion-ui-med`)보다 조금 짧은 시간과 조금 긴 시간.
const SOON: f64 = 0.13;
const LATE: f64 = 0.16;

const PARENT: usize = 1;
const LAST: usize = 5;

fn theme() -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
}

fn row(id: &'static str, label: &'static str, enabled: bool) -> MenuBodyRow<'static> {
    MenuBodyRow {
        id: Some(egui::Id::unique(id)),
        label,
        keys: Vec::new(),
        icon: None,
        enabled,
        tooltip: None,
        submenu: None,
    }
}

fn leaf(label: &'static str) -> MenuBodyItem<'static> {
    MenuBodyItem::Row(row(label, label, true))
}

fn off(label: &'static str) -> MenuBodyItem<'static> {
    MenuBodyItem::Row(row(label, label, false))
}

fn parent(label: &'static str, items: Vec<MenuBodyItem<'static>>) -> MenuBodyItem<'static> {
    MenuBodyItem::Row(MenuBodyRow {
        submenu: Some(items),
        ..row(label, label, true)
    })
}

/// 첫 행, 부모(비활성·구분선·두 행·부모), 구분선, 비활성 행, 빈 부모, 끝 행.
fn items() -> Vec<MenuBodyItem<'static>> {
    vec![
        leaf("first"),
        parent(
            "move",
            vec![
                off("here"),
                MenuBodyItem::Separator,
                leaf("one"),
                leaf("two"),
                parent("more", vec![leaf("deep")]),
            ],
        ),
        MenuBodyItem::Separator,
        off("off"),
        parent("empty", Vec::new()),
        leaf("last"),
    ]
}

struct Menu {
    ctx: egui::Context,
    th: Theme,
    items: Vec<MenuBodyItem<'static>>,
    mark: MenuMark,
    at: egui::Pos2,
    screen: egui::Vec2,
    time: f64,
    shapes: Vec<egui::Shape>,
    /// 마지막 패스가 다음 패스를 얼마 뒤에 요청했는지.
    repaint: std::time::Duration,
    /// 최상위 목록의 스크롤 자리를 egui가 기억하는 이름.
    list: egui::Id,
}

impl Menu {
    fn new(items: Vec<MenuBodyItem<'static>>) -> Self {
        let ctx = tasty_egui_theme::new_context();
        ctx.global_style_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
        let mut menu = Self {
            mark: MenuMark::new(&ctx),
            ctx,
            th: theme(),
            items,
            at: AT,
            screen: SCREEN,
            time: 0.0,
            shapes: Vec::new(),
            repaint: std::time::Duration::MAX,
            list: egui::Id::NULL,
        };
        menu.pass(Vec::new(), &[]);
        menu.pass(Vec::new(), &[]);
        menu
    }

    fn pass(&mut self, events: Vec<egui::Event>, presses: &[MenuPress]) -> Option<Vec<usize>> {
        self.time += STEP;
        let body = MenuBody::context(&self.th, &self.items);
        let (th, mark, at) = (&self.th, &mut self.mark, self.at);
        let list = &mut self.list;
        let mut chosen = None;
        let mut out = self.ctx.run_pass(
            egui::RawInput {
                events,
                time: Some(self.time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
                ..Default::default()
            },
            |ctx| {
                let screen = ctx.viewport_rect();
                let border = th.border_width.value();
                let size = body.size(ctx, th, screen.size());
                egui::Area::new(egui::Id::unique("menu"))
                    .fixed_pos(at + egui::Vec2::splat(border))
                    .constrain(false)
                    .fade_in(false)
                    .show(ctx, |ui| {
                        ui.set_min_size(size);
                        let rect = egui::Rect::from_min_size(at, size)
                            .translate(egui::Vec2::splat(border));
                        let mut ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(rect.shrink(th.popup_content_margin().value())),
                        );
                        let room = MenuRoom {
                            rect: screen,
                            clip: screen,
                        };
                        *list = ui.make_persistent_id(egui::IdSalt::new("menu_body_rows"));
                        chosen = body.show(&mut ui, th, room, mark, presses);
                    });
            },
        );
        out.textures_delta.clear();
        self.shapes = out.shapes.into_iter().map(|c| c.shape).collect();
        self.repaint = out
            .viewport_output
            .values()
            .map(|view| view.repaint_delay)
            .min()
            .expect("a viewport");
        chosen
    }

    fn press(&mut self, step: MenuStep) -> Option<Vec<usize>> {
        self.press_with(step, false)
    }

    fn press_with(&mut self, step: MenuStep, repeat: bool) -> Option<Vec<usize>> {
        let chosen = self.pass(Vec::new(), &[MenuPress { step, repeat }]);
        // 스크롤한 자리는 다음 패스들에 보인다.
        for _ in 0..3 {
            self.pass(Vec::new(), &[]);
        }
        chosen
    }

    fn point(&mut self, to: egui::Pos2) {
        self.pass(vec![egui::Event::PointerMoved(to)], &[]);
        self.pass(Vec::new(), &[]);
    }

    /// 포인터를 움직이지 않고 `secs`초를 보낸다.
    fn rest(&mut self, secs: f64) {
        let end = self.time + secs;
        while self.time < end {
            self.pass(Vec::new(), &[]);
        }
    }

    fn click(&mut self, at: egui::Pos2) -> Option<Vec<usize>> {
        self.point(at);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![button(true)], &[]);
        let chosen = self.pass(vec![button(false)], &[]);
        self.pass(Vec::new(), &[]);
        chosen
    }

    fn wheel(&mut self, by: f32) {
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, by),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        self.pass(vec![wheel], &[]);
        for _ in 0..20 {
            self.pass(Vec::new(), &[]);
        }
    }

    fn state(&self) -> (Vec<usize>, usize) {
        let body = MenuBody::context(&self.th, &self.items);
        (body.marked(&self.mark), self.mark.open)
    }

    /// 그린 상자. 얕은 상자부터다.
    fn boxes(&self) -> Vec<egui::Rect> {
        self.mark.drawn.iter().map(|drawn| drawn.rect).collect()
    }

    fn label(&self, label: &str) -> egui::Rect {
        self.shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} is drawn"))
    }

    fn fills(&self, color: egui::Color32) -> Vec<egui::Rect> {
        self.shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r) if r.fill == color => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    /// 포인터를 부모 행에 올리고 하위 메뉴가 열릴 때까지 둔다.
    fn open_by_pointer(&mut self) -> egui::Pos2 {
        let at = self.label("move").center();
        self.point(at);
        self.rest(LATE);
        assert_eq!(self.state(), (vec![PARENT], 1));
        at
    }
}

fn marks(path: &[usize], open: usize) -> (Vec<usize>, usize) {
    (path.to_vec(), open)
}

#[test]
fn the_keys_go_into_a_submenu_and_back() {
    let mut menu = Menu::new(items());
    menu.press(MenuStep::Next);
    menu.press(MenuStep::Into);
    assert_eq!(menu.state(), marks(&[0], 0), "only a parent opens");
    menu.press(MenuStep::Next);
    assert_eq!(menu.state(), marks(&[PARENT], 0), "a mark opens nothing");
    for enter in [MenuStep::Into, MenuStep::Run] {
        assert_eq!(menu.press(enter), None, "a parent is never chosen");
        // 비활성 행과 구분선을 건너 첫 실행 가능한 행이다.
        assert_eq!(menu.state(), marks(&[PARENT, 2], 1));
        menu.press(MenuStep::Previous);
        assert_eq!(menu.state(), marks(&[PARENT, 4], 1), "its own list wraps");
        menu.press(MenuStep::Next);
        menu.press(MenuStep::Next);
        assert_eq!(menu.state(), marks(&[PARENT, 3], 1));
        menu.press(MenuStep::Back);
        assert_eq!(menu.state(), marks(&[PARENT], 0), "back on the parent");
    }
    menu.press(MenuStep::Back);
    assert_eq!(menu.state(), marks(&[PARENT], 0), "nothing is open");
    menu.press(MenuStep::Next);
    assert_eq!(menu.state(), marks(&[LAST], 0), "an empty parent is off");
}

#[test]
fn a_row_of_a_submenu_is_chosen_by_its_path() {
    let mut menu = Menu::new(items());
    for step in [MenuStep::Next, MenuStep::Next, MenuStep::Run] {
        assert_eq!(menu.press(step), None);
    }
    assert_eq!(menu.press_with(MenuStep::Run, true), None, "a held key");
    assert_eq!(menu.press(MenuStep::Run), Some(vec![PARENT, 2]));
    menu.press(MenuStep::Previous);
    menu.press(MenuStep::Into);
    assert_eq!(menu.state(), marks(&[PARENT, 4, 0], 2));
    assert_eq!(menu.boxes().len(), 3);
    assert_eq!(menu.press(MenuStep::Run), Some(vec![PARENT, 4, 0]));
}

/// 한 패스에 몰려 온 키도 도착한 순서대로 하위 메뉴를 열고 그 안에서 고른다. 닫았다 다시 연 하위 메뉴도 같다.
#[test]
fn keys_of_one_pass_open_a_submenu_and_choose_in_it() {
    let burst = [
        MenuStep::Previous,
        MenuStep::Into,
        MenuStep::Next,
        MenuStep::Run,
    ]
    .map(|step| MenuPress {
        step,
        repeat: false,
    });
    for reopened in [false, true] {
        let mut menu = Menu::new(items());
        if reopened {
            for step in [
                MenuStep::Next,
                MenuStep::Next,
                MenuStep::Into,
                MenuStep::Back,
            ] {
                menu.press(step);
            }
            menu.press(MenuStep::Next);
        } else {
            menu.press(MenuStep::Previous);
        }
        assert_eq!(menu.state(), marks(&[LAST], 0));
        let chosen = menu.pass(Vec::new(), &burst);
        assert_eq!(chosen, Some(vec![PARENT, 3]), "reopened {reopened}");
    }
}

/// 접는 누름은 하나씩 접고, 누르고 있는 키는 더 접지 않는다.
#[test]
fn one_press_folds_the_innermost_submenu() {
    let mut menu = Menu::new(items());
    for step in [
        MenuStep::Next,
        MenuStep::Next,
        MenuStep::Into,
        MenuStep::Previous,
        MenuStep::Into,
    ] {
        menu.press(step);
    }
    assert_eq!(menu.mark.submenu_boxes().count(), 2);
    menu.press(MenuStep::Fold);
    assert_eq!(menu.state(), marks(&[PARENT, 4], 1));
    menu.press_with(MenuStep::Fold, true);
    assert_eq!(menu.state(), marks(&[PARENT, 4], 1), "a held key");
    menu.press(MenuStep::Fold);
    assert_eq!(menu.state(), marks(&[PARENT], 0));
    assert!(!menu.mark.submenu_open());
    assert_eq!(menu.mark.submenu_boxes().count(), 0);
}

/// 활성 채움은 메뉴 전체에서 한 행이다. 활성 행이 하위 메뉴에 있으면 부모는 호버 색이다.
#[test]
fn the_parent_of_the_marked_row_keeps_the_hover_tint() {
    let mut menu = Menu::new(items());
    let active = menu.th.surface_active().to_egui();
    let tint = menu.th.menu_item_bg_hover().to_egui_premultiplied();
    menu.open_by_pointer();
    assert_eq!(menu.fills(active).len(), 1);
    assert!(menu.fills(active)[0].contains(menu.label("move").center()));
    assert!(menu.fills(tint).is_empty(), "the parent is the marked row");
    menu.press(MenuStep::Into);
    assert_eq!(menu.state(), marks(&[PARENT, 2], 1));
    assert_eq!(menu.fills(active).len(), 1);
    assert!(menu.fills(active)[0].contains(menu.label("one").center()));
    assert_eq!(menu.fills(tint).len(), 1);
    assert!(menu.fills(tint)[0].contains(menu.label("move").center()));
}

#[test]
fn the_pointer_opens_a_parent_after_resting_on_it() {
    let mut menu = Menu::new(items());
    let at = menu.label("move").center();
    menu.point(at);
    assert_eq!(menu.state(), marks(&[PARENT], 0));
    menu.rest(SOON - 2.0 * STEP);
    assert_eq!(menu.state(), marks(&[PARENT], 0), "not yet");
    assert!(
        menu.repaint < std::time::Duration::from_millis(50),
        "the menu asks for the pass that opens it: {:?}",
        menu.repaint
    );
    menu.rest(LATE - SOON + 2.0 * STEP);
    assert_eq!(menu.state(), marks(&[PARENT], 1), "no row in it is marked");
    assert_eq!(menu.boxes().len(), 2);

    // 열리기 전에 다른 행으로 가면 열리지 않는다.
    let mut menu = Menu::new(items());
    menu.point(at);
    menu.rest(0.05);
    menu.point(menu.label("last").center());
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[LAST], 0));
    // 비활성 행과 여백으로 가도 열리지 않고 활성 행은 그대로다. 다시 올리면 다시 기다린다.
    for away in [menu.label("off").center(), AT + egui::vec2(2.0, 2.0)] {
        menu.point(at);
        menu.rest(0.05);
        menu.point(away);
        menu.rest(LATE);
        assert_eq!(menu.state(), marks(&[PARENT], 0), "{away:?}");
        menu.point(at);
        menu.rest(LATE);
        assert_eq!(menu.state(), marks(&[PARENT], 1));
        menu.press(MenuStep::Back);
    }
}

#[test]
fn a_click_opens_a_parent_at_once_and_a_second_one_leaves_it_open() {
    let mut menu = Menu::new(items());
    let at = menu.label("move").center();
    for _ in 0..2 {
        assert_eq!(menu.click(at), None);
        assert_eq!(menu.state(), marks(&[PARENT], 1));
    }
    assert!(menu.time < 0.12, "before the pointer's own delay");
    let one = menu.label("one").center();
    assert_eq!(menu.click(one), Some(vec![PARENT, 2]));
    let empty = menu.label("empty").center();
    assert_eq!(menu.click(empty), None);
    assert_eq!(menu.click(menu.label("last").center()), Some(vec![LAST]));
}

/// 부모에서 하위 상자로 비스듬히 가는 동안 지나는 행은 활성이 되지 않고 하위 메뉴도 닫히지 않는다.
#[test]
fn a_move_toward_the_submenu_keeps_it_open() {
    let mut items = items();
    // 하위 상자가 부모 아래로 길게 내려와 비스듬히 갈 수 있다.
    items[LAST] = leaf("a last row that is wide enough to pass over");
    let mut menu = Menu::new(items);
    let start = menu.label("move").left_center();
    menu.point(start);
    menu.rest(LATE);
    let target = menu.label("more").left_center();
    let path = |t: f32| start + (target - start) * t;
    let mut passed = 0;
    for i in 1..=12 {
        menu.point(path(i as f32 / 12.0));
        assert_eq!(menu.mark.open, 1, "step {i}");
        let root = menu.boxes()[0];
        let row = menu.th.menu_item_height().value();
        let over = path(i as f32 / 12.0);
        if root.contains(over) && over.y > start.y + row {
            passed += 1;
            assert_eq!(menu.state(), marks(&[PARENT], 1), "step {i}");
        }
    }
    assert!(passed > 0, "the way passes over another row");
    assert_eq!(menu.state(), marks(&[PARENT, 4], 1));

    // 하위 상자로 가다 다른 행에 멈추면 그 행이 활성이 되고 하위 메뉴를 접는다.
    menu.point(start);
    assert_eq!(menu.state(), marks(&[PARENT], 1), "back on the parent");
    let last = egui::pos2(menu.boxes()[0].right() - 8.0, 0.0);
    let last = egui::pos2(
        last.x,
        menu.label("a last row that is wide enough to pass over")
            .center()
            .y,
    );
    menu.point(last);
    assert_eq!(menu.state(), marks(&[PARENT], 1), "heads for the submenu");
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[LAST], 0));
}

#[test]
fn a_move_that_heads_elsewhere_folds_at_once() {
    let mut menu = Menu::new(items());
    menu.open_by_pointer();
    menu.point(menu.label("first").left_center());
    assert_eq!(menu.state(), marks(&[0], 0));
}

/// 하위 메뉴의 행에서 부모 행으로 돌아오면 부모가 활성이고 하위 메뉴는 열려 있다.
#[test]
fn the_pointer_back_on_the_parent_keeps_its_submenu() {
    let mut menu = Menu::new(items());
    let at = menu.open_by_pointer();
    menu.point(menu.label("more").center());
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[PARENT, 4], 2));
    menu.point(at);
    assert_eq!(menu.state(), marks(&[PARENT], 1));
    menu.point(egui::pos2(700.0, 500.0));
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[PARENT], 1), "outside every box");
}

/// 하위 상자의 자리. 첫 행이 부모 행과 나란하고 두 상자는 테두리만큼 겹친다.
#[test]
fn the_submenu_takes_the_side_with_room_and_stays_in_it() {
    let room = egui::Rect::from_min_max(egui::pos2(8.0, 8.0), egui::pos2(392.0, 292.0));
    let parent = |x: f32| egui::Rect::from_min_size(egui::pos2(x, 8.0), egui::vec2(100.0, 200.0));
    let at = |x: f32, row_top: f32, w: f32, h: f32| {
        submenu::place(parent(x), row_top, egui::vec2(w, h), room, 4.0, 1.0)
    };
    // 오른쪽. 끝이 꼭 맞으면 그대로이고 한 픽셀이라도 넘치면 왼쪽이다.
    assert_eq!(at(100.0, 60.0, 193.0, 80.0), egui::pos2(199.0, 55.0));
    assert_eq!(at(250.0, 60.0, 43.0, 80.0), egui::pos2(349.0, 55.0));
    assert_eq!(at(250.0, 60.0, 44.0, 80.0), egui::pos2(207.0, 55.0));
    // 어느 쪽에도 들지 않으면 넓은 쪽에서 자리 안으로 옮긴다.
    assert_eq!(at(100.0, 60.0, 200.0, 80.0), egui::pos2(192.0, 55.0));
    assert_eq!(at(250.0, 60.0, 300.0, 80.0), egui::pos2(8.0, 55.0));
    // 아래가 모자라면 끝이 자리 안에 들 만큼만 올린다.
    assert_eq!(at(100.0, 250.0, 100.0, 80.0).y, 212.0);
    assert_eq!(at(100.0, 250.0, 100.0, 284.0).y, 8.0);
}

#[test]
fn the_drawn_boxes_touch_and_line_up_at_every_edge_of_the_window() {
    for (at, screen) in [
        (AT, SCREEN),
        (egui::pos2(600.0, 440.0), SCREEN),
        (egui::pos2(0.0, 0.0), egui::vec2(240.0, 200.0)),
    ] {
        let mut menu = Menu::new(items());
        (menu.at, menu.screen) = (at, screen);
        menu.pass(Vec::new(), &[]);
        for step in [MenuStep::Next, MenuStep::Next, MenuStep::Into] {
            menu.press(step);
        }
        let [root, sub] = menu.boxes()[..] else {
            panic!("two boxes: {:?}", menu.boxes());
        };
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, screen);
        assert!(window.contains_rect(sub), "{sub:?} in {window:?}");
        let border = menu.th.border_width.value();
        if at == AT {
            assert_eq!(sub.left(), root.right() - border);
            assert_eq!(menu.label("here").top(), menu.label("move").top());
        } else if screen == SCREEN {
            assert_eq!(sub.right(), root.left() + border, "opens on the left");
        }
    }
}

#[test]
fn a_long_submenu_is_cut_to_the_room_and_shows_the_marked_row() {
    let rows = vec![parent(
        "many",
        (0..40).map(|_| MenuBodyItem::row("row", true)).collect(),
    )];
    let mut menu = Menu::new(rows);
    for step in [MenuStep::Next, MenuStep::Into, MenuStep::Previous] {
        menu.press(step);
    }
    assert_eq!(menu.state(), marks(&[0, 39], 1));
    let sub = menu.boxes()[1];
    assert_eq!((sub.top(), sub.bottom()), (0.0, SCREEN.y));
    let row = menu.fills(menu.th.surface_active().to_egui())[0];
    assert!(sub.contains_rect(row), "{row:?} in {sub:?}");
    // 닫았다 다시 연 하위 메뉴는 맨 위부터다.
    menu.press(MenuStep::Back);
    menu.press(MenuStep::Into);
    assert_eq!(menu.state(), marks(&[0, 0], 1));
    assert_eq!(menu.mark.drawn[1].offset, 0.0);
}

/// 사용자가 스크롤한 목록은 그 하위 메뉴를 접고 포인터가 기다리던 일을 끝낸다. 하위 메뉴만 스크롤하면 접지 않는다.
#[test]
fn scrolling_a_list_folds_its_submenu() {
    let mut rows: Vec<_> = (0..30).map(|_| MenuBodyItem::row("row", true)).collect();
    rows.insert(
        0,
        parent(
            "many",
            (0..30).map(|_| MenuBodyItem::row("in", true)).collect(),
        ),
    );
    let mut menu = Menu::new(rows);
    let at = menu.label("many").center();
    menu.point(at);
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[0], 1));
    menu.point(menu.boxes()[1].center());
    let inside = menu.state();
    assert_eq!(inside.1, 1);
    menu.wheel(-60.0);
    assert!(menu.mark.drawn[1].offset > 0.0, "the submenu scrolls");
    assert_eq!(menu.state(), inside);
    menu.point(at);
    assert_eq!(menu.state(), marks(&[0], 1));
    menu.wheel(-10.0);
    assert!(menu.mark.drawn[0].offset > 0.0, "the first list scrolls");
    assert_eq!(menu.state(), marks(&[0], 0));
    menu.rest(LATE);
    assert_eq!(
        menu.state(),
        marks(&[0], 0),
        "a still pointer opens nothing"
    );
    menu.point(at + egui::vec2(1.0, 0.0));
    menu.rest(LATE);
    assert_eq!(
        menu.state(),
        marks(&[0], 1),
        "the next move is a new arrival"
    );
}

/// 목록이 바뀌어도 활성 행과 열린 부모를 식별자로 이어 간다.
#[test]
fn an_open_submenu_follows_its_parent_through_list_changes() {
    let mut menu = Menu::new(items());
    for step in [MenuStep::Next, MenuStep::Next, MenuStep::Into] {
        menu.press(step);
    }
    let held = menu.mark.clone();
    menu.items.insert(0, leaf("new"));
    menu.pass(Vec::new(), &[]);
    assert_eq!(menu.state(), marks(&[PARENT + 1, 2], 1), "the parent moved");

    // 하위 메뉴의 활성 행만 사라지면 부모가 활성이고 하위 메뉴는 열려 있다. 남의 자리를 실행하지 않는다.
    menu.items = items();
    if let MenuBodyItem::Row(row) = &mut menu.items[PARENT] {
        row.submenu.as_mut().expect("a parent").remove(2);
    }
    assert_eq!(menu.press(MenuStep::Run), None);
    assert_eq!(menu.state(), marks(&[PARENT, 2], 1), "the press goes in");

    // 부모가 사라지거나, 비활성이 되거나, 하위 항목이 없어지면 접는다.
    let gone = |change: fn(&mut Vec<MenuBodyItem<'static>>)| {
        let mut menu = Menu::new(items());
        menu.mark = held.clone();
        menu.pass(Vec::new(), &[]);
        assert_eq!(menu.boxes().len(), 2);
        change(&mut menu.items);
        let run = MenuPress {
            step: MenuStep::Run,
            repeat: false,
        };
        assert_eq!(menu.pass(Vec::new(), &[run]), None);
        assert_eq!(menu.boxes().len(), 1);
        assert_eq!(menu.state(), marks(&[], 0));
        menu.items = items();
        menu.pass(Vec::new(), &[]);
        assert_eq!(menu.state(), marks(&[], 0), "it does not come back");
    };
    gone(|items| drop(items.remove(PARENT)));
    gone(|items| items[PARENT] = off("move"));
    gone(|items| {
        if let MenuBodyItem::Row(row) = &mut items[PARENT] {
            row.enabled = false;
        }
    });
    gone(|items| items[PARENT] = parent("move", Vec::new()));
}

/// 누르는 사이 부모가 다른 줄로 밀려도 누른 하위 행이 클릭된다.
#[test]
fn a_press_in_a_submenu_follows_its_row() {
    let mut menu = Menu::new(items());
    menu.click(menu.label("move").center());
    let at = menu.label("two").center();
    menu.point(at);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    menu.pass(vec![button(at, true)], &[]);
    if let MenuBodyItem::Row(row) = &mut menu.items[PARENT] {
        row.submenu
            .as_mut()
            .expect("a parent")
            .insert(2, leaf("new"));
    }
    menu.pass(Vec::new(), &[]);
    assert!(
        !menu.label("two").contains(at),
        "another row slid under the pointer"
    );
    let chosen = menu.pass(vec![button(at, false)], &[]);
    assert_eq!(chosen, Some(vec![PARENT, 4]), "the row that was pressed");
}

/// 부모의 표시는 행 오른쪽 끝에 자리를 차지하고, 하위 상자의 폭은 자기 행으로 정한다.
#[test]
fn the_parent_row_has_room_for_its_chevron_and_each_box_its_own_width() {
    let long = "Open the list of every display window";
    let mut menu = Menu::new(vec![
        leaf(long),
        MenuBodyItem::Row(MenuBodyRow {
            submenu: Some(vec![leaf("a")]),
            ..row("parent", long, true)
        }),
    ]);
    let th = theme();
    let natural = |items: Vec<MenuBodyItem<'static>>| {
        MenuBody::context(&th, &items)
            .size(&menu.ctx, &th, SCREEN)
            .x
    };
    let extra = th.icon_glyph_size_sm.value() + th.spacing_sm.value();
    let plain = natural(vec![leaf(long)]);
    assert_eq!(natural(vec![parent(long, vec![leaf("a")])]), plain + extra);
    for step in [MenuStep::Previous, MenuStep::Into] {
        menu.press(step);
    }
    let border = th.border_width.value() * 2.0;
    let boxes = menu.boxes();
    assert_eq!(boxes[0].width(), plain + extra + border);
    assert_eq!(boxes[1].width(), th.fallback_menu_min_width().value());
}

/// 떠난 자리와 하위 상자의 가까운 변이 한 세로선에 있으면 삼각형의 넓이가 없다. 그 선에서는 상자 쪽으로 가는 이동만 센다.
#[test]
fn a_flat_triangle_counts_only_a_move_toward_the_submenu() {
    let rect = |x: std::ops::RangeInclusive<f32>, y: std::ops::RangeInclusive<f32>| {
        egui::Rect::from_x_y_ranges(x, y)
    };
    let cases = [
        // 오른쪽 펼침과 왼쪽 펼침.
        (
            100.0,
            rect(0.0..=160.0, 0.0..=400.0),
            rect(100.0..=260.0, 100.0..=160.0),
        ),
        (
            160.0,
            rect(100.0..=260.0, 0.0..=400.0),
            rect(0.0..=160.0, 100.0..=160.0),
        ),
    ];
    for (x, own, sub) in cases {
        let heads =
            |from: f32, to: egui::Pos2| submenu::heads_for(to, egui::pos2(x, from), own, sub);
        assert!(!heads(120.0, egui::pos2(x, 180.0)), "x {x}: down and away");
        assert!(!heads(120.0, egui::pos2(x, 80.0)), "x {x}: up and away");
        assert!(!heads(200.0, egui::pos2(x, 220.0)), "x {x}: farther below");
        assert!(heads(200.0, egui::pos2(x, 180.0)), "x {x}: up to the box");
        assert!(heads(60.0, egui::pos2(x, 80.0)), "x {x}: down to the box");
        for off in [-1.0, 1.0] {
            assert!(
                !heads(120.0, egui::pos2(x + off, 130.0)),
                "x {x}: off the line"
            );
        }
    }
}

/// 기다리는 동안 목록이 바뀌어 그 행이 포인터 아래에 없거나 고를 수 없으면, 기한이 돼도 열거나 활성으로 만들지 않는다.
#[test]
fn a_rest_acts_only_on_the_row_still_under_the_pointer() {
    type Change = fn(&mut Vec<MenuBodyItem<'static>>, usize);
    let changes: [(&str, Change); 4] = [
        ("moved", |items, at| items.insert(at, leaf("new"))),
        ("swapped", |items, at| items.swap(0, at)),
        ("gone", |items, at| drop(items.remove(at))),
        ("off", |items, at| {
            if let MenuBodyItem::Row(row) = &mut items[at] {
                row.enabled = false;
            }
        }),
    ];
    for (name, change) in changes {
        // 부모 행이 하위 메뉴를 열기까지의 기다림.
        let mut menu = Menu::new(items());
        menu.point(menu.label("move").center());
        menu.rest(0.05);
        change(&mut menu.items, PARENT);
        let end = menu.time + LATE;
        while menu.time < end {
            menu.pass(Vec::new(), &[]);
            assert_eq!(menu.mark.open, 0, "{name}: opened");
            assert!(menu.state().0.len() <= 1);
        }
        let marked: &[usize] = match name {
            "moved" => &[PARENT + 1],
            "swapped" => &[0],
            _ => &[],
        };
        assert_eq!(menu.state(), marks(marked, 0), "{name}");

        // 하위 상자로 가다 멈춘 행이 활성이 되기까지의 기다림.
        let wide = "a last row that is wide enough to pass over";
        let mut items = items();
        items[LAST] = leaf(wide);
        let mut menu = Menu::new(items);
        menu.point(menu.label("move").left_center());
        menu.rest(LATE);
        let at = egui::pos2(menu.boxes()[0].right() - 8.0, menu.label(wide).center().y);
        menu.point(at);
        assert_eq!(menu.state(), marks(&[PARENT], 1), "heads for the submenu");
        if name == "swapped" {
            menu.items.swap(LAST, LAST - 2);
        } else {
            change(&mut menu.items, LAST);
        }
        let end = menu.time + LATE;
        while menu.time < end {
            menu.pass(Vec::new(), &[]);
            assert_eq!(menu.state(), marks(&[PARENT], 1), "{name}: marked");
        }
    }
    // 돌아온 포인터는 새로 온 것이라 다시 기다린다.
    let mut menu = Menu::new(items());
    let at = menu.label("move").center();
    menu.point(at);
    menu.items.insert(0, leaf("new"));
    menu.rest(LATE);
    menu.items.remove(0);
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[PARENT], 0), "a still pointer");
    menu.point(at + egui::vec2(1.0, 0.0));
    menu.rest(LATE);
    assert_eq!(menu.state(), marks(&[PARENT], 1));
}

/// 목록이 바뀌어 활성 행이나 열린 부모가 보이는 자리 밖으로 밀리면, 그 패스부터 온전히 보이고 하위 상자는 그 행에 붙는다.
#[test]
fn a_list_change_keeps_the_marked_row_and_the_open_parent_in_view() {
    fn rows(prefix: &str, count: usize) -> Vec<MenuBodyItem<'static>> {
        (0..count)
            .map(|i| leaf(Box::leak(format!("{prefix} {i}").into_boxed_str())))
            .collect()
    }
    for open in [false, true] {
        let mut list = rows("row", 40);
        list.insert(3, parent("many", vec![leaf("in")]));
        let mut menu = Menu::new(list);
        menu.at.y = 0.0;
        menu.pass(Vec::new(), &[]);
        for _ in 0..4 {
            menu.press(MenuStep::Next);
        }
        if open {
            menu.press(MenuStep::Into);
        }
        let check = |menu: &Menu, seen: &str| {
            let root = menu.boxes()[0];
            let row = menu.label("many");
            let half = menu.th.menu_item_height().value() / 2.0;
            let whole = egui::Rect::from_center_size(
                egui::pos2(root.center().x, row.center().y),
                egui::vec2(1.0, 2.0 * half),
            );
            assert!(
                root.expand(0.5).contains_rect(whole),
                "{seen}: {row:?} in {root:?}"
            );
            if open {
                let top = menu.label("in").top();
                assert!(
                    (top - row.top()).abs() < 0.5,
                    "{seen}: {top} beside {row:?}"
                );
            }
        };
        check(&menu, "before");
        // 아래로 밀렸다가 위로 돌아온다.
        let mut longer = rows("new", 30);
        longer.append(&mut menu.items);
        menu.items = longer;
        menu.pass(Vec::new(), &[]);
        check(&menu, "pushed below");
        menu.pass(Vec::new(), &[]);
        check(&menu, "pushed below, next");
        let offset = menu.mark.drawn[0].offset;
        menu.items.drain(..30);
        menu.pass(Vec::new(), &[]);
        check(&menu, "back above");
        assert!(menu.mark.drawn[0].offset < offset);
        assert_eq!(menu.mark.open, usize::from(open));
        // 사용자가 스크롤해 가린 행은 목록이 그대로면 되돌리지 않는다.
        menu.point(menu.boxes()[0].center());
        menu.wheel(-400.0);
        assert!(menu.mark.drawn[0].offset > 100.0, "the user's scroll stays");
    }
}

/// 기다리는 동안 같은 식별자의 부모가 실행 행이 되면 기한이 돼도 하위 메뉴를 연 것으로 세지 않는다.
#[test]
fn a_rest_does_not_open_a_row_that_lost_its_submenu() {
    let mut menu = Menu::new(items());
    menu.point(menu.label("move").center());
    menu.rest(0.05);
    menu.items[PARENT] = leaf("move");
    let end = menu.time + LATE;
    while menu.time < end {
        menu.pass(Vec::new(), &[]);
        assert!(!menu.mark.submenu_open(), "nothing opens");
    }
    assert_eq!(menu.state(), marks(&[PARENT], 0));
}

/// 목록이 바뀌어 자동으로 옮긴 스크롤은, 메뉴 밖의 휠이 같은 패스에 와도 사용자의 스크롤이 아니다. 그 목록 위의 휠은
/// 목록이 함께 바뀌어도 사용자의 스크롤이라 하위 메뉴를 접는다.
#[test]
fn only_the_users_own_scroll_of_the_list_folds_the_submenu() {
    fn rows(prefix: &str, count: usize) -> Vec<MenuBodyItem<'static>> {
        (0..count)
            .map(|i| leaf(Box::leak(format!("{prefix} {i}").into_boxed_str())))
            .collect()
    }
    let wheel = |by: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, by),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    let opened = |over_list: bool| {
        let mut list = rows("row", 40);
        list.insert(3, parent("many", vec![leaf("in")]));
        let mut menu = Menu::new(list);
        menu.at.y = 0.0;
        menu.pass(Vec::new(), &[]);
        let root = menu.boxes()[0];
        menu.point(if over_list {
            root.center()
        } else {
            egui::pos2(SCREEN.x - 5.0, SCREEN.y - 5.0)
        });
        while menu.state().0 != [3] {
            menu.press(MenuStep::Next);
        }
        menu.press(MenuStep::Into);
        assert_eq!(menu.mark.open, 1);
        menu
    };
    let attached = |menu: &Menu, seen: &str| {
        assert_eq!(menu.mark.open, 1, "{seen}: stays open");
        let (row, first) = (menu.label("many"), menu.label("in"));
        assert!(menu.boxes()[0].contains(row.center()), "{seen}: {row:?}");
        assert!(
            (row.top() - first.top()).abs() < 0.5,
            "{seen}: {first:?} beside {row:?}"
        );
    };
    let pushed = |menu: &mut Menu| {
        let mut longer = rows("new", 30);
        longer.append(&mut menu.items);
        menu.items = longer;
    };
    for by in [-40.0, 40.0] {
        let mut menu = opened(false);
        pushed(&mut menu);
        menu.pass(vec![wheel(by)], &[]);
        attached(&menu, "pushed below");
        for _ in 0..20 {
            menu.pass(Vec::new(), &[]);
            attached(&menu, "pushed below, later");
        }
        menu.items.drain(..30);
        menu.pass(vec![wheel(by)], &[]);
        attached(&menu, "back above");
        // 목록이 짧아져 스크롤이 줄어든 것도 사용자의 스크롤이 아니다.
        menu.items.truncate(5);
        menu.pass(vec![wheel(by)], &[]);
        attached(&menu, "everything fits");
    }
    for change in [false, true] {
        let mut menu = opened(true);
        if change {
            pushed(&mut menu);
        }
        menu.wheel(-40.0);
        assert_eq!(menu.mark.open, 0, "changed {change}: the user's scroll");
    }
    // 스크롤바는 누르기만 하면 접지 않고, 끌어 스크롤하면 접는다.
    let mut menu = opened(false);
    let root = menu.boxes()[0];
    let inset = menu.th.popup_content_margin().value() + menu.th.border_width.value();
    let bar = egui::pos2(root.right() - inset - 2.0, root.top() + inset + 10.0);
    menu.point(bar);
    let press = egui::Event::PointerButton {
        pos: bar,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    menu.pass(vec![press], &[]);
    menu.pass(Vec::new(), &[]);
    assert_eq!((menu.mark.open, menu.mark.drawn[0].offset), (1, 0.0));
    menu.point(bar + egui::vec2(0.0, 60.0));
    assert!(menu.mark.drawn[0].offset > 0.0, "the bar scrolls the list");
    assert_eq!(menu.mark.open, 0, "the scroll bar");
}

/// 긴 목록의 `at`번째 행이 연 하위 메뉴와, 손잡이와 포인터를 함께 다루는 스크롤바.
struct OnBar {
    menu: Menu,
    /// 행이 놓이는 자리의 위쪽과 높이. 스크롤바가 오가는 범위와 같다.
    top: f32,
    view: f32,
    x: f32,
}

impl OnBar {
    fn opened(at: usize) -> Self {
        let mut list: Vec<_> = (0..40)
            .map(|i| leaf(Box::leak(format!("row {i}").into_boxed_str())))
            .collect();
        list.insert(at, parent("many", vec![leaf("in")]));
        let mut menu = Menu::new(list);
        menu.at.y = 0.0;
        menu.pass(Vec::new(), &[]);
        while menu.state().0 != [at] {
            menu.press(MenuStep::Next);
        }
        menu.press(MenuStep::Into);
        assert_eq!(menu.mark.open, 1);
        let root = menu.boxes()[0];
        let inset = menu.th.popup_content_margin().value() + menu.th.border_width.value();
        Self {
            top: root.top() + inset,
            view: menu.mark.drawn[0].height,
            x: root.right() - inset - 2.0,
            menu,
        }
    }

    fn offset(&self) -> f32 {
        self.menu.mark.drawn[0].offset
    }

    /// 손잡이의 가운데.
    fn handle(&self) -> egui::Pos2 {
        let content = 41.0 * self.menu.th.menu_item_height().value();
        let middle = (self.offset() + self.view / 2.0) / content;
        egui::pos2(self.x, self.top + middle * self.view)
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        let button = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.menu.pass(vec![button], &[]);
    }
}

/// 손잡이 밖을 누르면 egui는 끌기가 되기 전에 목록을 옮긴다. 그 패스에 접는다.
#[test]
fn a_press_beside_the_scroll_handle_folds_the_submenu() {
    let mut bar = OnBar::opened(3);
    let at = egui::pos2(bar.x, bar.top + bar.view - 5.0);
    bar.menu.point(at);
    assert_eq!((bar.menu.mark.open, bar.offset()), (1, 0.0));
    bar.button(at, true);
    assert!(bar.offset() > 0.0, "the press scrolls the list");
    assert_eq!(bar.menu.mark.open, 0, "in the same pass");
    bar.button(at, false);
    assert_eq!(bar.menu.mark.open, 0);
}

/// 끌기로 세지 않을 만큼 조금만 끌고 떼도 목록이 옮겨졌으면 접는다.
#[test]
fn a_small_pull_of_the_scroll_handle_folds_the_submenu() {
    let mut bar = OnBar::opened(3);
    let at = bar.handle();
    bar.menu.point(at);
    bar.button(at, true);
    assert_eq!((bar.menu.mark.open, bar.offset()), (1, 0.0));
    let pulled = at + egui::vec2(0.0, 3.0);
    let moved = vec![egui::Event::PointerMoved(pulled)];
    bar.menu.pass(moved, &[]);
    assert!(bar.menu.ctx.dragged_id().is_none(), "not a drag yet");
    assert!(bar.offset() > 0.0, "the pull scrolls the list");
    assert_eq!(bar.menu.mark.open, 0);
    bar.button(pulled, false);
    assert_eq!(bar.menu.mark.open, 0);
}

/// 손잡이를 누르기만 하면 목록이 그대로라 접지 않는다. 이미 스크롤된 목록도 그렇다.
#[test]
fn a_press_on_the_scroll_handle_alone_keeps_the_submenu() {
    for row in 3..=40 {
        let mut bar = OnBar::opened(row);
        let offset = bar.offset();
        assert!(offset > 0.0 || row < 24, "row {row}: {offset}");
        for off in [0.0, 0.3, -7.7] {
            let at = bar.handle() + egui::vec2(0.0, off);
            bar.menu.point(at);
            bar.button(at, true);
            // 오래 누르면 끌기가 된다.
            bar.menu.rest(1.0);
            assert!(bar.menu.ctx.dragged_id().is_some());
            assert_eq!(bar.menu.mark.open, 1, "row {row}, {off}: held");
            bar.button(at, false);
            assert_eq!(bar.menu.mark.open, 1, "row {row}, {off}: let go");
            assert!((bar.offset() - offset).abs() < 0.01, "row {row}, {off}");
        }
    }
}

impl OnBar {
    /// 하위 메뉴를 연 채 목록의 자리만 옮긴다. 여는 일은 부모를 보여 주고 사용자의 스크롤은 접으므로, 부모가 가려진
    /// 채 열린 상태는 egui가 기억하는 자리를 바꿔 만든다.
    fn hide_parent(&mut self, offset: f32) {
        let ctx = self.menu.ctx.clone();
        let mut state =
            egui::scroll_area::State::load(&ctx, self.menu.list).expect("the list scrolls");
        state.set_offset(egui::vec2(state.unclamped_offset().x, offset));
        state.store(&ctx, self.menu.list);
        self.menu.pass(Vec::new(), &[]);
        assert_eq!((self.menu.mark.open, self.offset()), (1, offset));
        assert!(self.parent_hidden());
    }

    fn parent_hidden(&self) -> bool {
        self.menu.mark.drawn[0]
            .hidden
            .contains(&self.menu.mark.path[0])
    }

    /// 사용자의 스크롤이 하위 메뉴를 접었고, 옮긴 자리가 다음 패스들에도 그대로다.
    fn stays_folded_at(&mut self, offset: f32) {
        for pass in 0..5 {
            assert_eq!(self.menu.mark.open, 0, "pass {pass}");
            assert_eq!(self.offset(), offset, "pass {pass}: the user's scroll");
            self.menu.pass(Vec::new(), &[]);
        }
    }
}

/// 스크롤바의 누름과 뗌이 한 패스에 와도, 하위 행이 활성이던 목록이 부모를 보이려고 되돌아가지 않는다.
#[test]
fn a_click_beside_the_scroll_handle_in_one_pass_keeps_the_scroll() {
    let mut bar = OnBar::opened(3);
    let at = egui::pos2(bar.x, bar.top + bar.view - 5.0);
    bar.menu.point(at);
    assert_eq!(bar.menu.state(), marks(&[3, 0], 1), "a row of the submenu");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    bar.menu.pass(vec![button(true), button(false)], &[]);
    let offset = bar.offset();
    assert!(offset > 0.0, "the click scrolls the list");
    bar.stays_folded_at(offset);
    assert!(bar.parent_hidden());
    assert_eq!(bar.menu.state(), marks(&[3], 0));
}

/// 한 패스에 다 쓰이는 작은 휠로 접혀도 그 스크롤이 남는다.
fn wheel_folds_and_stays(mut bar: OnBar) {
    bar.menu.point(egui::pos2(bar.x, bar.top + 5.0));
    assert_eq!(bar.menu.state().0.len(), 2, "a row of the submenu");
    let before = bar.offset();
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 5.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    bar.menu.pass(vec![wheel], &[]);
    assert_eq!(bar.offset(), before - 5.0);
    bar.stays_folded_at(before - 5.0);
}

#[test]
fn a_small_wheel_over_a_hidden_parent_keeps_the_scroll() {
    let mut bar = OnBar::opened(3);
    bar.hide_parent(300.0);
    wheel_folds_and_stays(bar);
}

/// 끝 쪽 행은 아래 가장자리에 맞춰 보이므로 위로 조금만 스크롤해도 잘린다.
#[test]
fn a_small_wheel_that_cuts_the_parent_keeps_the_scroll() {
    wheel_folds_and_stays(OnBar::opened(30));
}

/// Esc와 ←로 접으면 가려진 부모 행을 보여 준다.
#[test]
fn folding_with_a_key_shows_the_hidden_parent() {
    for step in [MenuStep::Fold, MenuStep::Back] {
        let mut bar = OnBar::opened(3);
        bar.hide_parent(300.0);
        bar.menu.press(step);
        assert_eq!(bar.menu.state(), marks(&[3], 0), "{step:?}");
        assert!(!bar.parent_hidden(), "{step:?}");
        let label = bar.menu.label("many");
        assert!(
            label.top() >= bar.top && label.bottom() <= bar.top + bar.view,
            "{step:?}: {label:?}"
        );
    }
}
