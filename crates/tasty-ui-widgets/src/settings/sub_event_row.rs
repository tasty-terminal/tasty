//! 설정 › 단축키 › 서브 이벤트의 슬롯 한 줄(정본 `ui_kits/terminal/overlays/kb_sub_events_subtab.jsx`).
//!
//! 제목 열 뒤에 조합 칸들, 동작 Select, (키 보내기일 때만) KeyRecorder를 차례로 놓는다. 줄에 들어갈 폭이 없으면
//! 컨트롤이 조합 칸의 x에서 다음 줄로 간다(정본 `flex-wrap`, 줄 간격 `space-xs`). KeyRecorder는 슬롯과 버튼이
//! 한 덩어리로 넘어간다. 모든 컨트롤의 높이는 `kb-plugin-record-height`다. 이 위젯은 그리고 사용자 동작만
//! 돌려주며, 녹화 상태와 값은 호스트가 바꾼다.

use tasty_type_appearance::theme::Theme;

use crate::controls::kb_record::{KbRecordSlot, kb_record_slot_sized};
use crate::controls::key_recorder::{
    KeyRecorderAction, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, key_recorder,
};
use crate::controls::select::select;
use crate::settings::kb_plugins::unrecognized_key_caption;
use crate::settings::settings_row_stack::{StackRow, settings_stack_row};

/// 보낼 키 칸.
#[derive(Debug, Clone, Copy)]
pub struct SubEventKey<'a> {
    pub state: KeyRecorderState<'a>,
    pub labels: KeyRecorderLabels<'a>,
    /// 사용자 동작을 받는지([`KeyRecorderView::interactive`]).
    pub interactive: bool,
}

/// 그릴 슬롯 한 줄.
#[derive(Debug, Clone, Copy)]
pub struct SubEventRowView<'a> {
    /// 이 줄의 egui ID 재료. 화면 안에서 슬롯마다 다르다.
    pub id_salt: &'a str,
    pub title: &'a str,
    /// 조합 칸과 그 칸이 누름을 받는지. 바인딩이 있으면 끝에 더하기 칸(또는 그 자리의 녹화 칸)이 온다.
    pub combo: &'a [(KbRecordSlot<'a>, bool)],
    /// 동작 Select의 항목과 고른 항목.
    pub actions: &'a [&'a str],
    pub action: usize,
    pub action_enabled: bool,
    /// 보낼 키. 키를 보내지 않는 동작이면 `None`이고 칸을 그리지 않는다.
    pub key: Option<SubEventKey<'a>>,
    /// 해석하지 못한 키의 안내와 저장된 키. 컨트롤 줄 아래에 그린다.
    pub error: Option<(&'a str, &'a str)>,
}

/// 사용자가 한 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubEventRowAction {
    /// 조합 칸(순번)을 눌렀다.
    RecordCombo(usize),
    /// 동작 Select에서 항목(순번)을 골랐다.
    SelectAction(usize),
    /// 보낼 키 칸의 동작.
    Key(KeyRecorderAction),
}

/// 슬롯 한 줄을 그리고 이번 프레임의 사용자 동작을 돌려준다.
pub fn sub_event_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &SubEventRowView<'_>,
) -> Option<SubEventRowAction> {
    let mut out = None;
    let frame = StackRow {
        id: ui.scope_id().with(view.id_salt),
        label_col: theme.kb_plugin_title_width(),
        row_h: theme.kb_plugin_row_min_height(),
        label: view.title,
        hint: None,
        align_top: true,
    };
    settings_stack_row(ui, theme, frame, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            ui.push_id(view.id_salt, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                    controls(ui, theme, view, &mut out);
                });
            });
            if let Some((label, key)) = view.error {
                unrecognized_key_caption(ui, theme, label, key);
            }
        });
    });
    out
}

fn controls(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &SubEventRowView<'_>,
    out: &mut Option<SubEventRowAction>,
) {
    let height = theme.kb_plugin_record_height();
    for (i, (slot, enabled)) in view.combo.iter().enumerate() {
        // 바인딩 뒤의 마지막 칸은 더하기 자리다. 그 칸을 녹화하는 동안에도 같은 최소 폭을 쓴다.
        let width = if i > 0 && i + 1 == view.combo.len() {
            theme.kb_record_add_width()
        } else {
            theme.kb_record_width()
        };
        if kb_record_slot_sized(ui, theme, *slot, width, height, *enabled).clicked() {
            *out = Some(SubEventRowAction::RecordCombo(i));
        }
    }
    let mut action = view.action;
    if select(
        ui,
        theme,
        view.id_salt,
        &mut action,
        view.actions,
        theme.kb_plugin_mode_width().value(),
        view.action_enabled,
    ) {
        *out = Some(SubEventRowAction::SelectAction(action));
    }
    if let Some(key) = &view.key {
        let recorder = KeyRecorderView {
            state: key.state,
            height: Some(height),
            labels: key.labels,
            interactive: key.interactive,
        };
        if let Some(action) = key_recorder(ui, theme, &recorder) {
            *out = Some(SubEventRowAction::Key(action));
        }
    }
}
