//! host 팝업 정의(`PopupDef`)의 본문 칸 `draw_fn`이 가리키는 낡은 서명 본문(`&mut MainViewState`를 받는 함수)의
//! 목록을 고정한다. 목록에서는 항목 삭제만 허용한다. 처리기 문맥 가드(`handler_context_reach`)는 U2a에서 옮긴
//! 처리기 모듈부터 적용하고, 기존 host 본문은 U3d가 `PopupBodyCx`로 바꿀 때까지 이 목록이 늘지 않게 막는다.
//!
//! 세는 것: 시험 밖 `src/` 코드의 `PopupDef { … }` 구조체 리터럴에서 `draw_fn:` 초기화 하나를 항목 하나로 센다.
//! 항목 이름은 (리터럴이 있는 파일, 초기화 식)이다. 식이 경로면 경로 그대로, 래퍼 클로저면 클로저 안에서 처음 부르는
//! 경로 함수를 `closure→경로`로 적는다. 자리표시 `drawn_by_view`(그리는 일이 없다)와 별도 무대
//! `FullscreenStageDef::draw_fn`은 세지 않는다.
//!
//! 고정 방식: `FROZEN`은 U2a 기점(aa2d3b0a55)에서 센 34개이고 그 내용의 SHA-256을 `FROZEN_SHA256`으로 고정한다.
//! 본문을 새 서명으로 옮겨 목록에서 빼면 `RETIRED`에 그 항목을 더한다. 실제 수집 결과는 `FROZEN - RETIRED`와 같아야
//! 한다. 그래서 같은 개수의 새 본문으로 바꿔치기(이름·파일을 바꾼 본문 포함)는 `FROZEN`에 없어 실패하고,
//! `FROZEN`을 고치면 해시가 어긋나 실패한다.
//!
//! 함께 보는 것: `PopupDef` 리터럴마다 `draw_fn:`이 있어야 한다(`..기존_정의` 구조체 갱신으로 본문을 복제하지 못하게).
//! `.draw_fn =` 대입도 없어야 한다(만든 뒤 본문을 갈아 끼우지 못하게).
//!
//! 잡지 못하는 것:
//! - 목록에 남은 본문 함수가 안에서 부르는 헬퍼가 늘어나는 것(본문 안쪽 권한의 양). U3d가 항목을 뺄 때 새 서명 함수와
//!   그 아래 호출이 `MainViewState`에 닿지 않는지는 이 가드가 아니라 U3d의 검사가 본다(§4.4 본문 개수 가드 행).
//! - `PopupDef`를 리터럴이 아닌 길(매크로 등)로 만드는 것.
//! - 래퍼 클로저가 첫 경로 함수 말고 다른 낡은 본문을 더 부르는 것(첫 호출만 이름으로 쓴다).

use std::collections::BTreeSet;

use crate::cfg_predicate::blank_gated_lines;
use crate::sha256::sha256_hex;
use crate::shipping_scope::test_only_files;

use super::{mask_non_code, matching_delim, repo_root, rust_sources, word_positions};

/// U2a 기점(aa2d3b0a55)에서 센 낡은 서명 본문 34개. 바꾸지 않는다. 뺄 때는 `RETIRED`에 더한다.
const FROZEN: [(&str, &str); 34] = [
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::dialog::draw_rename_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::info_modal::draw_info_modal",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::modifier_hint_overlay::draw_hint_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::mouse_capture_menu::draw_menu",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::notification::draw_notification_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::restore_notice::draw_notice_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::search_bar::draw_search_bar",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::tools_menu::draw_tools_menu",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::tutorial::topic_popup::draw_tutorial_topics_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::port_scanner::draw_port_scanner_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::remote_attach::draw_remote_attach_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::remote_tool::draw_remote_tool_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::approval::draw_approval_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::command_palette::draw_command_palette_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_close_remote::draw_confirm_close_remote",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_delete_category::draw_confirm_delete_category",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_force_detach_workspace::draw_confirm_force_detach_workspace",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::convert::draw_convert_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::dag_list::draw_dag_list_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run_large",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run_progress",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::explorer_conflict::draw",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::explorer_properties::draw",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::file_handler_picker::draw_file_handler_picker",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::file_picker::draw_file_picker",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_pane_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_tab_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_workspace_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::rail_category::draw_rail_category_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::script_confirm::draw_script_confirm_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::transfer::draw_transfer_error",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::transfer::draw_transfer_progress",
    ),
    ("src/adapters/ui/popup/remote_row.rs", "draw"),
];

/// `FROZEN`을 `파일|식\n`으로 이은 내용의 SHA-256.
const FROZEN_SHA256: &str = "5b5840185d4a1c3659cc44022a019068f62fddc2af849f88ca70afae164ff041";

/// 새 서명으로 옮겨 목록에서 뺀 항목(`FROZEN`의 (파일, 식) 그대로). U3d 끝에서 `FROZEN` 전부가 된다.
const RETIRED: &[(&str, &str)] = &[
    (
        "src/adapters/ui/popup/defs.rs",
        "super::explorer_properties::draw",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::port_scanner::draw_port_scanner_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::tools_menu::draw_tools_menu",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::convert::draw_convert_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::dialog::draw_rename_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::search_bar::draw_search_bar",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::remote_attach::draw_remote_attach_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "closure→super::remote_tool::draw_remote_tool_popup",
    ),
    ("src/adapters/ui/popup/remote_row.rs", "draw"),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::file_picker::draw_file_picker",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::command_palette::draw_command_palette_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::notification::draw_notification_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::rail_category::draw_rail_category_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::mouse_capture_menu::draw_menu",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_workspace_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_tab_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::preset_apply::draw_apply_pane_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::transfer::draw_transfer_error",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::dag_list::draw_dag_list_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_force_detach_workspace::draw_confirm_force_detach_workspace",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_close_remote::draw_confirm_close_remote",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::approval::draw_approval_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::tutorial::topic_popup::draw_tutorial_topics_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::restore_notice::draw_notice_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::modifier_hint_overlay::draw_hint_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::explorer_conflict::draw",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::file_handler_picker::draw_file_handler_picker",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::confirm_delete_category::draw_confirm_delete_category",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::script_confirm::draw_script_confirm_popup",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::transfer::draw_transfer_progress",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run_large",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "super::download_run::draw_download_run_progress",
    ),
    (
        "src/adapters/ui/popup/defs.rs",
        "crate::adapters::ui::info_modal::draw_info_modal",
    ),
];

/// These adapters lend only the listed fields, reads or dispatch callback. Pin the whole closure so passing the view
/// or consulting additional state at the call site remains a guard violation.
const BODY_PROJECTIONS: &[&str] = &[
    "|ui,state,_,_|super::display_windows::draw(ui,&mutstate.dialogs.displays)",
    "|ui,state,engine,cx|{body(ui,|intent|state.dispatch_intent(intent),engine,cx)}",
    "|ui,state,_,_|state.dialogs.capture_queue.draw(ui)",
    "|ui,state,engine,cx|{super::child_graph::draw(ui,state.child_graph_catalog.clone(),|sid|state.reveal_surface(engine,sid),engine,cx,)}",
    "|ui,state,engine,cx|super::explorer_properties::draw(ui,super::explorer_properties::property_view(cx.payload,&state.explorer_views),&engine.settings.general.explorer_props_time_format,cx,|action,props|action.apply(props,state,engine),)",
    "|ui,state,engine,cx|super::port_scanner::draw_port_scanner_popup(ui,(&mutstate.port_scan,&mutstate.port_favorites_scan),&mutstate.port_filter,&state.navigation,engine,cx.instance,cx.payload,).finish(|intent|state.dispatch_intent(intent))",
    "|ui,state,engine,cx|{lettarget=state.command_target(engine);crate::adapters::ui::tools_menu::draw_tools_menu(ui,&state.tool_registry,target.surface,cx.payload,&mutcx.keys,cx.instance).finish(|choice|choice.apply(state,engine,&target))}",
    "|ui,state,engine,cx|super::convert::draw_convert_popup(ui,engine,cx).finish(|(surface,action)|super::convert::apply_convert_action(state,engine,surface,action))",
    "|ui,state,engine,cx|crate::adapters::ui::dialog::draw_rename_popup(ui,|target,buffer|crate::adapters::ui::dialog::submit_rename(state,engine,target,buffer),engine,cx,)",
    "|ui,state,engine,cx|crate::adapters::ui::search_bar::draw_search_bar(ui,crate::adapters::ui::search_bar::search_target(cx.payload,state,engine),&mutstate.search,&mutstate.terminal_views,engine,cx,)",
    "|ui,state,engine,cx|{letlocal=super::remote_attach::local_target(state,engine);super::remote_attach::draw_remote_attach_popup(ui,state.webview_identity.clone(),|request|super::remote_attach::enqueue(state,request),cx,local,)}",
    "|ui,state,_,cx|super::remote_tool::draw_remote_tool_popup(ui,state.webview_identity.clone(),&mutstate.remote_tool_filter,cx)",
    "|ui,state,engine,cx|{draw(ui,row_reason(cx.payload,&state.attach_notices),|intent|state.dispatch_intent(intent),engine,cx,)}",
    "|ui,state,engine,cx|super::file_picker::draw_file_picker(ui,|intent|state.dispatch_intent(intent),engine,cx)",
    "|ui,state,engine,cx|super::command_palette::draw_command_palette_popup(ui,super::command_palette::palette_rows(state,engine,super::command_palette::query_of(cx.payload)),cx,).finish(|cmd|super::command_palette::submit_command(state,engine,cmd))",
    "|ui,state,engine,_|crate::adapters::ui::notification::draw_notification_content(ui,&crate::adapters::ui::notification::panel_entries(engine),false,|request|request.apply(state,engine),)",
    "|ui,state,_,_|super::download_run::draw_download_run(ui,&mutstate.dialogs.download_run.ask).finish(|ask|super::download_run::start_confirmed(state,ask))",
    "|ui,state,engine,cx|crate::adapters::ui::mouse_capture_menu::draw_menu(ui,cx.payload,|id|engine.foreground_name(id)).finish(|choice|choice.apply(state))",
    "|ui,state,engine,cx|{letkind=tasty_presets::PresetKind::Workspace;super::preset_apply::draw_apply_popup(ui,&state.preset_store.list(kind),state.dialogs.preset_picker_selection.slot_mut(kind),&mutcx.keys,).finish(|name|super::preset_apply::submit_preset(state,engine,kind,name))}",
    "|ui,state,engine,cx|{letkind=tasty_presets::PresetKind::Tab;super::preset_apply::draw_apply_popup(ui,&state.preset_store.list(kind),state.dialogs.preset_picker_selection.slot_mut(kind),&mutcx.keys,).finish(|name|super::preset_apply::submit_preset(state,engine,kind,name))}",
    "|ui,state,engine,cx|{letkind=tasty_presets::PresetKind::Pane;super::preset_apply::draw_apply_popup(ui,&state.preset_store.list(kind),state.dialogs.preset_picker_selection.slot_mut(kind),&mutcx.keys,).finish(|name|super::preset_apply::submit_preset(state,engine,kind,name))}",
    "|ui,state,engine,cx|super::transfer::draw_transfer_error(ui,super::transfer::retry_target(cx.payload,engine),|intent|state.dispatch_intent(intent),cx,)",
    "|ui,state,engine,cx|super::workflow_list::draw_workflow_list_popup(ui,state.active_workspace_index(engine),|surface|state.reveal_surface(engine,surface),engine,cx,)",
    "|ui,state,engine,cx|super::confirm_force_detach_workspace::draw_confirm_force_detach_workspace(ui,|id|super::confirm_force_detach_workspace::apply_force_detach(state,engine,id),engine,cx,)",
    "|ui,state,engine,cx|super::confirm_close_remote::draw_confirm_close_remote(ui,|pending|super::confirm_close_remote::confirm(state,pending),engine,cx,)",
    "|ui,state,_,cx|super::approval::draw_approval_popup(ui,state.approval_inbox.front().cloned(),|intent|state.dispatch_intent(intent),cx,)",
    "|ui,state,_,cx|crate::adapters::ui::tutorial::topic_popup::draw_tutorial_topics_popup(ui,&mutstate.tutorial,&mutstate.tutorial_history,cx,)",
    "|ui,state,_,cx|crate::adapters::ui::restore_notice::draw_notice_popup(ui,state.pass_notice()==Some(cx.instance),&mutstate.restore_notices.drawn,cx,)",
    "|ui,state,engine,_|crate::adapters::ui::modifier_hint_overlay::draw_hint_popup(ui,&mutstate.modifier_hint,engine.settings,)",
    "|ui,state,_,cx|super::explorer_conflict::draw(ui,&mutstate.explorer_views,cx,)",
    "|ui,_,engine,cx|super::file_handler_picker::draw_file_handler_picker(ui,engine,cx)",
    "|ui,state,engine,cx|super::confirm_delete_category::draw_confirm_delete_category(ui,|intent|state.dispatch_intent(intent),engine,cx)",
    "|ui,state,_,_|super::download_run::draw_download_run_large(ui,&mutstate.dialogs.download_run)",
    "|ui,state,_,_|super::download_run::draw_download_run_progress(ui,&mutstate.dialogs.download_run)",
    "|ui,state,_,cx|crate::adapters::ui::info_modal::draw_info_modal(ui,&mutstate.dialogs.permission_settings_requested,cx)",
];

/// 세지 않는 본문(마지막 경로 이름).
const NOT_COUNTED: &[&str] = &["drawn_by_view"];

const TYPE: &str = "PopupDef";
const FIELD: &str = "draw_fn";

/// 파일 하나에서 찾은 것.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Found {
    /// 세는 본문 항목(식).
    pub(super) bodies: Vec<String>,
    /// `draw_fn:`이 없는 리터럴과 `.draw_fn =` 대입의 줄.
    pub(super) problems: Vec<String>,
}

fn line_at(text: &str, pos: usize) -> usize {
    text[..pos].bytes().filter(|b| *b == b'\n').count() + 1
}

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 앞 단어(식별자). 공백을 건너뛴다.
fn word_before(code: &str, pos: usize) -> &str {
    let head = code[..pos].trim_end();
    let start = head
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    &head[start..]
}

/// `PopupDef {` 앞이 구조체 리터럴 자리인지. 정의·impl 머리와 반환 타입(`-> PopupDef {`, `-> &'static PopupDef {`)은 아니다.
fn is_literal_head(head: &str) -> bool {
    let trimmed = head.trim_end();
    let trimmed = trimmed
        .strip_suffix("'static")
        .unwrap_or(trimmed)
        .trim_end();
    !(trimmed.ends_with("->")
        || trimmed.ends_with('&')
        || matches!(
            word_before(head, head.len()),
            "struct" | "impl" | "for" | "enum"
        ))
}

/// 리터럴 본문 `{…}`에서 깊이 0의 `draw_fn:` 초기화 식들.
fn field_inits(code: &str, open: usize, close: usize) -> Vec<String> {
    let inner = &code[open + 1..close];
    let mut out = Vec::new();
    for at in word_positions(inner, FIELD) {
        if depth_at(inner, at) != 0 {
            continue;
        }
        let rest = &inner[at + FIELD.len()..];
        let trimmed = rest.trim_start();
        if !trimmed.starts_with(':') || trimmed.starts_with("::") {
            continue;
        }
        let expr_at = at + FIELD.len() + (rest.len() - trimmed.len()) + 1;
        out.push(expr_until_comma(&inner[expr_at..]));
    }
    out
}

/// 문자열 앞부분의 괄호 깊이.
fn depth_at(code: &str, pos: usize) -> i32 {
    code[..pos].chars().fold(0, |d, c| match c {
        '(' | '[' | '{' => d + 1,
        ')' | ']' | '}' => d - 1,
        _ => d,
    })
}

/// 깊이 0의 `,`나 끝까지. 클로저 매개변수 `|a, b|`는 건너뛴다.
fn expr_until_comma(s: &str) -> String {
    let trimmed = s.trim_start();
    let lead = s.len() - trimmed.len();
    let mut from = 0;
    if let Some(params) = trimmed.strip_prefix('|') {
        from = params.find('|').map_or(0, |i| i + 2);
    }
    let mut depth = 0i32;
    for (i, c) in trimmed[from..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => return s[..lead + from + i].trim().to_string(),
            _ => {}
        }
    }
    s.trim().to_string()
}

/// 초기화 식의 항목 이름. 클로저면 `closure→첫 경로 호출`.
fn entry_of(expr: &str) -> String {
    let flat = squeeze(expr);
    if !flat.starts_with('|') {
        return flat;
    }
    let body = flat[1..].find('|').map_or("", |i| &flat[i + 2..]);
    let mut at = 0;
    while let Some(open) = body[at..].find('(').map(|o| at + o) {
        let start = body[..open]
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
            .map_or(0, |i| i + 1);
        let callee = &body[start..open];
        if callee.contains("::") {
            return format!("closure→{callee}");
        }
        at = open + 1;
    }
    format!("closure→?{body}")
}

/// 파일 하나(원문)의 `PopupDef` 리터럴 본문 항목과 문제.
pub(super) fn scan(src: &str) -> Found {
    let code = mask_non_code(&blank_gated_lines(src, "test"));
    let mut found = Found::default();
    for at in word_positions(&code, TYPE) {
        let after = code[at + TYPE.len()..].trim_start();
        if !after.starts_with('{') || !is_literal_head(&code[..at]) {
            continue;
        }
        let open = code.len() - after.len();
        let Some(close) = matching_delim(&code, open) else {
            continue;
        };
        let inits = field_inits(&code, open, close);
        if inits.is_empty() {
            found.problems.push(format!(
                "{}행: `{TYPE}` 리터럴에 `{FIELD}:`이 없다(구조체 갱신으로 본문을 복제하지 않는다)",
                line_at(&code, at)
            ));
        }
        for expr in inits {
            // Only the UI and the popup instance cross this adapter. Any extra
            // argument, expression or named state parameter stays in the legacy audit.
            let compact = squeeze(&expr);
            if BODY_PROJECTIONS.contains(&compact.as_str()) {
                continue;
            }
            if compact
                .strip_prefix("|ui,_,_,cx|")
                .and_then(|call| call.strip_suffix("(ui,cx)"))
                .is_some_and(|path| {
                    !path.is_empty()
                        && path.split("::").all(|part| {
                            !part.is_empty()
                                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                })
            {
                continue;
            }
            let entry = entry_of(&expr);
            let last = entry.rsplit("::").next().unwrap_or(&entry);
            if !NOT_COUNTED.contains(&last) {
                found.bodies.push(entry);
            }
        }
    }
    let flat = squeeze(&code);
    let assign = format!(".{FIELD}=");
    let assigned = flat
        .match_indices(&assign)
        .any(|(i, _)| !flat[i + assign.len()..].starts_with('='));
    if assigned {
        found.problems.push(format!(
            "`.{FIELD} =` 대입이 있다(만든 정의의 본문을 갈아 끼우지 않는다)"
        ));
    }
    found
}

fn frozen_text() -> String {
    FROZEN
        .iter()
        .map(|(file, entry)| format!("{file}|{entry}\n"))
        .collect()
}

#[test]
fn the_frozen_roster_is_unchanged() {
    assert_eq!(
        sha256_hex(frozen_text().as_bytes()),
        FROZEN_SHA256,
        "FROZEN을 고쳤다. 본문을 목록에서 뺄 때는 FROZEN이 아니라 RETIRED에 더한다"
    );
    let unique: BTreeSet<&(&str, &str)> = FROZEN.iter().collect();
    assert_eq!(unique.len(), FROZEN.len(), "FROZEN에 겹친 항목이 있다");
    assert_eq!(
        RETIRED.iter().collect::<BTreeSet<_>>(),
        unique,
        "모든 호스트 본문은 등록부가 건네는 데이터와 동작만 받는다"
    );
}

#[test]
fn legacy_popup_bodies_only_shrink() {
    let sources = rust_sources();
    let test_only = test_only_files(&repo_root(), &sources);
    let mut found: Vec<(String, String)> = Vec::new();
    let mut problems = Vec::new();
    for (rel, src) in &sources {
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if !rel_s.starts_with("src/") || test_only.contains(rel) || !src.contains(FIELD) {
            continue;
        }
        let f = scan(src);
        found.extend(f.bodies.into_iter().map(|b| (rel_s.clone(), b)));
        problems.extend(f.problems.into_iter().map(|p| format!("{rel_s} {p}")));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let expected: Vec<(String, String)> = FROZEN
        .iter()
        .filter(|e| !RETIRED.contains(e))
        .map(|(f, e)| (f.to_string(), e.to_string()))
        .collect();
    let added: Vec<&(String, String)> = found.iter().filter(|e| !expected.contains(e)).collect();
    let gone: Vec<&(String, String)> = expected.iter().filter(|e| !found.contains(e)).collect();
    let mut seen = BTreeSet::new();
    let doubled: Vec<&(String, String)> = found.iter().filter(|e| !seen.insert(*e)).collect();
    assert!(
        added.is_empty() && doubled.is_empty(),
        "낡은 서명(`&mut MainViewState`) 팝업 본문이 늘었다. 새 팝업 본문은 낡은 목록에 더하지 않는다(U3d 전까지 \
         삭제만 허용, §5.7). 늘어난 항목: {added:?}, 두 번 쓰인 항목: {doubled:?}"
    );
    assert!(
        gone.is_empty(),
        "목록의 본문이 사라졌다: {gone:?}. 본문을 새 서명으로 옮겼으면 RETIRED에 더한다. 이름만 바꿨다면 늘어난 \
         항목과 함께 나온다"
    );
    // 대조: 수집이 비지 않았다(0건 판정이 빈 수집이 아님을 보인다).
    assert_eq!(found.len(), FROZEN.len() - RETIRED.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_direct_body_with_no_access_to_window_or_engine_is_local() {
        assert!(
            scan("PopupDef { draw_fn: |ui, _, _, cx| super::body(ui, cx), }")
                .bodies
                .is_empty()
        );
        assert_eq!(
            scan("PopupDef { draw_fn: |ui, state, _, cx| super::body(ui, state, cx), }")
                .bodies
                .len(),
            1
        );
    }

    #[test]
    fn a_path_body_is_counted() {
        let src = "fn d() -> PopupDef {\n    PopupDef {\n        id: X,\n        draw_fn: super::a::draw,\n        on_close: None,\n    }\n}\n";
        assert_eq!(scan(src).bodies, ["super::a::draw"]);
    }

    #[test]
    fn a_wrapper_closure_is_counted_by_its_first_path_call() {
        let src = "PopupDef {\n    draw_fn: |ui, state, engine, cx| {\n        super::r::draw_r(ui, state, engine, &mut cx.keys)\n    },\n    x: 1,\n}";
        assert_eq!(scan(src).bodies, ["closure→super::r::draw_r"]);
        let one_line = "PopupDef { draw_fn: |ui, state, engine, cx| super::p::draw_p(ui, state, engine, cx.instance), y: 2 }";
        assert_eq!(scan(one_line).bodies, ["closure→super::p::draw_p"]);
    }

    #[test]
    fn placeholders_stages_and_tests_are_not_counted() {
        let src = "PopupDef { draw_fn: crate::adapters::ui::popup::drawn_by_view, }\n\
                   FullscreenStageDef { draw_fn: draw_blank_stage }\n\
                   pub struct PopupDef { pub draw_fn: fn(u8) -> u8 }\n\
                   // PopupDef { draw_fn: commented }\n\
                   #[cfg(test)]\nmod tests {\n    fn t() { PopupDef { draw_fn: test_body }; }\n}\n";
        assert_eq!(scan(src), Found::default());
    }

    #[test]
    fn a_literal_without_a_body_field_is_a_problem() {
        let src = "PopupDef { id: Y, ..base_def() }";
        assert_eq!(scan(src).problems.len(), 1);
        // decl 안의 구조체 갱신은 리터럴 자체의 draw_fn과 무관하다.
        let ok = "PopupDef { decl: PopupDecl { a: 1, ..host_decl() }, draw_fn: super::a::d }";
        assert_eq!(scan(ok).problems, Vec::<String>::new());
    }

    #[test]
    fn assigning_a_body_after_construction_is_a_problem() {
        assert_eq!(
            scan("fn f(mut d: PopupDef) { d.draw_fn = other; }")
                .problems
                .len(),
            1
        );
        assert!(
            scan("fn f(d: &PopupDef) -> bool { d.draw_fn == other }")
                .problems
                .is_empty()
        );
    }

    #[test]
    fn a_nested_field_named_draw_fn_is_not_the_body() {
        let src = "PopupDef { extra: Inner { draw_fn: not_this }, draw_fn: super::a::d }";
        assert_eq!(scan(src).bodies, ["super::a::d"]);
    }
}
