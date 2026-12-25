//! 링크로 요청된 항목의 검증 결과를 이 앱 안에서 확인한다.
use super::super::{PopupAction, PopupDef, PopupPayload};
use crate::app::settings::hub_installs::{Asker, HubInstall, Progress, Script};
use crate::app::settings::settings_change::{SettingsOutcome, SettingsPoll, SettingsWait};
use crate::i18n::t;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use tasty_hub::{Client, HubAddress, InstallLink, Kind, Proposal};

pub(crate) const ID: &str = "hub_install";
pub enum Review {
    Requested(String),
    Loading(Receiver<Result<Proposal, String>>),
    Ready(Box<Proposal>, bool),
    /// App이 확인한 파일을 쓰는 중이다.
    Installing(Receiver<Progress>),
    Saving(SettingsWait),
    Message(String),
}

pub(crate) fn open(state: &mut crate::state::MainViewState, link: String) {
    let request = crate::intent::OpenRequest::new(ID, super::super::PopupScope::Window)
        .with_payload(PopupPayload::HubInstall(Box::new(Review::Requested(link))))
        .centered()
        .focused();
    state.dispatch_intent(crate::intent::UiIntent::OpenPopup(request).from_agent_ipc());
}

fn prepare(raw: &str, ctx: &egui::Context) -> Review {
    let link = match InstallLink::parse(raw) {
        Ok(link) => link,
        Err(tasty_hub::LinkError::Update) => {
            return Review::Message(t("hub.install.update").into());
        }
        Err(_) => return Review::Message(t("hub.install.invalid").into()),
    };
    let address = HubAddress::official();
    let Some(home) = tasty_utils::path::tasty_home() else {
        return Review::Message(t("hub.install.unavailable").into());
    };
    let work = move || {
        Client::new(address, env!("CARGO_PKG_VERSION"))
            .review(link)
            .and_then(|download| Proposal::new(download, home))
            .map_err(|e| e.to_string())
    };
    match run("hub-review", ctx, work) {
        Some(rx) => Review::Loading(rx),
        None => Review::Message(t("hub.install.unavailable").into()),
    }
}

/// `work`를 작업 스레드에서 돌리고 결과가 오면 팝업을 다시 그린다. 스레드를 만들지 못하면 `None`이다.
fn run<T: Send + 'static>(
    name: &str,
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<Receiver<T>> {
    let (tx, rx) = mpsc::sync_channel(1);
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if tx.send(work()).is_ok() {
                ctx.request_repaint();
            }
        })
        .is_ok()
        .then_some(rx)
}

fn installed() -> Review {
    Review::Message(t("hub.install.done").into())
}

/// 쓰기와 등록을 App에 맡긴다. 이 팝업이 먼저 닫혀도 끝까지 진행한다.
fn install(proposal: Proposal, overwrite: bool, ctx: &egui::Context) -> (HubInstall, Review) {
    let download = proposal.download();
    let script = (download.link().kind() == Kind::Script).then(|| Script {
        name: download.name().to_owned(),
        sha256: download.digest().to_owned(),
    });
    let (reply, progress) = mpsc::channel();
    let ctx = ctx.clone();
    let install = HubInstall {
        work: Box::new(move || proposal.install(overwrite).map_err(|e| e.to_string())),
        script,
        asker: Asker {
            reply,
            wake: std::sync::Arc::new(move || ctx.request_repaint()),
        },
    };
    (install, Review::Installing(progress))
}

fn body(
    ui: &mut egui::Ui,
    installs: &mut Vec<HubInstall>,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cx: &mut super::super::PopupCx<'_>,
) -> PopupAction {
    let PopupPayload::HubInstall(review) = cx.payload else {
        return PopupAction::Close;
    };
    match &mut **review {
        Review::Requested(raw) => **review = prepare(raw, ui.ctx()),
        Review::Loading(rx) => match rx.try_recv() {
            Ok(Ok(value)) => **review = Review::Ready(Box::new(value), false),
            Ok(Err(reason)) => **review = Review::Message(reason),
            Err(TryRecvError::Disconnected) => {
                **review = Review::Message(t("hub.install.unavailable").into())
            }
            Err(TryRecvError::Empty) => {}
        },
        Review::Installing(rx) => match rx.try_recv() {
            Ok(Progress::Done) => **review = installed(),
            Ok(Progress::Registering(wait)) => **review = Review::Saving(wait),
            Ok(Progress::Failed(reason)) => **review = Review::Message(reason),
            Err(TryRecvError::Disconnected) => {
                **review = Review::Message(t("hub.install.unavailable").into())
            }
            Err(TryRecvError::Empty) => {}
        },
        Review::Saving(wait) => match wait.poll() {
            SettingsPoll::Pending => {}
            SettingsPoll::Ready(SettingsOutcome::Applied { saved: Ok(()), .. }) => {
                **review = installed()
            }
            _ => **review = Review::Message(t("hub.install.script_failed").into()),
        },
        _ => {}
    }
    let mut confirm = false;
    let mut close = false;
    match &mut **review {
        Review::Ready(proposal, overwrite) => {
            let item = proposal.download();
            let link = item.link();
            ui.heading(item.name());
            ui.label(format!(
                "{} · {} · {}",
                link.kind().as_str(),
                link.version(),
                item.owner()
            ));
            ui.label(proposal.download().relative_path().display().to_string());
            if let Some(w) = item.warnings() {
                ui.strong(t("hub.install.warning"));
                ui.label(format!("{:?}", w.level));
                egui::ScrollArea::vertical()
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .max_height(ui.available_height() * 0.45)
                    .show(ui, |ui| {
                        for finding in &w.findings {
                            ui.label(format!(
                                "{} · {} · {}",
                                finding.level, finding.rule, finding.line
                            ));
                        }
                        if w.truncated {
                            ui.label(t("hub.install.truncated"));
                        }
                    });
            }
            if proposal.replaces_existing() {
                ui.checkbox(overwrite, t("hub.install.overwrite"));
            }
            ui.horizontal(|ui| {
                close = ui.button(t("hub.install.cancel")).clicked();
                confirm = ui
                    .add_enabled(
                        !proposal.replaces_existing() || *overwrite,
                        egui::Button::new(t("hub.install.accept")),
                    )
                    .clicked();
            });
        }
        Review::Message(message) => {
            ui.label(message.as_str());
            close = ui.button(t("hub.install.close")).clicked();
        }
        // 확인한 뒤에는 되돌리지 않는다. 다른 방법으로 닫아도 설치와 등록은 끝까지 간다.
        Review::Installing(..) => {
            tasty_ui_widgets::Spinner::new().show(ui, &crate::theme::theme());
        }
        _ => {
            tasty_ui_widgets::Spinner::new().show(ui, &crate::theme::theme());
            close = ui.button(t("hub.install.cancel")).clicked();
        }
    }
    if confirm
        && let Review::Ready(proposal, overwrite) =
            std::mem::replace(&mut **review, Review::Message(String::new()))
    {
        **review = if proposal.download().link().kind() == Kind::Script
            && engine
                .settings
                .scripts
                .iter()
                .any(|s| !s.triggers.is_empty() && s.path == proposal.destination())
        {
            Review::Message(t("hub.install.bound").into())
        } else {
            let (install, review) = install(*proposal, overwrite, ui.ctx());
            installs.push(install);
            review
        };
        ui.ctx().request_repaint();
    }
    if close {
        PopupAction::Close
    } else {
        PopupAction::None
    }
}

pub(in super::super) fn definition(theme: &crate::theme::Theme) -> PopupDef {
    PopupDef {
        id: ID,
        keymap: None,
        decl: super::super::defs::host_decl(super::super::popup_size(egui::vec2(
            theme.graph_child_popup_width().value(),
            theme.graph_child_popup_height().value(),
        ))),
        title_key: "hub.install.title",
        fullscreen_stage: None,
        title_fn: None,
        sizer: None,
        drag_region: None,
        on_open: None,
        draw_fn: |ui, state, engine, cx| body(ui, &mut state.pending_hub_installs, engine, cx),
        #[cfg(debug_assertions)]
        debug_payload: None,
        on_close: None,
    }
}
