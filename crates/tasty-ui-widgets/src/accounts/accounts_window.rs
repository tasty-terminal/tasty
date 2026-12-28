//! 계정 창의 내용(정본 `accounts_window.jsx`): 머리, 페이지 목록, 페이지 영역과 그 상태. 본체와 갤러리가 함께 호출한다.
//!
//! 창 틀·그림자는 호출부 것이고 문구는 호출부가 넘긴다. 페이지 내용은 플러그인이 그리므로 `page` 클로저가 받은
//! 자리를 채운다. Tab 순서는 목록, 페이지, 머리의 닫기 버튼이다. egui 는 만든 순서로 포커스를 옮기므로 머리의 버튼을
//! 마지막에 만든다.

use tasty_type_appearance::theme::Theme;

use crate::{CenterState, ListCtrl, ListCtrlFocusRing, ListCtrlItem};

/// 고른 페이지의 상태.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountsPageState<'a> {
    /// 플러그인이 그린 페이지를 보인다.
    Ready,
    /// 페이지의 첫 프레임을 기다린다.
    Loading,
    /// 플러그인이 멈췄거나 페이지를 열지 못했다. `body`는 플러그인 이름을 넣은 설명이다.
    Stopped { body: &'a str },
}

/// 창의 문구.
#[derive(Clone, Copy, Debug)]
pub struct AccountsWindowCopy<'a> {
    pub title: &'a str,
    pub empty_title: &'a str,
    pub empty_body: &'a str,
    pub loading: &'a str,
    pub stopped_title: &'a str,
    pub retry: &'a str,
    pub close: &'a str,
}

/// 창에 보일 것.
#[derive(Clone, Copy, Debug)]
pub struct AccountsWindow<'a> {
    pub copy: AccountsWindowCopy<'a>,
    /// 페이지 제목. 목록 순서다. 비면 목록 없이 빈 상태 하나를 그린다.
    pub titles: &'a [&'a str],
    pub selected: usize,
    pub page: AccountsPageState<'a>,
    /// OS 제목 줄에 닫기 버튼이 있다. 있으면 머리에 두지 않는다.
    pub os_close: bool,
    /// 목록을 키 포커스를 쥔 모양으로 고정해 그린다(갤러리 표본).
    pub list_focused: bool,
}

/// 창에서 일어난 일과 자리.
#[derive(Clone, Copy, Debug, Default)]
pub struct AccountsWindowOutput {
    /// 누르거나 방향키로 고른 페이지.
    pub picked: Option<usize>,
    pub close: bool,
    pub retry: bool,
    /// 페이지 영역. 제공자가 없으면 `None`.
    pub page: Option<egui::Rect>,
    /// 목록이 키 포커스를 쥐고 있다.
    pub list_has_focus: bool,
    /// 머리의 닫기 버튼 상자.
    pub close_rect: Option<egui::Rect>,
}

/// `rect`에 창 내용을 그린다. `page`는 [`AccountsPageState::Ready`]일 때만 페이지 영역을 받아 부른다.
pub fn accounts_window(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    view: AccountsWindow<'_>,
    page: impl FnOnce(&mut egui::Ui, egui::Rect),
) -> AccountsWindowOutput {
    let mut out = AccountsWindowOutput::default();
    let header_bottom = rect.top() + theme.accounts_header_height().value();
    let header = rect.with_max_y(header_bottom);
    let body = rect.with_min_y(header_bottom);
    paint_header(ui, theme, header, &view);

    ui.painter()
        .rect_filled(body, 0.0, theme.bg_panel().to_egui());
    if view.titles.is_empty() {
        CenterState::empty(tasty_icons::USER, view.copy.empty_title)
            .sub_line(Some(view.copy.empty_body))
            .show_in(ui, theme, body);
    } else {
        let rule_left = body.left() + theme.accounts_list_width().value();
        list(ui, theme, body.with_max_x(rule_left), &view, &mut out);
        let area = body.with_min_x(rule_left + theme.border_width.value());
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rule_left, body.top()),
                egui::pos2(area.left(), body.bottom()),
            ),
            0.0,
            theme.separator.to_egui_premultiplied(),
        );
        out.page = Some(area);
        match view.page {
            AccountsPageState::Ready => page(ui, area),
            AccountsPageState::Loading => {
                CenterState::loading(view.copy.loading).show_in(ui, theme, area);
            }
            AccountsPageState::Stopped { body } => {
                out.retry = CenterState::error(view.copy.stopped_title)
                    .sub_line(Some(body))
                    .action(view.copy.retry, None)
                    .show_in(ui, theme, area)
                    .action_clicked;
            }
        }
    }

    if !view.os_close {
        let resp = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(close_rect(theme, header)),
                |ui| {
                    crate::IconButton::new().show(ui, theme, &|ui, rect, color| {
                        tasty_icons::CLOSE
                            .image(rect.width(), color)
                            .paint_at(ui, rect);
                    })
                },
            )
            .inner;
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, view.copy.close));
        out.close_rect = Some(resp.rect);
        out.close = resp.on_hover_text(view.copy.close).clicked();
    }
    out
}

/// 머리 여백. 정본 값은 창의 1px 보더 안쪽이라 보더가 없는 창에서는 `border_width`를 더한다(Plugins 창과 같다).
fn header_pads(theme: &Theme) -> (f32, f32) {
    (
        (theme.accounts_header_pad_left() + theme.border_width).value(),
        (theme.accounts_header_pad_right() + theme.border_width).value(),
    )
}

/// 머리에서 아래 1px 줄을 뺀 안쪽. 글리프·제목·버튼이 이 안에서 세로 가운데에 선다.
fn header_inner(theme: &Theme, header: egui::Rect) -> egui::Rect {
    header.with_max_y(header.bottom() - theme.border_width.value())
}

fn close_rect(theme: &Theme, header: egui::Rect) -> egui::Rect {
    let side = crate::ControlSize::Md.height(theme);
    let inner = header_inner(theme, header);
    let right = inner.right() - header_pads(theme).1;
    egui::Rect::from_min_size(
        egui::pos2(right - side, inner.center().y - side * 0.5),
        egui::vec2(side, side),
    )
}

/// 머리 띠, 글리프, 제목. 닫기 버튼은 마지막에 따로 만든다.
fn paint_header(ui: &egui::Ui, theme: &Theme, header: egui::Rect, view: &AccountsWindow<'_>) {
    let painter = ui.painter_at(header);
    let inner = header_inner(theme, header);
    painter.rect_filled(header, 0.0, theme.bg_sidebar().to_egui());
    painter.rect_filled(
        header.with_min_y(inner.bottom()),
        0.0,
        theme.separator.to_egui_premultiplied(),
    );
    let glyph = theme.icon_glyph_size_md.value();
    let glyph_rect = egui::Rect::from_min_size(
        egui::pos2(
            inner.left() + header_pads(theme).0,
            inner.center().y - glyph * 0.5,
        ),
        egui::vec2(glyph, glyph),
    );
    tasty_icons::USER
        .image(glyph, theme.accounts_header_glyph().to_egui())
        .paint_at(ui, glyph_rect);
    let left = glyph_rect.right() + (theme.spacing_xs + theme.spacing_sm).value();
    let right = if view.os_close {
        inner.right() - header_pads(theme).1
    } else {
        close_rect(theme, header).left() - theme.spacing_sm.value()
    };
    let ink = theme.text_primary().to_egui();
    let text = egui::RichText::new(view.copy.title)
        .size(theme.font_size_max.value())
        .strong()
        .color(ink);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (right - left).max(0.0),
        egui::TextStyle::Body,
    );
    let top = inner.center().y - galley.size().y * 0.5;
    painter.galley(egui::pos2(left, top), galley, ink);
}

/// 페이지 목록. 목록 전체가 Tab 정지점 하나이고, 포커스를 쥔 동안 위·아래·Home·End 가 옮기면서 고른다. 끝에서 돌지
/// 않는다.
fn list(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    view: &AccountsWindow<'_>,
    out: &mut AccountsWindowOutput,
) {
    ui.painter()
        .rect_filled(rect, 0.0, theme.bg_sidebar().to_egui());
    let last = view.titles.len() - 1;
    let selected = view.selected.min(last);
    let stop = ui.interact(
        rect,
        ui.scope_id().with("accounts_list"),
        egui::Sense::FOCUSABLE,
    );
    stop.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListBox, true, view.copy.title));
    // 누름으로 온 포커스는 링을 보이지 않는다(정본 `:focus-visible`). 키를 쓰면 보인다.
    let by_pointer_id = stop.id.with("by_pointer");
    let mut by_pointer = ui.data(|d| d.get_temp::<bool>(by_pointer_id).unwrap_or(false));
    out.list_has_focus = stop.has_focus();
    if stop.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                stop.id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        if let Some(to) = moved(ui, selected, last) {
            by_pointer = false;
            out.picked = (to != selected).then_some(to);
        }
    } else {
        by_pointer = false;
    }
    let shown = out.picked.unwrap_or(selected);

    let ring =
        (view.list_focused || (stop.has_focus() && !by_pointer)).then(|| ListCtrlFocusRing {
            rest: theme.accounts_list_focus_ring().to_egui(),
            hovered: theme.accounts_list_focus_ring_hover().to_egui(),
        });
    let items: Vec<ListCtrlItem<'_>> = view.titles.iter().map(|t| ListCtrlItem::new(t)).collect();
    // 부르는 쪽의 정렬과 관계없이 첫 행은 위에 선다.
    let builder = egui::UiBuilder::new()
        .max_rect(rect)
        .layout(egui::Layout::top_down(egui::Align::Min));
    ui.scope_builder(builder, |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("accounts_list_scroll")
            .auto_shrink([false, false])
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .show(ui, |ui| {
                let drawn = ListCtrl::new()
                    .chevron(false)
                    .width(rect.width())
                    .single_stop(ring)
                    .show(ui, theme, &items, Some(shown));
                if out.picked.is_some()
                    && let Some(row) = drawn.selected_rect
                {
                    ui.scroll_to_rect(row, None);
                }
                if let Some(i) = drawn.clicked {
                    stop.request_focus();
                    by_pointer = true;
                    out.picked = (i != selected).then_some(i);
                }
            });
    });
    ui.data_mut(|d| d.insert_temp(by_pointer_id, by_pointer));
}

/// 수식 키 없는 위·아래·Home·End 가 이번 패스에 옮긴 자리. 해당 키가 없으면 `None`이다.
fn moved(ui: &egui::Ui, from: usize, last: usize) -> Option<usize> {
    use egui::Key;
    ui.input_mut(|i| {
        let mut to = None;
        for (key, step) in [
            (Key::ArrowUp, Step::By(-1)),
            (Key::ArrowDown, Step::By(1)),
            (Key::Home, Step::To(0)),
            (Key::End, Step::To(last)),
        ] {
            for _ in 0..i.count_and_consume_key(egui::Modifiers::NONE, key) {
                let at = to.unwrap_or(from);
                to = Some(match step {
                    Step::By(d) => at.saturating_add_signed(d).min(last),
                    Step::To(at) => at,
                });
            }
        }
        to
    })
}

#[derive(Clone, Copy)]
enum Step {
    By(isize),
    To(usize),
}

/// 목록·구분선·페이지 최소 폭을 뺀 나머지는 페이지 몫이다. 시험이 자리를 대조한다.
#[cfg(test)]
fn page_left(theme: &Theme) -> tasty_type_geometry::length::LogicalPx {
    theme.accounts_list_width() + theme.border_width
}

#[cfg(test)]
#[path = "tests/accounts_window_tests.rs"]
mod tests;
