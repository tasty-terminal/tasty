//! 설정 › 단축키 › 서브 이벤트의 슬롯 줄 예제(정본 `vendor/gallery/overlays-windows/sub-events.jsx`).
//!
//! 본체와 같은 `tasty_ui_widgets::sub_event_row`를 부른다. 조합 칸·Select·KeyRecorder가 한 줄에 놓일 때와
//! 폭이 모자라 줄이 바뀔 때의 자리를 보는 예제라 실제 녹화는 하지 않는다. 설정 본문 폭에서는 라벨이 컨트롤 옆에
//! 있고 보낼 키 칸이 조합 칸의 x에서 다음 줄로 간다. 동작 Select는 열 수 있지만 고른 값은 남기지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    KbRecordSlot, KeyRecorderLabels, KeyRecorderState, SubEventKey, SubEventRowView, sub_event_row,
};

use crate::i18n::{t, t_fmt};

/// 모든 컨트롤이 라벨 옆 한 줄에 들어가는 폭. 정본 견본의 패널 폭과 같다.
const WIDE_WIDTH: LogicalPx = LogicalPx(720.0);

/// 동작 Select도 다음 줄로 가는 좁은 폭. Plugins 서브탭의 좁은 폭 견본과 같다.
const NARROW_WIDTH: LogicalPx = LogicalPx(460.0);

struct Row {
    keys: Option<&'static str>,
    recording_combo: bool,
    action: usize,
    key: Option<KeyRecorderState<'static>>,
}

/// 견본 하나: 설명, 폭(`None`이면 설정 본문 폭), 줄들.
struct Specimen {
    caption: &'static str,
    width: Option<LogicalPx>,
    rows: Vec<Row>,
}

fn row(keys: Option<&'static str>, action: usize, key: Option<KeyRecorderState<'static>>) -> Row {
    Row {
        keys,
        recording_combo: false,
        action,
        key,
    }
}

fn specimens() -> Vec<Specimen> {
    use KeyRecorderState::{Disabled, Empty, Invalid, Recording, Set};
    vec![
        Specimen {
            caption: "set and unset — slot 1 sends a key · slot 2 switches tabs (no key field) · slot 3 is new · the key field wraps to the shortcut's x",
            width: None,
            rows: vec![
                row(Some("Ctrl+Alt+1"), 0, Some(Set("Escape"))),
                row(Some("Ctrl+Alt+Right"), 1, None),
                row(None, 0, Some(Empty)),
            ],
        },
        Specimen {
            caption: "recording slot 1's key to send — the other key fields are disabled",
            width: None,
            rows: vec![
                row(Some("Ctrl+Alt+1"), 0, Some(Recording)),
                row(Some("Ctrl+Alt+2"), 0, Some(Disabled("Enter"))),
            ],
        },
        Specimen {
            caption: "recording slot 1's shortcut",
            width: None,
            rows: vec![Row {
                recording_combo: true,
                ..row(None, 0, Some(Disabled("Escape")))
            }],
        },
        Specimen {
            caption: "a saved key to send that does not parse",
            width: None,
            rows: vec![row(Some("Ctrl+Alt+2"), 0, Some(Invalid("ctrl+nokey")))],
        },
        Specimen {
            caption: "wide (720) — every control on one line",
            width: Some(WIDE_WIDTH),
            rows: vec![
                row(Some("Ctrl+Alt+1"), 0, Some(Set("Escape"))),
                row(None, 0, Some(Empty)),
            ],
        },
        Specimen {
            caption: "narrow (460) — the action and the key field wrap, nothing runs past the edge",
            width: Some(NARROW_WIDTH),
            rows: vec![
                row(Some("Ctrl+Alt+1"), 0, Some(Set("Escape"))),
                row(None, 0, Some(Empty)),
            ],
        },
    ]
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xl.value();
        for (s, specimen) in specimens().iter().enumerate() {
            let width = specimen
                .width
                .unwrap_or(theme.settings_content_max_width())
                .value();
            ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                ui.label(
                    egui::RichText::new(specimen.caption)
                        .size(theme.font_size_caption.value())
                        .color(theme.text_muted().to_egui()),
                );
                // 행 모두에 공통인 설명은 서브탭 맨 위에 한 번 둔다.
                if s == 0 {
                    tasty_ui_widgets::settings_info_note(
                        ui,
                        theme,
                        t("settings.keybindings.sub_event.intro"),
                    );
                }
                for (i, row) in specimen.rows.iter().enumerate() {
                    draw_row(ui, theme, &format!("kb_sub_events_{s}_{i}"), i, row);
                }
            });
        }
    });
}

fn draw_row(ui: &mut egui::Ui, theme: &Theme, id_salt: &str, i: usize, row: &Row) {
    let recording = row.recording_combo
        || matches!(
            row.key,
            Some(KeyRecorderState::Recording | KeyRecorderState::Disabled(_))
        );
    let combo = match row.keys {
        _ if row.recording_combo => vec![(
            KbRecordSlot::Recording(t("settings.keybindings.hint_press_key")),
            true,
        )],
        Some(keys) => vec![
            (KbRecordSlot::Binding(keys), !recording),
            (KbRecordSlot::Add, !recording),
        ],
        None => vec![(
            KbRecordSlot::Empty(t("settings.keybindings.hint_none")),
            !recording,
        )],
    };
    let error = match row.key {
        Some(KeyRecorderState::Invalid(key)) => {
            Some((t("settings.keybindings.plugins.unrecognized_key"), key))
        }
        _ => None,
    };
    let title = t_fmt(
        "settings.keybindings.sub_event.slot_label",
        &(i + 1).to_string(),
    );
    // 고정 견본이라 동작은 버린다.
    let _ = sub_event_row(
        ui,
        theme,
        &SubEventRowView {
            id_salt,
            title: &title,
            combo: &combo,
            actions: &[
                t("settings.keybindings.sub_event.action_send_key"),
                t("settings.keybindings.sub_event.action_next_tab"),
                t("settings.keybindings.sub_event.action_prev_tab"),
            ],
            action: row.action,
            action_enabled: !recording,
            key: row.key.map(|state| SubEventKey {
                state,
                labels: KeyRecorderLabels {
                    empty: t("settings.keybindings.hint_none"),
                    recording: t("settings.keybindings.hint_press_any_key"),
                    clear: t("settings.keybindings.key_recorder_clear"),
                    cancel: t("settings.keybindings.key_recorder_cancel"),
                    tooltip: t("settings.keybindings.key_recorder_tooltip"),
                },
                interactive: false,
            }),
            error,
        },
    );
}
