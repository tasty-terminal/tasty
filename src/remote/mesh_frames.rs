//! 클라이언트가 조립한 mesh frame을 로컬 surface ID별로 보관한다.
//! SharedBuffer footer는 포함하지 않는다. update는 generation·frame_seq를 비교하지 않고 받은 값으로 덮어쓴다.

#[cfg(feature = "gui")]
pub(crate) mod edits;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug)]
pub(crate) struct AttachMeshFrame {
    /// mesh_wire::decode_paint에 전달할 footer 없는 payload.
    pub(crate) bytes: Vec<u8>,
    pub(crate) generation: u64,
    pub(crate) frame_seq: u64,
    pub(crate) full_textures: bool,
    pub(crate) cursor: Option<[f32; 4]>,
}

/// One live mirror in a presentation batch, including mirrors awaiting their first frame.
#[cfg(feature = "gui")]
pub(crate) struct MeshSurfaceFrame {
    pub(crate) surface: u32,
    pub(crate) frame: Option<Arc<AttachMeshFrame>>,
}

#[derive(Debug, Default)]
pub(crate) struct AttachMeshFrameStore {
    frames: HashMap<u32, Arc<AttachMeshFrame>>,
    #[cfg(feature = "gui")]
    pub(crate) edits: HashMap<u32, Arc<edits::ClientEdits>>,
}

impl AttachMeshFrameStore {
    #[cfg(feature = "gui")]
    pub(crate) fn transfer_to(&mut self, dest: &mut Self, id: u32) {
        if let Some(frame) = self.frames.remove(&id) {
            dest.frames.insert(id, frame);
        }
        if let Some(edits) = self.edits.remove(&id) {
            dest.edits.insert(id, edits);
        }
    }
    pub(crate) fn update(
        &mut self,
        surface_id: u32,
        bytes: Vec<u8>,
        generation: u64,
        frame_seq: u64,
        full_textures: bool,
        cursor: Option<[f32; 4]>,
    ) {
        self.frames.insert(
            surface_id,
            Arc::new(AttachMeshFrame {
                bytes,
                generation,
                frame_seq,
                full_textures,
                cursor,
            }),
        );
    }

    pub(crate) fn get(&self, surface_id: u32) -> Option<&Arc<AttachMeshFrame>> {
        self.frames.get(&surface_id)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn capture(&self, surface: u32) -> MeshSurfaceFrame {
        MeshSurfaceFrame {
            surface,
            frame: self.get(surface).cloned(),
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn set_edit_support(&mut self, sid: u32, enabled: bool) {
        if enabled {
            self.edits.entry(sid).or_default();
        } else {
            self.edits.remove(&sid);
        }
    }
    pub(crate) fn remove(&mut self, surface_id: u32) {
        #[cfg(feature = "gui")]
        self.edits.remove(&surface_id);
        self.frames.remove(&surface_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_then_get_round_trips() {
        let mut store = AttachMeshFrameStore::default();
        store.update(1, vec![1, 2, 3], 5, 9, true, None);
        let f = store.get(1).unwrap();
        assert_eq!(f.bytes, vec![1, 2, 3]);
        assert_eq!(f.generation, 5);
        assert_eq!(f.frame_seq, 9);
        assert!(f.full_textures);
    }

    #[test]
    fn caret_does_not_survive_a_frame_without_a_cursor() {
        let mut store = AttachMeshFrameStore::default();
        let cursor = Some([1., 2., 1., 16.]);
        store.update(1, vec![], 1, 1, true, cursor);
        assert_eq!(store.get(1).unwrap().cursor, cursor);
        store.update(1, vec![], 2, 2, false, None);
        assert_eq!(store.get(1).unwrap().cursor, None);
    }

    #[test]
    fn get_missing_is_none() {
        let store = AttachMeshFrameStore::default();
        assert!(store.get(1).is_none());
    }

    #[test]
    fn update_overwrites_previous_frame() {
        let mut store = AttachMeshFrameStore::default();
        store.update(1, vec![1], 1, 1, true, None);
        store.update(1, vec![2, 2], 2, 2, false, None);
        let f = store.get(1).unwrap();
        assert_eq!(f.bytes, vec![2, 2]);
        assert_eq!(f.generation, 2);
    }

    #[test]
    fn a_displayed_frame_survives_replacement_and_removal_without_copying_its_payload() {
        let mut store = AttachMeshFrameStore::default();
        let payload = vec![1, 2, 3];
        let allocation = payload.as_ptr();
        store.update(4, payload, 5, 8, true, None);
        let displayed = Arc::clone(store.get(4).unwrap());
        store.update(4, vec![9], 6, 9, false, None);
        assert_eq!(store.get(4).unwrap().frame_seq, 9);
        store.remove(4);
        assert_eq!(displayed.bytes.as_ptr(), allocation);
        assert_eq!(displayed.bytes, [1, 2, 3]);
        assert_eq!((displayed.generation, displayed.frame_seq), (5, 8));
    }

    #[test]
    fn remove_clears_entry() {
        let mut store = AttachMeshFrameStore::default();
        store.update(1, vec![1], 1, 1, true, None);
        store.remove(1);
        assert!(store.get(1).is_none());
    }
}
