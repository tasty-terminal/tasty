//! Settings editors return values. App applies registry/file effects after the modal is removed.
use crate::core::file_snapshot::tracker::Ticket;
use crate::file::{
    format::{DetectorDecl, DetectorId},
    handler::{HandlerId, UserHandlerUpsertDecl},
};
use tasty_utils::save_error::SaveError;
#[derive(Clone, Debug)]
pub(crate) enum RegistryEdit {
    Extension {
        extension: String,
        order: Vec<DetectorId>,
    },
    DetectorEnabled(DetectorId, bool),
    RemoveDetector(DetectorId),
    AddDetector(DetectorDecl),
    HandlerPlacement(HandlerId, Option<tasty_file_handler::OpenPlacement>),
    HandlerEnabled(HandlerId, bool),
    RemoveHandler(HandlerId),
    AddHandler(UserHandlerUpsertDecl),
    HookEnabled(crate::hook_handler::HookHandlerId, bool),
    RemoveHook(crate::hook_handler::HookHandlerId),
    UpsertHook(crate::hook_handler::registry::UserHookHandlerUpsertDecl),
}
#[derive(Default)]
pub(crate) struct SettingsEdits {
    pub(crate) setup_installs: Vec<String>,
    pub(crate) registry: Vec<RegistryEdit>,
    pub(crate) clear_scrollback: bool,
}

#[derive(Clone)]
pub(crate) struct SettingsEditOwner {
    pub(crate) format: std::sync::Arc<crate::file::format::FileFormatRegistry>,
    pub(crate) handler: std::sync::Arc<crate::file::handler::FileHandlerRegistry>,
}

/// `file-handlers.toml`과 `hook-handlers.toml`의 이름.
const FILES: &str = "file-handlers.toml";
const HOOKS: &str = "hook-handlers.toml";

type FilesBefore = (
    tasty_file_format::UserConfigSnapshot,
    tasty_file_handler::registry::UserConfigSnapshot,
);
type HooksBefore = crate::hook_handler::registry::UserConfigSnapshot;

/// 결과를 기다리는 레지스트리 파일 하나의 저장.
struct RegistrySave<Before> {
    ticket: Ticket,
    /// 편집 전의 사용자 설정. 저장하지 못하면 되돌린다. 파일 글로 바꿀 수 없는 값이 있어도 되돌리도록 메모리의 값
    /// 그대로다.
    before: Before,
    /// 이 저장의 표시 revision. 그 뒤에 다른 저장이 있었으면 되돌리지 않는다.
    revision: Option<u64>,
}

/// 레지스트리 편집을 담는 파일마다의 저장. 바꾸지 않은 파일은 `None`이다.
pub(crate) struct RegistrySaves {
    owner: SettingsEditOwner,
    files: Option<RegistrySave<FilesBefore>>,
    hooks: Option<RegistrySave<HooksBefore>>,
}

/// 끝난 레지스트리 저장.
pub(crate) struct RegistrySaved {
    pub(crate) files: Result<(), NotSaved>,
    pub(crate) hooks: Result<(), NotSaved>,
}

/// 저장하지 못한 레지스트리 파일.
pub(crate) struct NotSaved {
    pub(crate) file: &'static str,
    pub(crate) error: SaveError,
    /// 저장할 내용이 남아 있어 종료할 때 다시 저장한다.
    pub(crate) retried: bool,
}

impl RegistrySaved {
    /// 저장하지 못한 파일마다의 이유.
    pub(crate) fn errors(&self) -> impl Iterator<Item = &SaveError> {
        [&self.files, &self.hooks]
            .into_iter()
            .filter_map(|saved| saved.as_ref().err())
            .map(|failed| &failed.error)
    }

    pub(crate) fn failures(self) -> impl Iterator<Item = NotSaved> {
        self.files.err().into_iter().chain(self.hooks.err())
    }
}

impl RegistrySaves {
    /// 두 파일이 모두 끝났으면 결과를 돌려준다.
    pub(crate) fn poll(&self) -> Option<RegistrySaved> {
        let done = |ticket: Option<&Ticket>, file| match ticket {
            Some(ticket) => ticket.poll().map(|saved| {
                saved.map_err(|error| NotSaved {
                    file,
                    error,
                    retried: !ticket.was_refused(),
                })
            }),
            None => Some(Ok(())),
        };
        Some(RegistrySaved {
            files: done(self.files.as_ref().map(|save| &save.ticket), FILES)?,
            hooks: done(self.hooks.as_ref().map(|save| &save.ticket), HOOKS)?,
        })
    }
}

impl super::super::App {
    pub(crate) fn apply_settings_edits(&mut self, owner: SettingsEditOwner, edits: SettingsEdits) {
        if edits.clear_scrollback {
            self.clear_stored_scrollback();
        }
        self.apply_registry_edits(owner, edits.registry, true);
    }

    /// 저장된 스크롤백 파일을 모두 지운다. 폴더를 읽고 지우는 일은 file writer 스레드가 한다.
    pub(crate) fn clear_stored_scrollback(&self) {
        let submitted = crate::app::files::file_writer::command::submit(
            self.services.file_command_queue().as_ref(),
            0,
            crate::scrollback_store::clear_all,
            |()| 0,
        );
        if let Err(error) = submitted {
            tracing::warn!(error = %error.message, "stored scrollback was not cleared");
        }
    }

    /// 레지스트리에 바로 적용하고 파일 저장을 접수한다. `notify`가 거짓이면 실패는 결과를 기다리는 쪽이 알린다.
    pub(crate) fn apply_registry_edits(
        &mut self,
        owner: SettingsEditOwner,
        edits: Vec<RegistryEdit>,
        notify: bool,
    ) -> RegistrySaves {
        let SettingsEditOwner { format, handler } = &owner;
        let files_before = (
            format.user_config_snapshot(),
            handler.user_config_snapshot(),
        );
        let hook = crate::hook_handler::global();
        let hooks_before = hook.user_config_snapshot();
        let mut files_changed = false;
        let mut hooks_changed = false;
        for edit in edits {
            let (files, hooks) = apply_registry_edit(format, handler, hook, edit);
            files_changed |= files;
            hooks_changed |= hooks;
        }
        let refused = |file: &str, error: String| {
            if notify {
                super::super::files::file_consumers::report(file, vec![error.clone()]);
            }
            Ticket::refused(error)
        };
        let rules = self.services.registries.file_rules.as_ref();
        let files = files_changed.then(|| {
            let ticket = match rules {
                Some(rules) => rules.submit_with(format, handler, notify),
                None => refused(FILES, "file path is unavailable".into()),
            };
            RegistrySave {
                ticket,
                before: files_before,
                revision: rules.map(|rules| rules.status().0),
            }
        });
        let hooks = hooks_changed.then(|| {
            let submitted = hook.submit_file(self.services.file_snapshot_sink(), notify);
            RegistrySave {
                ticket: submitted.map_or_else(|error| refused(HOOKS, error), |(_, ticket)| ticket),
                before: hooks_before,
                revision: hook.file_status().map(|(visible, ..)| visible),
            }
        });
        RegistrySaves {
            owner,
            files,
            hooks,
        }
    }

    /// 저장하지 못한 편집을 레지스트리에서 거두고, 종료 전의 재저장도 편집 전의 내용을 쓰게 한다. 편집 전의 내용을 파일
    /// 글로 바꿀 수 없어 그 저장이 또 거절돼도 레지스트리는 편집 전과 같다.
    pub(crate) fn take_back_registry_edits(&self, saves: RegistrySaves, saved: &RegistrySaved) {
        let SettingsEditOwner { format, handler } = &saves.owner;
        if saved.files.is_err()
            && let Some(rules) = &self.services.registries.file_rules
            && let Some((formats, handlers)) = unmoved(saves.files, Some(rules.status().0))
        {
            format.restore_user_config(formats);
            handler.restore_user_config(handlers);
            rules.submit_with(format, handler, false);
        }
        let hook = crate::hook_handler::global();
        let hooks_now = hook.file_status().map(|(visible, ..)| visible);
        if saved.hooks.is_err()
            && let Some(before) = unmoved(saves.hooks, hooks_now)
        {
            hook.restore_user_config(before);
            if let Err(error) = hook.submit_file(self.services.file_snapshot_sink(), false) {
                tracing::warn!(%error, "hook handlers were not saved again");
            }
        }
    }
}

/// 그 뒤에 다른 저장이 없었으면 편집 전의 내용.
fn unmoved<Before>(save: Option<RegistrySave<Before>>, now: Option<u64>) -> Option<Before> {
    save.filter(|save| save.revision == now)
        .map(|save| save.before)
}

pub(crate) fn apply_registry_edit(
    format: &crate::file::format::FileFormatRegistry,
    handler: &crate::file::handler::FileHandlerRegistry,
    hook: &crate::hook_handler::registry::HookHandlerRegistry,
    edit: RegistryEdit,
) -> (bool, bool) {
    match edit {
        RegistryEdit::Extension { extension, order } => {
            if order.is_empty() {
                format.clear_user_extension_priority(&extension);
            } else {
                format.set_user_extension_priority(&extension, order);
            }
            (true, false)
        }
        RegistryEdit::DetectorEnabled(id, enabled) => {
            format.set_user_detector_disabled(&id, !enabled);
            (true, false)
        }
        RegistryEdit::RemoveDetector(id) => {
            format.remove_user_detector(&id);
            (true, false)
        }
        RegistryEdit::AddDetector(value) => {
            if let Err(error) = format.upsert_user_detector(value) {
                report_registry_edit_failure(error, "settings detector edit failed");
            }
            (true, false)
        }
        RegistryEdit::HandlerPlacement(id, place) => {
            handler.set_user_open_placement(&id, place);
            (true, false)
        }
        RegistryEdit::HandlerEnabled(id, enabled) => {
            handler.set_user_handler_disabled(&id, !enabled);
            (true, false)
        }
        RegistryEdit::RemoveHandler(id) => {
            handler.remove_user_handler(&id);
            (true, false)
        }
        RegistryEdit::AddHandler(value) => {
            if let Err(error) = handler.upsert_user_handler(value) {
                report_registry_edit_failure(error, "settings handler edit failed");
            }
            (true, false)
        }
        RegistryEdit::HookEnabled(id, enabled) => {
            hook.set_user_handler_disabled(&id, !enabled);
            (false, true)
        }
        RegistryEdit::RemoveHook(id) => {
            hook.remove_user_handler(&id);
            (false, true)
        }
        RegistryEdit::UpsertHook(value) => {
            if let Err(error) = hook.upsert_user_handler(value) {
                report_registry_edit_failure(error, "settings hook edit failed");
            }
            (false, true)
        }
    }
}

fn report_registry_edit_failure(error: impl std::fmt::Display, message: &str) {
    tracing::warn!(%error, "{message}");
}
