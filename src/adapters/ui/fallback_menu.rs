//! WebView와 플러그인 surface의 문맥 메뉴. Linux에서는 GTK 메뉴를 열 수 없을 때도 쓴다.
use super::popup::PopupAction;
use crate::platform::native_menu::MenuItem;
use crate::theme::{Theme, theme};
use tasty_ui_widgets::{TooltipPlacement, WrappedMenuRow, hover_tooltip_toward};

pub(crate) const ID: &str = "fallback_menu";
pub(crate) struct Menu {
    items: Vec<MenuItem>,
    active: Option<usize>,
    last_pointer: Option<egui::Pos2>,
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

fn row<R>(item: &MenuItem, f: impl FnOnce(WrappedMenuRow<'_>) -> R) -> R {
    let keys: Vec<_> = item
        .shortcut
        .iter()
        .flat_map(|s| s.parts.iter().map(String::as_str))
        .collect();
    f(WrappedMenuRow {
        keys: &keys,
        label: &item.label,
        has_icon: item.icon.is_some(),
    })
}

fn axis(anchor: f32, span: f32, min: f32, max: f32) -> f32 {
    let start = if anchor + span <= max {
        anchor
    } else {
        anchor - span
    };
    start.clamp(min, (max - span).max(min))
}

fn measure(ctx: &egui::Context, th: &Theme, items: &[MenuItem], bounds: egui::Rect) -> egui::Vec2 {
    let border = th.border_width.value() * 2.;
    let margin = th.popup_content_margin().value() * 2.;
    let chrome = border + margin;
    let widest = items
        .iter()
        .filter(|i| !i.is_separator())
        .map(|i| row(i, |r| r.natural_width(ctx, th)))
        .fold(0., f32::max);
    let outer = (widest + chrome)
        .clamp(
            th.fallback_menu_min_width().value(),
            th.fallback_menu_max_width().value(),
        )
        .min(bounds.width());
    let height = |width| {
        items
            .iter()
            .map(|i| {
                if i.is_separator() {
                    2. * th.spacing_xs.value()
                } else {
                    row(i, |r| r.height(ctx, th, width))
                }
            })
            .sum::<f32>()
    };
    egui::vec2(
        (outer - border).max(1.),
        (height(outer - chrome) + margin)
            .min(bounds.height() - border)
            .max(1.),
    )
}

impl Menu {
    pub fn new(ctx: &egui::Context, items: &[MenuItem], at: egui::Pos2) -> (Self, egui::Pos2) {
        let th = theme();
        let bounds = ctx
            .screen_rect()
            .shrink(th.fallback_menu_edge_margin().value());
        let items = flatten(items);
        let size = measure(ctx, &th, &items, bounds);
        let pos = egui::pos2(
            axis(at.x, size.x, bounds.left(), bounds.right()),
            axis(at.y, size.y, bounds.top(), bounds.bottom()),
        );
        (
            Self {
                items,
                active: None,
                last_pointer: ctx.input(|i| i.pointer.latest_pos()),
                size,
                choice: None,
            },
            pos,
        )
    }

    fn step(&mut self, down: bool) {
        let n = self.items.len();
        let start = self
            .active
            .map_or(if down { n.saturating_sub(1) } else { 0 }, |i| i);
        self.active = (1..=n)
            .map(|d| {
                if down {
                    (start + d) % n
                } else {
                    (start + n - d) % n
                }
            })
            .find(|&i| self.items[i].enabled && !self.items[i].is_separator());
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        keys: &mut super::popup::keys::PopupKeys,
    ) -> PopupAction {
        let th = theme();
        let mut scroll = false;
        let mut confirm = false;
        for (key, repeat) in keys.take_presses_with_repeat(
            |mods, key, repeat| {
                (mods.is_none()
                    && matches!(
                        key,
                        egui::Key::ArrowDown
                            | egui::Key::ArrowUp
                            | egui::Key::Enter
                            | egui::Key::Space
                    ))
                .then_some((key, repeat))
            },
            |_| true,
        ) {
            if matches!(key, egui::Key::Enter | egui::Key::Space) {
                if repeat || self.active.is_none() {
                    continue;
                }
                confirm = true;
                break;
            }
            self.step(key == egui::Key::ArrowDown);
            scroll = true;
        }
        // 열기나 화살표 이동을 일으킨 프레임의 위치는 다음 실제 이동의 기준일 뿐이다.
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let moved = !scroll && !confirm && pointer.is_some() && pointer != self.last_pointer;
        self.last_pointer = pointer;
        let mut transfer = None;
        ui.spacing_mut().item_spacing.y = 0.;
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, item) in self.items.iter().enumerate() {
                    if item.is_separator() {
                        tasty_ui_widgets::menu_separator(ui, &th);
                        continue;
                    }
                    let icon = item.icon.map(|icon| {
                        move |ui: &mut egui::Ui, rect: egui::Rect, tint: egui::Color32| {
                            egui::Image::from_bytes(
                                format!("bytes://fallback-{:?}.svg", egui::Id::new(icon.svg)),
                                icon.svg.as_bytes(),
                            )
                            .tint(tint)
                            .paint_at(ui, rect);
                        }
                    });
                    let active = self.active == Some(i);
                    let response = row(item, |r| {
                        r.show(
                            ui,
                            &th,
                            icon.as_ref()
                                .map(|p| p as tasty_ui_widgets::IconPainter<'_>),
                            active,
                            item.enabled,
                        )
                    });
                    let visible = response.rect.intersect(ui.clip_rect()).is_positive();
                    if active && confirm && visible && item.enabled {
                        self.choice = Some(item.id);
                    } else if active && (scroll || confirm) {
                        response.scroll_to_me(None);
                    }
                    if moved && item.enabled && visible && response.hovered() && !active {
                        transfer = Some(i);
                    }
                    if let Some(text) = &item.tooltip {
                        hover_tooltip_toward(ui, &th, &response, text, TooltipPlacement::Right);
                    }
                    if item.enabled && response.clicked_by(egui::PointerButton::Primary) {
                        self.choice = Some(item.id);
                    }
                }
            });
        if let Some(index) = transfer {
            self.active = Some(index);
            ui.ctx().request_repaint();
        }
        if self.choice.is_some() {
            PopupAction::Close
        } else {
            PopupAction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_and_skips_disabled_and_separators() {
        let mut m = Menu {
            items: vec![
                MenuItem::disabled(1, "a"),
                MenuItem::new(2, "b"),
                MenuItem::separator(),
                MenuItem::new(3, "c"),
            ],
            size: egui::Vec2::ZERO,
            active: None,
            last_pointer: None,
            choice: None,
        };
        for (down, want) in [(false, 3), (true, 1), (true, 3), (false, 1)] {
            m.step(down);
            assert_eq!(m.active, Some(want));
        }
        m.items.truncate(1);
        m.active = None;
        m.step(true);
        assert_eq!(m.active, None);
    }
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
            active: Some(29),
            last_pointer: None,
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
        let mut menu = Menu {
            items: vec![MenuItem::new(1, "first"), MenuItem::new(2, "second")],
            active: Some(1),
            last_pointer: Some(pos),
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
            assert_eq!(menu.active, Some(expected));
        }
    }

    #[test]
    fn flips_then_clamps() {
        assert_eq!(axis(40., 50., 8., 92.), 40.);
        assert_eq!(axis(90., 50., 8., 92.), 40.);
        assert_eq!(axis(40., 80., 8., 92.), 8.);
    }
}
