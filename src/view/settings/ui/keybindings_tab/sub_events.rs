//! A shortcut, action and optional outgoing key share one wrapping row.
use super::*;
use tasty_settings::keybindings::{SUB_EVENT_FIELDS, SubEventAction, SubEventSlot};
use tasty_ui_widgets::{
    KeyRecorderAction, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, StackRow,
    key_recorder, select, settings_stack_row,
};

pub(super) fn draw(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    recording: &mut Option<RecordingSlot>,
    pending: &mut Option<PendingBinding>,
    capture: &KeyCapture,
) {
    let th = crate::theme::theme();
    if let Some(slot) = recording.as_ref()
        && let FieldKind::Outgoing(i) = slot.field_kind
        && let KeyCapture::Combo(token) = capture
    {
        settings.keybindings.sub_events[i].key.clone_from(token);
        *recording = None;
    }
    draw_keybinding_entries(
        ui,
        &mut settings.keybindings,
        RowLayout {
            general: &settings.general,
            label_col: th.kb_plugin_title_width(),
        },
        recording,
        pending,
        capture,
        &[],
    );
    ui.label(
        egui::RichText::new(t("settings.keybindings.sub_event.intro"))
            .color(th.text_muted().to_egui())
            .size(th.font_size_caption.value()),
    );
    entries::kb_row_gap(ui, &th);
    for (i, field) in SUB_EVENT_FIELDS.into_iter().enumerate() {
        let label = crate::i18n::t_fmt(
            "settings.keybindings.sub_event.slot_label",
            &(i + 1).to_string(),
        );
        let frame = StackRow {
            id: ui.scope_id().with(field),
            label_col: th.kb_plugin_title_width(),
            row_h: th.kb_plugin_row_min_height(),
            label: &label,
            hint: None,
            align_top: true,
        };
        let slot = &mut settings.keybindings.sub_events[i];
        settings_stack_row(ui, &th, frame, |ui| {
            ui.push_id(field, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = th.spacing_sm.value();
                    let enabled = pending.is_none() && recording.is_none();
                    combo_slots(ui, slot, &settings.general, field, recording, enabled);
                    let choices = [
                        SubEventAction::SendKey,
                        SubEventAction::NextTab,
                        SubEventAction::PrevTab,
                    ];
                    let mut index = choices
                        .iter()
                        .position(|v| *v == slot.action)
                        .unwrap_or_default();
                    if select(
                        ui,
                        &th,
                        field,
                        &mut index,
                        &[
                            t("settings.keybindings.sub_event.action_send_key"),
                            t("settings.keybindings.sub_event.action_next_tab"),
                            t("settings.keybindings.sub_event.action_prev_tab"),
                        ],
                        th.kb_plugin_mode_width().value(),
                        enabled,
                    ) {
                        slot.action = choices[index];
                    }
                    if slot.action == SubEventAction::SendKey {
                        outgoing(ui, slot, &settings.general, i, recording, pending.is_none());
                    }
                });
            });
            if !slot.key.is_empty() && !slot.is_live() {
                ui.label(crate::i18n::t_fmt(
                    "settings.keybindings.plugins.unrecognized_key",
                    &slot.key,
                ));
            }
        });
        entries::kb_row_gap(ui, &th);
    }
}

fn combo_slots(
    ui: &mut egui::Ui,
    slot: &SubEventSlot,
    general: &GeneralSettings,
    field: &str,
    recording: &mut Option<RecordingSlot>,
    enabled: bool,
) {
    use tasty_ui_widgets::{KbRecordSlot, kb_record_slot_sized};
    let th = crate::theme::theme();
    for idx in 0..=slot.combo.len() {
        let current = recording
            .as_ref()
            .is_some_and(|r| r.field_id == field && r.idx == idx);
        let value = slot
            .combo
            .get(idx)
            .map(|b| tasty_settings::KeybindingSettings::format_display(b, general));
        let state = if current {
            KbRecordSlot::Recording(t("settings.keybindings.hint_press_key"))
        } else if let Some(value) = &value {
            KbRecordSlot::Binding(value)
        } else if idx == 0 {
            KbRecordSlot::Empty(t("settings.keybindings.hint_none"))
        } else {
            KbRecordSlot::Add
        };
        let width = if idx > 0 && value.is_none() {
            th.kb_record_add_width()
        } else {
            th.kb_record_width()
        };
        if kb_record_slot_sized(
            ui,
            &th,
            state,
            width,
            th.kb_plugin_record_height(),
            enabled || current,
        )
        .clicked()
        {
            *recording = Some(RecordingSlot {
                field_id: field.into(),
                idx,
                field_kind: FieldKind::Combo,
            });
        }
    }
}

fn outgoing(
    ui: &mut egui::Ui,
    slot: &mut SubEventSlot,
    general: &GeneralSettings,
    i: usize,
    recording: &mut Option<RecordingSlot>,
    interactive: bool,
) {
    let th = crate::theme::theme();
    let value = tasty_settings::KeybindingSettings::format_display(&slot.key, general);
    let state = if recording
        .as_ref()
        .is_some_and(|r| r.field_kind == FieldKind::Outgoing(i))
    {
        KeyRecorderState::Recording
    } else if recording.is_some() {
        KeyRecorderState::Disabled(&value)
    } else if slot.key.is_empty() {
        KeyRecorderState::Empty
    } else if !slot.is_live() {
        KeyRecorderState::Invalid(&slot.key)
    } else {
        KeyRecorderState::Set(&value)
    };
    let labels = KeyRecorderLabels {
        empty: t("settings.keybindings.hint_none"),
        recording: t("settings.keybindings.hint_press_any_key"),
        clear: t("settings.keybindings.key_recorder_clear"),
        cancel: t("settings.keybindings.key_recorder_cancel"),
        tooltip: t("settings.keybindings.key_recorder_tooltip"),
    };
    match key_recorder(
        ui,
        &th,
        &KeyRecorderView {
            state,
            height: Some(th.kb_plugin_record_height()),
            labels,
            interactive,
        },
    ) {
        Some(KeyRecorderAction::StartRecording) => {
            *recording = Some(RecordingSlot {
                field_id: format!("outgoing_{i}"),
                idx: i,
                field_kind: FieldKind::Outgoing(i),
            })
        }
        Some(KeyRecorderAction::Cancel) => *recording = None,
        Some(KeyRecorderAction::Clear) => slot.key.clear(),
        None => {}
    }
}
