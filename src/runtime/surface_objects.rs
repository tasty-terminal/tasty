//! engine의 surface 실행 객체 입구.
//!
//! 객체의 조회·넣기·꺼내기는 이 입구를 거친다. 넣기는 그 id의 잎이 트리에 있을 때만 받고, 없으면
//! 객체를 돌려준다. 입구 밖에서 객체 저장소를 직접 만지지 않는다.
use super::engine_access::{EngineMut, EngineRef};
use super::engine_session::EngineSession;
use crate::model::Surface;

impl<'a> EngineRef<'a> {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&'a dyn Surface> {
        self.runtime
            .surfaces
            .get(&id)
            .map(|surface| surface.as_ref())
    }
}

impl EngineMut<'_> {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&dyn Surface> {
        self.runtime
            .surfaces
            .get(&id)
            .map(|surface| surface.as_ref())
    }

    #[cfg(feature = "gui")]
    pub(crate) fn surface_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        self.runtime
            .surfaces
            .get_mut(&id)
            .map(|surface| surface.as_mut())
    }
}

impl EngineSession {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&dyn Surface> {
        self.runtime
            .surfaces
            .get(&id)
            .map(|surface| surface.as_ref())
    }
}
