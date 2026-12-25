//! A shortcut, action and optional outgoing key share one wrapping row.
use super::*;
use tasty_settings::keybindings::{SUB_EVENT_FIELDS, SubEventAction, SubEventSlot};
use tasty_ui_widgets::{
    KbRecordSlot, KeyRecorderAction, KeyRecorderLabels, KeyRecorderState, SubEventKey,
    SubEventRowAction, SubEventRowView, sub_event_row,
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
        let slot = &mut settings.keybindings.sub_events[i];
        slot_row(
            ui,
            &th,
            slot,
            &settings.general,
            i,
            field,
            &label,
            recording,
            pending.is_none(),
        );
        entries::kb_row_gap(ui, &th);
    }
}

/// 슬롯 한 줄. 그리기는 갤러리와 같은 `sub_event_row`가 하고, 여기서는 상태를 넘기고 동작을 반영한다.
#[allow(clippy::too_many_arguments)] // reason: 한 줄이 읽고 바꾸는 화면 상태가 그만큼이다
fn slot_row(
    ui: &mut egui::Ui,
    th: &tasty_type_appearance::theme::Theme,
    slot: &mut SubEventSlot,
    general: &GeneralSettings,
    i: usize,
    field: &str,
    title: &str,
    recording: &mut Option<RecordingSlot>,
    no_pending: bool,
) {
    let idle = no_pending && recording.is_none();
    let shown: Vec<String> = slot
        .combo
        .iter()
        .map(|b| tasty_settings::KeybindingSettings::format_display(b, general))
        .collect();
    let combo: Vec<(KbRecordSlot<'_>, bool)> = (0..=shown.len())
        .map(|idx| {
            let current = recording
                .as_ref()
                .is_some_and(|r| r.field_id == field && r.idx == idx);
            let state = if current {
                KbRecordSlot::Recording(t("settings.keybindings.hint_press_key"))
            } else if let Some(value) = shown.get(idx) {
                KbRecordSlot::Binding(value)
            } else if idx == 0 {
                KbRecordSlot::Empty(t("settings.keybindings.hint_none"))
            } else {
                KbRecordSlot::Add
            };
            (state, idle || current)
        })
        .collect();
    let choices = [
        SubEventAction::SendKey,
        SubEventAction::NextTab,
        SubEventAction::PrevTab,
    ];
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
    let key = (slot.action == SubEventAction::SendKey).then_some(SubEventKey {
        state,
        labels: KeyRecorderLabels {
            empty: t("settings.keybindings.hint_none"),
            recording: t("settings.keybindings.hint_press_any_key"),
            clear: t("settings.keybindings.key_recorder_clear"),
            cancel: t("settings.keybindings.key_recorder_cancel"),
            tooltip: t("settings.keybindings.key_recorder_tooltip"),
        },
        interactive: no_pending,
    });
    let error = (!slot.key.is_empty() && !slot.is_live()).then(|| {
        (
            t("settings.keybindings.plugins.unrecognized_key"),
            slot.key.as_str(),
        )
    });
    let action = sub_event_row(
        ui,
        th,
        &SubEventRowView {
            id_salt: field,
            title,
            combo: &combo,
            actions: &[
                t("settings.keybindings.sub_event.action_send_key"),
                t("settings.keybindings.sub_event.action_next_tab"),
                t("settings.keybindings.sub_event.action_prev_tab"),
            ],
            action: choices
                .iter()
                .position(|v| *v == slot.action)
                .unwrap_or_default(),
            action_enabled: idle,
            key,
            error,
        },
    );
    match action {
        Some(SubEventRowAction::RecordCombo(idx)) => {
            *recording = Some(RecordingSlot {
                field_id: field.into(),
                idx,
                field_kind: FieldKind::Combo,
            })
        }
        Some(SubEventRowAction::SelectAction(index)) => slot.action = choices[index],
        Some(SubEventRowAction::Key(KeyRecorderAction::StartRecording)) => {
            *recording = Some(RecordingSlot {
                field_id: format!("outgoing_{i}"),
                idx: i,
                field_kind: FieldKind::Outgoing(i),
            })
        }
        Some(SubEventRowAction::Key(KeyRecorderAction::Cancel)) => *recording = None,
        Some(SubEventRowAction::Key(KeyRecorderAction::Clear)) => slot.key.clear(),
        None => {}
    }
}
