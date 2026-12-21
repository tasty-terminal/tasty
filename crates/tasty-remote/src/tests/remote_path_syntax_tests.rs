//! descriptor에서 원격 경로 문법을 정하는 순서를 본다. 키는 글자로 적어 상수 이름 변경도 함께 잡는다.

use super::RemoteSyntax;
use serde_json::json;
use tasty_utils::host_path::PathSyntax;

fn descriptor(extra: serde_json::Value) -> serde_json::Value {
    let mut value = json!({
        "event": "attached_workspace",
        "workspace_id": 1,
        "name": "w",
        "tree": null,
        "surfaces": [],
    });
    for (k, v) in extra.as_object().expect("extra keys").iter() {
        value[k] = v.clone();
    }
    value
}

#[test]
fn an_announced_syntax_wins_over_the_pty_input() {
    let read = RemoteSyntax::from_descriptor(&descriptor(
        json!({"path_syntax": "posix", "pty_input": "win32-console"}),
    ));
    assert_eq!(read, RemoteSyntax::Announced(PathSyntax::Posix));
    let read = RemoteSyntax::from_descriptor(&descriptor(
        json!({"path_syntax": "windows", "pty_input": "vt"}),
    ));
    assert_eq!(read, RemoteSyntax::Announced(PathSyntax::Windows));
    assert_eq!(read.for_path("/looks/posix"), PathSyntax::Windows);
    assert!(!read.is_guessed());
}

#[test]
fn without_a_known_path_syntax_the_pty_input_decides() {
    for (extra, want) in [
        (json!({"pty_input": "win32-console"}), PathSyntax::Windows),
        (json!({"pty_input": "vt"}), PathSyntax::Posix),
        (
            json!({"path_syntax": "vms", "pty_input": "win32-console"}),
            PathSyntax::Windows,
        ),
    ] {
        let read = RemoteSyntax::from_descriptor(&descriptor(extra.clone()));
        assert_eq!(read, RemoteSyntax::PtyInput(want), "{extra}");
        assert_eq!(read.for_path(r"C:\x"), want, "{extra}");
        assert!(!read.is_guessed());
    }
}

#[test]
fn an_older_server_without_either_key_is_guessed_by_each_path_shape() {
    for extra in [json!({}), json!({"pty_input": "teletype"})] {
        let read = RemoteSyntax::from_descriptor(&descriptor(extra.clone()));
        assert_eq!(read, RemoteSyntax::Unknown, "{extra}");
        assert!(read.is_guessed());
        assert_eq!(read.for_path(r"C:\Users"), PathSyntax::Windows);
        assert_eq!(read.for_path("/home/u"), PathSyntax::Posix);
    }
}

#[test]
fn the_descriptor_values_are_the_path_syntax_wire_values() {
    use tasty_ipc::stream::{PATH_SYNTAX_POSIX, PATH_SYNTAX_WINDOWS};
    assert_eq!(
        PathSyntax::from_wire(PATH_SYNTAX_POSIX),
        Some(PathSyntax::Posix)
    );
    assert_eq!(
        PathSyntax::from_wire(PATH_SYNTAX_WINDOWS),
        Some(PathSyntax::Windows)
    );
}
