//! 저장 칸에 저장할 설정 문서를 만든다. 파일로 내보낼 때와 같은 섹션을 쓰고, 만드는 일은 file writer 스레드가 한다.

use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_settings::Settings;
use tasty_settings_share::doc::{Document, MAX_DOCUMENT_BYTES, SectionKind, WriteError};
use tasty_settings_share::{current_platform, desktop_target};
use tasty_ui_widgets::HubSaveMode;

use crate::app::App;
use crate::app::files::file_writer::command::{
    self, CommandDisposition, CommandOutcome, Ticket, value_bytes,
};
use crate::app::hub_account::{Made, MadeSlot, SlotMake};
use crate::app::settings::settings_export::{read_sections, save_info};

/// 만드는 중인 문서.
pub(crate) enum SlotMaking {
    /// 앞선 설정 변경이 적용되기를 기다린다. 먼저 만들면 옛 값을 쓴다.
    Held(SlotMake),
    Making(u64, Ticket<Made>),
}

impl App {
    /// 저장이 부탁한 문서를 만들기 시작하고, 끝난 것을 돌려준다.
    pub(crate) fn poll_slot_makes(&mut self) {
        let mut making = std::mem::take(&mut self.state.slot_makes);
        making.extend(
            self.state
                .hub_account
                .take_makes()
                .into_iter()
                .map(SlotMaking::Held),
        );
        for job in making {
            match job {
                SlotMaking::Held(make) => self.start_slot_make(make),
                SlotMaking::Making(number, ticket) => match ticket.poll() {
                    Some(made) => {
                        let made = made.unwrap_or_else(|error| Made::Failed(Some(error.message)));
                        self.slot_made(number, made);
                    }
                    None => {
                        let waits = SlotMaking::Making(number, ticket);
                        self.state.slot_makes.push(waits);
                    }
                },
            }
        }
    }

    fn slot_made(&mut self, number: u64, made: Made) {
        let wake = self.services.reply_wake();
        self.state.hub_account.slot_made(number, made, &wake);
    }

    fn start_slot_make(&mut self, make: SlotMake) {
        if self.state.shutdown.is_some() {
            return;
        }
        if self.journal.has_pending_settings() {
            self.state.slot_makes.push(SlotMaking::Held(make));
            return;
        }
        let number = make.number;
        let shortcuts = self
            .plugin_manager
            .as_ref()
            .map(|manager| manager.config.shortcut_overrides().clone());
        let (Some(settings), Some(shortcuts)) = (self.current_settings(), shortcuts) else {
            return self.slot_made(number, Made::Failed(None));
        };
        let document = make.document.as_ref();
        let bytes = value_bytes(&settings)
            .saturating_add(value_bytes(&shortcuts))
            .saturating_add(document.map_or(0, |document| document.as_str().len()));
        let submitted = command::submit_classified(
            self.services.file_command_queue().as_ref(),
            bytes,
            move || make_document(&make, &settings, &shortcuts),
            |made: &Made| match made {
                Made::Ready(made) => made.bytes.len(),
                _ => 0,
            },
            |made| CommandDisposition {
                outcome: if matches!(made, Made::Ready(_)) {
                    CommandOutcome::KnownSuccess
                } else {
                    CommandOutcome::KnownFailure
                },
                partial: false,
            },
        );
        match submitted {
            Ok(ticket) => {
                let making = SlotMaking::Making(number, ticket);
                self.state.slot_makes.push(making);
            }
            Err(error) => self.slot_made(number, Made::Failed(Some(error.message))),
        }
    }
}

fn make_document(make: &SlotMake, settings: &Settings, shortcuts: &ShortcutOverrides) -> Made {
    let platform = current_platform();
    let made = match read_sections(settings, shortcuts, &make.sections) {
        Ok(made) => made,
        Err(error) => return Made::Failed(Some(error.message)),
    };
    if made.sections.is_empty() {
        return Made::Nothing;
    }
    let target = desktop_target(platform);
    let in_slot = |kind: &SectionKind| {
        let mut entries = make.document.iter().flat_map(|own| own.list(&target));
        entries.any(|entry| entry.name == kind.name())
    };
    let kept = made.skipped.iter().any(|skipped| in_slot(&skipped.kind));
    let names = made.skipped.iter().map(|skipped| skipped.kind.name());
    let left_out: Vec<String> = names.map(str::to_owned).collect();
    if kept && make.mode == HubSaveMode::New {
        return Made::LeftOut(left_out);
    }
    let info = match save_info(platform, make.device_name.clone(), make.slot_name.clone()) {
        Ok(info) => info,
        Err(error) => return Made::Failed(Some(error.message)),
    };
    let written = match &make.document {
        Some(own) if make.mode == HubSaveMode::Overwrite => own.overwrite(&info, &made.sections),
        _ => Document::create(&info, &made.sections),
    };
    let document = match written {
        Ok(document) => document,
        Err(WriteError::TooLarge { size }) => return Made::TooLarge(size),
        Err(error) => return Made::Failed(Some(error.to_string())),
    };
    let bytes = document.as_str().as_bytes().to_vec();
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Made::TooLarge(bytes.len());
    }
    let kinds: Vec<_> = made.sections.iter().map(|section| section.kind()).collect();
    let losses = make.document.as_ref();
    let losses = losses.map_or_else(Vec::new, |own| own.overwrite_warnings(&kinds, &target));
    let repaired = SectionKind::ALL.iter().map(|kind| kind.name());
    let repaired = repaired.filter(|name| {
        let within = |path: &String| path.split('.').next() == Some(name);
        made.repaired.iter().any(within)
    });
    Made::Ready(MadeSlot {
        bytes,
        left_out,
        kept,
        repaired: repaired.map(str::to_owned).collect(),
        losses,
    })
}

#[cfg(test)]
mod tests;
