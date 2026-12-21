//! 끊긴 attach client가 쥐고 있던 점유와 버퍼의 해제.
use crate::core::attach::AttachClientId;
use crate::runtime::engine::engine_access::EngineMut;

impl EngineMut<'_> {
    /// 끊긴 client의 점유와 연결별 버퍼를 놓는다. 메모리와 임시 파일만 해제하므로 구조 저널이 중단된 동안에도 부른다.
    /// 점유가 풀린 surface가 있었으면 true다.
    pub(crate) fn release_stream_client(&mut self, client: AttachClientId) -> bool {
        let released = self.live.occupancy.release_all_for_client(client);
        self.remote.forget_client_structures(client);
        self.remote.host.bulk_transfers.clear_client(client);
        self.remote.host.capture_uploads.clear_client(client);
        self.remote.host.mesh_mirror.remove_for_client(client);
        !released.is_empty()
    }
}
