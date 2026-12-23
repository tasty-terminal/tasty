//! client가 bulk 연결로 올린 파일의 용량 확인과 저장. 권한과 대상 폴더는 메인 루프에서 정하고, 폴더를 세는
//! 일과 파일 복사는 [`HostJobs`]의 worker가 한다.

use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag};
use tasty_ipc::stream_hub::StreamHub;
use tasty_model::WorkspaceId;
use tasty_utils::local_path::LocalPathExt as _;

use super::save_bulk_file;
use crate::remote::bulk_transfer::CapacityCheck;
use crate::remote::host_jobs::HostJobs;
use crate::remote::transfer_spool::TransferOwner;
use crate::runtime::engine::engine_access::EngineMut;

fn default_bulk_transfer_dir() -> Option<std::path::PathBuf> {
    crate::paths::tasty_home().map(|h| h.join_local("transfers"))
}

/// 설정 경로가 비어 있으면 기본 transfers 폴더를 쓴다. begin의 사용량 계산과 commit 저장이 공유한다.
pub(crate) fn resolve_bulk_transfer_dir(
    settings: &tasty_settings::Settings,
) -> Option<std::path::PathBuf> {
    let configured = settings.remote_transfer.dir.trim();
    if configured.is_empty() {
        default_bulk_transfer_dir()
    } else {
        tasty_utils::path_resolve::resolve_path(configured).ok()
    }
}

/// 바로 아래 일반 파일의 크기만 더한다. 디렉터리 읽기 실패는 0, 개별 항목·metadata 오류는 건너뛴다.
/// 항목 수에 상한이 없어 메인 루프에서 부르지 않는다.
fn dir_used_bytes(dir: &std::path::Path) -> u64 {
    tasty_utils::loop_thread::assert_may_wait("transfer folder measurement");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// 포화 덧셈 결과가 상한보다 큰지 확인한다. 같으면 허용하므로 상한이 u64::MAX면 포화값도 허용된다.
fn exceeds_capacity(used: u64, incoming: u64, max_bytes: u64) -> bool {
    used.saturating_add(incoming) > max_bytes
}

/// 저장 폴더의 사용량과 total_size로 begin을 허용할지 결정한다. 초과하면 거절한다.
/// 사용량은 worker가 세므로 전송을 먼저 등록하고, 결과가 나오기 전에 온 청크는 spool에 받는다. 상한보다 큰
/// 전송은 세지 않고 바로 거절하므로 미리 받는 양은 상한을 넘지 않는다. 거절한 전송의 뒤 청크와 commit은
/// 등록되지 않은 전송처럼 다룬다.
/// 동시 전송의 미저장 바이트를 예약하거나 commit 때 다시 용량을 검사하지 않는다.
pub(crate) fn begin_bulk_transfer(
    engine: &mut EngineMut<'_>,
    jobs: &HostJobs,
    hub: &StreamHub,
    client_id: u32,
    transfer_id: u64,
    filename: String,
    total_size: u64,
) {
    let Some(dir) = resolve_bulk_transfer_dir(&engine.runtime.settings) else {
        reject_bulk_transfer(
            hub,
            client_id,
            transfer_id,
            "transfer directory unavailable",
        );
        return;
    };
    let max_bytes = engine
        .runtime
        .settings
        .remote_transfer
        .max_mb
        .saturating_mul(1024 * 1024);
    if exceeds_capacity(0, total_size, max_bytes) {
        tracing::warn!(
            "bulk transfer: larger than the capacity (incoming={total_size}, max={max_bytes}) — rejecting begin"
        );
        reject_bulk_transfer(hub, client_id, transfer_id, "capacity exceeded");
        return;
    }
    let Some(owner) = TransferOwner::capture(&engine.as_ref(), hub, client_id, true) else {
        reject_bulk_transfer(
            hub,
            client_id,
            transfer_id,
            "bulk origin is no longer attached",
        );
        return;
    };
    let capacity = CapacityCheck::default();
    let transfers = &mut engine.remote.host.bulk_transfers;
    if let Err(error) = transfers.begin(
        client_id,
        transfer_id,
        filename,
        total_size,
        owner,
        capacity.clone(),
    ) {
        reject_bulk_transfer(hub, client_id, transfer_id, &error);
        return;
    }
    let worker_hub = hub.clone();
    let checked = jobs.transfer(move || {
        let used = dir_used_bytes(&dir);
        let admitted = !exceeds_capacity(used, total_size, max_bytes);
        if !admitted {
            tracing::warn!(
                "bulk transfer: capacity exceeded (used={used}, incoming={total_size}, max={max_bytes}) — rejecting begin"
            );
            reject_bulk_transfer(&worker_hub, client_id, transfer_id, "capacity exceeded");
        }
        capacity.settle(admitted);
    });
    if let Err(rejected) = checked {
        drop(transfers.take(client_id, transfer_id));
        reject_bulk_transfer(hub, client_id, transfer_id, &rejected.to_string());
    }
}

/// 연결에 지정된 bulk_workspace를 누군가 점유하고 있는지 확인한 뒤 저장하고 경로를 회신한다.
/// bulk client 자체의 점유나 SSH 연결의 동일성을 여기서 확인하지는 않는다.
/// dir가 없으면 저장할 수 없으며 클립보드는 변경하지 않는다.
/// 권한은 부를 때 확인하고, 저장과 회신은 worker가 앞서 접수한 전송 작업 뒤에 한다. 저장을 시작한 뒤 연결이
/// 끊겨도 파일은 남는다.
pub(crate) fn finalize_bulk_transfer(
    engine: &mut EngineMut<'_>,
    jobs: &HostJobs,
    hub: &StreamHub,
    client_id: u32,
    transfer_id: u64,
    bulk_workspace: WorkspaceId,
    dir: Option<std::path::PathBuf>,
) {
    let authorized = engine
        .live
        .occupancy
        .workspace_holder(bulk_workspace)
        .is_some();
    // 권한 확인에 실패해도 버퍼를 회수해 큰 업로드가 메모리에 남지 않게 한다.
    let taken = engine
        .remote
        .host
        .bulk_transfers
        .take(client_id, transfer_id);
    let admitted = if !authorized {
        Err("bound workspace has no active holder".to_string())
    } else {
        match (taken, dir) {
            (None, _) => Err(NO_UPLOADED_BYTES.to_string()),
            (Some(_), None) => Err("transfer directory unavailable".to_string()),
            (Some(received), Some(dir))
                if received.owner.current(&engine.as_ref(), hub, client_id) =>
            {
                Ok((received, dir))
            }
            (Some(_), Some(_)) => Err("bulk origin grant or registration retired".into()),
        }
    };
    let worker_hub = hub.clone();
    // 거절도 줄을 거쳐야 앞서 접수한 begin의 거절보다 먼저 도착하지 않는다.
    let submitted = jobs.transfer(move || {
        let result = admitted.and_then(|(received, dir)| {
            if received.capacity.refused() {
                return Err(NO_UPLOADED_BYTES.to_string());
            }
            tasty_utils::loop_thread::assert_may_wait("transferred file copy");
            save_bulk_file(&dir, &received.filename, "bulk-file", received.spool)
        });
        push_bulk_result(&worker_hub, client_id, transfer_id, result);
    });
    if let Err(rejected) = submitted {
        push_bulk_result(hub, client_id, transfer_id, Err(rejected.to_string()));
    }
}

pub(super) const NO_UPLOADED_BYTES: &str = "no uploaded bytes for this transfer_id";

fn push_bulk_result(
    hub: &StreamHub,
    client_id: u32,
    transfer_id: u64,
    result: Result<String, String>,
) {
    let (path, reason) = match result {
        Ok(path) => (Some(path), None),
        Err(reason) => (None, Some(reason)),
    };
    let reply = StreamControl::BulkResult {
        transfer_id,
        ok: reason.is_none(),
        path,
        reason,
    };
    let frame = StreamFrame::new(
        StreamTag::Control,
        serde_json::to_vec(&reply).unwrap_or_default(),
    );
    let _ = hub.push(client_id, frame); // 손실·끊김 처리는 허브에 맡기고 여기서는 재전송하지 않는다.
}

pub(crate) fn reject_bulk_transfer(hub: &StreamHub, client: u32, transfer: u64, reason: &str) {
    let Some(binding) = hub.client_binding(client) else {
        return;
    };
    let reply = StreamControl::BulkResult {
        transfer_id: transfer,
        ok: false,
        path: None,
        reason: Some(reason.into()),
    };
    hub.push_bound(
        client,
        &binding,
        StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&reply).unwrap_or_default(),
        ),
    );
}
pub(crate) fn append_bulk_transfer(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client: u32,
    transfer: u64,
    seq: u32,
    bytes: &[u8],
) -> bool {
    let accepted =
        TransferOwner::capture(&engine.as_ref(), hub, client, true).is_some_and(|owner| {
            engine
                .remote
                .host
                .bulk_transfers
                .append(client, transfer, seq, bytes, &owner)
        });
    if !accepted {
        reject_bulk_transfer(
            hub,
            client,
            transfer,
            "bulk transfer rejected: stale origin, invalid sequence/length, or spool failure",
        );
        if let Some(binding) = hub.client_binding(client) {
            hub.unregister_bound(client, &binding);
        }
        engine.remote.host.bulk_transfers.clear_client(client);
    }
    accepted
}

#[cfg(test)]
mod capacity_tests {
    use super::{dir_used_bytes, exceeds_capacity};
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn relative_transfer_folder_uses_the_launch_directory() {
        let mut settings = tasty_settings::Settings::default();
        settings.remote_transfer.dir = " incoming ".into();
        let folder = super::resolve_bulk_transfer_dir(&settings).unwrap();
        assert!(folder.is_absolute() && folder.ends_with("incoming"));
        settings.remote_transfer.dir = "https://example.org".into();
        assert!(super::resolve_bulk_transfer_dir(&settings).is_none());
    }

    #[test]
    fn dir_used_bytes_sums_top_level_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join_local("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.path().join_local("b.bin"), vec![0u8; 250]).unwrap();
        let sub = dir.path().join_local("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join_local("c.bin"), vec![0u8; 999]).unwrap();
        assert_eq!(dir_used_bytes(dir.path()), 350);
    }

    #[test]
    fn dir_used_bytes_missing_dir_is_zero() {
        let missing = std::path::Path::new("/nonexistent/tasty/transfers/xyz");
        assert_eq!(dir_used_bytes(missing), 0);
    }

    #[test]
    fn capacity_boundary_equal_is_allowed() {
        assert!(!exceeds_capacity(400, 100, 500));
        assert!(!exceeds_capacity(0, 500, 500));
        assert!(!exceeds_capacity(500, 0, 500));
    }

    #[test]
    fn capacity_boundary_over_is_rejected() {
        assert!(exceeds_capacity(400, 101, 500));
        assert!(exceeds_capacity(0, 501, 500));
    }

    #[test]
    fn capacity_saturates_on_overflow() {
        assert!(exceeds_capacity(u64::MAX, 1, 500));
        assert!(exceeds_capacity(u64::MAX - 1, 100, 1_000_000));
    }
}
