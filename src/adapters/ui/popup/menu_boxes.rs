//! Tasty가 직접 그리는 메뉴가 펼친 하위 상자의 등록부. 하위 상자는 egui 팝업이 아니라 본문이 그리는 별도 Area라,
//! 열림과 자리를 본문이 그린 패스마다 여기에 남긴다. 자식 팝업 등록부(`child_overlay_rects`·`child_layer_ids`·
//! `child_popup_open`)를 읽는 판정이 이 값도 함께 본다.
//!
//! 그린 상자와 열림은 다른 값이다. 포인터는 그린 뒤에 하위 메뉴를 열거나 접는다. 자리와 레이어를 묻는 판정은 그 패스에
//! 그린 상자([`boxes`])를, Esc 판정은 다음에 그릴 상태([`submenu_open`])를 읽는다.

use tasty_ui_widgets::MenuMark;

use super::PopupInstanceId;

/// 메뉴 하나의 하위 메뉴.
#[derive(Clone, Default)]
struct Submenus {
    /// 하위 메뉴가 열려 있는지. 아직 그리지 않은 것도 센다.
    open: bool,
    /// 마지막 패스에 그린 하위 상자의 레이어 id와 테두리를 포함한 영역. 얕은 상자부터다.
    drawn: Vec<(egui::Id, egui::Rect)>,
}

type MenuBoxMap = std::collections::HashMap<PopupInstanceId, Submenus>;

fn registry_id() -> egui::Id {
    egui::Id::unique("popup.menu_box_registry")
}

/// 메뉴 본문을 그린 뒤 그 하위 메뉴를 보고한다.
pub(crate) fn report(ctx: &egui::Context, instance: PopupInstanceId, mark: &MenuMark) {
    let submenus = Submenus {
        open: mark.submenu_open(),
        drawn: mark
            .submenu_boxes()
            .map(|(layer, rect)| (layer.id, rect))
            .collect(),
    };
    ctx.memory_mut(|m| {
        m.data
            .get_temp_mut_or_default::<MenuBoxMap>(registry_id())
            .insert(instance, submenus);
    });
}

/// `instance`가 마지막 패스에 그린 하위 상자. 얕은 상자부터다.
pub(crate) fn boxes(ctx: &egui::Context, instance: PopupInstanceId) -> Vec<(egui::Id, egui::Rect)> {
    registered(ctx, instance).drawn
}

/// `instance`의 하위 메뉴가 열려 있는지.
pub(super) fn submenu_open(ctx: &egui::Context, instance: PopupInstanceId) -> bool {
    registered(ctx, instance).open
}

/// `open`이 거짓인 인스턴스의 항목을 지운다.
pub(super) fn retain(ctx: &egui::Context, open: impl Fn(PopupInstanceId) -> bool) {
    ctx.memory_mut(|m| {
        m.data
            .get_temp_mut_or_default::<MenuBoxMap>(registry_id())
            .retain(|owner, _| open(*owner));
    });
}

fn registered(ctx: &egui::Context, instance: PopupInstanceId) -> Submenus {
    ctx.memory(|m| {
        m.data
            .get_temp::<MenuBoxMap>(registry_id())?
            .remove(&instance)
    })
    .unwrap_or_default()
}
