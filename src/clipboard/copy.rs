//! The one door every host text copy goes through: the window's [`TerminalClipboard`] picks the
//! backend (its Wayland selection on a native Wayland start, arboard elsewhere) and the window's
//! toast stack reports the result. Terminal selections, vi yanks, link menus, copy shortcuts and
//! egui widget copies (a text field's Ctrl+C or Ctrl+X, a selectable label, `ctx.copy_text`) all
//! end here, so a failed write never shows a success toast.
//! `crates/tasty-doc-guards/src/source_guards/clipboard_write_has_one_door.rs` keeps other clipboard writes out.

use super::error::ClipboardError;
use super::terminal::TerminalClipboard;
use crate::adapters::ui::{ToastKind, ToastManager, ToastScope};

/// The success toast of a text copy. Its message key and toast kind are decided here only, so a new
/// caller cannot pair a copy key with the wrong kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyToast {
    /// Text the user copied (`toast.copied`).
    Copied,
    /// Text the user cut: the copy also removed it from the field (`toast.cut`).
    Cut,
    /// A path the user copied (`toast.copied_path`).
    CopiedPath,
    /// Text a terminal program wrote with OSC 52 (`toast.copied_osc52`). It makes a write the user
    /// did not ask for visible, so it is information rather than a success.
    CopiedOsc52,
    /// The address of a Tasty Hub sign-in (`settings.hub.address_copied`).
    HubSignInAddress,
    /// A new recovery key of Tasty Hub (`settings.hub.key_copied`).
    HubRecoveryKey,
}

impl CopyToast {
    fn key(self) -> &'static str {
        match self {
            Self::Copied => "toast.copied",
            Self::Cut => "toast.cut",
            Self::CopiedPath => "toast.copied_path",
            Self::CopiedOsc52 => "toast.copied_osc52",
            Self::HubSignInAddress => "settings.hub.address_copied",
            Self::HubRecoveryKey => "settings.hub.key_copied",
        }
    }

    fn kind(self) -> ToastKind {
        match self {
            Self::Copied
            | Self::Cut
            | Self::CopiedPath
            | Self::HubSignInAddress
            | Self::HubRecoveryKey => ToastKind::Success,
            Self::CopiedOsc52 => ToastKind::Info,
        }
    }
}

/// Writes `text` and shows the result: `toast` (with `hint`) on success, the error's own toast on
/// failure. Returns whether the write succeeded.
pub(crate) fn copy_text(
    clipboard: &mut TerminalClipboard,
    toasts: &mut ToastManager,
    text: &str,
    primary: bool,
    toast: CopyToast,
    hint: Vec<String>,
    scope: ToastScope,
) -> bool {
    let result = write(clipboard, text, primary);
    copy_feedback(toasts, result, toast, hint, scope)
}

/// Writes what an egui widget of the window copied since the last call, if anything, and shows
/// the result in that window. A widget belongs to no surface, so the toast is window-wide. It is
/// `toast.cut` only when the copy came from a cut that removed that text from a field
/// ([`crate::gpu::EguiCopy`]), otherwise `toast.copied`. Returns whether there was a copy, so the
/// caller redraws to show the toast.
pub(crate) fn copy_egui_text(
    gpu: &mut crate::gpu::GpuState,
    clipboard: &mut TerminalClipboard,
    toasts: &mut ToastManager,
) -> bool {
    copy_taken_egui_text(gpu.take_egui_copy(), clipboard, toasts)
}

/// [`copy_egui_text`] once the copy is taken out of the window's egui state.
fn copy_taken_egui_text(
    copied: Option<crate::gpu::EguiCopy>,
    clipboard: &mut TerminalClipboard,
    toasts: &mut ToastManager,
) -> bool {
    let Some(copied) = copied else {
        return false;
    };
    copy_text(
        clipboard,
        toasts,
        &copied.text,
        false,
        egui_copy_toast(&copied),
        Vec::new(),
        ToastScope::Window,
    );
    true
}

/// The success toast of an egui widget's copy.
fn egui_copy_toast(copied: &crate::gpu::EguiCopy) -> CopyToast {
    if copied.cut {
        CopyToast::Cut
    } else {
        CopyToast::Copied
    }
}

fn write(
    clipboard: &mut TerminalClipboard,
    text: &str,
    primary: bool,
) -> Result<(), ClipboardError> {
    if primary {
        clipboard.set_text_primary(text)
    } else {
        clipboard.set_text(text)
    }
}

/// The toast for a finished copy. Also used by writes that cannot take the door itself (OSC 52
/// arrives on the Core side), so their feedback matches.
pub(crate) fn copy_feedback(
    toasts: &mut ToastManager,
    result: Result<(), ClipboardError>,
    toast: CopyToast,
    hint: Vec<String>,
    scope: ToastScope,
) -> bool {
    match result {
        Ok(()) => {
            toasts.push_with_hint(crate::i18n::t(toast.key()), toast.kind(), hint, scope);
            true
        }
        Err(error) => {
            error_toast(toasts, &error, scope);
            false
        }
    }
}

pub(crate) fn error_toast(toasts: &mut ToastManager, error: &ClipboardError, scope: ToastScope) {
    let (key, kind) = error.feedback();
    toasts.push(crate::i18n::t(key), kind, scope);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unavailable() -> TerminalClipboard {
        TerminalClipboard::unavailable(ClipboardError::BackendUnavailable("fixture".into()))
    }

    /// Given a window whose clipboard cannot be written, When text is copied, Then the error's
    /// toast shows instead of the success key and the door reports failure.
    #[test]
    fn a_failed_copy_shows_the_error_toast_not_the_success_toast() {
        let mut toasts = ToastManager::new();
        let copied = copy_text(
            &mut unavailable(),
            &mut toasts,
            "text",
            false,
            CopyToast::Copied,
            Vec::new(),
            ToastScope::Window,
        );
        assert!(!copied);
        assert_eq!(
            toasts.messages(),
            vec![crate::i18n::t("toast.clipboard_unavailable")]
        );
    }

    /// Given a finished write, When its feedback is shown for each copy toast, Then exactly one
    /// toast with that toast's message shows, a success for the user's copy, cut and path copy and
    /// information for an OSC 52 write.
    #[test]
    fn a_successful_copy_shows_one_toast_of_its_kind() {
        for (toast, key, kind) in [
            (CopyToast::Copied, "toast.copied", ToastKind::Success),
            (CopyToast::Cut, "toast.cut", ToastKind::Success),
            (
                CopyToast::CopiedPath,
                "toast.copied_path",
                ToastKind::Success,
            ),
            (
                CopyToast::CopiedOsc52,
                "toast.copied_osc52",
                ToastKind::Info,
            ),
        ] {
            let mut toasts = ToastManager::new();
            assert!(copy_feedback(
                &mut toasts,
                Ok(()),
                toast,
                Vec::new(),
                ToastScope::Window,
            ));
            assert_eq!(toasts.messages(), vec![crate::i18n::t(key)], "{toast:?}");
            assert_eq!(toasts.kinds(), vec![kind], "{toast:?}");
        }
    }

    /// Given an egui copy that a cut made and one that a copy made, When the window picks their
    /// toast, Then the cut gets "Text cut" and the copy gets "Copied".
    #[test]
    fn an_egui_cut_gets_the_cut_toast_and_a_copy_the_copied_toast() {
        for (cut, toast) in [(true, CopyToast::Cut), (false, CopyToast::Copied)] {
            let copied = crate::gpu::EguiCopy {
                text: "text".into(),
                cut,
            };
            assert_eq!(egui_copy_toast(&copied), toast);
        }
    }

    /// Given a window (a boot screen, the quit dialog) whose clipboard cannot be written, When an
    /// egui widget's copy is handed over, Then one failure toast shows and the window is told to
    /// redraw; without a copy nothing shows.
    #[test]
    fn an_egui_copy_that_fails_shows_one_failure_toast() {
        let mut toasts = ToastManager::new();
        assert!(!copy_taken_egui_text(None, &mut unavailable(), &mut toasts));
        assert!(toasts.messages().is_empty());
        assert!(copy_taken_egui_text(
            Some(crate::gpu::EguiCopy {
                text: "text".into(),
                cut: true,
            }),
            &mut unavailable(),
            &mut toasts
        ));
        assert_eq!(
            toasts.messages(),
            vec![crate::i18n::t("toast.clipboard_unavailable")]
        );
    }
}
