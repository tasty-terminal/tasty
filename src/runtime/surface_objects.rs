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

    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub(crate) fn surface_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        self.runtime
            .surfaces
            .get_mut(&id)
            .map(|surface| surface.as_mut())
    }

    /// [`EngineSession::put_surface_object`]와 같다.
    #[cfg(any(feature = "gui", test))]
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

    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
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
    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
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

/// 시험 준비용 mirror workspace 하나(그 surface 잎 하나). 트리에 그 id 잎이 없던 시험 객체에 잎을 준다.
/// workspace·pane·탭 id는 시험 id와 겹치지 않게 높은 범위에서 고른다.
#[cfg(test)]
fn test_leaf_workspace(id: u32, kind: &str) -> crate::model::Workspace {
    let base = 0x4000_0000 + id;
    let descriptor = crate::model::SurfaceDescriptor::new(id, kind);
    let pane = crate::model::Pane::new_with_surface(base, base, kind.to_owned(), descriptor);
    let mut workspace = crate::model::Workspace::new_with_pane(base, "test leaf".into(), pane);
    workspace.mirror = true;
    workspace
}

/// 시험 준비: 그 id의 잎 칸에 객체를 넣는다. 잎을 먼저 만들어야 하고, 잎이 없으면 시험 실패다. 바꿔 끼운
/// 옛 객체는 해제한다.
#[cfg(test)]
impl EngineSession {
    pub(crate) fn install_surface_object(&mut self, id: u32, object: Box<dyn Surface>) {
        if self.put_surface_object(id, object).is_err() {
            panic!("surface {id} has no leaf to hold its object");
        }
    }

    /// 시험 준비: 그 id의 잎을 시험용 mirror workspace에 새로 만들고 객체를 넣는다.
    pub(crate) fn install_surface_object_in_new_leaf(&mut self, id: u32, object: Box<dyn Surface>) {
        self.core_state
            .push_mirror_workspace(test_leaf_workspace(id, object.kind()));
        self.install_surface_object(id, object);
    }
}

#[cfg(test)]
impl EngineMut<'_> {
    pub(crate) fn install_surface_object(&mut self, id: u32, object: Box<dyn Surface>) {
        if self.put_surface_object(id, object).is_err() {
            panic!("surface {id} has no leaf to hold its object");
        }
    }

    /// 시험 준비: 그 id의 잎을 시험용 mirror workspace에 새로 만들고 객체를 넣는다.
    pub(crate) fn install_surface_object_in_new_leaf(&mut self, id: u32, object: Box<dyn Surface>) {
        self.core
            .push_mirror_workspace(test_leaf_workspace(id, object.kind()));
        self.install_surface_object(id, object);
    }

    // 이유: 이 시험 도우미는 linux gui 시험(`force_detach_event_tests`)만 부른다.
    #[cfg_attr(not(all(feature = "gui", target_os = "linux")), allow(dead_code))]
    pub(crate) fn has_surface_object(&self, id: u32) -> bool {
        self.surface_object(id).is_some()
    }

    /// 객체가 든 surface id 전부.
    // 이유: 이 시험 도우미는 linux gui 시험(`force_detach_event_tests`)만 부른다.
    #[cfg_attr(not(all(feature = "gui", target_os = "linux")), allow(dead_code))]
    pub(crate) fn surface_object_ids(&self) -> Vec<u32> {
        self.runtime.surfaces.keys().copied().collect()
    }
}
