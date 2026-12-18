//! `tasty remote attach --into-gui --profile`의 `remote.attach` 인자.

use crate::commands::RemoteCommands;

/// 값이 없는 키는 싣지 않는다. 처리기가 `remote_workspace`의 null을 잘못된 값으로 읽는다.
pub(super) fn attach_params(command: &RemoteCommands) -> serde_json::Value {
    let RemoteCommands::Attach {
        workspace,
        profile,
        new_workspace,
        name,
        cwd,
        ..
    } = command
    else {
        unreachable!("only remote attach opens a tunnel from the GUI");
    };
    let mut params = serde_json::json!({});
    let optional = [
        ("profile", profile.as_deref().map(serde_json::Value::from)),
        ("remote_workspace", workspace.map(serde_json::Value::from)),
        ("new_workspace", new_workspace.then_some(true.into())),
        ("name", name.as_deref().map(serde_json::Value::from)),
        ("cwd", cwd.as_deref().map(serde_json::Value::from)),
    ];
    for (key, value) in optional {
        if let Some(value) = value {
            params[key] = value;
        }
    }
    params
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use serde_json::json;
    #[cfg(debug_assertions)]
    use tasty_utils::local_path::LocalPathExt as _;

    use crate::request::command_to_request;
    use crate::{Cli, Commands};

    fn sent(args: &[&str]) -> (String, serde_json::Value) {
        let cli = Cli::try_parse_from(args).unwrap();
        let command: Commands = cli.command.unwrap();
        let request = command_to_request(&command);
        (request.method, request.params)
    }

    #[test]
    fn reverse_terminal_offer_uses_a_single_surface_and_preserves_no_reconnect() {
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "42",
            "--into-gui",
            "--profile",
            "peer",
            "--reverse",
            "--no-reconnect",
        ]);
        assert_eq!(method, "remote.offer_surface");
        assert_eq!(
            params,
            json!({"surface_id":42,"profile":"peer","no_reconnect":true})
        );
    }

    #[test]
    fn reverse_attach_only_offers_an_explicit_local_workspace() {
        let base = [
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--profile",
            "peer",
            "--reverse",
        ];
        assert!(Cli::try_parse_from(base).is_err());
        assert!(Cli::try_parse_from(base.into_iter().chain(["--new-workspace"])).is_err());
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--profile",
            "peer",
            "--reverse",
            "--workspace",
            "42",
        ]);
        assert_eq!(method, "remote.offer_workspace");
        assert_eq!(params, json!({"workspace_id":42,"profile":"peer"}));
    }

    #[test]
    fn a_target_without_a_port_asks_the_gui_to_open_the_tunnel() {
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--workspace",
            "2",
            "--profile",
            "host",
        ]);
        assert_eq!(method, "remote.attach");
        assert_eq!(
            params,
            json!({
                "profile": "host",
                "remote_workspace": 2,
            })
        );
    }

    #[test]
    fn a_new_workspace_carries_its_name_and_remote_cwd_as_given() {
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--new-workspace",
            "--profile",
            "user@host",
            "--name",
            "build",
            "--cwd",
            "relative/on/remote",
        ]);
        assert_eq!(method, "remote.attach");
        assert_eq!(
            params,
            json!({
                "profile": "user@host",
                "new_workspace": true,
                "name": "build",
                "cwd": "relative/on/remote",
            })
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_target_port_keeps_attach_into_gui() {
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--workspace",
            "2",
            "--target-port",
            "45123",
        ]);
        assert_eq!(method, "attach.into_gui");
        assert_eq!(params, json!({"port":45123,"workspace":2}));
    }

    /// 상대 `--record`는 경로 유틸의 실행 폴더 기준 절대 경로로 보낸다. GUI의 폴더는 호출자와 다르다.
    /// 생략하면 키를 싣지 않는 것이 위 시험의 대조다.
    #[cfg(debug_assertions)]
    #[test]
    fn a_relative_record_is_sent_as_an_absolute_path() {
        use tasty_utils::path_resolve::{
            LaunchDir, pop_launch_dir_override, push_launch_dir_override,
        };
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join_local("port.record-v2"), "{}").unwrap();
        push_launch_dir_override(LaunchDir::Known(dir.path().to_path_buf()));
        let expected = dir
            .path()
            .join_local("port.record-v2")
            .to_string_lossy()
            .into_owned();
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--workspace",
            "2",
            "--target-port",
            "45123",
            "--record",
            "port.record-v2",
        ]);
        pop_launch_dir_override();
        assert_eq!(method, "attach.into_gui");
        assert_eq!(
            params,
            json!({ "port": 45123, "workspace": 2, "record": expected })
        );
        assert!(std::path::Path::new(&expected).is_absolute());
    }

    /// Given 연결 레코드를 가리키는 심볼릭 링크, When `--record`로 주면, Then CLI는 링크를 따라가지 않고
    /// 링크 경로 그대로 보내며, GUI가 그 경로를 읽는 레코드 reader는 링크를 거절한다. 링크 대상 경로는
    /// 읽힌다(대조: 따라간 경로를 보냈다면 거절을 지났다).
    #[cfg(unix)]
    #[cfg(debug_assertions)]
    #[test]
    fn a_record_given_as_a_link_is_sent_unresolved_and_refused_by_the_reader() {
        use tasty_ipc::connection_record::{InstanceIdentity, PublishedRecord, read_record};
        let dir = tempfile::tempdir().unwrap();
        let real = dir
            .path()
            .join_local("real")
            .join_local("tasty.port.record-v2");
        let published =
            PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 45123, &real).unwrap();
        let link = dir.path().join_local("link.record-v2");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (method, params) = sent(&[
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--workspace",
            "2",
            "--target-port",
            "45123",
            "--record",
            link.to_str().unwrap(),
        ]);
        assert_eq!(method, "attach.into_gui");
        let sent_path = params["record"].as_str().unwrap().to_string();
        assert_eq!(std::path::Path::new(&sent_path), link.as_path());
        assert!(read_record(std::path::Path::new(&sent_path)).is_err());
        assert_eq!(read_record(&real).unwrap().port, 45123);
        published.retire().unwrap();
    }

    /// 레코드는 `--target-port`의 상대를 확인하는 값이라 포트 없이 받지 않는다.
    #[cfg(debug_assertions)]
    #[test]
    fn a_record_needs_a_target_port() {
        let parsed = Cli::try_parse_from([
            "tasty",
            "remote",
            "attach",
            "--into-gui",
            "--workspace",
            "2",
            "--record",
            "port.record-v2",
        ]);
        assert!(parsed.is_err());
    }

    /// `--record`는 `--into-gui`의 연결만 읽는다. `--into-gui` 없이 `--target-port`와 주면 일반 SSH
    /// attach가 레코드를 읽지 않고 연결하므로 파싱 단계에서 거절한다. `--into-gui`를 더한 같은 호출이
    /// 파싱되는 것이 대조다.
    #[cfg(debug_assertions)]
    #[test]
    fn a_record_without_into_gui_is_refused() {
        let args = [
            "tasty",
            "remote",
            "attach",
            "--workspace",
            "2",
            "--target-port",
            "45123",
            "--record",
            "port.record-v2",
        ];
        let Err(error) = Cli::try_parse_from(args) else {
            panic!("--record without --into-gui parsed");
        };
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
        assert!(error.to_string().contains("--into-gui"), "{error}");
        let mut with_gui = args.to_vec();
        with_gui.insert(3, "--into-gui");
        assert!(Cli::try_parse_from(with_gui).is_ok());
    }

    #[test]
    fn a_missing_profile_and_port_are_rejected_before_rpc() {
        assert!(
            Cli::try_parse_from([
                "tasty",
                "remote",
                "attach",
                "--into-gui",
                "--workspace",
                "2"
            ])
            .is_err()
        );
    }

    /// 연결 끊기 대상은 mirror 의 로컬 workspace id 다. 원격 id 와 섞지 않도록 이름을 붙여 보낸다.
    #[test]
    fn disconnect_sends_the_local_mirror_workspace_id() {
        let (method, params) = sent(&["tasty", "remote", "disconnect", "--workspace", "7"]);
        assert_eq!(method, "remote.disconnect");
        assert_eq!(params, json!({ "workspace_id": 7 }));
    }

    /// Given 저장된 원격 행의 로컬 id, When `tasty remote connect --workspace` 로 부르면,
    /// Then `remote.connect` 에 그 id 를 `workspace_id` 로 보낸다.
    #[test]
    fn connect_sends_the_local_saved_row_id() {
        let (method, params) = sent(&["tasty", "remote", "connect", "--workspace", "7"]);
        assert_eq!(method, "remote.connect");
        assert_eq!(params, json!({ "workspace_id": 7 }));
    }
}
