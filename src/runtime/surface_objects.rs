//! engine의 surface 실행 객체 입구.
//!
//! 객체는 그 id의 surface 잎 칸에 든다(`tasty_core::CoreState`의 잎 칸 접근자). 조회·넣기·꺼내기는 이
//! 입구를 거친다. 넣기는 그 id의 잎이 트리에 있을 때만 받고, 없으면 객체를 돌려준다. 칸 연산은 트리 색인을
//! 비우지 않는다.
//!
//! 조회·꺼내기는 잎 칸 다음에 engine의 미배치 mirror 보관(`EngineRuntime::unplaced_mirror_objects`)을
//! 본다. 잎이 빠졌지만 attach 세션 매핑에 남은 mirror 객체가 그곳에 있고, 이전 객체 맵처럼 같은 id로
//! 찾혀야 하기 때문이다. 한 id의 객체는 잎 칸과 그 보관 중 한 곳에만 있다.
use super::engine_access::{EngineMut, EngineRef};
use super::engine_session::EngineSession;
use crate::model::Surface;

/// 미배치 mirror 보관에서 그 id 객체의 자리.
pub(crate) fn unplaced_position(unplaced: &[Box<dyn Surface>], id: u32) -> Option<usize> {
    unplaced
        .iter()
        .position(|object| object.surface_id() == Some(id))
}

/// 미배치 mirror 보관에서 그 id 객체.
pub(crate) fn unplaced_object(unplaced: &[Box<dyn Surface>], id: u32) -> Option<&dyn Surface> {
    unplaced_position(unplaced, id).map(|index| unplaced[index].as_ref())
}

impl<'a> EngineRef<'a> {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&'a dyn Surface> {
        let unplaced: &'a [Box<dyn Surface>] = &self.runtime.unplaced_mirror_objects;
        self.core
            .leaf_object(id)
            .or_else(|| unplaced_object(unplaced, id))
    }
}

impl EngineMut<'_> {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&dyn Surface> {
        self.core
            .leaf_object(id)
            .or_else(|| unplaced_object(&self.runtime.unplaced_mirror_objects, id))
    }

    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub(crate) fn surface_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        if self.core.has_leaf_object(id) {
            return self.core.leaf_object_mut(id);
        }
        let unplaced = &mut self.runtime.unplaced_mirror_objects;
        let index = unplaced_position(unplaced, id)?;
        Some(unplaced[index].as_mut())
    }

    /// [`EngineSession::put_surface_object`]와 같다.
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn put_surface_object(
        &mut self,
        id: u32,
        object: Box<dyn Surface>,
    ) -> Result<Option<Box<dyn Surface>>, Box<dyn Surface>> {
        self.core.put_leaf_object(id, object)
    }

    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub(crate) fn take_surface_object(&mut self, id: u32) -> Option<Box<dyn Surface>> {
        self.core.take_leaf_object(id).or_else(|| {
            let unplaced = &mut self.runtime.unplaced_mirror_objects;
            unplaced_position(unplaced, id).map(|index| unplaced.remove(index))
        })
    }
}

impl EngineSession {
    pub(crate) fn surface_object(&self, id: u32) -> Option<&dyn Surface> {
        self.core_state
            .leaf_object(id)
            .or_else(|| unplaced_object(&self.runtime.unplaced_mirror_objects, id))
    }

    pub(crate) fn surface_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        if self.core_state.has_leaf_object(id) {
            return self.core_state.leaf_object_mut(id);
        }
        let unplaced = &mut self.runtime.unplaced_mirror_objects;
        let index = unplaced_position(unplaced, id)?;
        Some(unplaced[index].as_mut())
    }

    pub(crate) fn has_surface_object(&self, id: u32) -> bool {
        self.surface_object(id).is_some()
    }

    /// 객체를 그 id의 잎 칸에 넣고 바꿔 끼운 옛 객체를 돌려준다. 그 id의 잎이 트리에 없으면 넣지 않고
    /// `Err`로 돌려준다.
    pub(crate) fn put_surface_object(
        &mut self,
        id: u32,
        object: Box<dyn Surface>,
    ) -> Result<Option<Box<dyn Surface>>, Box<dyn Surface>> {
        self.core_state.put_leaf_object(id, object)
    }

    pub(crate) fn take_surface_object(&mut self, id: u32) -> Option<Box<dyn Surface>> {
        self.core_state.take_leaf_object(id).or_else(|| {
            let unplaced = &mut self.runtime.unplaced_mirror_objects;
            unplaced_position(unplaced, id).map(|index| unplaced.remove(index))
        })
    }

    /// 잎 칸의 모든 객체와 그 잎 id(트리 순서), 이어 미배치 mirror 보관의 객체. 객체마다 한 번이다.
    #[cfg(any(feature = "gui", test))]
    // 이유: headless 시험 빌드에는 이 입구를 부르는 gui 코드가 없다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub(crate) fn surface_objects(&self) -> Vec<(u32, &dyn Surface)> {
        let mut objects = self.core_state.leaf_objects_by_id();
        objects.extend(
            self.runtime
                .unplaced_mirror_objects
                .iter()
                .filter_map(|object| Some((object.surface_id()?, object.as_ref()))),
        );
        objects
    }

    /// 잎 칸의 모든 객체를 트리 순서로 꺼내고, 이어 미배치 mirror 보관을 비운다.
    pub(crate) fn take_all_surface_objects(&mut self) -> Vec<Box<dyn Surface>> {
        let mut objects = self.core_state.take_leaf_objects();
        objects.append(&mut self.runtime.unplaced_mirror_objects);
        objects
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

    /// 잎 칸에 객체가 든 surface id. 미배치 보관은 넣지 않는다([`Self::has_surface_object`]는 넣는다).
    // 이유: 이 시험 도우미는 linux gui 시험(`force_detach_event_tests`)만 부른다.
    #[cfg_attr(not(all(feature = "gui", target_os = "linux")), allow(dead_code))]
    pub(crate) fn surface_object_ids(&self) -> Vec<u32> {
        self.core
            .leaf_objects_by_id()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }
}
