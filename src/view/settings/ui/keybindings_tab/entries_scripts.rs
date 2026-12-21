//! Keybindings › Scripts 서브탭 — 등록 스크립트(`Settings.scripts`)에 단축키를 바인딩한다 (docs/features/hooks/index.md).
//!
//! 고정 액션과 달리 스크립트는 동적이라 `RecordingSlot.field_id` 를 `script:<id>` 규약으로
//! 재사용한다. 바인딩 소유권은 이 탭에 있고(Misc › Scripts 관리 창은 조회·진입만), combo 충돌은
//! 고정 액션 + 다른 스크립트 바인딩과 함께 검사한다.

use crate::i18n::t;
use crate::settings::{KeybindingSettings, Settings};

use super::{FieldKind, KeyCapture, RecordingSlot};
use tasty_ui_widgets::{
    KbRecordSlot, SettingsRow, StackRow, kb_record_slot, settings_label_column, settings_stack_row,
    vspace,
};

/// `RecordingSlot.field_id` 가 이 접두사면 스크립트 바인딩 슬롯.
const SCRIPT_SLOT_PREFIX: &str = "script:";

pub(super) fn draw_script_bindings(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    recording_field: &mut Option<RecordingSlot>,
    captured: &KeyCapture,
) {
    let th = crate::theme::theme();

    // 녹화된 combo 처리 — script: 슬롯만.
    if let Some(slot) = recording_field.clone()
        && let Some(script_id) = slot.field_id.strip_prefix(SCRIPT_SLOT_PREFIX)
    {
        match captured {
            KeyCapture::Combo(combo) => {
                match settings.keybindings.combo_conflict(combo, Some(script_id)) {
                    Some(conflict) => tracing::warn!(
                        target: "tasty_lua",
                        "script binding '{combo}' conflicts with {conflict} — ignored"
                    ),
                    None => settings
                        .keybindings
                        .set_script_binding(script_id, combo.clone()),
                }
                *recording_field = None;
            }
            KeyCapture::Clear => {
                // Escape — 바인딩 해제.
                settings
                    .keybindings
                    .set_script_binding(script_id, String::new());
                *recording_field = None;
            }
            KeyCapture::None => {}
        }
    }

    if settings.scripts.is_empty() {
        vspace(ui, th.spacing_sm);
        ui.label(
            egui::RichText::new(t("settings.keybindings.scripts_empty"))
                .size(th.font_size_caption.value())
                .color(th.text_muted()),
        );
        return;
    }

    // 스크립트 (id, 표시이름) — keybindings 를 변형하는 동안 registry 대여를 피하려 미리 수집.
    let scripts: Vec<(String, String)> = settings
        .scripts
        .iter()
        .map(|e| {
            let name = if e.name.is_empty() {
                e.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| e.id.clone())
            } else {
                e.name.clone()
            };
            (e.id.clone(), name)
        })
        .collect();
    // 라벨 열은 스크립트 이름 중 가장 긴 것에 맞추고 설정 행과 같은 범위로 clamp 한다.
    let name_rows: Vec<SettingsRow<'_>> = scripts
        .iter()
        .map(|(_, name)| SettingsRow::new(name))
        .collect();
    let label_col = settings_label_column(ui, &th, &name_rows);

    for (id, name) in &scripts {
        let slot_id = format!("{SCRIPT_SLOT_PREFIX}{id}");
        let is_recording = matches!(recording_field, Some(slot) if slot.field_id == slot_id);
        let current = settings
            .keybindings
            .script_binding_combo(id)
            .unwrap_or("")
            .to_string();

        // 서브탭 공유 폭의 라벨 열. 긴 사용자 스크립트 이름은 열 안에서 줄을 바꾸고, 버튼이 라벨 옆에
        // 들어가지 않으면 행을 쌓는다.
        let frame = StackRow {
            id: ui.scope_id().with(("kb_script", id)),
            label_col,
            row_h: th.kb_record_height(),
            label: name,
            hint: None,
            align_top: true,
        };
        settings_stack_row(ui, &th, frame, |ui| {
            let display = if is_recording {
                t("settings.keybindings.hint_press_key").to_string()
            } else if current.is_empty() {
                t("settings.keybindings.hint_none").to_string()
            } else {
                KeybindingSettings::format_display(&current, &settings.general)
            };
            let slot = if is_recording {
                KbRecordSlot::Recording(&display)
            } else if current.is_empty() {
                KbRecordSlot::Empty(&display)
            } else {
                KbRecordSlot::Binding(&display)
            };
            if kb_record_slot(ui, &th, slot, th.kb_record_width(), true).clicked() {
                *recording_field = Some(RecordingSlot {
                    field_id: slot_id.clone(),
                    idx: 0,
                    field_kind: FieldKind::Combo,
                });
            }
        });
        super::entries::kb_row_gap(ui, &th);
    }
}
