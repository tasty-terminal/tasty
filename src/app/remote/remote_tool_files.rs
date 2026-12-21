//! Accepted remote file requests outlive their Views; UI effects require the original observer.
mod preparation;
mod retention;
use crate::adapters::ui::popup::kinds::remote_tool::{self, AttachForm, PasskeyForm, ProfileForm};
use crate::app::remote::remote_file_commands as files;
use crate::view::ui::View as _;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicUsize, Ordering},
};
use tasty_remote_profiles::{Passkey, PasskeyCommand, ProfileCommand};

#[derive(Clone)]
pub(crate) enum FileAction {
    SaveProfile(ProfileForm),
    SaveAttach(AttachForm),
    SavePasskey(PasskeyForm),
    DeleteProfile(String),
    DeletePasskey(String),
    Reveal { key: Passkey, editing: bool },
    Detect(String),
}
/// The final request copy releases its pending form state, including rejected/retired observers.
pub(crate) struct PendingToken(Arc<AtomicUsize>);
impl PendingToken {
    pub(crate) fn admit(counter: Arc<AtomicUsize>) -> Arc<Self> {
        counter.fetch_add(1, Ordering::Relaxed);
        Arc::new(Self(counter))
    }
}
impl Drop for PendingToken {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}
#[derive(Clone)]
pub(crate) struct FileRequest {
    pub(crate) popup: Weak<()>,
    pub(crate) view: Weak<()>,
    pub(crate) action: FileAction,
    /// 이 요청을 낸 편집 또는 목록 공개의 표지. 저장과 값 조회만 가진다.
    pub(crate) owner: Option<Weak<std::sync::atomic::AtomicBool>>,
    pub(crate) _pending: Arc<PendingToken>,
}
pub(crate) enum FileValue {
    Saved,
    Detection(tasty_remote::profile_detection::DetectionId, String),
    Revealed(String),
}
#[derive(Default)]
pub(crate) struct Pending {
    budget: retention::Budget,
    requests: Vec<Waiting>,
}
struct Waiting {
    request: FileRequest,
    ticket: files::Ticket,
    _retained: retention::Reservation,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.requests.is_empty() {
            tracing::warn!(
                pending = self.requests.len(),
                "remote file results not collected before owner drop"
            );
        }
    }
}
fn prepare(action: FileAction) -> Result<files::Request, String> {
    match action {
        FileAction::SaveProfile(form) => preparation::profile(form),
        FileAction::SaveAttach(form) => preparation::attach(form),
        FileAction::SavePasskey(form) => preparation::key(form),
        FileAction::DeleteProfile(name) => Ok(files::Request::Profile {
            command: Box::new(ProfileCommand::Remove { name }),
            linked: None,
            detect: false,
        }),
        FileAction::DeletePasskey(name) => {
            Ok(files::Request::Passkey(PasskeyCommand::Remove { name }))
        }
        FileAction::Reveal { key, .. } => Ok(files::Request::Reveal(key)),
        FileAction::Detect(_) => Err("detection preparation belongs to its retained owner".into()),
    }
}

impl super::super::App {
    pub(crate) fn process_remote_tool_requests(&mut self, id: winit::window::WindowId) {
        let Some(main) = self.view.views.get(&id).and_then(|view| view.as_main()) else {
            return;
        };
        let ctx = main.base.gpu.egui_ctx.clone();
        let identity = main.base.state.identity();
        for request in remote_tool::take_file_requests(&ctx) {
            if !request.view.ptr_eq(&identity) {
                continue;
            }
            if matches!(&request.action, FileAction::Reveal { .. })
                && request.popup.strong_count() == 0
            {
                continue;
            }
            let retained = match self
                .remote_io
                .budget
                .reserve(retention::weight(&request.action))
            {
                Ok(reservation) => reservation,
                Err(error) => {
                    self.deliver_remote_file(&request, Err(error.into()));
                    continue;
                }
            };
            if let FileAction::Detect(name) = &request.action {
                let result = self
                    .services
                    .profile_detections
                    .enqueue(name.clone())
                    .map(|id| FileValue::Detection(id, name.clone()));
                self.deliver_remote_file(&request, result);
                continue;
            }
            let command = match prepare(request.action.clone()) {
                Ok(command) => command,
                Err(error) => {
                    self.deliver_remote_file(&request, Err(error));
                    continue;
                }
            };
            match files::submit(&self.services, command) {
                Ok(ticket) => self.remote_io.requests.push(Waiting {
                    request,
                    ticket,
                    _retained: retained,
                }),
                Err(error) => {
                    self.deliver_remote_file(&request, Err(error.gui_message()));
                }
            }
        }
    }
    /// 결과를 요청한 팝업에 넘기고 받았는지 돌려준다. 창을 없앤 동안에는 보관한 창 상태에 그 팝업이 있다.
    fn deliver_remote_file(
        &mut self,
        request: &FileRequest,
        result: Result<FileValue, String>,
    ) -> bool {
        let Some((state, window)) = self.view_state_mut(&request.view) else {
            return false;
        };
        let delivered = remote_tool::accept_file_result(state, request, result);
        self.mark_view_dirty(window);
        delivered
    }
    /// 창을 없애기 전에 그 창의 원격 도구가 든 패스키 값을 지운다.
    pub(crate) fn forget_remote_tool_secrets(&mut self, state: &mut crate::state::MainViewState) {
        let pending = self.remote_io.requests.iter_mut();
        remote_tool::forget_secrets(state, pending.map(|waiting| &mut waiting.request));
    }
    /// 다시 연 창 `to`가 없앤 창 `from`의 요청을 이어받는다.
    pub(in super::super) fn move_remote_files(&mut self, from: &Weak<()>, to: &Weak<()>) {
        for waiting in &mut self.remote_io.requests {
            if waiting.request.view.ptr_eq(from) {
                waiting.request.view = to.clone();
            }
        }
    }
    pub(crate) fn finish_remote_files(&mut self) {
        let mut running = Vec::new();
        for pending in std::mem::take(&mut self.remote_io.requests) {
            let Some(result) = files::poll(&pending.ticket) else {
                running.push(pending);
                continue;
            };
            let result = result
                .map(|output| {
                    let detection = output.begin_detection(&self.services);
                    match output.value {
                        files::Value::Revealed(value) => FileValue::Revealed(value),
                        _ => detection.map_or(FileValue::Saved, |(id, name)| {
                            FileValue::Detection(id, name)
                        }),
                    }
                })
                .map_err(|error| error.gui_message());
            let error = result.as_ref().err().cloned();
            let delivered = self.deliver_remote_file(&pending.request, result);
            if !delivered && let Some(error) = error {
                tracing::warn!(%error,"remote file request failed after its observer retired");
            }
        }
        self.remote_io.requests = running;
    }
    pub(crate) fn poll_profile_detections(&mut self) {
        for update in self.services.profile_detections.poll() {
            for view in self.view.views.values_mut() {
                if let Some(main) = view.as_main_mut()
                    && remote_tool::accept_detection(&mut main.state, &update)
                {
                    main.mark_dirty();
                }
            }
            for state in self.engines.parked_popup_views_mut() {
                remote_tool::accept_detection(state, &update);
            }
        }
    }
}

#[cfg(test)]
mod tests;
