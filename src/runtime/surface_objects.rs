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

    /// [`EngineSession::put_surface_object`]와 같다.
    #[cfg(feature = "gui")]
    pub(crate) fn put_surface_object(
        &mut self,
        id: u32,
        object: Box<dyn Surface>,
    ) -> Result<Option<Box<dyn Surface>>, Box<dyn Surface>> {
        if !self.core.has_surface_leaf(id) {
            return Err(object);
        }
        Ok(self.runtime.surfaces.insert(id, object))
    }

    #[cfg(feature = "gui")]
    pub(crate) fn take_surface_object(&mut self, id: u32) -> Option<Box<dyn Surface>> {
        self.runtime.surfaces.remove(&id)
    }
}

impl EngineSession {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&dyn Surface> {
        self.runtime
            .surfaces
            .get(&id)
            .map(|surface| surface.as_ref())
    }

    pub(crate) fn surface_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        self.runtime
            .surfaces
            .get_mut(&id)
            .map(|surface| surface.as_mut())
    }

    pub(crate) fn has_surface_object(&self, id: u32) -> bool {
        self.runtime.surfaces.contains_key(&id)
    }

    /// 객체를 그 id의 잎 자리에 넣고 바꿔 끼운 옛 객체를 돌려준다. 그 id의 잎이 트리에 없으면 넣지 않고
    /// `Err`로 돌려준다.
    pub(crate) fn put_surface_object(
        &mut self,
        id: u32,
        object: Box<dyn Surface>,
    ) -> Result<Option<Box<dyn Surface>>, Box<dyn Surface>> {
        if !self.core_state.has_surface_leaf(id) {
            return Err(object);
        }
        Ok(self.runtime.surfaces.insert(id, object))
    }

    pub(crate) fn take_surface_object(&mut self, id: u32) -> Option<Box<dyn Surface>> {
        self.runtime.surfaces.remove(&id)
    }

    /// 모든 객체와 그 잎 id. 객체마다 한 번이다.
    #[cfg(feature = "gui")]
    pub(crate) fn surface_objects(&self) -> Vec<(u32, &dyn Surface)> {
        self.runtime
            .surfaces
            .iter()
            .map(|(id, surface)| (*id, surface.as_ref()))
            .collect()
    }

    /// 모든 객체를 꺼낸다.
    pub(crate) fn take_all_surface_objects(&mut self) -> Vec<Box<dyn Surface>> {
        self.runtime
            .surfaces
            .drain()
            .map(|(_, surface)| surface)
            .collect()
    }
}
