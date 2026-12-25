//! 새 복구 키를 사용자가 고른 파일에 쓴다. 계정은 적지 않는다. 쓰는 일은 file writer 스레드가 한다.

use tasty_hub_account::NewKey;
use tasty_utils::file_replace::{self, Access};
use zeroize::Zeroizing;

use super::state::PrivateText;
use super::{HubAccount, HubEvent};
use crate::app::App;
use crate::app::files::file_writer::command::{self, CommandDisposition, CommandOutcome, Ticket};
use crate::i18n::{t, t_fmt};
use crate::view::file_chooser::SaveTarget;

/// 쓰는 중인 파일.
pub(crate) struct KeyFile {
    key: NewKey,
    path: PrivateText,
    written: Ticket<bool>,
}

/// 파일의 내용. `date`는 만든 날이다.
fn words(key: &str, date: &str) -> Zeroizing<String> {
    let lines = [
        t("settings.hub.file_heading"),
        "",
        key,
        "",
        t("settings.hub.file_use"),
        t("settings.hub.file_replaced"),
        &t_fmt("settings.hub.file_created", date),
        "",
    ];
    Zeroizing::new(lines.join("\n"))
}

fn today() -> String {
    crate::clock::format_in(crate::clock::now(), &crate::clock::local_zone(), "%Y-%m-%d")
}

impl HubAccount {
    /// 자리를 고르는 동안 계정이나 키가 바뀌었으면 아무것도 쓰지 않는다. 쓸 수 있으면 쓰는 중으로 두고 내용을 준다. 로그인이
    /// 만료돼도 들고 있는 키는 쓸 수 있다.
    pub(super) fn start_key_file(&mut self, key: &NewKey, date: &str) -> Option<Zeroizing<String>> {
        let shown = self.state.keys.new_key.as_mut();
        let shown = shown.filter(|shown| shown.key == *key && !shown.saving)?;
        let text = words(&shown.key.recovery_key()?.to_text(), date);
        shown.saving = true;
        shown.save_failed = false;
        Some(text)
    }

    pub(super) fn key_file_written(&mut self, key: &NewKey, path: PrivateText, written: bool) {
        let shown = self.state.keys.new_key.as_mut();
        if let Some(shown) = shown.filter(|shown| shown.key == *key) {
            shown.saving = false;
            shown.save_failed = !written;
        }
        // 쓰는 사이 로그아웃했거나 다른 계정으로 로그인했으면 앞 계정의 일은 말하지 않는다.
        if written && self.held.is_of(key.account_id()) {
            self.events.push(HubEvent::KeySaved(path));
        }
    }
}

impl App {
    /// 부탁받은 파일을 쓰기 시작하고, 끝난 것을 알린다.
    pub(crate) fn poll_key_files(&mut self) {
        for (key, target) in std::mem::take(&mut self.state.hub_account.key_files) {
            self.start_key_file(key, target);
        }
        for file in std::mem::take(&mut self.state.key_files) {
            match file.written.poll() {
                Some(written) => {
                    let written = written.unwrap_or(false);
                    self.state
                        .hub_account
                        .key_file_written(&file.key, file.path, written);
                }
                None => self.state.key_files.push(file),
            }
        }
    }

    fn start_key_file(&mut self, key: NewKey, target: SaveTarget) {
        let service = &mut self.state.hub_account;
        let Some(text) = service.start_key_file(&key, &today()) else {
            return;
        };
        let path = PrivateText::from(target.path.display().to_string());
        let submitted = command::submit_classified(
            self.services.file_command_queue().as_ref(),
            text.len(),
            move || write(&target, &text),
            |_: &bool| 0,
            |written| CommandDisposition {
                outcome: if *written {
                    CommandOutcome::KnownSuccess
                } else {
                    CommandOutcome::KnownFailure
                },
                partial: false,
            },
        );
        match submitted {
            Ok(written) => self.state.key_files.push(KeyFile { key, path, written }),
            Err(error) => {
                tracing::warn!("the recovery key file was not written: {}", error.message);
                service.key_file_written(&key, path, false);
            }
        }
    }
}

/// 새 파일의 권한. Unix는 소유자만 읽고 쓴다. Windows는 폴더에서 물려받는다.
const ACCESS: Access = if cfg!(windows) {
    Access::Folder
} else {
    Access::Owner
};

/// 경고를 보고 확정한 파일만 바꾼다. 그사이 생긴 파일은 그대로 두고 실패로 알린다. 덮어쓴 파일의 권한도 새 파일과 같고, 있던
/// 파일의 권한은 물려받지 않는다.
fn write(target: &SaveTarget, text: &str) -> bool {
    let written = if target.overwrite {
        file_replace::replace_private(&target.path, text.as_bytes())
    } else {
        file_replace::create_new_or_in_place(&target.path, text.as_bytes(), ACCESS)
    };
    if let Err(error) = &written {
        // 경로는 사용자가 고른 것이라 적지 않는다.
        tracing::warn!("the recovery key file was not written: {:?}", error.kind());
    }
    written.is_ok()
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use tasty_utils::local_path::LocalPathExt as _;

    use super::*;

    /// 새로 만들 때도, 누구나 읽던 파일을 덮어쓸 때도 소유자만 읽고 쓴다.
    #[test]
    fn the_file_is_for_its_owner_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        for overwrite in [false, true] {
            let path = dir.path().join_local(format!("{overwrite}.txt"));
            if overwrite {
                std::fs::write(&path, "old").expect("write");
                let wide = std::fs::Permissions::from_mode(0o644);
                std::fs::set_permissions(&path, wide).expect("chmod");
            }
            let target = SaveTarget {
                path: path.clone(),
                overwrite,
            };
            assert!(write(&target, "secret"));
            let mode = std::fs::metadata(&path).expect("metadata").permissions();
            assert_eq!(mode.mode() & 0o777, 0o600, "{overwrite}");
            assert_eq!(std::fs::read_to_string(&path).expect("read"), "secret");
        }
    }
}
