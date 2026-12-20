//! WebView와 플러그인 surface의 문맥 메뉴. Linux에서는 GTK 메뉴를 열 수 없을 때도 쓴다.
use super::popup::PopupAction;
use crate::platform::native_menu::MenuItem;
use crate::theme::theme;
use tasty_ui_widgets::{MenuBody, MenuBodyItem, MenuBodyRow, MenuIconPainter, MenuMark};

pub(crate) const ID: &str = "fallback_menu";
pub(crate) struct Menu {
    items: Vec<MenuItem>,
    mark: MenuMark,
    pub size: egui::Vec2,
    pub choice: Option<u32>,
}

/// 펼침 UI가 없는 이 메뉴에서도 모든 하위 항목을 고를 수 있게 한 단계 목록으로 편다.
/// 부모는 비활성 머리글이 되고 자식이 그 아래에 이어진다. 비활성 부모 아래의 항목은 모두 비활성이다.
fn flatten(items: &[MenuItem]) -> Vec<MenuItem> {
    fn push(out: &mut Vec<MenuItem>, items: &[MenuItem], reachable: bool) {
        for item in items {
            let mut row = item.clone();
            row.enabled = reachable && item.enabled;
            if item.submenu.is_some() {
                // 자식을 뺀 부모로 남긴다. 말단 행으로 바꾸면 라벨이 빈 머리글이 구분선이 된다.
                row.submenu = Some(Vec::new());
                row.enabled = false;
                row.shortcut = None;
            }
            out.push(row);
            if let Some(children) = &item.submenu {
                push(out, children, reachable && item.enabled);
            }
        }
    }
    let mut out = Vec::new();
    push(&mut out, items, true);
    out
}

/// 공용 메뉴 본문에 넘기는 항목.
fn body_items(items: &[MenuItem]) -> Vec<MenuBodyItem<'_>> {
    items
        .iter()
        .map(|item| {
            if item.is_separator() {
                return MenuBodyItem::Separator;
            }
            MenuBodyItem::Row(MenuBodyRow {
                id: None,
                label: &item.label,
                keys: item
                    .shortcut
                    .iter()
                    .flat_map(|s| s.parts.iter().map(String::as_str))
                    .collect(),
                icon: item.icon.map(|icon| -> MenuIconPainter<'_> {
                    Box::new(move |ui, rect, tint| {
                        egui::Image::from_bytes(
                            format!("bytes://fallback-{:?}.svg", egui::Id::new(icon.svg)),
                            icon.svg.as_bytes(),
                        )
                        .tint(tint)
                        .paint_at(ui, rect);
                    })
                }),
                enabled: item.enabled,
                tooltip: item.tooltip.as_deref(),
            })
        })
        .collect()
}

/// 메뉴 본문의 왼쪽 위. 자리는 테두리를 포함한 바깥 상자로 정한다. 축마다 누른 자리의 오른쪽·아래에 두고, 넘치면
/// 왼쪽·위로 뒤집는다. 어느 쪽에도 들지 않으면 뒤집지 않는다. 그 뒤 `room` 안으로 옮긴다.
fn place(at: egui::Pos2, body: egui::Vec2, room: egui::Rect, border: f32) -> egui::Pos2 {
    let axis = |at: f32, size: f32, min: f32, max: f32| {
        let start = if at + size > max && at - size >= min {
            at - size
        } else {
            at
        };
        start.min(max - size).max(min)
    };
    let outer = body + egui::Vec2::splat(border * 2.0);
    egui::pos2(
        axis(at.x, outer.x, room.left(), room.right()) + border,
        axis(at.y, outer.y, room.top(), room.bottom()) + border,
    )
}

/// 테두리를 포함한 메뉴가 쓸 수 있는 자리. 창 가장자리에서 여백만큼 안쪽이고, 팝업을 그리는 자리처럼 타이틀바 아래다.
/// 그릴 때의 제한(`PopupManager::draw_routed`)보다 좁아, 여기서 정한 자리와 크기를 그리기가 바꾸지 않는다.
fn room(ctx: &egui::Context, th: &crate::theme::Theme) -> egui::Rect {
    ctx.screen_rect()
        .shrink(th.fallback_menu_edge_margin().value())
        .intersect(super::sidebar::tools::room(ctx))
}

impl Menu {
    pub fn new(ctx: &egui::Context, items: &[MenuItem], at: egui::Pos2) -> (Self, egui::Pos2) {
        let th = theme();
        let room = room(ctx, &th);
        let items = flatten(items);
        let size = MenuBody::context(&th, &body_items(&items)).size(ctx, &th, room.size());
        let pos = place(at, size, room, th.border_width.value());
        (
            Self {
                items,
                mark: MenuMark::new(ctx),
                size,
                choice: None,
            },
            pos,
        )
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        keys: &mut super::popup::keys::PopupKeys,
    ) -> PopupAction {
        let th = theme();
        let presses = super::menu_keys::take(keys);
        let items = body_items(&self.items);
        let Some(row) = MenuBody::context(&th, &items).show(ui, &th, &mut self.mark, &presses)
        else {
            return PopupAction::None;
        };
        self.choice = Some(self.items[row].id);
        PopupAction::Close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submenus_become_disabled_headers_with_flat_children() {
        let items = [
            MenuItem::new(1, "a"),
            MenuItem::submenu(
                "parent",
                vec![
                    MenuItem::new(11, "b"),
                    MenuItem::separator(),
                    MenuItem::disabled(12, "c"),
                    MenuItem::submenu("nested", vec![MenuItem::new(21, "d")]),
                ],
            ),
            MenuItem {
                enabled: false,
                ..MenuItem::submenu(
                    "off",
                    vec![
                        MenuItem::new(31, "e"),
                        MenuItem::submenu("off nested", vec![MenuItem::new(41, "f")]),
                    ],
                )
            },
            MenuItem::submenu("empty", Vec::new()),
            MenuItem::submenu("", vec![MenuItem::new(51, "h")]),
            MenuItem::new(2, "g"),
        ];
        let flat = flatten(&items);
        assert!(
            flat.iter()
                .all(|i| i.submenu.as_ref().is_none_or(Vec::is_empty))
        );
        let separators = flat.iter().filter(|i| i.is_separator()).count();
        assert_eq!(separators, 1, "an unnamed parent stays a header");
        let rows: Vec<_> = flat
            .iter()
            .map(|i| (i.label.as_str(), i.enabled.then_some(i.id)))
            .collect();
        assert_eq!(
            rows,
            [
                ("a", Some(1)),
                ("parent", None),
                ("b", Some(11)),
                ("", None),
                ("c", None),
                ("nested", None),
                ("d", Some(21)),
                ("off", None),
                ("e", None),
                ("off nested", None),
                ("f", None),
                ("empty", None),
                ("", None),
                ("h", Some(51)),
                ("g", Some(2)),
            ]
        );
    }
    #[test]
    fn a_hidden_row_is_revealed_before_a_fresh_press_can_activate_it() {
        use crate::adapters::ui::popup::{PopupKeyboard, keys::PopupKeys};
        let ctx = egui::Context::default();
        let mut menu = Menu {
            items: (0..30).map(|i| MenuItem::new(i, "row")).collect(),
            mark: MenuMark::at(&ctx, 29),
            size: egui::vec2(200., 120.),
            choice: None,
        };
        let mut frame = |events: Vec<egui::Event>| {
            let _frame = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, menu.size)),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut keys =
                            PopupKeys::new(ctx, true, PopupKeyboard::Keys, &Default::default());
                        let _action = menu.draw(ui, &mut keys);
                    });
                },
            );
            menu.choice
        };
        let key = |key, repeat| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                modifiers: egui::Modifiers::NONE,
                pressed: true,
                repeat,
            }]
        };
        assert_eq!(frame(vec![]), None);
        assert_eq!(frame(key(egui::Key::Enter, false)), None);
        for _ in 0..40 {
            assert_eq!(frame(vec![]), None);
        }
        assert_eq!(frame(key(egui::Key::Enter, true)), None);
        assert_eq!(frame(key(egui::Key::Space, false)), Some(29));
    }
    #[test]
    fn opening_position_does_not_take_the_keyboard_selection() {
        use crate::adapters::ui::popup::{PopupKeyboard, keys::PopupKeys};
        let ctx = egui::Context::default();
        let pos = egui::pos2(30., 20.);
        let _out = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(pos)],
                ..Default::default()
            },
            |_| {},
        );
        let mut menu = Menu {
            items: vec![MenuItem::new(1, "first"), MenuItem::new(2, "second")],
            mark: MenuMark::at(&ctx, 1),
            size: egui::vec2(200., 120.),
            choice: None,
        };
        for (at, expected) in [(pos, 1), (pos, 1), (egui::pos2(1., 1.), 1), (pos, 0)] {
            let _out = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(at)],
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, menu.size)),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut keys =
                            PopupKeys::new(ctx, true, PopupKeyboard::Keys, &Default::default());
                        let _action = menu.draw(ui, &mut keys);
                    });
                },
            );
            let items = body_items(&menu.items);
            let marked = MenuBody::context(&theme(), &items).marked(&menu.mark);
            assert_eq!(marked, Some(expected));
        }
    }

    /// 정본 `placeFallbackMenu`와 같은 자리. 본문 98에 테두리 1을 더한 바깥 상자가 100이고 여백은 8이다.
    #[test]
    fn the_outer_box_flips_at_the_edge_and_stays_in_the_room() {
        let corner = |v| egui::pos2(v, v);
        let room = egui::Rect::from_min_max(egui::pos2(8., 8.), egui::pos2(392., 392.));
        for (click, outer) in [
            // 오른쪽에 꼭 맞으면 그대로, 한 픽셀이라도 넘치면 뒤집는다.
            (292., 292.),
            (293., 193.),
            // 왼쪽·위 여백 안을 눌러도 여백을 지킨다.
            (0., 8.),
            (8., 8.),
            // 오른쪽·아래 여백 안을 눌러도 뒤집은 자리가 여백을 넘지 않는다.
            (392., 292.),
            (400., 292.),
        ] {
            let pos = place(corner(click), egui::Vec2::splat(98.), room, 1.);
            assert_eq!(pos, corner(outer + 1.), "click at {click}");
        }
        // 어느 쪽에도 들지 않으면 뒤집지 않고 끝 여백에 맞춘다.
        let pos = place(corner(200.), egui::Vec2::splat(298.), room, 1.);
        assert_eq!(pos, corner(93.));
        // 창보다 큰 메뉴는 여백 안 크기로 잰 뒤라 위 여백에 붙는다.
        let pos = place(corner(200.), egui::Vec2::splat(382.), room, 1.);
        assert_eq!(pos, corner(9.));
    }
}
