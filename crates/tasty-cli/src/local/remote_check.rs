//! 인증된 요청 채널로 확인한 원격 버전과 워크스페이스 수.
use crate::out::outln;
use crate::ssh::SshTarget;
use anyhow::Result;
use tasty_i18n::t_args;
/// 성공하면 원격 포트와 가능한 버전 정보를 출력한다. 실패 단계는 오류로 반환하며 재연결하지 않는다.
pub fn run_remote_check(
    target: SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
) -> Result<()> {
    let dest = target.destination.clone();
    let (remote_port, info) =
        tasty_remote::browse::check(target, remote_tasty, port_mode, port_file)?;
    let version = info.version.as_deref();
    let ws_count = Some(info.workspaces.len() as u64);
    let port_str = remote_port.to_string();
    match (version, ws_count) {
        (Some(v), Some(n)) => outln!(
            "{}",
            tasty_i18n::t_count(
                "cli.remote_check.alive_full",
                n,
                &[dest.as_str(), &port_str, v, &n.to_string()],
            )
        )?,
        (Some(v), None) => outln!(
            "{}",
            t_args(
                "cli.remote_check.alive_version",
                &[dest.as_str(), &port_str, v],
            )
        )?,
        _ => outln!(
            "{}",
            t_args("cli.remote_check.alive_basic", &[dest.as_str(), &port_str])
        )?,
    }
    Ok(())
}
