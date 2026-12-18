//! Cross-OS fixture. The peer is a fresh Tasty home with a single scratch workspace.
//! Read only that fixture's connection record from stdin. Never print it.
mod attach_common;
mod common;

use attach_common::{dial_with_token, wait_for_control_event, write_control_frame};
use serde_json::json;
use tasty_ipc::connection_record::{ConnectionRecord, ParsedRecord};
use tasty_ipc::favorites::{Change, Favorite, RESULT, Request};
use tasty_ipc::remote_link::AttachTarget;
use tasty_utils::host_path::RemotePath;

#[test]
#[ignore = "requires an isolated peer, a forwarded loopback port and fixture record on stdin"]
fn exercise_remote_os_paths() {
    let get = |key| std::env::var(key).unwrap();
    let port = get("FIXTURE_PORT").parse().unwrap();
    let id = get("FIXTURE_WORKSPACE").parse().unwrap();
    let folder = get("FIXTURE_PATH");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let Ok(ParsedRecord::Record(record)) = ConnectionRecord::parse(&line) else {
        panic!("missing fixture record")
    };
    let mut link =
        dial_with_token(port, record.token, AttachTarget::Workspace(id)).expect("fixture link");
    let descriptor = wait_for_control_event(&mut link, "attached_workspace");
    let syntax = tasty_remote::remote_path_syntax::RemoteSyntax::from_descriptor(&descriptor);
    assert!(!syntax.is_guessed());
    let root = RemotePath::new(syntax.for_path(&folder), &folder);
    assert!(root.is_absolute());
    assert_eq!(root.syntax().wire(), get("FIXTURE_OS"));
    write_control_frame(
        &mut link,
        &json!({"event":"list_dir_request","request_id":3,"dir":folder}),
    );
    let reply = wait_for_control_event(&mut link, "list_dir_result");
    assert_eq!(reply["ok"], true);
    let name = reply["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "notes.md")
        .unwrap()["name"]
        .as_str()
        .unwrap();
    let path = root.join(name);
    assert_eq!(path.parent().as_ref(), Some(&root));
    assert_eq!(path.file_name(), Some("notes.md"));
    assert_eq!(path.wire(), get("FIXTURE_FILE"));
    let item = Favorite {
        path: folder.clone(),
        label: "QA folder".into(),
    };
    for (change, present) in [
        (Change::Add(item), true),
        (Change::List, true),
        (
            Change::Remove {
                path: folder.clone(),
            },
            false,
        ),
    ] {
        write_control_frame(
            &mut link,
            &serde_json::to_value(Request::ExplorerFavorites { change }).unwrap(),
        );
        let reply = wait_for_control_event(&mut link, RESULT);
        assert_eq!(
            reply["result"]["Ok"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["path"] == folder),
            present
        );
    }
}
