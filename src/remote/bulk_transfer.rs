//! 파일 전송 청크를 (client_id, transfer_id)별로 누적한다.
//! 프레임 해석은 stream_hub, 권한 확인·저장은 attach_runtime이 맡는다.
//! 연결 종료 시 호출자가 clear_client로 미완료 버퍼를 회수해야 한다.

use std::collections::HashMap;

use super::transfer_spool::{Spool, TransferOwner};
use std::sync::{Arc, OnceLock};

/// 저장 폴더의 용량 확인 결과. worker가 정하고, 정해지기 전에 온 청크는 spool에 받아 둔다.
#[derive(Clone, Default)]
pub(crate) struct CapacityCheck(Arc<OnceLock<bool>>);
impl CapacityCheck {
    pub(crate) fn settle(&self, admitted: bool) {
        let _first = self.0.set(admitted); // 이유: 확인은 전송마다 한 번이고 처음 결과만 쓴다.
    }
    pub(crate) fn refused(&self) -> bool {
        self.0.get() == Some(&false)
    }
}

/// commit이 저장할 다 받은 전송.
pub(crate) struct ReceivedTransfer {
    pub(crate) filename: String,
    pub(crate) owner: TransferOwner,
    pub(crate) spool: Spool,
    pub(crate) capacity: CapacityCheck,
}

struct BulkPartial {
    filename: String,
    total_size: u64,
    next_seq: u32,
    spool: Spool,
    owner: TransferOwner,
    capacity: CapacityCheck,
}
#[derive(Default)]
pub(crate) struct BulkTransferRegistry {
    transfers: HashMap<(u32, u64), BulkPartial>,
}
impl BulkTransferRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) fn begin(
        &mut self,
        client: u32,
        id: u64,
        filename: String,
        total_size: u64,
        owner: TransferOwner,
        capacity: CapacityCheck,
    ) -> Result<(), String> {
        self.transfers.remove(&(client, id));
        if self.transfers.len() >= 256 {
            return Err("pending transfer capacity exhausted".into());
        }
        let spool = Spool::new()?;
        self.transfers.insert(
            (client, id),
            BulkPartial {
                filename,
                total_size,
                next_seq: 0,
                spool,
                owner,
                capacity,
            },
        );
        Ok(())
    }
    pub(crate) fn append(
        &mut self,
        client: u32,
        id: u64,
        seq: u32,
        bytes: &[u8],
        owner: &TransferOwner,
    ) -> bool {
        let accepted = self.transfers.get_mut(&(client, id)).is_some_and(|entry| {
            if entry.capacity.refused()
                || !entry.owner.same(owner)
                || seq != entry.next_seq
                || entry.spool.len().saturating_add(bytes.len() as u64) > entry.total_size
            {
                return false;
            }
            let Some(next) = entry.next_seq.checked_add(1) else {
                return false;
            };
            if let Err(error) = entry.spool.append(bytes) {
                tracing::warn!(%error,"bulk spool write failed");
                return false;
            }
            entry.next_seq = next;
            true
        });
        if !accepted {
            self.transfers.remove(&(client, id));
        }
        accepted
    }
    pub(crate) fn take(&mut self, client: u32, id: u64) -> Option<ReceivedTransfer> {
        let entry = self.transfers.remove(&(client, id))?;
        (entry.spool.len() == entry.total_size).then_some(ReceivedTransfer {
            filename: entry.filename,
            owner: entry.owner,
            spool: entry.spool,
            capacity: entry.capacity,
        })
    }
    pub(crate) fn clear_client(&mut self, client: u32) {
        self.transfers.retain(|(id, _), _| *id != client);
    }
}
