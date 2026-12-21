//! 버튼 아래 메뉴(정본 `MenuPanel`·`MenuButton`): Add widget, Move to, Add item.
//!
//! egui 팝업은 배치와 바깥 누름·Escape 닫기만 주므로 키·닫힘·포커스 계약을 여기서 따로 지킨다: 열면 첫
//! 사용 가능 항목이 활성이고, Up·Down은 사용 가능 항목만 지나며, Enter·Space가 고른다. Escape는 메뉴만 닫고 버튼에
//! 포커스를 돌려준다. 바깥 누름과 Tab(포커스 이탈)은 닫는다. 비활성 항목은 남고 이유를 오른쪽 툴팁으로 보인다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{MenuItemVariant, Tooltip, TooltipPlacement};

/// 메뉴 항목 하나.
#[derive(Clone)]
pub struct MenuEntry {
    /// 고른 항목을 알아보는 열쇠(정본 `key`).
    pub key: String,
    pub label: String,
    pub icon: Option<tasty_icons::Icon>,
    /// 라벨 앞에 accent-agent 점(플러그인 표본).
    pub dot: bool,
    /// 있으면 비활성이고 이 이유를 툴팁으로 보인다.
    pub reason: Option<String>,
}

impl MenuEntry {
    fn enabled(&self) -> bool {
        self.reason.is_none()
    }
}

/// 열린 메뉴 한 패스의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuOutcome {
    /// 그 위치의 항목을 골랐다. 메뉴는 닫히고 포커스는 버튼으로 간다.
    Pick(usize),
    /// 메뉴만 닫는다. `refocus`면 버튼에 포커스를 돌려준다(Escape).
    Close { refocus: bool },
}

/// 사용 가능한 첫 항목.
pub fn first_enabled(entries: &[MenuEntry]) -> Option<usize> {
    entries.iter().position(MenuEntry::enabled)
}

/// 열린 메뉴의 키를 읽고 소비한다. 버튼을 그리기 전에 불러 Enter·Space가 버튼을 다시 누르지 않게 한다. `active`는
/// 이번 패스의 활성 항목으로 고쳐진다.
pub fn menu_keys(
    ui: &egui::Ui,
    entries: &[MenuEntry],
    active: &mut Option<usize>,
) -> Option<MenuOutcome> {
    let enabled: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.enabled())
        .map(|(i, _)| i)
        .collect();
    if active.is_none_or(|a| !enabled.contains(&a)) {
        *active = enabled.first().copied();
    }
    let at = active.and_then(|a| enabled.iter().position(|i| *i == a));
    ui.input_mut(|input| {
        use egui::{Key, Modifiers};
        if input.consume_key(Modifiers::NONE, Key::Escape) {
            return Some(MenuOutcome::Close { refocus: true });
        }
        if input.key_pressed(Key::Tab) {
            return Some(MenuOutcome::Close { refocus: false });
        }
        if input.consume_key(Modifiers::NONE, Key::ArrowDown)
            && let Some(at) = at
        {
            *active = enabled.get((at + 1).min(enabled.len() - 1)).copied();
        }
        if input.consume_key(Modifiers::NONE, Key::ArrowUp)
            && let Some(at) = at
        {
            *active = enabled.get(at.saturating_sub(1)).copied();
        }
        let pick = input.consume_key(Modifiers::NONE, Key::Enter)
            | input.consume_key(Modifiers::NONE, Key::Space);
        if pick {
            return active.map(MenuOutcome::Pick);
        }
        None
    })
}

/// 메뉴 패널의 입력.
pub struct MenuPanelProps<'a> {
    /// 패널 영역 id.
    pub id: egui::Id,
    /// 메뉴를 연 버튼 사각형. 패널은 그 아래 space-xs에 선다.
    pub anchor: egui::Rect,
    /// 버튼 끝에 맞춘다(정본 `align="end"`, Move to).
    pub align_end: bool,
    pub entries: &'a [MenuEntry],
    pub active: Option<usize>,
    /// 이유 툴팁을 고정으로 연 항목의 열쇠(갤러리 프레임).
    pub tip: Option<&'a str>,
    /// 누름을 받지 않는다(갤러리 프레임).
    pub inert: bool,
}

/// 패널 폭: 가장 넓은 라벨과 아이콘 칸, 행 여백, 패널 여백, 테두리를 `tools-menu-min-width`~`max-width`에 넣는다.
fn panel_width(ctx: &egui::Context, th: &Theme, entries: &[MenuEntry]) -> f32 {
    let font = egui::FontId::proportional(th.font_size_body.value());
    let icon = th.icon_glyph_size_md.value() + th.spacing_sm.value();
    let widest = ctx.fonts_mut(|f| {
        entries
            .iter()
            .map(|e| {
                let text = f
                    .layout_no_wrap(e.label.clone(), font.clone(), egui::Color32::PLACEHOLDER)
                    .rect
                    .width();
                text + if e.icon.is_some() || e.dot { icon } else { 0.0 }
            })
            .fold(0.0_f32, f32::max)
    });
    let chrome = th.menu_item_padding_x().value() * 2.0
        + th.spacing_xs.value() * 2.0
        + th.border_width.value() * 2.0;
    let min = th.tools_menu_min_width().value();
    let max = th.tools_menu_max_width().value().max(min);
    (widest.ceil() + chrome).clamp(min, max)
}

/// 메뉴 패널을 버튼 아래에 그린다. 반환은 (누른 항목, 포인터가 이번 패스에 새로 들어가 활성이 될 항목, 패널 사각형).
pub fn draw_menu_panel(
    ui: &egui::Ui,
    th: &Theme,
    props: &MenuPanelProps<'_>,
) -> (Option<usize>, Option<usize>, egui::Rect) {
    let ctx = ui.ctx().clone();
    let width = panel_width(&ctx, th, props.entries);
    let gap = th.spacing_xs.value();
    let x = if props.align_end {
        props.anchor.right() - width
    } else {
        props.anchor.left()
    };
    let pos = egui::pos2(x, props.anchor.bottom() + gap);
    let mut picked = None;
    let mut hovered = None;
    let inner = egui::Area::new(props.id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .interactable(!props.inert)
        .show(&ctx, |ui| {
            egui::Frame::new()
                .fill(th.surface_raised().to_egui())
                .stroke(egui::Stroke::new(
                    th.border_width.value(),
                    th.border_default().to_egui(),
                ))
                .corner_radius(th.corner_radius.value())
                .shadow(th.shadow_popover().to_egui())
                .inner_margin(gap)
                .show(ui, |ui| {
                    let inner_w = width - gap * 2.0 - th.border_width.value() * 2.0;
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, entry) in props.entries.iter().enumerate() {
                        let icon = entry.icon;
                        let dot = entry.dot;
                        let paint = move |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
                            if let Some(icon) = icon {
                                icon.image(r.width(), c).paint_at(ui, r);
                            } else if dot {
                                let d = th.status_dot_size.value();
                                ui.painter().circle_filled(
                                    r.center(),
                                    d / 2.0,
                                    th.accent_agent().to_egui(),
                                );
                            }
                        };
                        let painter: Option<tasty_ui_widgets::IconPainter<'_>> =
                            (icon.is_some() || dot).then_some(&paint);
                        let response = tasty_ui_widgets::menu_item(
                            ui,
                            th,
                            painter,
                            &entry.label,
                            None,
                            MenuItemVariant::Normal,
                            props.active == Some(i),
                            entry.enabled(),
                        );
                        if let Some(reason) = &entry.reason {
                            if props.tip == Some(entry.key.as_str()) {
                                Tooltip::new(reason)
                                    .placement(TooltipPlacement::Right)
                                    .id_source(("bars-menu-tip", props.id, i))
                                    .show(ui, th, response.rect);
                            } else {
                                tasty_ui_widgets::hover_tooltip_toward(
                                    ui,
                                    th,
                                    &response,
                                    reason,
                                    TooltipPlacement::Right,
                                );
                            }
                        } else {
                            if response.hovered() {
                                hovered = Some(i);
                            }
                            if response.clicked() {
                                picked = Some(i);
                            }
                        }
                    }
                });
        });
    // 포인터가 새 행에 들어간 패스에만 활성을 넘긴다. 같은 행 위에 머무는 동안은 방향키가 고른 활성이 남는다.
    let hover_id = props.id.with("hovered-row");
    let last: Option<usize> = ctx.data(|d| d.get_temp(hover_id)).flatten();
    ctx.data_mut(|d| d.insert_temp(hover_id, hovered));
    let moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let entered = hovered.filter(|h| moved && last != Some(*h));
    (picked, entered, inner.response.rect)
}

/// 메뉴를 연 버튼의 포커스. 포인터로 연 패스에도 버튼에 포커스를 주어 다음 Tab·Shift+Tab이 버튼 옆으로 간다. 메뉴가
/// 열린 동안에는 ↑·↓와 Escape를 egui의 포커스 이동·해제에서 막아 메뉴가 받게 하고, 닫히면 막음을 푼다.
pub(super) fn hold_button_focus(ui: &egui::Ui, button: egui::Id, open: bool, just_opened: bool) {
    if just_opened {
        ui.memory_mut(|m| m.request_focus(button));
    }
    if ui.memory(|m| m.has_focus(button)) {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                button,
                egui::EventFilter {
                    vertical_arrows: open,
                    escape: open,
                    ..Default::default()
                },
            )
        });
    }
}

/// 이번 패스에 바깥(패널과 버튼 밖)을 눌렀는지.
pub(super) fn pressed_outside(ui: &egui::Ui, panel: egui::Rect, button: egui::Rect) -> bool {
    ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !panel.contains(p) && !button.contains(p))
    })
}
