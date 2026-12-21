//! macOS 수식키 표시 스타일. 저장된 바인딩은 바꾸지 않는다.
//! 기호 글꼴의 누락을 피하려 symbol 스타일은 벡터 아이콘으로 그린다.
//! 관련 정책: docs/design/policies/key-mapping.md.

use crate::i18n::t;
use crate::settings::Settings;
use tasty_icons::Icon;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, SettingsRow, menu_option_icon, settings_label_column, vspace,
};

/// 표시 스타일 항목. symbol을 선택하면 버튼에는 아이콘만, 목록에는 아이콘과 라벨을 표시한다.
struct DisplayStyleOption {
    value: &'static str,
    label: &'static str,
    icon: Option<Icon>,
}

pub fn draw_general_display_tab(ui: &mut egui::Ui, settings: &mut Settings) {
    let th = crate::theme::theme();
    vspace(ui, th.spacing_sm);

    let rows = [
        SettingsRow::new(t("settings.general.alt_display_style_label")),
        SettingsRow::new(t("settings.general.option_display_style_label")),
        SettingsRow::new(t("settings.general.shift_display_style_label")),
    ];
    let col = settings_label_column(ui, &th, &rows);
    let [alt, option, shift] = rows;
    ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();
    alt.show(ui, &th, col, |ui| {
        display_style_combo(
            ui,
            &th,
            "alt_display_style",
            &mut settings.general.alt_display_style,
            &[
                DisplayStyleOption {
                    value: "alt",
                    label: t("settings.general.alt_display_style_alt"),
                    icon: None,
                },
                DisplayStyleOption {
                    value: "cmd",
                    label: t("settings.general.alt_display_style_cmd"),
                    icon: None,
                },
                DisplayStyleOption {
                    value: "symbol",
                    label: t("settings.general.alt_display_style_symbol"),
                    icon: Some(tasty_icons::CMD_KEY),
                },
            ],
        )
    });

    option.show(ui, &th, col, |ui| {
        display_style_combo(
            ui,
            &th,
            "option_display_style",
            &mut settings.general.option_display_style,
            &[
                DisplayStyleOption {
                    value: "option",
                    label: t("settings.general.option_display_style_option"),
                    icon: None,
                },
                DisplayStyleOption {
                    value: "symbol",
                    label: t("settings.general.option_display_style_symbol"),
                    icon: Some(tasty_icons::OPTION_KEY),
                },
            ],
        )
    });

    shift.show(ui, &th, col, |ui| {
        display_style_combo(
            ui,
            &th,
            "shift_display_style",
            &mut settings.general.shift_display_style,
            &[
                DisplayStyleOption {
                    value: "shift",
                    label: t("settings.general.shift_display_style_shift"),
                    icon: None,
                },
                DisplayStyleOption {
                    value: "symbol",
                    label: t("settings.general.shift_display_style_symbol"),
                    icon: Some(tasty_icons::SHIFT_KEY),
                },
            ],
        )
    });
}

/// 아이콘을 지원하는 표시 스타일 드롭다운 하나. 닫힌 트리거는 현재 선택이
/// `"symbol"` 이면 아이콘 단독(+chevronDown), 아니면 텍스트(+chevronDown). 트리거는 두 경우 모두 쉴 때
/// Select 틀(select-bg 채움, select-border 테두리)이다. 펼친
/// 옵션 리스트는 [`menu_item`] 행(아이콘 있으면 leading) + 활성 행 trailing 체크.
fn display_style_combo(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    value: &mut String,
    options: &[DisplayStyleOption],
) {
    let current = options
        .iter()
        .find(|o| o.value == value.as_str())
        .unwrap_or(&options[0]);

    let chevron_paint = |ui: &mut egui::Ui, rect: egui::Rect, color: egui::Color32| {
        tasty_icons::CHEVRON_DOWN
            .image(rect.height(), color)
            .paint_at(ui, rect);
    };
    let glyph = current.icon;
    let glyph_paint = move |ui: &mut egui::Ui, rect: egui::Rect, color: egui::Color32| {
        if let Some(icon) = glyph {
            icon.image(rect.height(), color).paint_at(ui, rect);
        }
    };

    let mut button = Button::new(if current.icon.is_some() {
        ""
    } else {
        current.label
    })
    .variant(ButtonVariant::Secondary)
    .select_rest(true)
    .trailing_icon(&chevron_paint);
    if current.icon.is_some() {
        button = button.leading_icon(&glyph_paint);
    }
    let resp = button.show(ui, theme);

    let popup_id = ui.make_persistent_id((id_salt, "display_style_popup"));
    if resp.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
        tasty_egui_theme::popup_below_widget(
            ui,
            popup_id,
            &resp,
            egui::PopupCloseBehavior::CloseOnClick,
            |ui| {
                // 목록은 트리거 폭 이상이고, 옵션 행이 라벨·아이콘·체크 자리에 맞춰 더 넓힌다.
                ui.set_min_width(resp.rect.width());
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut picked: Option<&'static str> = None;
                for opt in options {
                    let is_active = opt.value == value.as_str();
                    let icon_closure = opt.icon.map(|icon| {
                        move |ui: &mut egui::Ui, rect: egui::Rect, color: egui::Color32| {
                            icon.image(rect.height(), color).paint_at(ui, rect);
                        }
                    });
                    let icon_paint = icon_closure
                        .as_ref()
                        .map(|f| f as &dyn Fn(&mut egui::Ui, egui::Rect, egui::Color32));
                    // 현재 값은 공용 옵션 행의 selected(글자 + 오른쪽 체크, 채움 없음)다.
                    let row = menu_option_icon(ui, theme, icon_paint, opt.label, is_active);
                    if row.clicked() && !is_active {
                        picked = Some(opt.value);
                    }
                }
                if let Some(v) = picked {
                    *value = v.to_string();
                }
            },
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::painted_test_support::{paint, themes};

    /// 닫힌 표시 스타일 트리거는 아이콘만 보일 때와 글자가 보일 때 모두 Select rest 틀(select-bg 채움,
    /// select-border 테두리)이다.
    #[test]
    fn the_closed_trigger_reads_the_select_rest_tokens_for_icon_and_text() {
        for th in themes() {
            // 한 테마에서는 select-border와 button-secondary-border가 같은 값이라 채움·테두리 짝으로 가른다.
            assert_ne!(
                (th.select_bg(), th.select_border()),
                (th.button_secondary_bg(), th.button_secondary_border())
            );
            let want = (th.select_bg().to_egui(), th.select_border().to_egui());
            for current in ["symbol", "alt"] {
                let p = paint(|ui| {
                    let mut value = current.to_owned();
                    display_style_combo(
                        ui,
                        &th,
                        "display_style_test",
                        &mut value,
                        &[
                            DisplayStyleOption {
                                value: "alt",
                                label: "Alt",
                                icon: None,
                            },
                            DisplayStyleOption {
                                value: "symbol",
                                label: "Symbol",
                                icon: Some(tasty_icons::CMD_KEY),
                            },
                        ],
                    );
                });
                // Button은 채움과 테두리를 따로 그린다. 테두리 사각형과 같은 자리의 채움 사각형을 짝짓는다.
                let frames: Vec<_> = p
                    .stroked_rects()
                    .into_iter()
                    .map(|(rect, _, edge)| {
                        let fill = p
                            .shapes
                            .iter()
                            .find_map(|s| match s {
                                egui::Shape::Rect(r) if r.rect == rect && r.stroke.width == 0.0 => {
                                    Some(r.fill)
                                }
                                _ => None,
                            })
                            .unwrap_or(egui::Color32::TRANSPARENT);
                        (fill, edge)
                    })
                    .collect();
                assert_eq!(frames, vec![want], "{current}");
            }
        }
    }
}
