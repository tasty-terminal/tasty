//! 위젯 행(정본 `WidgetRow`)과 고정 길이 입력(정본 `LengthInput`).
//!
//! 행: 번호, 이름(플러그인 표본은 accent-agent 점), Length Select, 고정이면 px 입력과 단위, 위·아래, Move to, 제거.
//! 길이 입력은 포커스를 가진 동안 친 글자를 그대로 두고, 숫자만 있으면 범위(1~8192)에 넣어 초안에 쓴다. 그 밖의 글자는
//! 초안을 바꾸지 않는다. Enter와 포커스 이탈은 초안 값을 보인다.

use tasty_settings::{BarEdge, WidgetKind, WidgetLength, clamp_length};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{ControlSize, IconButton, Input, TooltipPlacement};

use super::{BarsAction, BarsCopy, WidgetView};

/// 행 하나의 입력.
pub(super) struct RowProps<'a> {
    pub index: usize,
    pub count: usize,
    pub edge: BarEdge,
    pub view: &'a WidgetView,
    pub copy: BarsCopy<'a>,
    /// 바가 꺼져 행 전체가 비활성이다.
    pub disabled: bool,
    /// 이 행 길이 입력의 글자(편집 중이면 창 상태의 글자, 갤러리 프레임이면 고정 글자).
    pub typed: Option<&'a str>,
    /// 갤러리 프레임이 글자를 고정했다(포커스 모양으로 그림).
    pub typed_pinned: bool,
    /// Move to 버튼에 포커스 모양을 고정한다(갤러리 프레임).
    pub pin_move_focus: bool,
    /// 이번 패스에 Move to 버튼에 포커스를 준다.
    pub focus_move: bool,
    /// Move to 메뉴가 열렸다(버튼을 눌린 모양으로).
    pub move_open: bool,
}

/// 행 한 패스의 결과.
pub(super) struct RowOutput {
    pub action: Option<BarsAction>,
    /// Move to 버튼을 눌렀다.
    pub move_pressed: bool,
    pub move_rect: egui::Rect,
    /// Move to 버튼의 위젯 id(포커스를 주고 잠글 때 쓴다).
    pub move_id: egui::Id,
    /// 길이 입력의 새 글자. `Some(None)`이면 편집 글자를 버린다(초안 값을 보임).
    pub typed: Option<Option<String>>,
}

/// 길이 입력의 글자를 해석한다: 숫자만이면 범위에 넣은 값이다(정본 `/^\d+$/`). 너무 긴 숫자는 상한이다.
pub fn parse_length(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(clamp_length(text.parse::<i64>().unwrap_or(i64::MAX)))
}

fn muted(th: &Theme, disabled: bool) -> egui::Color32 {
    if disabled {
        th.state_disabled_fg().to_egui()
    } else {
        th.text_muted().to_egui()
    }
}

fn icon_button(
    ui: &mut egui::Ui,
    th: &Theme,
    icon: tasty_icons::Icon,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let paint = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        icon.image(r.width(), c).paint_at(ui, r);
    };
    let response = IconButton::new()
        .size(ControlSize::Sm)
        .enabled(enabled)
        .show(ui, th, &paint);
    tasty_ui_widgets::hover_tooltip_toward(ui, th, &response, tip, TooltipPlacement::Top);
    response
}

/// 행 하나를 그린다.
pub(super) fn draw_row(ui: &mut egui::Ui, th: &Theme, props: &RowProps<'_>) -> RowOutput {
    let mut out = RowOutput {
        action: None,
        move_pressed: false,
        move_rect: egui::Rect::NOTHING,
        move_id: egui::Id::NULL,
        typed: None,
    };
    let enabled = !props.disabled;
    let w = props.view;
    let fixed = matches!(w.length, WidgetLength::Px(_));
    let gap = th.spacing_sm.value();
    let button = ControlSize::Sm.height(th);
    let index_w = th.spacing_lg.value();
    let select_w = th.field_width_md.value();
    let input_w = th.number_field_min_width().value();
    let unit_font = egui::FontId::monospace(th.font_size_caption.value());
    let unit_w = ui
        .painter()
        .layout_no_wrap(
            "px".to_string(),
            unit_font.clone(),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x;
    let length_part = if fixed {
        gap + input_w + th.number_field_unit_gap().value() + unit_w
    } else {
        0.0
    };
    let rest = index_w + gap + gap + select_w + length_part + (gap + button) * 4.0;
    let name_w = (ui.available_width() - rest).max(0.0);
    let row_h = th.settings_row_min_height().value();
    let identity = w.widget.identity();
    let row = ui.horizontal(|ui| {
        ui.set_min_height(row_h);
        ui.spacing_mut().item_spacing.x = gap;
        // 번호.
        let (index_rect, _) =
            ui.allocate_exact_size(egui::vec2(index_w, row_h), egui::Sense::hover());
        ui.painter().text(
            egui::pos2(index_rect.left(), index_rect.center().y),
            egui::Align2::LEFT_CENTER,
            (props.index + 1).to_string(),
            unit_font.clone(),
            muted(th, props.disabled),
        );
        // 이름.
        let (name_rect, _) =
            ui.allocate_exact_size(egui::vec2(name_w, row_h), egui::Sense::hover());
        let mut x = name_rect.left();
        if matches!(w.widget, super::RowWidget::Plugin { .. }) {
            let d = th.status_dot_size.value();
            ui.painter().circle_filled(
                egui::pos2(x + d / 2.0, name_rect.center().y),
                d / 2.0,
                th.accent_agent().to_egui(),
            );
            x += d + gap;
        }
        let ink = if props.disabled {
            th.state_disabled_fg().to_egui()
        } else {
            th.text_secondary().to_egui()
        };
        let mut job = egui::text::LayoutJob::single_section(
            w.widget.name(props.copy),
            egui::TextFormat::simple(egui::FontId::proportional(th.font_size_body.value()), ink),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width((name_rect.right() - x).max(0.0));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(x, name_rect.center().y - galley.size().y / 2.0),
            galley,
            ink,
        );
        // Length Select: 사이드바의 워크스페이스만 Fill을 고를 수 있다.
        let fill_offered = w.widget.kind() == Some(WidgetKind::Workspaces) && props.edge.down();
        let fill_label = (props.copy)("settings.bars.length_fill");
        let fixed_label = (props.copy)("settings.bars.length_fixed");
        let options: Vec<&str> = if fill_offered {
            vec![&fill_label, &fixed_label]
        } else {
            vec![&fixed_label]
        };
        let mut chosen = match (fill_offered, fixed) {
            (true, false) => 0,
            (true, true) => 1,
            (false, _) => 0,
        };
        let before = chosen;
        tasty_ui_widgets::select(
            ui,
            th,
            &format!("bars-length-{identity}"),
            &mut chosen,
            &options,
            select_w,
            enabled,
        );
        if chosen != before {
            out.action = Some(BarsAction::ChooseLength {
                row: props.index,
                fill: fill_offered && chosen == 0,
            });
        }
        if let WidgetLength::Px(px) = w.length {
            let mut text = props.typed.map_or_else(|| px.to_string(), str::to_string);
            let response = ui
                .scope(|ui| {
                    ui.spacing_mut().item_spacing.x = th.number_field_unit_gap().value();
                    let response = Input::new()
                        .mono(true)
                        .width(input_w)
                        .id(ui.scope_id().with(("bars-length-input", identity.as_str())))
                        .enabled(enabled)
                        .focus_look(props.typed_pinned)
                        .show(ui, th, &mut text);
                    let unit_ink = if props.disabled {
                        th.state_disabled_fg().to_egui()
                    } else {
                        th.number_field_unit_fg().to_egui()
                    };
                    ui.label(
                        egui::RichText::new("px")
                            .font(unit_font.clone())
                            .color(unit_ink),
                    );
                    response
                })
                .inner;
            if response.changed() {
                if let Some(px) = parse_length(&text) {
                    out.action = Some(BarsAction::SetLength {
                        row: props.index,
                        px,
                    });
                }
                out.typed = Some(Some(text));
            } else if !props.typed_pinned {
                let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if response.lost_focus()
                    || enter
                    || (!response.has_focus() && props.typed.is_some())
                {
                    out.typed = Some(None);
                }
            }
        }
        let up = icon_button(
            ui,
            th,
            tasty_icons::CHEVRON_UP,
            &(props.copy)("settings.bars.move_up"),
            enabled && props.index > 0,
        );
        if up.clicked() {
            out.action = Some(BarsAction::Swap {
                row: props.index,
                with: props.index - 1,
            });
        }
        let down = icon_button(
            ui,
            th,
            tasty_icons::CHEVRON_DOWN,
            &(props.copy)("settings.bars.move_down"),
            enabled && props.index + 1 < props.count,
        );
        if down.clicked() {
            out.action = Some(BarsAction::Swap {
                row: props.index,
                with: props.index + 1,
            });
        }
        let move_paint = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
            tasty_icons::MOVE.image(r.width(), c).paint_at(ui, r);
        };
        let move_button = |ui: &mut egui::Ui| {
            IconButton::new()
                .size(ControlSize::Sm)
                .enabled(enabled)
                .active(props.move_open)
                .show(ui, th, &move_paint)
        };
        let moved = if props.pin_move_focus {
            tasty_ui_widgets::pinned_focus(ui, move_button)
        } else {
            move_button(ui)
        };
        if props.focus_move && enabled {
            moved.request_focus();
        }
        if !props.move_open {
            tasty_ui_widgets::hover_tooltip_toward(
                ui,
                th,
                &moved,
                &(props.copy)("settings.bars.move_to"),
                TooltipPlacement::Top,
            );
        }
        out.move_pressed = moved.clicked();
        out.move_rect = moved.rect;
        out.move_id = moved.id;
        let remove = icon_button(
            ui,
            th,
            tasty_icons::CLOSE,
            &(props.copy)("settings.bars.remove"),
            enabled,
        );
        if remove.clicked() {
            out.action = Some(BarsAction::Remove { row: props.index });
        }
    });
    let rect = row.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - th.border_width.value() / 2.0,
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
    out
}
