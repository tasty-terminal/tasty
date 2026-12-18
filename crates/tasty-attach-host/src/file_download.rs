//! attach holder 가 원격 파일 하나를 client 로 가져오는 제어 메시지("다운로드 후 실행").
//!
//! client 가 경로를 지정해 먼저 크기와 식별 정보를 묻고(`stat`), 그 뒤 위치를 지정해 한 조각씩 읽는다
//! (`read`). 서버는 요청 사이에 상태를 두지 않는다. 조각마다 첫 응답의 식별 정보와 지금 파일을 대조해
//! 전송 중 교체·변경을 실패로 돌려준다. client 가 다음 조각을 요청하지 않으면 전송이 멈추므로 취소는
//! client 쪽에서 끝난다. 별도 포트·서비스 없이 기존 holder 연결의 Control 프레임으로 오간다.
//!
//! 구 서버는 이 event 를 모르고 버린다. client 는 attach descriptor 에 [`CAPABILITY`] 가 있는 연결에만 보낸다.

// 이름은 tasty-attach-protocol이 정의하고 이 경로로 다시 내보낸다.
pub use tasty_attach_protocol::FILE_DOWNLOAD_CAPABILITY as CAPABILITY;
/// [`CAPABILITY`] 의 버전.
pub const VERSION: u32 = 1;

pub use tasty_attach_protocol::file_download::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_result_round_trip_with_their_event_tags() {
        let identity = FileIdentity {
            size: 3,
            modified_ns: Some(7),
            created_ns: Some(5),
            file_id: Some((1, 2)),
        };
        let req = FileDownloadMsg::FileDownloadRequest {
            request_id: 4,
            path: "/srv/a.bin".into(),
            op: DownloadOp::Read {
                offset: 0,
                identity: identity.clone(),
            },
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["event"], "file_download_request");
        assert_eq!(json["op"]["op"], "read");
        assert_eq!(
            serde_json::from_value::<FileDownloadMsg>(json).unwrap(),
            req
        );
        let res = FileDownloadMsg::FileDownloadResult {
            request_id: 4,
            outcome: DownloadOutcome::Refused {
                reason: DownloadRefusal::Directory,
            },
        };
        let json = serde_json::to_value(&res).unwrap();
        assert_eq!(json["event"], "file_download_result");
        assert_eq!(json["outcome"]["status"], "refused");
        assert_eq!(json["outcome"]["reason"], "directory");
        assert_eq!(
            serde_json::from_value::<FileDownloadMsg>(json).unwrap(),
            res
        );
    }

    #[test]
    fn a_full_chunk_fits_half_a_frame_after_base64() {
        let encoded = CHUNK_BYTES.div_ceil(3) * 4;
        assert!(encoded + 1024 < u64::from(crate::stream::MAX_FRAME_LEN) / 2);
    }
}
