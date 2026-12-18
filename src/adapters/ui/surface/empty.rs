//! EmptySurface의 egui 렌더링. 가운데 Surface Type 버튼과, 빈 자리가 된 사유가 있으면 그 위의 문장.
//! 모양은 갤러리와 같은 `tasty_ui_widgets::empty_surface`가 그린다. 여기서는 문장을 번역해 넘긴다.

use crate::model::{EmptyCause, EmptyReason, EmptySurface};
use crate::theme;

/// Action bubbled up from the empty surface UI.
pub enum EmptyAction {
    PowerOn(u32),
    /// User clicked the convert button. Carries the surface id to open the popup for.
    OpenConvertPopup(u32),
}

/// 사유 문장. 모델은 문구를 저장하지 않으므로 그릴 때 plugin 표시 이름으로 번역한다.
pub fn reason_sentence(reason: &EmptyReason) -> String {
    let name = reason.plugin_name.as_str();
    match reason.cause {
        EmptyCause::Disabled => crate::i18n::t_fmt("empty_surface.reason_plugin_disabled", name),
        EmptyCause::Removed => crate::i18n::t_fmt("empty_surface.reason_plugin_removed", name),
        EmptyCause::Disconnected => {
            crate::i18n::t_fmt("empty_surface.reason_plugin_disconnected", name)
        }
    }
}

/// Draw the EmptySurface body. Returns an EmptyAction if the user interacted.
/// `bed_focused` picks the bed value that shows focus across the whole surface.
pub fn draw_empty(
    ui: &mut egui::Ui,
    empty: &EmptySurface,
    bed_focused: bool,
) -> Option<EmptyAction> {
    let th = theme::theme();
    let off = empty.powered_off.as_ref().and_then(|s| s["kind"].as_str());
    let reason = off
        .map(|kind| crate::i18n::t_fmt("empty_surface.powered_off", kind))
        .or_else(|| empty.reason.as_ref().map(reason_sentence));
    let out = tasty_ui_widgets::empty_surface(
        ui,
        &th,
        ui.max_rect(),
        &tasty_ui_widgets::EmptySurfaceView {
            focused: bed_focused,
            button_label: crate::i18n::t(if off.is_some() {
                "empty_surface.power_on"
            } else {
                "convert_popup.title"
            }),
            reason: reason.as_deref(),
        },
    );
    out.button.clicked().then_some(if off.is_some() {
        EmptyAction::PowerOn(empty.id)
    } else {
        EmptyAction::OpenConvertPopup(empty.id)
    })
}
