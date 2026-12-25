//! 기기 이름. 버튼이나 Enter를 누를 때 정한다.

use super::parts::{block, head, measured, status_line};
use super::{HubAction, Page};
use crate::settings::settings_share::parts::Face;
use crate::{Button, ButtonVariant, Input, ShareTone};

/// 적은 이름을 어떻게 할 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubDeviceCheck {
    /// 정해 둔 이름과 같다.
    Same,
    Ready,
    TooLong,
    BadCharacters,
}

#[derive(Clone, Copy)]
pub struct HubDeviceView<'a> {
    /// 정해 둔 이름. 없으면 비어 있다.
    pub saved: &'a str,
    pub check: &'a dyn Fn(&str) -> HubDeviceCheck,
}

impl Page<'_, '_> {
    pub(super) fn device(
        &mut self,
        ui: &mut egui::Ui,
        device: HubDeviceView<'_>,
        typed: &mut String,
    ) {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_sm, |ui| {
            let title = copy.get("settings.hub.device");
            head(ui, theme, &title, None);
            let label = copy.get("settings.hub.device_set");
            let placeholder = copy.get("settings.hub.device_placeholder");
            let set = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                    let button = Button::new(&label).variant(ButtonVariant::Secondary);
                    let button_width = button.desired_width(ui, theme).value();
                    let rest = ui.available_width() - button_width - theme.spacing_sm.value();
                    let invalid = is_error((device.check)(typed));
                    let input = Input::new()
                        .id(ui.scope_id().with("settings_hub_device"))
                        .placeholder(&placeholder)
                        .invalid(invalid)
                        .width(rest.min(theme.field_width_xl.value()))
                        .show(ui, theme, typed);
                    input.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(
                            egui::Role::TextInput,
                            ui.is_enabled(),
                            &title,
                        );
                        info.current_text_value = Some(typed.clone());
                        info
                    });
                    let ready = (device.check)(typed) == HubDeviceCheck::Ready;
                    let entered =
                        input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let clicked = button.enabled(ready).show(ui, theme).clicked();
                    ready && (entered || clicked)
                })
                .inner;
            if set {
                self.press(HubAction::SetDevice);
            }
            let problem = match (device.check)(typed) {
                HubDeviceCheck::BadCharacters => Some("settings.hub.device_bad_chars"),
                HubDeviceCheck::TooLong => Some("settings.hub.device_too_long"),
                HubDeviceCheck::Same | HubDeviceCheck::Ready => None,
            };
            if let Some(key) = problem {
                status_line(ui, theme, ShareTone::Danger, &copy.get(key));
            }
            let muted = theme.text_muted().to_egui();
            for key in ["settings.hub.device_desc", "settings.hub.device_sent"] {
                let words = copy.get(key);
                measured(ui, theme, &words, Face::Caption, muted, theme.measure_xl);
            }
        });
    }
}

fn is_error(check: HubDeviceCheck) -> bool {
    matches!(
        check,
        HubDeviceCheck::TooLong | HubDeviceCheck::BadCharacters
    )
}
