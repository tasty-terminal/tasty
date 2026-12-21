//! 하위 메뉴를 여는 부모 행과 펼친 하위 메뉴의 정적 그림. 앱은 이 메뉴를 OS 메뉴로 열므로 펼침과 배치는
//! OS가 정한다. 시안 `MenuItem`의 `submenu`·`open`과 `SidebarMenuFrame`의 모양만 옮긴다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{IconPainter, MenuItemVariant, menu_item, menu_item_with_hover};

use super::dialog as kit;
use crate::catalog::icons::CHEVRON_RIGHT;

/// 시안 메뉴 최소 폭(`minWidth: 176`, 테두리·안쪽 여백 포함).
pub const MENU_MIN_W: LogicalPx = LogicalPx(176.0);

/// 부모 행의 모습.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParentLook {
    Rest,
    /// 포인터나 키보드가 이 행에 있다.
    Marked,
    /// 하위 메뉴의 행이 표시를 가져가 부모는 호버 배경만 남는다.
    Open,
    /// 옮길 대상이 없어 펼쳐지지 않는다.
    Off,
}

/// 부모 행을 줄이지 않고 담는 메뉴의 바깥 폭. 최소 폭보다 좁아지지 않는다.
pub fn parent_menu_width(
    ctx: &egui::Context,
    theme: &Theme,
    has_icon: bool,
    label: &str,
) -> LogicalPx {
    let gap = theme.spacing_sm.value();
    let icon = if has_icon {
        theme.icon_glyph_size_md.value() + gap
    } else {
        0.0
    };
    let chevron = gap + theme.icon_glyph_size_sm.value();
    let font = egui::FontId::proportional(theme.font_size_body.value());
    let text = ctx.fonts_mut(|f| {
        f.layout_no_wrap(label.to_owned(), font, egui::Color32::PLACEHOLDER)
            .rect
            .width()
    });
    let chrome = theme.menu_item_padding_x().value() * 2.0
        + theme.popup_content_margin().value() * 2.0
        + theme.border_width.value() * 2.0;
    LogicalPx((text.ceil() + chrome + icon + chevron).max(MENU_MIN_W.value()))
}

/// 부모 행. 오른쪽 끝에 chevronRight(icon-size-sm)를 행 아이콘과 같은 색으로 둔다.
pub fn parent_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Option<IconPainter<'_>>,
    label: &str,
    look: ParentLook,
) -> egui::Rect {
    let rect = menu_item_with_hover(
        ui,
        theme,
        icon,
        label,
        None,
        MenuItemVariant::Normal,
        look == ParentLook::Marked,
        look != ParentLook::Off,
        look == ParentLook::Open,
    )
    .rect;
    let ink = match look {
        ParentLook::Rest | ParentLook::Open => theme.text_secondary(),
        ParentLook::Marked => theme.menu_item_part_fg_active(),
        ParentLook::Off => theme.state_disabled_fg(),
    };
    let size = theme.icon_glyph_size_sm.value();
    let center = egui::pos2(
        rect.right() - theme.menu_item_padding_x().value() - size * 0.5,
        rect.center().y,
    );
    CHEVRON_RIGHT.image(size, ink.to_egui()).paint_at(
        ui,
        egui::Rect::from_center_size(center, egui::Vec2::splat(size)),
    );
    rect
}

/// `menu`를 그리고 그 오른쪽에 하위 메뉴를 펼친다. `menu`는 부모 행의 자리를 돌려준다. 부모가 없으면 펼치지 않는다.
/// 두 상자는 테두리 하나만큼 겹치고 첫 행은 부모 행과 같은 높이에 놓인다.
pub fn with_submenu(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &[&str],
    marked: Option<usize>,
    menu: impl FnOnce(&mut egui::Ui) -> Option<egui::Rect>,
) {
    let drawn = ui.vertical(menu);
    let Some(parent) = drawn.inner else {
        return;
    };
    let border = theme.border_width.value();
    let ring = theme.popup_content_margin().value();
    let at = egui::pos2(
        drawn.response.rect.right() - border,
        parent.top() - ring - border,
    );
    let room = egui::Rect::from_min_size(
        at,
        egui::vec2(MENU_MIN_W.value(), drawn.response.rect.height()),
    );
    let mut side = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    menu_box(&mut side, theme, MENU_MIN_W, |ui| {
        for (i, label) in labels.iter().enumerate() {
            menu_item(
                ui,
                theme,
                None,
                label,
                None,
                MenuItemVariant::Normal,
                marked == Some(i),
                true,
            );
        }
    });
    ui.expand_to_include_rect(side.min_rect());
}

/// 바깥 폭이 `width`인 메뉴 상자. 안쪽 둘레는 네 변 모두 `popup-content-margin`이다.
pub fn menu_box<R>(
    ui: &mut egui::Ui,
    theme: &Theme,
    width: LogicalPx,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let ring = theme.popup_content_margin().value();
    let mut out = None;
    kit::frame_card_menu(ui, theme, kit::border_box_inner(theme, width), |ui| {
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(ring as i8))
            .show(ui, |ui| out = Some(add(ui)));
    });
    out
}
