//! WebView와 플러그인 surface의 문맥 메뉴. Linux에서는 GTK 메뉴를 열 수 없을 때도 쓴다.
use super::super::popup::PopupAction;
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
                            format!("bytes://fallback-{:?}.svg", egui::Id::unique(icon.svg)),
                            icon.svg.as_bytes(),
                        )
                        .tint(tint)
                        .paint_at(ui, rect);
                    })
                }),
                enabled: item.enabled,
                tooltip: item.tooltip.as_deref(),
                submenu: item.submenu.as_deref().map(body_items),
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
    ctx.viewport_rect()
        .shrink(th.fallback_menu_edge_margin().value())
        .intersect(super::super::chrome::sidebar::tools::room(ctx))
}

impl Menu {
    pub fn new(ctx: &egui::Context, items: &[MenuItem], at: egui::Pos2) -> (Self, egui::Pos2) {
        let th = theme();
        let room = room(ctx, &th);
        let size = MenuBody::context(&th, &body_items(items)).size(ctx, &th, room.size());
        let pos = place(at, size, room, th.border_width.value());
        (
            Self {
                items: items.to_vec(),
                mark: MenuMark::new(ctx),
                size,
                choice: None,
            },
            pos,
        )
    }

    /// 열린 채로 항목을 바꾼다. 쓰는 시험이 debug 빌드에만 있다.
    #[cfg(all(test, debug_assertions))]
    pub(in super::super) fn set_items(&mut self, items: &[MenuItem]) {
        self.items = items.to_vec();
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        keys: &mut super::super::popup::key_input::keys::PopupKeys,
        instance: super::super::popup::PopupInstanceId,
    ) -> PopupAction {
        let th = theme();
        let items = body_items(&self.items);
        let body = MenuBody::context(&th, &items);
        let room = room(ui.ctx(), &th);
        let Some(path) =
            super::super::menus::menu_keys::show(ui, &body, room, &mut self.mark, keys, instance)
        else {
            return PopupAction::None;
        };
        self.choice = item_at(&self.items, &path).map(|item| item.id);
        PopupAction::Close
    }
}

/// 단계마다의 줄 번호 `path`가 가리키는 항목.
fn item_at<'a>(items: &'a [MenuItem], path: &[usize]) -> Option<&'a MenuItem> {
    let (row, deeper) = path.split_first()?;
    let item = items.get(*row)?;
    if deeper.is_empty() {
        return Some(item);
    }
    item_at(item.submenu.as_deref()?, deeper)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ui::popup::PopupInstanceId;
    #[test]
    fn a_hidden_row_is_revealed_before_a_fresh_press_can_activate_it() {
        use crate::adapters::ui::popup::{PopupKeyboard, key_input::keys::PopupKeys};
        let ctx = tasty_egui_theme::new_context();
        let mut menu = Menu {
            items: (0..30).map(|i| MenuItem::new(i, "row")).collect(),
            mark: MenuMark::at(&ctx, &[29], 0),
            size: egui::vec2(200., 120.),
            choice: None,
        };
        let mut frame = |events: Vec<egui::Event>| {
            ctx.run_pass(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, menu.size)),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let mut keys =
                                PopupKeys::new(ctx, true, PopupKeyboard::Keys, &Default::default());
                            let _action = menu.draw(ui, &mut keys, PopupInstanceId::NONE);
                        })
                    });
                },
            )
            .textures_delta
            .clear();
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
        use crate::adapters::ui::popup::{PopupKeyboard, key_input::keys::PopupKeys};
        let ctx = tasty_egui_theme::new_context();
        let pos = egui::pos2(30., 20.);
        ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(pos)],
                ..Default::default()
            },
            |_| {},
        )
        .textures_delta
        .clear();
        let mut menu = Menu {
            items: vec![MenuItem::new(1, "first"), MenuItem::new(2, "second")],
            mark: MenuMark::at(&ctx, &[1], 0),
            size: egui::vec2(200., 120.),
            choice: None,
        };
        for (at, expected) in [(pos, 1), (pos, 1), (egui::pos2(1., 1.), 1), (pos, 0)] {
            ctx.run_pass(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(at)],
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, menu.size)),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let mut keys =
                                PopupKeys::new(ctx, true, PopupKeyboard::Keys, &Default::default());
                            let _action = menu.draw(ui, &mut keys, PopupInstanceId::NONE);
                        })
                    });
                },
            )
            .textures_delta
            .clear();
            let items = body_items(&menu.items);
            let marked = MenuBody::context(&theme(), &items).marked(&menu.mark);
            assert_eq!(marked, [expected]);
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
