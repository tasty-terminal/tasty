//! Tasty 자체 파일 열기 팝업. 로컬과 원격 디렉터리 조회를 같은 UI로 제공한다.
//! 동작은 `docs/features/native-file-picker/index.md`, 원격 조회 권한은 docs/features/remote-attach/index.md를 따른다.
//! OS의 로컬 파일 선택 대화상자는 원격 경로를 탐색할 수 없어 이 화면을 따로 둔다.
//!
//! 표시 함수는 FilePickerProps를 받아 동작을 반환하며 갤러리에서 따로 그릴 수 있다.
//! 로컬 목록은 App의 제한된 read worker에서 읽고 현재 popup receipt에 반영한다.
//! 원격 목록은 pending_list_dir_forward에 넣고 attach 응답으로 갱신한다.
//! 응답 제한은 매 프레임 sent_at의 경과 시간으로 확인하며 로컬 읽기에는 적용하지 않는다.

#[cfg(test)]
#[path = "file_picker/tests/admission_tests.rs"]
mod admission_tests;
mod apply;
#[cfg(test)]
#[path = "file_picker/tests/fold_tests.rs"]
mod fold_tests;
pub(crate) mod folder;
#[cfg(test)]
#[path = "file_picker/tests/folder_tests.rs"]
mod folder_tests;
pub(crate) mod instances;
#[cfg(test)]
#[path = "file_picker/tests/layout_tests.rs"]
mod layout_tests;
pub(crate) mod list_keys;
mod location;
#[cfg(test)]
#[path = "file_picker/tests/menu_keys_app_tests.rs"]
mod menu_keys_app_tests;
#[cfg(test)]
#[path = "file_picker/tests/pure_return_tests.rs"]
mod pure_return_tests;
#[cfg(test)]
#[path = "file_picker/tests/remote_open_tests.rs"]
mod remote_open_tests;

#[cfg(test)]
#[path = "file_picker/tests/list_keys_app_tests.rs"]
mod list_keys_app_tests;
mod paths;
#[cfg(test)]
#[path = "file_picker/tests/row_focus_app_tests.rs"]
mod row_focus_app_tests;
#[cfg(test)]
#[path = "file_picker/tests/row_ink_tests.rs"]
mod row_ink_tests;
pub(crate) mod save;
#[cfg(test)]
#[path = "file_picker/tests/save_tests.rs"]
mod save_tests;
#[cfg(test)]
#[path = "file_picker/tests/zoom_tests.rs"]
mod zoom_tests;

pub(crate) use location::locate;
pub(crate) use paths::{crumb_label, join_dir, matches_filters, path_ancestors};

use crate::runtime::engine::engine_read::EngineRead;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty_type_geometry::length::LogicalPx;

use crate::adapters::ui::popup::PopupAction;
use crate::i18n::{t, t_count_template};
use crate::state::{FilePickerResult, FpLoadState, MainViewState};
use crate::theme;
#[cfg(test)]
use crate::theme::Theme;

pub const FILE_PICKER_POPUP_ID: &str = "file_picker";

pub(crate) const POPUP_WIDTH: LogicalPx = LogicalPx(640.0);
pub(crate) const POPUP_HEIGHT: LogicalPx = LogicalPx(480.0);

// 원격 연결 화면과 같은 공용 중앙 안내 영역 치수.
/// 원격 응답이 이 시간 안에 오지 않으면 `ErrorConn` 으로 전이한다(soft timeout). 서버가 답하지 않는 경우와,
/// 전송이 끝나도 mirror workspace 가 남는 저장 행처럼 workspace 소멸로는 잡히지 않는 경우를 기한으로 잡는다.
const LIST_DIR_SOFT_TIMEOUT: Duration = Duration::from_secs(8);

/// PopupDef.sizer — 고정 640×480(gallery specimen `FRAME_W`/`FRAME_H`).
pub fn picker_sizer(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    egui::vec2(POPUP_WIDTH.value(), POPUP_HEIGHT.value())
}

#[cfg(test)]
use tasty_ui_widgets::file_picker_list_head_height as list_head_height;
pub use tasty_ui_widgets::{
    CrumbView, FilePickerAction, FilePickerEntryView, FilePickerMode, FilePickerProps, FpViewState,
};
use tasty_ui_widgets::{draw_file_picker_contents, file_picker_row_height as row_height};

/// 뷰 한 프레임의 결과.
pub struct FilePickerViewOut {
    /// 이번 프레임 조작. 그리기(클릭·편집) 다음 키 조작이 도착 순서대로 온다. 호출자가 순서대로 적용한다.
    pub actions: Vec<FilePickerAction>,
    /// 뷰가 그린 헤더 줄. 셸 타이틀바가 없는 popup 은 이 사각형을 이동 손잡이로 보고한다.
    /// Esc 로 바로 닫히는 프레임에는 헤더를 그리지 않아 `Rect::NOTHING` 이다.
    pub header_rect: egui::Rect,
    /// 경로 막대가 그린 숨은 경로 메뉴의 egui popup id. 그 갈래를 그리지 않은 프레임에는 None이다.
    /// 호출자가 [`report_hidden_crumbs_menu`]로 자기 인스턴스의 자식 팝업 id로 보고한다.
    pub hidden_crumbs_menu: Option<egui::Id>,
}

/// 숨은 경로 메뉴의 자식 팝업 id 키.
pub(crate) const HIDDEN_CRUMBS_MENU_KEY: &str = "file_picker_hidden_crumbs";

/// 숨은 경로 메뉴 id를 `instance`의 자식 팝업 id로 보고한다. 메뉴를 그리지 않았으면 지운다.
/// 메뉴는 상자와 배치 범위 밖으로 나올 수 있어 포인터 대상이 되는 rect 등록부에는 넣지 않는다.
pub(crate) fn report_hidden_crumbs_menu(
    ui: &egui::Ui,
    instance: super::super::PopupInstanceId,
    menu: Option<egui::Id>,
) {
    super::super::report_child_popup_id(ui.ctx(), instance, HIDDEN_CRUMBS_MENU_KEY, menu);
}

/// 헤더·경로·푸터 영역을 먼저 정하고 목록에는 남은 높이를 준다.
/// 긴 경로는 breadcrumb 안에서 줄여 푸터 버튼 영역을 보존한다.
/// 폴더 키는 `keys`(관리자가 넘긴 키 통로)로 읽는다. 키를 받지 않는 인스턴스는 폴더 키에 반응하지 않는다.
pub fn draw_file_picker_view(
    ui: &mut egui::Ui,
    props: &FilePickerProps<'_>,
    keys: &mut super::super::key_input::keys::PopupKeys,
) -> FilePickerViewOut {
    draw_picker(ui, props, keys, false)
}

/// 설정 창 폴더 선택기에서는 선택한 폴더를 다시 누르면 행 포커스도 풀린다.
pub(crate) fn draw_picker(
    ui: &mut egui::Ui,
    props: &FilePickerProps<'_>,
    keys: &mut super::super::key_input::keys::PopupKeys,
    toggle_folder: bool,
) -> FilePickerViewOut {
    // 피커 몫 키는 위젯을 그리기 전에 입력에서 뺀다. 그래서 이름 칸·버튼이 그 키를 보지 않는다.
    let taken = list_keys::take_keys(ui, props, keys, list_keys::WidgetIds::load(ui));
    // 콘텐츠 영역은 창 가장자리까지 온다. 구역마다 배경·구분선은 전폭으로 두고
    // 내용은 `fp-*` 인셋 안에 그린다.
    let outer = ui.available_rect_before_wrap();
    let painted = draw_file_picker_contents(ui, props, outer);
    let mut out = FilePickerViewOut {
        actions: match painted.action {
            FilePickerAction::None => Vec::new(),
            action => vec![action],
        },
        header_rect: painted.header_rect,
        hidden_crumbs_menu: painted.hidden_crumbs_menu,
    };
    let ids = list_keys::WidgetIds {
        name_field: painted.name_field,
        menu_button: painted.menu_button,
        menu: painted.hidden_crumbs_menu,
        scrollbar: painted.scrollbar,
        focus_hold: None,
    };
    let owned = list_keys::settle_tab_enter(ui, taken, &ids);
    list_keys::WidgetIds {
        focus_hold: list_keys::focus_to_hold(ui, &owned, keys),
        ..ids
    }
    .store(ui);
    // 그리기 조작이 실제로 디렉터리를 옮기거나 닫으면 그리기 전 목록으로 만든 키 조작은 버린다. 아니면 그 조작(클릭)이
    // 정한 행 포커스에서 키를 이어 계산한다.
    if !out.actions.iter().any(|a| settles(props, a)) {
        let open = matches!(props.mode, FilePickerMode::Open { .. });
        let focus_row = out.actions.iter().fold(props.focus_row, |row, a| match a {
            FilePickerAction::Select(name)
                if toggle_folder && props.selected.first() == Some(name) =>
            {
                None
            }
            FilePickerAction::Select(name) => Some(name.as_str()),
            FilePickerAction::ConfirmEntry(name) if !open => Some(name.as_str()),
            FilePickerAction::ClearSelection => None,
            _ => row,
        });
        let list_view = painted.list_view.map(|rect| list_keys::ListView {
            offset: LogicalPx(rect.min.y),
            height: LogicalPx(rect.height()),
            row_h: row_height(props.theme),
        });
        let keyed = list_keys::actions(props, focus_row, &owned, list_view);
        // 누름을 입력에서 뺐으므로 egui 의 입력 기반 다시 그리기에 기대지 않고 바뀐 행 상태를 다음 프레임에 그린다.
        if !keyed.is_empty() {
            ui.ctx().request_repaint();
        }
        out.actions.extend(keyed);
    }
    ui.advance_cursor_after_rect(outer);
    out
}

/// 그리기 조작이 디렉터리를 옮기거나 피커를 닫는지. 이름이 아니라 실제 결과로 본다: 루트의 상위 폴더와 저장·폴더 모드
/// 파일 더블클릭(고르기와 같다)은 옮기지 않는다.
fn settles(props: &FilePickerProps<'_>, action: &FilePickerAction) -> bool {
    match action {
        FilePickerAction::Cancel
        | FilePickerAction::Confirm
        | FilePickerAction::NavigateInto(_)
        | FilePickerAction::NavigateTo(_)
        | FilePickerAction::Refresh => true,
        FilePickerAction::NavigateUp => props.up_enabled && props.crumbs.len() > 1,
        FilePickerAction::ConfirmEntry(_) => matches!(props.mode, FilePickerMode::Open { .. }),
        _ => false,
    }
}

/// 닫힌 피커의 결과를 넘긴다. 결과 없이 닫혔으면 취소로 넘겨 호출부가 계속 기다리지 않게 한다.
pub fn on_close_file_picker(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    instances::finish(state, closed);
}

/// 상위 폴더로 갈 수 있는지. 원격 피커의 출처 mirror 워크스페이스가 사라지면(세션 소실) 갈 수 없다.
/// Up 버튼(props `up_enabled`), Alt+↑, 적용 단계의 `NavigateUp`이 이 판정 하나를 읽는다.
pub(in super::super) fn up_enabled(
    d: &crate::state::FilePickerData,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> bool {
    d.mirror_ws_id
        .is_none_or(|id| engine.find_workspace_index_for_id(id).is_some())
}

/// 원격 피커의 프레임마다 바뀌는 값을 갱신한다: 출처 mirror 가 사라지면 세션 소실 오류로, 호스트 글자는 mirror 위치
/// 값에서, 원격 읽기가 응답 제한을 넘으면 시간 초과 오류로.
fn refresh_remote(
    data: &mut crate::state::FilePickerData,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    // 원격 mirror 워크스페이스가 사라지면 연결 오류로 표시한다. 전송 끝(`TransportEnd`)은 App 소유라
    // popup 에서 읽지 않고, mirror workspace 가 사라졌는지로 판별한다.
    if let Some(mirror_ws_id) = data.mirror_ws_id
        && engine.find_workspace_index_for_id(mirror_ws_id).is_none()
        && !matches!(&data.load, FpLoadState::ErrorConn(reason) if reason == t("filepicker.error_conn.session_lost"))
    {
        data.load = FpLoadState::ErrorConn(t("filepicker.error_conn.session_lost").to_string());
    }

    // 호스트 글자는 그리는 프레임마다 출처 mirror 의 위치 값에서 읽는다(열 때 값·첫 목록 응답 값이 있어도).
    // 위치 값이 없으면(동기화 전, 세션이 목록에서 빠진 회차) 마지막으로 본 값을 둔다.
    if let Some(mirror_ws_id) = data.mirror_ws_id
        && let Some(location) = engine.mirror_location_in(mirror_ws_id)
    {
        match data.remote_host.as_mut() {
            Some(host) if *host == location.host => {}
            Some(host) => host.clone_from(&location.host),
            None => data.remote_host = Some(location.host.clone()),
        }
    }

    if let FpLoadState::Loading { sent_at, .. } = data.load
        && data.mirror_ws_id.is_some()
        && sent_at.elapsed() > LIST_DIR_SOFT_TIMEOUT
    {
        data.load = FpLoadState::ErrorConn(t("filepicker.error_conn.timeout").to_string());
    }
}

/// 상태에서 화면 입력을 만들고 사용자 동작을 반영한다.
pub(crate) fn draw_file_picker(
    ui: &mut egui::Ui,
    mut dispatch: impl FnMut(crate::intent::DispatchedIntent),
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    let Some(data) = instances::picker_of_mut(cx.payload) else {
        return PopupAction::Close;
    };

    refresh_remote(data, engine);

    let th = theme::theme();
    // 예약 스크롤은 이번 프레임에 한 번 건다.
    let scroll_to = data.row_focus.scroll_to.take();
    // 키 입력은 관리자가 키를 준 인스턴스만 읽는다(`cx.keys`). 다른 범위의 피커는 같은 키에 취소·확정되지 않는다.
    // Esc 취소는 선언(`PopupEscape::Close`)대로 중앙 단계가 한다. 경로 메뉴가 열려 있으면 egui 가 그 메뉴만 닫고,
    // 펼친 묶음 안이면 중앙 단계가 묶음 뿌리부터 접는다.

    let syntax = engine.picker_syntax(data.mirror_ws_id);
    let crumb_targets = path_ancestors(syntax, &data.current_dir);
    let crumbs: Vec<CrumbView> = crumb_targets
        .iter()
        .map(|full| CrumbView {
            label: crumb_label(syntax, full),
        })
        .collect();

    let view_entries: Vec<FilePickerEntryView> = data
        .entries
        .iter()
        .filter(|e| e.is_dir || matches_filters(&data.filters, &e.name))
        .map(|e| FilePickerEntryView {
            name: e.name.clone(),
            is_dir: e.is_dir,
            size_display: crate::core::fs_list::human_size(e.is_dir, e.size),
            modified_display: crate::core::fs_list::format_modified(e.modified),
        })
        .collect();

    let view_state = match &data.load {
        FpLoadState::Loading { .. } => FpViewState::Loading,
        FpLoadState::Loaded => FpViewState::Loaded,
        FpLoadState::Empty => FpViewState::Empty,
        FpLoadState::ErrorPerm(r) => FpViewState::ErrorPerm(r.clone()),
        FpLoadState::ErrorConn(r) => FpViewState::ErrorConn(r.clone()),
    };

    // 폴더를 고르면 이름 칸은 비우고 확정 버튼은 해당 폴더로 이동한다.
    let selection_text = data
        .selected
        .iter()
        .filter(|name| {
            data.entries
                .iter()
                .find(|e| &&e.name == name)
                .is_some_and(|e| !e.is_dir)
        })
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let overwrite = data
        .save_name
        .as_ref()
        .is_some_and(|name| save::overwrites(name, &data.entries, data.folds_case));
    let folder_target = folder::target(data, syntax);
    let title_label = t(if data.folder {
        "picker.folder.title"
    } else if data.save_name.is_some() {
        "filepicker.save.title"
    } else {
        "filepicker.title"
    });
    let name_field_label = t(if data.folder {
        "picker.folder.label"
    } else {
        "filepicker.name_field_label"
    });
    let cancel_label = t("button.cancel");
    let empty_label = t(if data.folder {
        "picker.folder.empty"
    } else {
        "filepicker.empty"
    });
    let loading_label = t("filepicker.loading");
    let loading_body_local = t("filepicker.loading_body_local");
    let loading_body_remote = t("filepicker.loading_body_remote");
    let error_perm_title = t("filepicker.error_perm.title");
    let error_perm_retry = t("filepicker.error_perm.retry");
    let error_conn_title = t("filepicker.error_conn.title");
    let error_conn_reconnect = t("filepicker.error_conn.reconnect");

    let props = FilePickerProps {
        theme: &th,
        // 원격 여부는 열 때부터 안다. 호스트 글자를 아직 모르면 빈 호스트처럼 낱말 Remote를 그린다.
        remote_host: data
            .mirror_ws_id
            .map(|_| data.remote_host.as_deref().unwrap_or_default()),
        unnamed_host_label: t("attach.mirror_pill_label"),
        crumbs: &crumbs,
        state: view_state,
        entries: &view_entries,
        selected: &data.selected,
        focus_row: data.row_focus.row.as_deref(),
        // 키 포커스가 없는 인스턴스는 링을 숨긴다.
        ring: data.row_focus.ring && cx.keys.receives(),
        up_enabled: up_enabled(data, engine),
        scroll_to,
        mode: match &data.save_name {
            _ if data.folder => FilePickerMode::Folder {
                path: &folder_target,
                hint: t(if data.selected.is_empty() {
                    "picker.folder.hint.current"
                } else {
                    "picker.folder.hint.selected"
                }),
                file_tooltip: t("picker.folder.file.tooltip"),
            },
            Some(name) => FilePickerMode::Save {
                name,
                overwrite,
                can_confirm: save::confirmed_path(
                    std::path::Path::new(&data.current_dir),
                    name,
                    matches!(data.load, FpLoadState::Loaded | FpLoadState::Empty),
                    &data.entries,
                )
                .is_some(),
            },
            None => FilePickerMode::Open {
                selection_text: &selection_text,
            },
        },
        title_label,
        name_field_label,
        name_placeholder: t(if data.save_name.is_some() {
            "filepicker.save.name_placeholder"
        } else {
            "filepicker.no_file_selected"
        }),
        cancel_label,
        confirm_label: t(if data.folder {
            "picker.folder.confirm"
        } else if overwrite {
            "filepicker.save.overwrite_button"
        } else if data.save_name.is_some() {
            "filepicker.save.save_button"
        } else {
            "filepicker.open_button"
        }),
        overwrite_warning: t("filepicker.save.overwrite_warning"),
        folder_not_save_target: t("filepicker.folder_not_save_target"),
        folder_open_enters: t("filepicker.folder_open_enters"),
        hidden_folders_one: t_count_template("filepicker.hidden_folders", 1),
        hidden_folders_many: t("filepicker.hidden_folders"),
        empty_label,
        loading_label,
        loading_body_local,
        loading_body_remote,
        error_perm_title,
        error_perm_retry,
        error_conn_title,
        error_conn_reconnect,
        col_name: t("filepicker.column.name"),
        col_size: t("filepicker.column.size"),
        col_modified: t("filepicker.column.modified"),
        filters: &data.filters,
        filter_showing: t("filepicker.filter_showing"),
    };

    let out = draw_file_picker_view(ui, &props, &mut cx.keys);
    // 셸 타이틀바가 없으므로 위젯 헤더 줄을 이동 손잡이로 보고한다.
    super::super::key_input::header_drag::report(ui.ctx(), cx.instance, out.header_rect);
    report_hidden_crumbs_menu(ui, cx.instance, out.hidden_crumbs_menu);
    // 조작은 순서대로 적용한다(이름 편집 뒤 Enter 면 편집한 이름으로 확정을 판정한다). 닫으면 뒤 조작은 버린다.
    for action in out.actions {
        let result = apply::apply_action(data, &mut dispatch, engine, action);
        if !matches!(result, PopupAction::None) {
            return result;
        }
    }
    PopupAction::None
}

/// 원격은 로컬에서 검사하지 않고 주어진 경로를 사용한다. 없으면 서버가 홈으로 해석할 빈 문자열이다.
/// 로컬은 실제 절대 디렉터리만 채택하며 아니면 홈을 사용한다. 제때 답하지 않는 마운트의 경로는 그대로 열고
/// 목록을 읽는 worker가 오류를 알린다.
fn initial_dir(is_remote: bool, requested: Option<String>) -> String {
    if is_remote {
        return requested.unwrap_or_default();
    }
    requested
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && tasty_utils::path_probe::is_dir(p) != Some(false))
        .unwrap_or_else(|| tasty_utils::path::os_home_dir().unwrap_or_else(|| PathBuf::from("/")))
        .to_string_lossy()
        .to_string()
}

/// 피커를 연 쪽. popup 열기 intent의 출처를 정하며 플러그인이면 결과를 받을 requester를 담는다.
#[derive(Debug, Clone)]
pub(crate) enum FilePickerOpenedBy {
    /// Tools 메뉴와 그 단축키.
    ToolsMenu,
    /// 탭 스트립 같은 컨텍스트 메뉴.
    ContextMenu,
    /// `file_picker.trigger`를 보낸 플러그인.
    Plugin(crate::state::FilePickerRequester),
    /// 플러그인 페이지에서 사용자가 누른 navigation을 host가 확인한 `file_picker.trigger`.
    PluginForUser(crate::state::FilePickerRequester),
}

/// 기존 요청은 결과를 호출자가 가져갈 때까지 새 요청으로 대체하지 않는다.
#[derive(Debug)]
pub(crate) struct FilePickerBusy;

/// 같은 범위에 피커가 있으면 busy다. 열린 피커뿐 아니라 열기를 기다리는 요청과 닫혔지만 아직 전달되지 않은
/// 확정·취소 결과도 보호한다. 다른 범위의 피커는 막지 않는다.
pub(crate) fn ensure_available(
    state: &MainViewState,
    scope: &tasty_model::popup_kind::PopupScope,
) -> Result<(), FilePickerBusy> {
    if instances::has_picker_in(state, scope) {
        Err(FilePickerBusy)
    } else {
        Ok(())
    }
}

/// 피커가 고르는 대상. 기본은 기존 파일을 연다.
#[derive(Debug, Clone, Default)]
pub(crate) struct FilePickerOptions {
    /// 점 없는 확장자 필터. 비면 제한하지 않는다.
    pub(crate) filters: Vec<String>,
    /// 폴더 하나를 고른다.
    pub(crate) folder: bool,
    /// Some이면 이 이름으로 시작하는 저장 이름을 고른다.
    pub(crate) save_name: Option<String>,
}

/// 호출자가 정한 위치를 둘러보는 피커를 연다. 피커는 경로를 고르는 데서 끝나며,
/// 결과는 `request_id`와 함께 닫힐 때 출력함에 남아 App이 호출자에게 넘긴다.
/// 로컬은 navigate에서 동기로 읽기 시작하고 원격은 요청을 큐에 넣는다.
/// Busy면 기존 상태와 pending intent를 그대로 둔다.
/// `scope`는 피커가 작용하는 대상의 범위다. 여는 쪽이 정한다. 범위마다 피커 하나가 열린다.
pub(crate) fn open(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    request_id: crate::state::FilePickerRequestId,
    location: crate::state::FilePickerLocation,
    options: FilePickerOptions,
    opened_by: FilePickerOpenedBy,
    scope: tasty_model::popup_kind::PopupScope,
) -> Result<(), FilePickerBusy> {
    ensure_available(state, &scope)?;
    let (mirror_ws_id, dir) = match location {
        crate::state::FilePickerLocation::Local { dir } => (None, dir),
        crate::state::FilePickerLocation::Remote {
            mirror_ws_id, dir, ..
        } => (Some(mirror_ws_id), dir),
    };
    let initial_dir = initial_dir(mirror_ws_id.is_some(), dir);
    let requester = match &opened_by {
        FilePickerOpenedBy::Plugin(req) | FilePickerOpenedBy::PluginForUser(req) => {
            Some(req.clone())
        }
        FilePickerOpenedBy::ToolsMenu | FilePickerOpenedBy::ContextMenu => None,
    };

    let mut data = crate::state::FilePickerData {
        save_name: options.save_name,
        folder: options.folder,
        request_id,
        mirror_ws_id,
        // 호스트 글자는 열 때 위치에서 읽고, 그리는 프레임마다 그 mirror 의 위치 값으로 다시 맞춘다. 위치가
        // 아직 없으면(동기화 전) 비워 두고 위치 값이나 첫 목록 응답이 채운다.
        remote_host: mirror_ws_id
            .and_then(|ws| engine.mirror_location_in(ws))
            .map(|location| location.host.clone()),
        current_dir: initial_dir,
        load: FpLoadState::Empty,
        local_query: None,
        folds_case: false,
        entries: Vec::new(),
        selected: Vec::new(),
        row_focus: Default::default(),
        result: None,
        requester,
        filters: options.filters,
    };

    navigate(
        &mut data,
        &mut |intent| state.dispatch_intent(intent),
        engine,
        |dir, _is_remote| dir.to_string(),
    );

    let plugin_parent = data.requester.as_ref().and_then(|r| r.owner_popup_instance);
    let open_popup = crate::intent::UiIntent::OpenPopup(
        crate::intent::OpenRequest::new(FILE_PICKER_POPUP_ID, scope)
            .centered()
            .focused()
            .with_plugin_parent(plugin_parent)
            .with_payload(crate::adapters::ui::popup::PopupPayload::FilePicker(
                Box::new(data),
            )),
    );
    let dispatched = match opened_by {
        FilePickerOpenedBy::Plugin(req) => open_popup.from_agent_plugin(req.plugin_id),
        FilePickerOpenedBy::PluginForUser(_) => open_popup.from_user_menu("plugin_page"),
        FilePickerOpenedBy::ContextMenu => open_popup.from_user_context_menu(),
        FilePickerOpenedBy::ToolsMenu => open_popup.from_user_menu("tools_menu"),
    };
    state.dispatch_intent(dispatched);
    Ok(())
}

/// 폴더를 바꾸면 선택을 지우고 새 로컬 읽기 또는 원격 목록 요청을 등록한다.
fn navigate(
    d: &mut crate::state::FilePickerData,
    dispatch: &mut dyn FnMut(crate::intent::DispatchedIntent),
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    target_of: impl FnOnce(&str, Option<tasty_remote::remote_path_syntax::RemoteSyntax>) -> String,
) {
    let target = target_of(&d.current_dir, engine.picker_syntax(d.mirror_ws_id));
    d.current_dir = target.clone();
    d.selected.clear();
    d.row_focus = crate::state::FpRowFocus::default();

    if let Some(mirror_ws_id) = d.mirror_ws_id {
        d.local_query = None;
        d.folds_case = false;
        let request_id = crate::core::next_list_dir_request_id();
        d.load = FpLoadState::Loading {
            request_id,
            sent_at: Instant::now(),
        };
        if let Some(projection) = engine.mirror_projection_token(mirror_ws_id) {
            dispatch(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::ListDirectory {
                        request: crate::core::PendingListDirForward {
                            local_ws_id: mirror_ws_id,
                            request_id,
                            dir: target,
                            consumer: None,
                        },
                        projection,
                        target: None,
                    },
                )
                .from_user_menu("file_picker.list_directory"),
            );
        }
        return;
    }

    d.local_query = Some(crate::ports::directory::DirectoryRead::new(
        std::path::PathBuf::from(target),
    ));
    d.entries.clear();
    d.load = FpLoadState::Loading {
        request_id: crate::core::next_list_dir_request_id(),
        sent_at: Instant::now(),
    };
}

#[cfg(test)]
mod path_helper_tests {
    use super::{crumb_label, join_dir, matches_filters, path_ancestors};

    #[test]
    fn matches_filters_empty_always_passes() {
        assert!(matches_filters(&[], "notes.txt"));
        assert!(matches_filters(&[], "README.md"));
    }

    #[test]
    fn matches_filters_matches_case_insensitive_extension() {
        let filters = vec!["md".to_string(), "markdown".to_string()];
        assert!(matches_filters(&filters, "notes.md"));
        assert!(matches_filters(&filters, "NOTES.MD"));
        assert!(matches_filters(&filters, "readme.markdown"));
    }

    #[test]
    fn matches_filters_rejects_non_matching_extension() {
        let filters = vec!["md".to_string()];
        assert!(!matches_filters(&filters, "notes.txt"));
        assert!(!matches_filters(&filters, "no_extension"));
        assert!(!matches_filters(&filters, ".md"));
        assert!(matches_filters(&filters, r"part\.md"));
        assert!(!matches_filters(&filters, r"part.md\suffix"));
    }

    #[test]
    fn join_dir_remote_posix() {
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "/home/alice",
                "notes.txt"
            ),
            "/home/alice/notes.txt"
        );
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "/",
                "etc"
            ),
            "/etc"
        );
    }

    #[test]
    fn join_dir_remote_windows() {
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:\\Users\\alice",
                "notes.txt"
            ),
            "C:\\Users\\alice\\notes.txt"
        );
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:\\",
                "Users"
            ),
            "C:\\Users"
        );
    }

    #[test]
    fn join_dir_local_uses_platform_path() {
        let joined = join_dir(None, "/tmp/dir", "file.txt");
        assert!(joined.ends_with("file.txt"));
    }

    #[test]
    fn path_ancestors_remote_posix() {
        assert_eq!(
            path_ancestors(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "/home/alice/proj"
            ),
            vec!["/", "/home", "/home/alice", "/home/alice/proj"]
        );
    }

    #[test]
    fn path_ancestors_remote_windows() {
        assert_eq!(
            path_ancestors(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:\\Users\\alice"
            ),
            vec!["C:\\", "C:\\Users", "C:\\Users\\alice"]
        );
    }

    #[test]
    fn crumb_label_remote_windows_root_and_segment() {
        assert_eq!(
            crumb_label(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:\\"
            ),
            "C:\\"
        );
        assert_eq!(
            crumb_label(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:\\Users\\alice"
            ),
            "alice"
        );
    }

    #[test]
    fn crumb_label_remote_posix_root_and_segment() {
        assert_eq!(
            crumb_label(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "/"
            ),
            "/"
        );
        assert_eq!(
            crumb_label(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "/home/alice"
            ),
            "alice"
        );
    }
}
