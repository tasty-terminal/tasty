//! 파일·URL 대상 분류와 GUI 핸들러 실행. 비동기 식별과 picker 결과는 원래 요청 대상을 유지한다.

#[cfg(feature = "gui")]
pub(crate) mod picker_apply;
#[cfg(feature = "gui")]
mod placement;
#[cfg(feature = "gui")]
pub(crate) mod remote;

#[cfg(feature = "gui")]
use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use std::path::PathBuf;

#[cfg(feature = "gui")]
use crate::file::format::DetectorId;
use crate::file::format::FileTarget;
use crate::file::handler::HandlerAction;
#[cfg(feature = "gui")]
use crate::file::handler::{FileHandler, HandlerId};
#[cfg(feature = "gui")]
use crate::state::RequestContext;
#[cfg(feature = "gui")]
use crate::state::{FileHandlerPickerData, PickerHandlerSummary};
#[cfg(feature = "gui")]
pub(crate) use picker_apply::{apply_file_picker_result, apply_identify_result};

#[cfg(feature = "gui")]
pub(crate) use crate::core::origin::require_origin_pane;
#[cfg(feature = "gui")]
pub use crate::core::origin::{FileDispatchOrigin, FileDispatchPolicy, FileResultPlace};

/// 파일은 형식 식별을 거치고 http(s) URL은 바로 핸들러 선택·실행으로 전달한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchTarget {
    File(FileTarget),
    Url(String),
}

impl DispatchTarget {
    /// http(s) scheme과 비어 있지 않은 뒷부분만 확인한다. 완전한 URL 문법 검사는 아니다.
    pub fn http_url(uri: &str) -> Option<Self> {
        let (scheme, rest) = uri.split_once("://")?;
        let is_http = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
        (is_http && !rest.is_empty()).then(|| Self::Url(uri.to_string()))
    }

    #[cfg(feature = "gui")]
    pub fn display(&self) -> String {
        match self {
            Self::File(f) => f.display(),
            Self::Url(u) => u.clone(),
        }
    }

    fn surface_param_value(&self) -> String {
        match self {
            Self::File(f) => f.as_path().to_string_lossy().into_owned(),
            Self::Url(u) => u.clone(),
        }
    }

    /// 파일 경로만 file URI로 감싼다. 이미 URL인 대상은 그대로 OS opener에 넘긴다.
    fn system_open_uri(&self) -> String {
        match self {
            Self::File(f) => path_to_file_uri(f.as_path()),
            Self::Url(u) => u.clone(),
        }
    }
}

impl From<FileTarget> for DispatchTarget {
    fn from(target: FileTarget) -> Self {
        Self::File(target)
    }
}

/// OpenSurface가 URL을 받는다고 선언하는 파라미터 이름.
pub const URL_SURFACE_PARAM_KEY: &str = "url";

/// 파일은 모든 핸들러가 받는다. URL은 System 또는 url 키를 쓰는 OpenSurface만 받는다.
pub fn handler_accepts_target(action: &HandlerAction, target: &DispatchTarget) -> bool {
    match target {
        DispatchTarget::File(_) => true,
        DispatchTarget::Url(_) => match action {
            HandlerAction::System => true,
            HandlerAction::OpenSurface { param_key, .. } => param_key == URL_SURFACE_PARAM_KEY,
            HandlerAction::Ipc { .. } => false,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    /// file:// 접두사가 있는 입력에서 얻은 경로. 존재·절대 경로 여부는 별도로 확인해야 한다.
    FileTarget(PathBuf),
    External(String),
}

/// file://만 경로로 바꾸며 나머지는 외부 문자열로 둔다. 경로 존재나 scheme 허용 여부는 검사하지 않는다.
pub fn parse_link(uri: &str) -> LinkKind {
    if let Some(rest) = uri.strip_prefix("file://") {
        let path_str = if cfg!(windows) && looks_like_windows_drive_uri(rest) {
            rest.trim_start_matches('/')
        } else {
            rest
        };
        let decoded = percent_decode_lossy(path_str);
        return LinkKind::FileTarget(PathBuf::from(decoded));
    }
    LinkKind::External(uri.to_string())
}

fn looks_like_windows_drive_uri(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    bytes.len() >= 4
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && (bytes[3] == b'/' || bytes[3] == b'\\')
}

/// %xx를 바이트별 문자로 바꾼다. 잘못된 escape는 남기며 UTF-8 다중 바이트를 복원하지는 않는다.
fn percent_decode_lossy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]));
            if let (Some(a), Some(b)) = h {
                out.push(((a << 4) | b) as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 빈 후보도 picker로 표시한다. 대상에 맞는 핸들러만 후보·최근 목록에 남긴다.
#[cfg(feature = "gui")]
#[expect(
    clippy::too_many_arguments,
    reason = "the picker takes the request, its candidates and its origin as separate facts"
)]
pub(crate) fn open_picker(
    state: &mut RequestContext,
    engine: &mut EngineMut<'_>,
    target: DispatchTarget,
    detector: Option<DetectorId>,
    candidates: Vec<FileHandler>,
    candidates_are_fallback: bool,
    origin: PickerOrigin,
    policy: FileDispatchPolicy,
) {
    open_picker_from_read(
        state,
        &engine.read(),
        target,
        detector,
        candidates,
        candidates_are_fallback,
        origin,
        policy,
    );
}

/// 선택창이 작용하는 대상. 요청 출처 surface 와 선택창 범위를 함께 정한다.
#[cfg(feature = "gui")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerOrigin {
    /// 요청을 낸 surface. 선택 결과도 이 surface 를 출처로 실행하고, 선택창은 이 surface 범위다.
    Surface(u32),
    /// 출처 없이 실행하는 요청을 이 surface 에서 보여 준다(터미널 링크의 연결 동작).
    ShownIn(u32),
    /// 출처 surface 가 없는 창 단위 요청(출처 없는 IPC·에이전트 요청). 선택창은 창 범위다.
    Window,
}

#[cfg(feature = "gui")]
impl PickerOrigin {
    pub(crate) fn of(origin_surface_id: Option<u32>) -> Self {
        origin_surface_id.map_or(Self::Window, Self::Surface)
    }

    fn dispatch_origin(self) -> Option<u32> {
        match self {
            Self::Surface(sid) => Some(sid),
            Self::ShownIn(_) | Self::Window => None,
        }
    }

    fn scope(self) -> tasty_model::popup_kind::PopupScope {
        match self {
            Self::Surface(sid) | Self::ShownIn(sid) => {
                tasty_model::popup_kind::PopupScope::Surface(sid)
            }
            Self::Window => tasty_model::popup_kind::PopupScope::Window,
        }
    }
}

/// Build only popup presentation from the borrowed handler catalog.
/// 선택창은 작용 대상의 범위로 연다(작용 대상 범위 규칙, [`PickerOrigin`]).
#[cfg(feature = "gui")]
#[expect(
    clippy::too_many_arguments,
    reason = "the picker takes the request, its candidates and its origin as separate facts"
)]
pub(crate) fn open_picker_from_read(
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    target: DispatchTarget,
    detector: Option<DetectorId>,
    candidates: Vec<FileHandler>,
    candidates_are_fallback: bool,
    origin: PickerOrigin,
    policy: FileDispatchPolicy,
) {
    open_picker_adjusted(
        state,
        engine,
        target,
        detector,
        candidates,
        candidates_are_fallback,
        origin,
        policy,
        |_| {},
    );
}

/// [`open_picker_from_read`] 와 같고, 열기 요청을 보내기 전에 `adjust` 로 선택 데이터를 고친다.
#[cfg(feature = "gui")]
#[expect(
    clippy::too_many_arguments,
    reason = "the picker takes the request, its candidates and its origin as separate facts"
)]
pub(crate) fn open_picker_adjusted(
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    target: DispatchTarget,
    detector: Option<DetectorId>,
    candidates: Vec<FileHandler>,
    candidates_are_fallback: bool,
    origin: PickerOrigin,
    policy: FileDispatchPolicy,
    adjust: impl FnOnce(&mut crate::state::FileHandlerPickerData),
) {
    use crate::adapters::ui::popup::kinds::file_handler_picker::{PICKER_POPUP_ID, picker_of_mut};
    let FileDispatchPolicy {
        dispatch_origin,
        ignore_size_limit,
        run,
        result_place,
    } = policy;
    let scope = origin.scope();
    // 같은 범위의 선택창을 기다리던 요청은 결과 없이 끝난다. 새 요청이 그 선택창의 데이터를 바꾼다.
    if let Some(guard) = state
        .popups
        .instance_for(PICKER_POPUP_ID, &scope)
        .and_then(|iid| state.popups.instance_mut(iid))
        .and_then(|p| picker_of_mut(&mut p.payload))
        .and_then(|old| old.run.take())
    {
        finish_run(
            Some(guard.take()),
            crate::request_runs::RunState::Cancelled,
            "replaced by a newer file handler picker",
            serde_json::Value::Null,
        );
    }
    let recent_entries: Vec<(HandlerId, i64)> = state
        .file_handler_recent
        .list()
        .iter()
        .map(|e| (e.handler_id.clone(), e.last_used_at))
        .collect();
    let recent_handlers: Vec<(FileHandler, i64)> = recent_entries
        .iter()
        .filter_map(|(id, at)| {
            engine
                .file_handler
                .handler(id)
                .map(|handler| (handler, *at))
        })
        .collect();
    let (recent, cand) = picker_lists(&target, &recent_handlers, &candidates);
    // 전체 목록을 대체 후보로 쓴 경우에는 자동 실행할 기본 핸들러가 없다.
    let default_handler = (!candidates_are_fallback)
        .then(|| candidates.first().map(|h| h.id.clone()))
        .flatten();
    let target_display = target.display();
    let opened_in = engine
        .workspace_at(state.active_workspace_index(engine))
        .map(|workspace| workspace.id);
    let mut picker = FileHandlerPickerData {
        origin_surface_id: None,
        dispatch_origin,
        target,
        target_display,
        detector,
        candidates: cand,
        candidates_are_fallback,
        recent,
        default_handler,
        selected: None,
        result: None,
        ignore_size_limit,
        result_place,
        run: run.map(|run| {
            crate::request_runs::RunGuard::new(
                run,
                "the file handler picker closed without a choice",
            )
        }),
        remote_host: None,
        remote_reconnecting: false,
        opened_in,
        row_link: crate::adapters::ui::popup::kinds::remote_row::picker_row_link(engine, opened_in),
    };
    set_picker_origin(&mut picker, engine, origin.dispatch_origin());
    adjust(&mut picker);
    // 같은 범위에 열린 선택창은 위치를 두고 데이터만 바꾼다. 다른 범위의 선택창은 그대로 둔다.
    let intent = crate::intent::UiIntent::ReopenPopup(
        crate::intent::OpenRequest::new(PICKER_POPUP_ID, scope)
            .centered()
            .focused()
            .with_payload(crate::adapters::ui::popup::PopupPayload::HandlerPicker(
                Box::new(picker),
            )),
    );
    state.dispatch_intent(match dispatch_origin {
        FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
        FileDispatchOrigin::Agent => intent.from_agent_ipc(),
    });
}

/// picker 에 요청 출처 surface 를 싣는다. 출처 surface 가 있으면 선택을 연 workspace(`opened_in`)는 그
/// surface 의 workspace 다. IPC 요청은 사용자가 보고 있는 workspace 가 아니라 그 surface 에서 연 것이다.
/// 출처 surface 의 workspace 를 찾지 못하면(그 사이 surface 가 닫힘 등) 연 workspace 가 없다. 활성
/// workspace 로 남기면 다른 mirror 의 원격 상태를 이 picker 의 표지로 그리게 된다.
#[cfg(feature = "gui")]
pub(crate) fn set_picker_origin(
    picker: &mut crate::state::FileHandlerPickerData,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    origin_surface_id: Option<u32>,
) {
    picker.origin_surface_id = origin_surface_id;
    if let Some(sid) = origin_surface_id {
        picker.opened_in = engine
            .find_workspace_index_for_surface(sid)
            .and_then(|(index, _)| engine.workspace_at(index))
            .map(|workspace| workspace.id);
    }
    picker.row_link =
        crate::adapters::ui::popup::kinds::remote_row::picker_row_link(engine, picker.opened_in);
}

/// 최근 목록과 후보 양쪽에서 대상에 맞지 않는 항목을 빼고 중복 후보를 제거한다.
#[cfg(feature = "gui")]
fn picker_lists(
    target: &DispatchTarget,
    recent_handlers: &[(FileHandler, i64)],
    candidates: &[FileHandler],
) -> (Vec<PickerHandlerSummary>, Vec<PickerHandlerSummary>) {
    let recent_ids: Vec<&HandlerId> = recent_handlers.iter().map(|(h, _)| &h.id).collect();
    let recent = recent_handlers
        .iter()
        .filter(|(h, _)| handler_accepts_target(&h.action, target))
        .map(|(h, at)| handler_to_summary(h, Some(*at)))
        .collect();
    let cand = candidates
        .iter()
        .filter(|h| handler_accepts_target(&h.action, target))
        .filter(|h| !recent_ids.contains(&&h.id))
        .map(|h| handler_to_summary(h, None))
        .collect();
    (recent, cand)
}

#[cfg(feature = "gui")]
fn handler_to_summary(h: &FileHandler, last_used_at: Option<i64>) -> PickerHandlerSummary {
    // 번역이 없으면 키 자체 대신 짧은 ID 표시를 사용하도록 None을 반환한다.
    let display_name = h.display_name_i18n_key.as_deref().and_then(|k| {
        let translated = crate::i18n::t(k);
        (translated != k).then(|| translated.to_string())
    });
    PickerHandlerSummary {
        id: h.id.clone(),
        display_name,
        owner: h.owner.clone(),
        surface_kind: match &h.action {
            HandlerAction::OpenSurface { surface_kind, .. } => Some(surface_kind.clone()),
            HandlerAction::Ipc { .. } | HandlerAction::System => None,
        },
        last_used_at,
    }
}

/// 요청의 run에 최종 결과를 남긴다. run이 없는 요청(사용자 조작 등)이면 하지 않는다.
#[cfg(feature = "gui")]
pub(crate) fn finish_run(
    run: Option<u64>,
    state: crate::request_runs::RunState,
    result: impl Into<String>,
    extra: serde_json::Value,
) {
    if let Some(run) = run {
        crate::request_runs::finish(run, state, result, extra);
    }
}

#[cfg(feature = "gui")]
pub(crate) fn fail_run(run: Option<u64>, reason: impl Into<String>) {
    finish_run(
        run,
        crate::request_runs::RunState::Failed,
        reason,
        serde_json::Value::Null,
    );
}

/// 핸들러 실행을 요청한다. true는 IPC 큐 등록·OS 열기 요청·탭 생성 요청을 포함하며 최종 열기 성공은 아니다.
/// 명시 origin이 사라졌거나 대상 종류를 받지 못하거나 새 workspace에 넘길 경로를 절대화하지 못하면 false다.
/// 요청의 run은 여기서 거절한 실패는 여기서, OS 위임은 열기 worker의 결과가, 탭 생성은 journal 완료가, IPC는
/// 플러그인 응답이 끝낸다.
#[cfg(feature = "gui")]
pub fn execute_handler_action(
    core: &mut crate::app::services::AppServices,
    state: &mut RequestContext,
    engine: &mut EngineMut<'_>,
    handler: &FileHandler,
    target: &DispatchTarget,
    origin_surface_id: Option<u32>,
    policy: FileDispatchPolicy,
) -> bool {
    let FileDispatchPolicy {
        dispatch_origin,
        ignore_size_limit,
        run,
        result_place,
    } = policy;
    if let Err(reason) = handler_may_run(&engine.as_ref(), handler, target, origin_surface_id) {
        fail_run(run, reason);
        return false;
    }
    if let Some(run) = run {
        let action = match &handler.action {
            HandlerAction::OpenSurface { .. } => "open_surface",
            HandlerAction::Ipc { .. } => "ipc",
            HandlerAction::System => "system",
        };
        crate::request_runs::amend(
            run,
            None,
            serde_json::json!({ "handler": handler.id.as_str(), "action": action }),
        );
    }
    match &handler.action {
        HandlerAction::OpenSurface {
            surface_kind,
            param_key,
        } => {
            // 이유: 파일 크기 확인은 plugin이 맡으므로 호환 인자를 여기서는 사용하지 않는다.
            let _ = ignore_size_limit;

            let place = handler.open_placement;
            if place == crate::file::handler::OpenPlacement::NewWorkspace
                && let Some(anchor) = placement::remote_workspace_anchor(
                    state,
                    engine,
                    origin_surface_id,
                    result_place,
                )
            {
                let intent = crate::app::command::DomainIntent::OpenRemoteWorkspace {
                    anchor,
                    kind: surface_kind.clone(),
                    params: open_surface_params(param_key, target),
                };
                state.dispatch_intent(
                    match dispatch_origin {
                        FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
                        FileDispatchOrigin::Agent => intent.from_agent_ipc(),
                    }
                    .with_completion(run),
                );
                return true;
            }
            if (origin_surface_id.is_none()
                && cannot_open_here(state, engine, target, result_place))
                || place == crate::file::handler::OpenPlacement::NewWorkspace
            {
                return open_in_new_local_workspace(
                    state,
                    surface_kind,
                    param_key,
                    target,
                    dispatch_origin,
                    run,
                );
            }
            let params = open_surface_params(param_key, target);
            if let Some(split) = placement::split(place) {
                return split.queue(
                    state,
                    engine,
                    origin_surface_id,
                    surface_kind,
                    params,
                    policy,
                );
            }
            open_surface_tab(
                core,
                state,
                engine,
                surface_kind,
                params,
                origin_surface_id,
                policy,
            )
        }
        HandlerAction::Ipc { method, .. } => enqueue_handler_ipc(state, method, target, run),
        HandlerAction::System => {
            request_system_open(state, target, dispatch_origin, run);
            true
        }
    }
}

/// 실행하지 못하는 이유를 돌려준다. 이유는 호출자에게 돌려줄 영어 문장이다.
#[cfg(feature = "gui")]
fn handler_may_run(
    engine: &EngineRef<'_>,
    handler: &FileHandler,
    target: &DispatchTarget,
    origin_surface_id: Option<u32>,
) -> Result<(), String> {
    if let Some(sid) = origin_surface_id
        && let Err(message) = require_origin_pane(engine, sid)
    {
        tracing::warn!("{message}");
        return Err(message);
    }
    if remote::rejects_handler_for_origin(engine, handler, origin_surface_id) {
        return Err(format!(
            "file handler {} cannot open a remote file",
            handler.id
        ));
    }
    if !handler_accepts_target(&handler.action, target) {
        tracing::warn!(
            handler_id = %handler.id,
            target = %target.display(),
            "file handler does not accept this dispatch target; not executed",
        );
        return Err(format!(
            "file handler {} does not accept {}",
            handler.id,
            target.display()
        ));
    }
    Ok(())
}

/// OS 기본 프로그램에 넘기도록 요청한다. 열기는 App이 worker에서 하고 끝나면 [`finish_system_open`]이 run을
/// 끝낸다. 사용자가 직접 연 요청의 실패만 토스트로 알리고 에이전트·미증명 플러그인 요청에는 사용자 화면에
/// 띄우지 않는다(docs/design/systems/toast.md).
#[cfg(feature = "gui")]
fn request_system_open(
    state: &mut RequestContext,
    target: &DispatchTarget,
    dispatch_origin: FileDispatchOrigin,
    run: Option<u64>,
) {
    state
        .pending_os_opens
        .push(crate::app::files::os_open::WindowOpen {
            program: None,
            uri: target.system_open_uri(),
            failure: system_open_feedback(dispatch_origin, &target.display())
                .map(|message| (message, crate::adapters::ui::ToastScope::Window)),
            run,
            picked: None,
        });
}

/// 열기가 실패했을 때 띄울 문구. 사용자 요청이 아니면 None이다.
#[cfg(feature = "gui")]
fn system_open_feedback(dispatch_origin: FileDispatchOrigin, target: &str) -> Option<String> {
    (dispatch_origin == FileDispatchOrigin::User)
        .then(|| crate::terminal_link::open_failure_message("toast.open_system_failed", target))
}

/// OS 열기가 끝난 요청의 run을 끝낸다.
#[cfg(feature = "gui")]
pub(crate) fn finish_system_open(run: Option<u64>, opened: bool) {
    if opened {
        finish_run(
            run,
            crate::request_runs::RunState::Succeeded,
            "handed to the OS opener",
            serde_json::Value::Null,
        );
    } else {
        fail_run(run, "the OS opener could not be started");
    }
}

#[cfg(feature = "gui")]
fn enqueue_handler_ipc(
    state: &mut RequestContext,
    method: &str,
    target: &DispatchTarget,
    run: Option<u64>,
) -> bool {
    let DispatchTarget::File(file) = target else {
        tracing::warn!(method, "Ipc handler reached with a URL target");
        fail_run(run, format!("IPC handler {method} cannot take a URL"));
        return false;
    };
    state
        .pending_handler_ipc
        .push((method.to_string(), file.clone(), run));
    true
}

fn open_surface_params(param_key: &str, target: &DispatchTarget) -> serde_json::Value {
    serde_json::json!({ param_key: target.surface_param_value() })
}

/// origin이 있으면 그 pane에, 없으면 요청이 정한 결과 자리에 탭 생성을 요청한다. 자리를 정하지 않은
/// 요청(에이전트 IPC 등)만 처리 때의 선택 pane에 연다.
#[cfg(feature = "gui")]
pub(crate) fn open_surface_tab(
    _core: &mut crate::app::services::AppServices,
    state: &mut RequestContext,
    engine: &mut EngineMut<'_>,
    surface_kind: &str,
    params: serde_json::Value,
    origin_surface_id: Option<u32>,
    policy: FileDispatchPolicy,
) -> bool {
    let FileDispatchPolicy {
        dispatch_origin,
        run,
        result_place,
        ..
    } = policy;
    let origin_pane = match origin_surface_id
        .map(|sid| require_origin_pane(engine, sid))
        .transpose()
    {
        Ok(pane) => pane,
        Err(message) => {
            tracing::warn!("{message}");
            fail_run(run, message);
            return false;
        }
    };
    match origin_pane {
        Some(pane_id) => {
            // 비동기 에이전트 결과가 사용자 선택을 바꾸지 않도록 origin에 따라 선택 여부를 정한다.
            let intent = crate::app::command::DomainIntent::CreateTab {
                pane_id,
                cwd: None,
                cwd_source: None,
                kind: surface_kind.to_string(),
                name: None,
                surface_params: params.clone(),
                activate: dispatch_origin.selects_result(),
            };
            state.dispatch_intent(
                match dispatch_origin {
                    FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
                    FileDispatchOrigin::Agent => intent.from_agent_ipc(),
                }
                .with_completion(run),
            );
        }
        None => {
            // 위임한 핸들러도 사용자·에이전트를 구분하므로 origin을 보존한다.
            // 입력이 정한 pane 이 있으면 그 pane 에 연다(사라졌으면 해석이 버린다). 자리를 정하지 않은
            // 요청은 지금 선택 pane 에 연다.
            let target = match result_place {
                FileResultPlace::Pane(pane) => crate::intent::StructureTarget {
                    pane: Some(pane),
                    cwd_source: None,
                },
                FileResultPlace::Unbound | FileResultPlace::NewLocalWorkspace => {
                    let read = engine.read();
                    crate::intent::StructureTarget {
                        pane: state.focused_pane(&read).map(|pane| pane.id),
                        cwd_source: state.focused_surface_id(&read),
                    }
                }
            };
            let intent = crate::intent::Intent::NewTab {
                kind: Some(surface_kind.to_string()),
                params,
                target,
            };
            state.dispatch_intent(
                match dispatch_origin {
                    FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
                    FileDispatchOrigin::Agent => intent.from_agent_ipc(),
                }
                .with_completion(run),
            );
        }
    }
    true
}

/// origin 없이 탭을 여는 핸들러를 결과 자리에서 열 수 없는지. 열 수 없으면 새 로컬 workspace 를 만들어 연다
/// ([파일 핸들러 (File handler)](../../docs/features/file-handler/index.md)의 "열 수 없는 자리").
/// mirror workspace 의 탭은 원격으로 forward 되므로 로컬 파일을 열 수 없다. 받기를 요청한 mirror 가 정한
/// 자리(받은 파일)는 늘 새 workspace 다. 입력이 정한 pane 은 그 pane 의 workspace 를 보고, 그 pane 이
/// 사라졌으면 여기서 바꾸지 않는다(해석이 버린다). 자리를 정하지 않은 요청은 지금 선택을 본다.
#[cfg(feature = "gui")]
fn cannot_open_here(
    state: &RequestContext,
    engine: &EngineMut<'_>,
    target: &DispatchTarget,
    result_place: FileResultPlace,
) -> bool {
    let local_file = matches!(target, DispatchTarget::File(_));
    match result_place {
        FileResultPlace::NewLocalWorkspace => true,
        FileResultPlace::Pane(pane) => {
            local_file
                && engine
                    .find_workspace_index_for_pane(pane)
                    .and_then(|index| engine.workspace_at(index))
                    .is_some_and(|workspace| workspace.mirror)
        }
        // focused_pane 은 workspace 가 없으면 None 이라 active_workspace 보다 먼저 본다.
        FileResultPlace::Unbound => {
            state.focused_pane(engine).is_none()
                || local_file && state.active_workspace(engine).mirror
                || state.non_tab_draft_selected(engine)
        }
    }
}

/// 이름 없이(자동 이름) 일반 로컬 workspace 를 만들고 첫 surface 로 연다. cwd 는 파일의 상위 폴더이고 URL 이면
/// 없다. 요청 출처를 그대로 실어서 에이전트 요청은 만든 workspace 로 선택을 옮기지 않는다.
#[cfg(feature = "gui")]
fn open_in_new_local_workspace(
    state: &mut RequestContext,
    surface_kind: &str,
    param_key: &str,
    target: &DispatchTarget,
    dispatch_origin: FileDispatchOrigin,
    run: Option<u64>,
) -> bool {
    let (target, cwd) =
        match new_workspace_target(target, tasty_utils::path_resolve::absolute_native) {
            Ok(resolved) => resolved,
            Err(message) => {
                tracing::warn!("{message}");
                fail_run(run, message);
                return false;
            }
        };
    let params = open_surface_params(param_key, &target);
    let intent = crate::app::command::DomainIntent::CreateWorkspace {
        cwd,
        kind: surface_kind.to_string(),
        surface_params: params,
        name: None,
        subtitle: None,
        description: None,
        category: None,
    };
    state.dispatch_intent(
        match dispatch_origin {
            FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
            FileDispatchOrigin::Agent => intent.from_agent_ipc(),
        }
        .with_completion(run),
    );
    true
}

/// 새 workspace 에 넘길 대상과 cwd. 상대 경로는 파일을 읽는 기준(프로세스 cwd)으로 한 번 절대화해 인자와
/// cwd 에 함께 쓴다. 상대 인자와 절대 cwd 를 섞으면 cwd 를 기준으로 인자를 푸는 kind 가 다른 파일을 연다.
/// 절대화하지 못하면 기준을 잃으므로 workspace 를 만들지 않고 이유를 돌려준다. URL 이면 cwd 가 없다.
#[cfg(feature = "gui")]
fn new_workspace_target(
    target: &DispatchTarget,
    absolute: impl FnOnce(std::path::PathBuf) -> std::io::Result<std::path::PathBuf>,
) -> Result<(DispatchTarget, Option<std::path::PathBuf>), String> {
    match target {
        DispatchTarget::File(file) => {
            let path = absolute(file.as_path().to_path_buf()).map_err(|error| {
                format!(
                    "could not make {} absolute for a new workspace: {error}",
                    file.as_path().display()
                )
            })?;
            let cwd = path.parent().map(std::path::Path::to_path_buf);
            Ok((
                DispatchTarget::File(crate::file::format::FileTarget::new(path)),
                cwd,
            ))
        }
        DispatchTarget::Url(url) => Ok((DispatchTarget::Url(url.clone()), None)),
    }
}

/// 경로 구분자를 바꾸고 file URI 접두사를 붙인다. 특수문자 percent-encoding은 하지 않는다.
fn path_to_file_uri(abs: &std::path::Path) -> String {
    let s = abs.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "gui")]
    use tasty_utils::local_path::LocalPathExt as _;

    /// 절대화하지 못한 파일은 상대 경로로 새 workspace 를 만들지 않고 이유를 돌려준다. 절대화한 파일은 인자와
    /// cwd 가 같은 경로를 가리키고, URL 은 절대화 없이 cwd 가 없다.
    #[cfg(feature = "gui")]
    #[test]
    fn a_file_that_cannot_be_made_absolute_does_not_reach_a_new_workspace() {
        // 구분자를 플랫폼 것으로 조립해 기대값과 같은 문자열이 되게 한다(Windows 에서 `/` 로 이은 상대 경로를 join
        // 하면 `/` 가 남아 문자열이 달라진다).
        let relative = DispatchTarget::File(crate::file::format::FileTarget::new(
            std::path::Path::new("docs").join_local("notes.md"),
        ));
        let failed = new_workspace_target(&relative, |_| {
            Err(std::io::Error::other("no current directory"))
        });
        let Err(message) = failed else {
            panic!("a relative path kept for a new workspace: {failed:?}");
        };
        assert!(message.contains("docs"), "{message}");
        assert!(message.contains("no current directory"), "{message}");

        // 이유: 파일을 만들지 않고 절대 경로의 기준으로만 쓴다.
        let base = std::env::temp_dir();
        let (resolved, cwd) =
            new_workspace_target(&relative, |path| Ok(base.join_local(path))).expect("absolute");
        assert_eq!(cwd, Some(base.join_local("docs")));
        assert_eq!(
            resolved.surface_param_value(),
            base.join_local("docs")
                .join_local("notes.md")
                .to_string_lossy()
        );

        let url = DispatchTarget::Url("https://example.com/a".into());
        let (resolved, cwd) = new_workspace_target(&url, |_| {
            panic!("a URL is not made absolute");
        })
        .expect("url");
        assert_eq!(resolved.surface_param_value(), "https://example.com/a");
        assert_eq!(cwd, None);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn only_a_users_failed_system_open_gets_a_toast_message() {
        for origin in [FileDispatchOrigin::User, FileDispatchOrigin::Agent] {
            let failed = system_open_feedback(origin, "/tmp/a.pdf");
            assert_eq!(
                failed.is_some(),
                origin == FileDispatchOrigin::User,
                "{origin:?}: {failed:?}"
            );
        }
    }

    #[test]
    fn parse_link_external_http() {
        assert_eq!(
            parse_link("https://example.com/a?b=1"),
            LinkKind::External("https://example.com/a?b=1".into()),
        );
    }

    #[test]
    fn parse_link_external_mailto() {
        assert_eq!(
            parse_link("mailto:a@b.com"),
            LinkKind::External("mailto:a@b.com".into()),
        );
    }

    #[test]
    fn parse_link_file_unix() {
        assert_eq!(
            parse_link("file:///home/u/a.md"),
            LinkKind::FileTarget(PathBuf::from("/home/u/a.md")),
        );
    }

    #[test]
    fn parse_link_file_percent_decoded() {
        assert_eq!(
            parse_link("file:///home/u/My%20Doc.md"),
            LinkKind::FileTarget(PathBuf::from("/home/u/My Doc.md")),
        );
    }

    #[test]
    fn parse_link_file_percent_passthrough_invalid() {
        assert_eq!(
            parse_link("file:///home/%ZZ/a"),
            LinkKind::FileTarget(PathBuf::from("/home/%ZZ/a")),
        );
    }

    #[cfg(feature = "gui")]
    fn handler(id: &str, action: HandlerAction) -> FileHandler {
        FileHandler {
            open_placement: Default::default(),
            id: HandlerId::new(id),
            detector: DetectorId::new("markdown"),
            priority: 50,
            owner: crate::file::handler::HandlerOwner::Host,
            action,
            display_name_i18n_key: None,
            disabled: false,
        }
    }

    fn open_surface(kind: &str, key: &str) -> HandlerAction {
        HandlerAction::OpenSurface {
            surface_kind: kind.into(),
            param_key: key.into(),
        }
    }

    fn ipc() -> HandlerAction {
        HandlerAction::Ipc {
            method: "com.example.x.open".into(),
            owner_plugin_id: "com.example.x".into(),
        }
    }

    fn url(u: &str) -> DispatchTarget {
        DispatchTarget::http_url(u).expect("http(s) url")
    }

    fn file(p: &str) -> DispatchTarget {
        DispatchTarget::File(FileTarget::new(p))
    }

    #[test]
    fn http_url_accepts_only_http_and_https() {
        assert_eq!(
            DispatchTarget::http_url("https://example.com/page"),
            Some(DispatchTarget::Url("https://example.com/page".into())),
        );
        assert!(DispatchTarget::http_url("HTTP://example.com").is_some());
        assert_eq!(DispatchTarget::http_url("mailto:a@b.com"), None);
        assert_eq!(DispatchTarget::http_url("ftp://example.com/a"), None);
        assert_eq!(DispatchTarget::http_url("file:///tmp/a.md"), None);
        assert_eq!(DispatchTarget::http_url("https://"), None);
    }

    #[test]
    fn system_action_passes_url_through_unwrapped() {
        assert_eq!(
            url("https://example.com/page").system_open_uri(),
            "https://example.com/page",
        );
    }

    #[test]
    fn open_surface_action_forwards_url_as_param() {
        let params = open_surface_params("url", &url("https://example.com/page"));
        assert_eq!(
            params,
            serde_json::json!({ "url": "https://example.com/page" })
        );
    }

    #[test]
    fn path_targets_are_unchanged() {
        let t = file("/tmp/a.md");
        assert_eq!(t.system_open_uri(), "file:///tmp/a.md");
        assert_eq!(
            open_surface_params("file", &t),
            serde_json::json!({ "file": "/tmp/a.md" }),
        );
        for action in [
            open_surface("markdown", "file"),
            open_surface("html", "url"),
            ipc(),
            HandlerAction::System,
        ] {
            assert!(handler_accepts_target(&action, &t));
        }
    }

    #[test]
    fn url_target_acceptance_per_action_kind() {
        let t = url("https://example.com/page");
        assert!(handler_accepts_target(&HandlerAction::System, &t));
        assert!(handler_accepts_target(&open_surface("html", "url"), &t));
        assert!(!handler_accepts_target(
            &open_surface("markdown", "file"),
            &t
        ));
        assert!(!handler_accepts_target(&open_surface("x", "path"), &t));
        assert!(!handler_accepts_target(&ipc(), &t));
    }

    #[cfg(feature = "gui")]
    #[test]
    fn picker_lists_drop_handlers_that_cannot_take_a_url_from_recent_and_candidates() {
        let md = handler("host/md", open_surface("markdown", "file"));
        let html = handler("host/html", open_surface("html", "url"));
        let plugin = handler("com.example.x/open", ipc());
        let system = handler("host/system", HandlerAction::System);
        let recent = vec![
            (md.clone(), 1_700_000_000),
            (plugin.clone(), 1_700_000_100),
            (html.clone(), 1_700_000_200),
        ];
        let candidates = vec![md, html, plugin, system];

        let (recent_rows, cand_rows) =
            picker_lists(&url("https://example.com/page"), &recent, &candidates);
        let ids = |rows: &[PickerHandlerSummary]| -> Vec<String> {
            rows.iter().map(|r| r.id.as_str().to_string()).collect()
        };
        assert_eq!(ids(&recent_rows), vec!["host/html"]);
        assert_eq!(ids(&cand_rows), vec!["host/system"]);

        let (recent_rows, cand_rows) = picker_lists(&file("/tmp/a.md"), &recent, &candidates);
        assert_eq!(
            ids(&recent_rows),
            vec!["host/md", "com.example.x/open", "host/html"]
        );
        assert_eq!(ids(&cand_rows), vec!["host/system"]);
    }

    #[cfg(windows)]
    #[test]
    fn parse_link_file_windows_drive() {
        assert_eq!(
            parse_link("file:///C:/Users/a.txt"),
            LinkKind::FileTarget(PathBuf::from("C:/Users/a.txt")),
        );
    }
}
