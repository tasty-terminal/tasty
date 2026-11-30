//! mesh 바이트를 MeshData 청크로 나누고 재조립하는 코덱은 tasty-net-frame이 정의하고 이 경로로 다시 내보낸다.
//! 조립기는 한 frame의 청크마다 chunk_index를 뺀 헤더 전체(generation·frame_seq·full_textures 포함)를 대조하고,
//! 받은 데이터 합이 total_len을 넘는 순간 진행 중인 frame을 버린다.

pub use tasty_net_frame::{
    MESH_CHUNK_HEADER_LEN, MESH_CHUNK_MAX_PAYLOAD, MeshAssembleError, MeshChunkMeta,
    MeshFrameAssembler, decode_mesh_chunk, encode_mesh_chunk, split_mesh_frame,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{StreamTag, read_frame, write_frame};

    fn meta(chunk_index: u32, chunk_count: u32, total_len: u32, generation: u64) -> MeshChunkMeta {
        MeshChunkMeta {
            surface_id: 1,
            frame_id: 1,
            chunk_index,
            chunk_count,
            total_len,
            generation,
            frame_seq: 0,
            full_textures: false,
        }
    }

    #[test]
    fn a_large_frame_survives_the_frame_codec_and_reassembles() {
        let bytes: Vec<u8> = (0..(MESH_CHUNK_MAX_PAYLOAD * 2 + 777))
            .map(|i| (i % 256) as u8)
            .collect();
        let chunks = split_mesh_frame(3, 1, 10, 20, true, &bytes);
        assert_eq!(chunks.len(), 3);
        let mut assembler = MeshFrameAssembler::new();
        let mut result = None;
        for chunk in &chunks {
            let mut buf = Vec::new();
            write_frame(&mut buf, StreamTag::MeshData, chunk).unwrap();
            let frame = read_frame(&mut buf.as_slice()).unwrap();
            if let Some(done) = assembler.push_chunk(&frame.payload).unwrap() {
                result = Some(done);
            }
        }
        let (meta, assembled) = result.expect("every chunk arrived");
        assert_eq!(assembled, bytes);
        assert_eq!(
            (
                meta.surface_id,
                meta.generation,
                meta.frame_seq,
                meta.full_textures
            ),
            (3, 10, 20, true)
        );
    }

    /// 앞 청크와 generation이 다른 청크는 손상으로 보고 진행 중인 frame을 버린다.
    /// 버린 뒤 같은 frame의 남은 청크는 새 frame의 시작으로만 받는다.
    #[test]
    fn a_chunk_whose_generation_disagrees_drops_the_frame() {
        let mut assembler = MeshFrameAssembler::new();
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(0, 2, 4, 1), b"ab"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            assembler.push_chunk(&encode_mesh_chunk(&meta(1, 2, 4, 2), b"cd")),
            Err(MeshAssembleError::Malformed)
        );
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(1, 2, 4, 1), b"cd"))
                .unwrap()
                .is_none(),
            "the first chunk was dropped with the frame"
        );
    }

    #[test]
    fn an_out_of_range_index_drops_the_frame_in_progress() {
        let mut assembler = MeshFrameAssembler::new();
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(0, 2, 4, 1), b"ab"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            assembler.push_chunk(&encode_mesh_chunk(&meta(2, 2, 4, 1), b"cd")),
            Err(MeshAssembleError::Malformed)
        );
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(1, 2, 4, 1), b"cd"))
                .unwrap()
                .is_none()
        );
    }

    /// 같은 인덱스를 다시 보내 합이 total_len을 넘으면 frame이 끝나기 전에 버린다.
    #[test]
    fn data_over_total_len_drops_the_frame_before_it_completes() {
        let mut assembler = MeshFrameAssembler::new();
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(0, 3, 4, 1), b"ab"))
                .unwrap()
                .is_none()
        );
        assert!(
            assembler
                .push_chunk(&encode_mesh_chunk(&meta(1, 3, 4, 1), b"c"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            assembler.push_chunk(&encode_mesh_chunk(&meta(1, 3, 4, 1), b"cde")),
            Err(MeshAssembleError::LengthMismatch)
        );
    }

    /// 손상된 frame을 버린 뒤에도 다음 frame은 그대로 조립된다. GUI reader는 손상 청크를 버리고
    /// 뒤이은 완전한 frame으로 화면을 회복한다.
    #[test]
    fn the_next_frame_assembles_after_a_dropped_one() {
        let mut assembler = MeshFrameAssembler::new();
        assembler
            .push_chunk(&encode_mesh_chunk(&meta(0, 2, 4, 1), b"ab"))
            .unwrap();
        assembler
            .push_chunk(&encode_mesh_chunk(&meta(1, 2, 4, 9), b"cd"))
            .unwrap_err();
        let next = split_mesh_frame(1, 2, 1, 1, true, b"full");
        let mut done = None;
        for chunk in &next {
            done = assembler.push_chunk(chunk).unwrap();
        }
        let (meta, bytes) = done.expect("the next frame completes");
        assert_eq!(meta.frame_id, 2);
        assert_eq!(bytes, b"full");
    }
}
