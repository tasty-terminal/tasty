//! 목록 이동 키의 순수 계산. 행 포커스가 어느 행으로 가고 목록 view 가 얼마나 스크롤하는지를 egui 없이 정한다.
//! 규칙의 정본은 tasty-page spec `row-focus-and-list-keys`(start · ↑ ↓ · Home · End · PageUp · PageDown · scroll ·
//! inert rows)다.

/// 행 포커스를 옮기는 키.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoveKey {
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::file_picker_confirm_enabled;

/// 목록 view. 열 머리 아래 스크롤 영역의 위치와 높이다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ListView {
    /// 스크롤 위치(맨 위 0).
    pub(super) offset: LogicalPx,
    /// 보이는 높이.
    pub(super) height: LogicalPx,
    /// 행 높이(모든 행이 같다).
    pub(super) row_h: LogicalPx,
}

/// 이동 결과: 새 행 포커스 index 와 그 행을 보이게 하는 스크롤 위치.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Moved {
    pub(super) focus: usize,
    pub(super) offset: LogicalPx,
}

/// 행 경계 비교 허용치. 부동소수 스크롤 위치가 행 경계에 거의 닿은 경우를 닿은 것으로 본다.
const EPS: LogicalPx = LogicalPx(0.5);

impl ListView {
    /// `len` 에 행이 몇 개 들어가는지(소수 포함). 길이 둘의 비라 단위가 없다.
    fn rows_in(&self, len: LogicalPx) -> f32 {
        len / self.row_h
    }

    /// `index` 행의 위 끝.
    fn row_top(&self, index: usize) -> LogicalPx {
        self.row_h * index as f32
    }

    fn max_offset(&self, rows: usize) -> LogicalPx {
        (self.row_top(rows) - self.height).max(LogicalPx(0.0))
    }

    fn at(self, offset: LogicalPx, rows: usize) -> Self {
        Self {
            offset: offset.clamp(LogicalPx(0.0), self.max_offset(rows)),
            ..self
        }
    }

    /// 온전히 보이는 행 범위(양끝 포함). 한 행도 온전히 들어가지 않으면 None.
    fn fully_visible(&self, rows: usize) -> Option<(usize, usize)> {
        if rows == 0 || self.row_h <= LogicalPx(0.0) {
            return None;
        }
        let first = self.rows_in(self.offset - EPS).ceil().max(0.0) as usize;
        let end = self.rows_in(self.offset + self.height + EPS).floor() as usize;
        let last = end.min(rows).checked_sub(1)?;
        (first <= last).then_some((first, last))
    }

    /// 한 페이지 = view 에 들어가는 행 수 − 1(최소 1).
    fn page_rows(&self) -> usize {
        ((self.rows_in(self.height + EPS).floor() as usize).saturating_sub(1)).max(1)
    }
}

/// `index` 행 전체가 보이도록 가장 적게 움직인 스크롤 위치. 이미 보이면 그대로다.
pub(super) fn reveal(view: ListView, rows: usize, index: usize) -> LogicalPx {
    let top = view.row_top(index);
    let bottom = top + view.row_h;
    let offset = if top < view.offset - EPS {
        top
    } else if bottom > view.offset + view.height + EPS {
        bottom - view.height
    } else {
        view.offset
    };
    offset.clamp(LogicalPx(0.0), view.max_offset(rows))
}

/// 행 포커스를 `key` 로 옮긴다. `selectable[i]` 가 거짓인 행(폴더 모드 파일)은 모든 키가 건너뛴다.
/// 고를 수 있는 행이 없으면 None. 행 포커스가 view 밖이면 먼저 최소 거리로 보이게 한 뒤 그 행에서 동작한다.
pub(super) fn step(
    selectable: &[bool],
    focus: Option<usize>,
    view: ListView,
    key: MoveKey,
) -> Option<Moved> {
    let rows = selectable.len();
    let first = selectable.iter().position(|s| *s)?;
    let last = selectable.iter().rposition(|s| *s)?;
    let Some(from) = focus.filter(|i| *i < rows) else {
        let focus = match key {
            MoveKey::Down | MoveKey::PageDown | MoveKey::Home => first,
            MoveKey::Up | MoveKey::PageUp | MoveKey::End => last,
        };
        return Some(Moved {
            focus,
            offset: reveal(view, rows, focus),
        });
    };
    let view = view.at(reveal(view, rows, from), rows);
    let next_after = |i: usize| (i + 1..rows).find(|j| selectable[*j]);
    let prev_before = |i: usize| (0..i).rev().find(|j| selectable[*j]);
    let (focus, view) = match key {
        MoveKey::Down => (next_after(from).unwrap_or(from), view),
        MoveKey::Up => (prev_before(from).unwrap_or(from), view),
        MoveKey::Home => (first, view),
        MoveKey::End => (last, view),
        MoveKey::PageDown => page_down(selectable, from, view),
        MoveKey::PageUp => page_up(selectable, from, view),
    };
    Some(Moved {
        focus,
        offset: reveal(view, rows, focus),
    })
}

/// PageDown: 보이는 마지막 행 앞이면 그 행으로, 이미 그 행이면 한 페이지 내려 새 마지막 행으로. 끝에서는 멈춘다.
fn page_down(selectable: &[bool], from: usize, view: ListView) -> (usize, ListView) {
    let rows = selectable.len();
    let pick = |view: ListView| {
        let (_, last) = view.fully_visible(rows)?;
        (from + 1..=last).rev().find(|j| selectable[*j])
    };
    if let Some(i) = pick(view) {
        return (i, view);
    }
    let paged = view.at(view.offset + view.row_top(view.page_rows()), rows);
    match pick(paged) {
        Some(i) => (i, paged),
        None => match (from + 1..rows).find(|j| selectable[*j]) {
            Some(i) => (i, paged),
            None => (from, view),
        },
    }
}

/// PageUp: PageDown 의 대칭. 보이는 첫 행 뒤면 그 행으로, 이미 그 행이면 한 페이지 올려 새 첫 행으로.
fn page_up(selectable: &[bool], from: usize, view: ListView) -> (usize, ListView) {
    let rows = selectable.len();
    let pick = |view: ListView| {
        let (first, _) = view.fully_visible(rows)?;
        (first..from).find(|j| selectable[*j])
    };
    if let Some(i) = pick(view) {
        return (i, view);
    }
    let paged = view.at(view.offset - view.row_top(view.page_rows()), rows);
    match pick(paged) {
        Some(i) => (i, paged),
        None => match (0..from).rev().find(|j| selectable[*j]) {
            Some(i) => (i, paged),
            None => (from, view),
        },
    }
}

/// 피커 목록 키 하나의 조작.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListKey {
    /// 상위 폴더(Alt+↑).
    Parent,
    /// 확정(Enter).
    Confirm,
    /// 행 포커스 폴더로 들어가기(→).
    Into,
    /// 행 포커스 옮기기.
    Move(MoveKey),
    /// 행 포커스 행 고르기(Space).
    Pick,
    /// 상위 폴더(Backspace).
    Back,
}

/// 피커 노드 키맵. 위에서부터 맞춘다(Alt+↑ 가 ↑ 보다 먼저). 매처는 egui `matches_logically` 라 패턴에 없는
/// Shift·Alt 가 붙은 누름도 같은 조작이다. 세 모드가 같은 표를 쓴다.
const KEYMAP: [(egui::Modifiers, egui::Key, ListKey); 11] = [
    (egui::Modifiers::ALT, egui::Key::ArrowUp, ListKey::Parent),
    (egui::Modifiers::NONE, egui::Key::Enter, ListKey::Confirm),
    (egui::Modifiers::NONE, egui::Key::ArrowRight, ListKey::Into),
    (
        egui::Modifiers::NONE,
        egui::Key::ArrowDown,
        ListKey::Move(MoveKey::Down),
    ),
    (
        egui::Modifiers::NONE,
        egui::Key::ArrowUp,
        ListKey::Move(MoveKey::Up),
    ),
    (
        egui::Modifiers::NONE,
        egui::Key::Home,
        ListKey::Move(MoveKey::Home),
    ),
    (
        egui::Modifiers::NONE,
        egui::Key::End,
        ListKey::Move(MoveKey::End),
    ),
    (
        egui::Modifiers::NONE,
        egui::Key::PageUp,
        ListKey::Move(MoveKey::PageUp),
    ),
    (
        egui::Modifiers::NONE,
        egui::Key::PageDown,
        ListKey::Move(MoveKey::PageDown),
    ),
    (egui::Modifiers::NONE, egui::Key::Space, ListKey::Pick),
    (egui::Modifiers::NONE, egui::Key::Backspace, ListKey::Back),
];

/// 누름 하나의 피커 조작.
pub(super) fn classify(modifiers: egui::Modifiers, key: egui::Key) -> Option<ListKey> {
    KEYMAP
        .iter()
        .find(|(pattern, k, _)| *k == key && modifiers.matches_logically(*pattern))
        .map(|(_, _, op)| *op)
}

pub(crate) fn keymap(
    key: crate::adapters::ui::input::key_route::RouteKey,
    _: Option<&crate::settings::KeybindingSettings>,
) -> bool {
    key.key
        .is_some_and(|egui_key| list_keymap_receives(key.modifiers, egui_key))
}

/// 키 누름 하나가 피커 노드 키맵에 맞는지. 창 키 경로가 피커 노드에 줄지 정할 때 쓴다. 모드·payload 와 무관하다.
pub(crate) fn list_keymap_receives(modifiers: egui::Modifiers, key: egui::Key) -> bool {
    classify(modifiers, key).is_some()
}

/// 그리기 전에 아는, 키 몫을 가르는 값. 위젯 id 는 직전 프레임에 그린 값이다.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct WidgetIds {
    /// 저장 모드 이름 칸.
    pub(super) name_field: Option<egui::Id>,
    /// 경로 막대 `…` 메뉴 버튼과 그 메뉴의 popup id.
    pub(super) menu_button: Option<egui::Id>,
    pub(super) menu: Option<egui::Id>,
    /// 목록 세로 스크롤바. Tab 포커스를 받지만 Space 를 쓰지 않아 Space 는 목록 행 포커스 몫이다.
    pub(super) scrollbar: Option<egui::Id>,
    /// 직전 프레임에 피커가 화살표를 가져갈 때의 위젯 포커스. egui 가 그 화살표로 옮긴 포커스를 되돌린다.
    pub(super) focus_hold: Option<egui::Id>,
}

impl WidgetIds {
    fn key(ui: &egui::Ui) -> egui::Id {
        ui.scope_id().with("file_picker_widget_ids")
    }

    /// 직전 프레임에 저장한 값.
    pub(super) fn load(ui: &egui::Ui) -> Self {
        ui.ctx()
            .data(|d| d.get_temp::<Self>(Self::key(ui)))
            .unwrap_or_default()
    }

    /// 이번 프레임 값을 다음 프레임에 쓰게 둔다.
    pub(super) fn store(self, ui: &egui::Ui) {
        ui.ctx().data_mut(|d| d.insert_temp(Self::key(ui), self));
    }
}

/// 그리기 전에 이번 패스 피커 몫 키를 egui 입력에서 빼서 도착 순서대로 돌려준다. 몫 판정은 spec priority 순서다.
/// - 이 인스턴스의 `…` 메뉴가 열려 있으면 메뉴가 모든 키를 갖는다: 피커는 목록 키를 쓰지 않고 누름을 입력에 남겨 메뉴
///   행(Enter·Space 로 고른다)과 egui 방향 이동이 읽게 한다. 위젯 포커스가 메뉴 행(메뉴 popup 층의 위젯)이 아니면 그
///   위젯이 눌리지 않게 Enter·Space 만 빼서 버린다. 다른 egui 팝업이 열려 있으면 아무것도 빼지 않는다.
/// - Enter: `…` 버튼이 포커스면 위젯 몫(egui 가 메뉴를 연다)이고 그 뒤 키는 빼지 않는다(메뉴가 열린다). 그 밖에는 확정이
///   활성이거나, 이름 칸이 포커스이거나(칸이 Enter 로 포커스를 놓지 않게), 같은 패스에 앞선 행 키가 있으면 피커 몫이다.
///   확정 가능 여부는 적용 시점에 다시 본다. 셋 다 아니면 위젯 몫(egui 가 Tab 포커스 버튼을 누른다).
/// - 같은 패스의 Tab 뒤 키는 Tab 이 옮길 포커스를 아직 모른다: 그 Enter 는 확정이 활성이거나 앞선 행 키가 있을 때만
///   빼고 그린 뒤 [`settle_tab_enter`] 가 `…` 버튼 포커스를 다시 본다. 그 Space 는 위젯 몫이다.
/// - Space 는 위젯 포커스가 버튼(링크 포함)이나 이름 칸이면 위젯 몫이다. 목록 스크롤바 포커스(Space 를 쓰지 않는다)는 목록
///   몫이다. 저장 이름 칸이 포커스면 Space·Backspace·Home·End·→ 는 칸 몫.
/// - 나머지는 피커 몫이라 TextEdit·Button 이 보지 않는다.
///
/// 직전 프레임에 피커가 화살표를 가져갔는데 egui 가 패스 끝에 위젯 포커스를 옮겼으면(`Memory::end_pass` 방향 이동)
/// 그리기 전에 원래 위젯으로 되돌린다. 이번 몫이 이 인스턴스에 결속되지 않았으면 아무것도 하지 않는다.
pub(super) fn take_keys(
    ui: &egui::Ui,
    p: &super::FilePickerProps<'_>,
    keys: &mut crate::adapters::ui::popup::key_input::keys::PopupKeys,
    ids: WidgetIds,
) -> Taken {
    // A deferred press already passed through the window route. Its repaint
    // may contain no new window input, but must still honor popup ownership.
    let pending = WidgetIds::key(ui).with("deferred_enter");
    let deferred =
        ui.data_mut(|d| d.remove_temp::<u64>(pending)) == Some(ui.ctx().cumulative_pass_nr());
    if !keys.receives() || (!keys.routed_by_window() && !deferred) {
        return Taken::default();
    }
    if let Some(hold) = ids.focus_hold {
        ui.memory_mut(|m| {
            if m.focused() != Some(hold) {
                m.request_focus(hold);
            }
        });
    }
    let focused = ui.memory(|m| m.focused());
    let text_focus = focused.is_some() && focused == ids.name_field;
    let menu_button_focus = focused.is_some() && focused == ids.menu_button;
    // Space 는 버튼(링크 포함)과 이름 칸 포커스에만 양보한다. 그 밖에 Tab 포커스를 받는 위젯은 목록 스크롤바다.
    let space_to_list = focused.is_none() || focused == ids.scrollbar;
    let menu_open = ids
        .menu
        .is_some_and(|id| egui::Popup::is_id_open(ui.ctx(), id));
    if menu_open {
        // 메뉴가 키를 갖는다: 피커는 목록 키를 쓰지 않고, 포커스한 메뉴 행이 Enter·Space 로 눌리게 입력에 둔다. 위젯
        // 포커스가 메뉴 행이 아니면(`…` 버튼, Shift+Tab 으로 간 루트 링크, 이름 칸, 없음) 그 위젯이 눌리지 않게 Enter·Space
        // 를 빼서 버린다. egui 는 수식키(Ctrl·Alt·Shift·Cmd)가 붙은 Enter·Space 도 포커스 위젯의 클릭으로 치므로, 목록
        // 키맵이 아니라 수식키와 무관하게 두 키의 누름을 모두 뺀다.
        let in_menu = focused.zip(ids.menu).is_some_and(|(f, menu)| {
            ui.ctx().viewport(|v| {
                v.this_pass
                    .widgets
                    .get(f)
                    .or_else(|| v.prev_pass.widgets.get(f))
                    .is_some_and(|w| w.layer_id.id == menu)
            })
        });
        if !in_menu {
            let dropped = keys.take_keymap_presses(
                |_, key| matches!(key, egui::Key::Enter | egui::Key::Space).then_some(key),
                |_| true,
            );
            drop(dropped);
        }
        return Taken::default();
    }
    if egui::Popup::is_any_open(ui.ctx()) {
        return Taken::default();
    }
    // 같은 패스에서 Tab 뒤에 온 키 누름. 패스 시작에 읽은 위젯 포커스는 그 누름의 포커스가 아니다.
    let after_tab = keys.keymap_presses_after_tab(classify);
    let mut press = 0;
    let mut enter_after_tab = None;
    let mut owned_count = 0;
    let mut backwards = false;
    let confirm = file_picker_confirm_enabled(p);
    // 앞선 행 키가 선택을 바꿔 확정을 켤 수 있는지. 목록이 Loaded 이고 고를 수 있는 행이 있을 때, 이동은 선택이 따라가는
    // 모드(열기·폴더)에서, Space 는 모든 모드에서다.
    let inert_files = matches!(p.mode, super::FilePickerMode::Folder { .. });
    let rows_ready = matches!(p.state, super::FpViewState::Loaded)
        && p.entries.iter().any(|e| e.is_dir || !inert_files);
    let moves_select = !matches!(p.mode, super::FilePickerMode::Save { .. });
    let mut row_key_before = false;
    let mut menu_opening = false;
    let keys = keys.take_keymap_presses(classify, |op| {
        let tab = after_tab.get(press).copied().flatten();
        let tabbed = tab.is_some();
        press += 1;
        if menu_opening {
            return false;
        }
        let own = match op {
            ListKey::Confirm if menu_button_focus && !tabbed => {
                menu_opening = true;
                false
            }
            // Tab 뒤 Enter 는 그린 뒤 포커스로 다시 가른다([`settle_tab_enter`]). 확정이 꺼져 있으면 Tab 이 옮긴 위젯이
            // egui 에서 받는다.
            ListKey::Confirm if tabbed => {
                let own = confirm || row_key_before || ids.name_field.is_some();
                if own && enter_after_tab.is_none() {
                    backwards = tab == Some(true);
                    enter_after_tab = Some(owned_count);
                }
                own
            }
            ListKey::Confirm => confirm || text_focus || row_key_before,
            ListKey::Pick => space_to_list && !tabbed,
            ListKey::Back | ListKey::Into | ListKey::Move(MoveKey::Home | MoveKey::End) => {
                !text_focus
            }
            ListKey::Parent | ListKey::Move(_) => true,
        };
        owned_count += usize::from(own);
        row_key_before |= own
            && rows_ready
            && match op {
                ListKey::Move(_) => moves_select,
                ListKey::Pick => true,
                _ => false,
            };
        own
    });
    let mut keys = keys;
    if deferred {
        keys.insert(0, ListKey::Confirm);
        enter_after_tab = Some(0);
    } else if backwards
        && let Some(at) = enter_after_tab
        && !keys[..at].contains(&ListKey::Confirm)
    {
        // egui assigns the previous widget at the start of the next pass.
        let frame = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|d| d.insert_temp(pending, frame + 1));
        ui.ctx().request_repaint();
        keys.truncate(at);
        enter_after_tab = None;
    }
    Taken {
        keys,
        enter_after_tab,
    }
}

/// [`take_keys`] 가 뺀 피커 몫 키.
#[derive(Debug, Default)]
pub(super) struct Taken {
    /// 도착 순서의 조작.
    pub(super) keys: Vec<ListKey>,
    /// 같은 패스의 Tab 뒤에 온 Enter 를 확정 몫으로 뺐다. 그린 뒤 포커스로 다시 가른다.
    pub(super) enter_after_tab: Option<usize>,
}

/// 그린 뒤 피커 몫 키를 확정한다. 같은 패스의 Tab 이 닫힌 `…` 메뉴 버튼으로 포커스를 옮겼으면 그 뒤 Enter 는 확정하지
/// 않고 메뉴를 연다(spec 'Enter' 첫 줄). 그 Enter 와 뒤 키는 버린다. `ids` 는 이번 프레임에 그린 위젯 id 다.
pub(super) fn settle_tab_enter(ui: &egui::Ui, taken: Taken, ids: &WidgetIds) -> Vec<ListKey> {
    let mut keys = taken.keys;
    let focused = ui.memory(|m| m.focused());
    if let Some(at) = taken.enter_after_tab
        && !keys[..at].contains(&ListKey::Confirm)
        && focused.is_some()
        && focused == ids.menu_button
        && let Some(menu) = ids.menu
        && !egui::Popup::is_id_open(ui.ctx(), menu)
    {
        keys.truncate(at);
        egui::Popup::open_id(ui.ctx(), menu);
    }
    keys
}

/// 이번 패스 화살표가 모두 피커 몫(↑ ↓ → Alt+↑)이었으면 그린 뒤의 위젯 포커스를 다음 프레임에 지킬 값으로 돌려준다.
/// egui 는 패스의 마지막 화살표 방향으로 패스 끝에 포커스를 옮기므로, 위젯 몫 화살표(←, 이름 칸의 →)가 남았으면 그
/// 이동은 위젯 몫이라 지키지 않는다. `keys` 는 피커 몫을 뺀 뒤의 통로다.
pub(super) fn focus_to_hold(
    ui: &egui::Ui,
    owned: &[ListKey],
    keys: &crate::adapters::ui::popup::key_input::keys::PopupKeys,
) -> Option<egui::Id> {
    let arrow = owned.iter().any(|op| {
        matches!(
            op,
            ListKey::Into | ListKey::Move(MoveKey::Up | MoveKey::Down) | ListKey::Parent
        )
    });
    (arrow && !keys.has_arrow_press())
        .then(|| ui.memory(|m| m.focused()))
        .flatten()
}

/// 그린 뒤 피커 몫 키를 도착 순서대로 조작으로 바꾼다. `view` 는 이번 프레임에 그린 목록 view(목록을 그렸을 때만).
/// 행 키(이동·Space·→)는 목록이 Loaded 일 때만 쓴다. 디렉터리를 옮기거나 확정하는 조작 뒤 키는 버린다.
/// `focus_row` 는 이번 프레임 그리기 조작(클릭)을 반영한 행 포커스다. 같은 패스의 연속 키는 앞 키가 정한 행 포커스와
/// 스크롤 위치에서 이어 계산한다.
pub(super) fn actions(
    p: &super::FilePickerProps<'_>,
    focus_row: Option<&str>,
    owned: &[ListKey],
    view: Option<ListView>,
) -> Vec<super::FilePickerAction> {
    use super::{FilePickerAction as A, FilePickerMode, FpViewState};
    let inert = matches!(p.mode, FilePickerMode::Folder { .. });
    let selectable: Vec<bool> = p.entries.iter().map(|e| !inert || e.is_dir).collect();
    let select_moves = !matches!(p.mode, FilePickerMode::Save { .. });
    let mut focus = focus_row
        .and_then(|name| p.entries.iter().position(|e| e.name == name))
        .filter(|i| selectable[*i]);
    let mut view = view.filter(|_| matches!(p.state, FpViewState::Loaded));
    let mut out = Vec::new();
    for op in owned {
        match *op {
            ListKey::Parent | ListKey::Back => {
                // 상위 폴더가 없으면(루트) 옮기지 않으므로 뒤 키를 이어 읽는다.
                if p.up_enabled && p.crumbs.len() > 1 {
                    out.push(A::NavigateUp);
                    break;
                }
            }
            ListKey::Confirm => {
                out.push(A::Confirm);
                break;
            }
            ListKey::Move(key) => {
                let Some(v) = view else { continue };
                if let Some(m) = step(&selectable, focus, v, key) {
                    // 끝에서 멈춘 이동은 행 포커스·선택을 다시 쓰지 않고 링과 스크롤만 갱신한다.
                    out.push(if focus == Some(m.focus) {
                        A::ShowRing { scroll: m.offset }
                    } else {
                        A::FocusRow {
                            name: p.entries[m.focus].name.clone(),
                            select: select_moves,
                            scroll: m.offset,
                        }
                    });
                    focus = Some(m.focus);
                    view = Some(ListView {
                        offset: m.offset,
                        ..v
                    });
                }
            }
            ListKey::Pick => {
                let (Some(v), Some(i)) = (view, focus) else {
                    continue;
                };
                let offset = reveal(v, p.entries.len(), i);
                out.push(A::PickRow {
                    name: p.entries[i].name.clone(),
                    scroll: offset,
                });
                view = Some(ListView { offset, ..v });
            }
            ListKey::Into => {
                let (Some(v), Some(i)) = (view, focus) else {
                    continue;
                };
                if p.entries[i].is_dir {
                    out.push(A::NavigateInto(p.entries[i].name.clone()));
                    break;
                }
                let offset = reveal(v, p.entries.len(), i);
                out.push(A::ShowRing { scroll: offset });
                view = Some(ListView { offset, ..v });
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/list_keys_tests.rs"]
mod tests;
