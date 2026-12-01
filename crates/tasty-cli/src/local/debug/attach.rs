//! 로컬 loopback attach는 사용자 mirror 조작을 재현하므로 debug 빌드에서만 제공한다.
//! local::attach의 공용 세션 처리에 로컬 포트를 넘긴다. 원격은 tasty remote attach를 쓴다.

#![cfg(debug_assertions)]

use anyhow::Result;

use crate::local::attach::{
    AttachPoint, exit_if_incompatible, run_attach_on_port, run_attach_workspace_on_port,
};

/// 포트 파일 옆 연결 레코드의 포트와 토큰. 숫자 포트 파일과 레코드의 포트가 다르면 거절한다.
pub(crate) fn local_point(port_file: Option<&str>) -> Result<AttachPoint> {
    let record = crate::port_file::read_matching_record(port_file)?;
    Ok(AttachPoint::direct(record.port, record.token))
}

/// `tasty debug attach <surface>` (로컬 loopback) 진입점. force-detach 는 별도(JSON-RPC).
pub fn run_attach(
    surface: u32,
    dump_after: Option<u64>,
    send: Option<&str>,
    raw: bool,
    port_file: Option<&str>,
) -> Result<()> {
    run_attach_on_port(
        &local_point(port_file)?,
        surface,
        dump_after,
        &mut { send },
        raw,
    )
    .map_err(exit_if_incompatible)?;
    Ok(())
}

/// `tasty debug attach --workspace <id>` (로컬 loopback) 진입점.
pub fn run_attach_workspace(
    workspace: u32,
    dump_after: Option<u64>,
    send: Option<&str>,
    send_to: Option<u32>,
    port_file: Option<&str>,
) -> Result<()> {
    run_attach_workspace_on_port(
        &local_point(port_file)?,
        workspace,
        dump_after,
        &mut { send },
        send_to,
    )
    .map_err(exit_if_incompatible)?;
    Ok(())
}
