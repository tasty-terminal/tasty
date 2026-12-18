//! 현재 빌드에서 제외된 플랫폼의 호출과 별칭 import도 검사한다.
use crate::source_text::mask_non_code;

fn violations(source: &str) -> Vec<(usize, &str)> {
    const BANNED: &[&str] = &[
        "MessageDialog",
        "AsyncMessageDialog",
        "AlertDialog",
        "NSAlert",
        "MessageBox",
        "MessageBoxA",
        "MessageBoxW",
        "MessageBoxExA",
        "MessageBoxExW",
        "MessageBoxIndirectA",
        "MessageBoxIndirectW",
        "TaskDialog",
        "TaskDialogIndirect",
        "gtk_message_dialog_new",
        "gtk_message_dialog_new_with_markup",
        "gtk_alert_dialog_new",
    ];
    let mut found = Vec::new();
    for (idx, line) in mask_non_code(source).lines().enumerate() {
        for token in line.split(|c: char| !c.is_alphanumeric() && c != '_') {
            if let Some(&name) = BANNED.iter().find(|&&name| name == token) {
                found.push((idx + 1, name));
            }
        }
    }
    found
}

#[test]
fn no_system_message_dialogs() {
    let mut errors = Vec::new();
    for (path, source) in super::rust_sources() {
        for (line, name) in violations(&source) {
            errors.push(format!("{}:{line} {name}", path.display()));
        }
    }
    assert!(
        errors.is_empty(),
        "Tasty 내부 화면을 사용하세요.\n{}",
        errors.join("\n")
    );
}

#[test]
fn detects_imports_and_calls_but_not_prose_or_os_authentication() {
    let source = r#"
        use rfd::{MessageDialog as Ask, AsyncMessageDialog};
        #[cfg(windows)] use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW as ask;
        NSAlert::new();
        // MessageDialog
        let text = "TaskDialog";
        ShellExecuteExW(&mut params);
    "#;
    assert_eq!(
        violations(source),
        [
            (2, "MessageDialog"),
            (2, "AsyncMessageDialog"),
            (3, "MessageBoxW"),
            (4, "NSAlert")
        ]
    );
}
