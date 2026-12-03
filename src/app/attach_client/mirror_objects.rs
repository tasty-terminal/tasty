//! attach mirror 객체의 세 자리(준비 칸, 세션 미배치 보관, 트리 칸)를 한 장의 id 키 저장소처럼 다룬다.
//!
//! attach 한 호출(새 연결·재연결·구조 delta)은 시작에 세션의 미배치 보관을 꺼내 [`MirrorObjects`]를
//! 열고, 병합·fallback·Explorer 설치가 이 묶음으로 객체를 읽고 넣고 뺀다. 한 id의 객체는 세 자리 중 한
//! 곳에만 있다.
//! - 읽기는 준비 칸 → 미배치 보관 → 트리 칸 순으로 처음 찾은 객체다.
//! - 빼기는 세 자리 모두에서 뺀다.
//! - 바꿔 끼우기는 옛 객체를 세 자리에서 빼 해제하고, 새 객체를 [`MirrorObjects::put`] 규칙으로 둔다.
//! - 있으면 두기는 세 자리 어디든 객체가 있으면 새로 만들지 않는다.
//!
//! mirror workspace를 트리에 넣기 직전 [`MirrorObjects::place`]가 준비 칸과 미배치 보관의 객체를 그
//! workspace의 같은 id 빈 칸으로 옮긴다. 호출의 모든 반환 경로에서 [`MirrorObjects::finish`]가 남은
//! 객체를 그 시점 세션 매핑으로 나눠 매핑 id는 미배치 보관에 되돌리고 나머지는 해제한다. 해제할 객체
//! 중 live 문서 mirror(`RemoteSurface`)는 plugin 쪽 surface가 있으므로 engine 고아 객체 보관으로 넘겨
//! engine 철거가 철거 확인까지 맡게 한다.

use std::collections::{HashMap, HashSet};

use crate::plugin_bridge::remote_surface::RemoteSurface;
use crate::runtime::engine_access::EngineMut;
use tasty_model::{PaneNode, Surface, SurfaceLeaf, Workspace};

type Objects = Vec<Box<dyn Surface>>;

fn for_each_leaf_mut(node: &mut PaneNode, f: &mut dyn FnMut(&mut SurfaceLeaf)) {
    match node {
        PaneNode::Leaf(pane) => {
            for tab in &mut pane.tabs {
                tab.for_each_leaf_mut(f);
            }
        }
        PaneNode::Split { first, second, .. } => {
            for_each_leaf_mut(first, f);
            for_each_leaf_mut(second, f);
        }
    }
}

fn position(objects: &[Box<dyn Surface>], id: u32) -> Option<usize> {
    objects
        .iter()
        .position(|object| object.surface_id() == Some(id))
}

pub(super) struct MirrorObjects {
    prepared: Objects,
    unplaced: Objects,
}

impl MirrorObjects {
    /// 세션의 미배치 보관을 꺼내 연다. 호출 끝의 [`Self::finish`]가 남길 객체를 되돌린다.
    pub(super) fn open(unplaced: &mut Objects) -> Self {
        Self {
            prepared: Vec::new(),
            unplaced: std::mem::take(unplaced),
        }
    }

    pub(super) fn get<'a>(&'a self, engine: &'a EngineMut<'_>, id: u32) -> Option<&'a dyn Surface> {
        if let Some(index) = position(&self.prepared, id) {
            return Some(self.prepared[index].as_ref());
        }
        if let Some(index) = position(&self.unplaced, id) {
            return Some(self.unplaced[index].as_ref());
        }
        engine.surface_object(id)
    }

    pub(super) fn contains(&self, engine: &EngineMut<'_>, id: u32) -> bool {
        self.get(engine, id).is_some()
    }

    /// 세 자리 모두에서 그 id 객체를 뺀다.
    pub(super) fn remove(
        &mut self,
        engine: &mut EngineMut<'_>,
        id: u32,
    ) -> Option<Box<dyn Surface>> {
        let mut removed = None;
        while let Some(index) = position(&self.prepared, id) {
            removed = Some(self.prepared.remove(index));
        }
        while let Some(index) = position(&self.unplaced, id) {
            removed = Some(self.unplaced.remove(index));
        }
        engine.take_surface_object(id).or(removed)
    }

    /// 옛 객체를 세 자리에서 빼 해제하고 새 객체를 넣는다.
    pub(super) fn replace(
        &mut self,
        engine: &mut EngineMut<'_>,
        id: u32,
        object: Box<dyn Surface>,
    ) {
        drop(self.remove(engine, id));
        self.put(engine, id, object);
    }

    /// 세 자리 어디에도 그 id 객체가 없을 때만 `make`로 만들어 넣는다.
    pub(super) fn keep_or_insert(
        &mut self,
        engine: &mut EngineMut<'_>,
        id: u32,
        make: impl FnOnce() -> Box<dyn Surface>,
    ) {
        if !self.contains(engine, id) {
            self.put(engine, id, make());
        }
    }

    /// 세 자리에 그 id 객체가 없다는 전제로 새 객체를 둔다. 트리에 그 id 잎이 있으면 트리 칸, 없으면
    /// 준비 칸이다.
    fn put(&mut self, engine: &mut EngineMut<'_>, id: u32, object: Box<dyn Surface>) {
        match engine.put_surface_object(id, object) {
            Ok(displaced) => drop(displaced),
            Err(object) => self.prepared.push(object),
        }
    }

    /// `replace_mirror_workspace`가 돌려준, 새 트리에 잎이 없는 객체를 받는다. 마무리가 나눈다.
    pub(super) fn absorb(&mut self, returned: Objects) {
        self.prepared.extend(returned);
    }

    /// 트리에 넣지 못하고 돌아온 workspace 값의 객체를 준비 칸으로 거둔다. 마무리가 나눈다.
    pub(super) fn reclaim(&mut self, mut workspace: Workspace) {
        let prepared = &mut self.prepared;
        for_each_leaf_mut(workspace.pane_layout_mut(), &mut |leaf| {
            prepared.extend(leaf.take_object())
        });
    }

    /// 트리에 넣기 직전의 workspace 값에 준비 칸과 미배치 보관의 객체를 같은 id 빈 칸 잎으로 옮긴다.
    pub(super) fn place(&mut self, workspace: &mut Workspace) {
        if self.prepared.is_empty() && self.unplaced.is_empty() {
            return;
        }
        let (prepared, unplaced) = (&mut self.prepared, &mut self.unplaced);
        for_each_leaf_mut(workspace.pane_layout_mut(), &mut |leaf| {
            if leaf.has_object() {
                return;
            }
            let id = leaf.id;
            let object = match position(prepared, id) {
                Some(index) => prepared.remove(index),
                None => match position(unplaced, id) {
                    Some(index) => unplaced.remove(index),
                    None => return,
                },
            };
            drop(leaf.replace_object(object));
        });
    }

    /// 남은 객체를 나눈다. `remote_to_local` 값에 든 id는 `unplaced`(세션 미배치 보관)에 되돌리고, 나머지는
    /// 해제한다. 해제할 객체 중 `RemoteSurface`는 engine 고아 객체 보관으로 넘긴다.
    pub(super) fn finish(
        self,
        engine: &mut EngineMut<'_>,
        remote_to_local: &HashMap<u32, u32>,
        unplaced: &mut Objects,
    ) {
        let mapped: HashSet<u32> = remote_to_local.values().copied().collect();
        for object in self.prepared.into_iter().chain(self.unplaced) {
            if object.surface_id().is_some_and(|id| mapped.contains(&id)) {
                unplaced.push(object);
            } else if object.as_any().is::<RemoteSurface>() {
                engine.runtime.orphan_objects.push(object);
            }
        }
    }
}

/// 세션 매핑 id의 객체. 트리 칸 → 세션 미배치 보관 순으로 찾는다.
pub(super) fn session_object<'a>(
    unplaced: &'a [Box<dyn Surface>],
    engine: &'a EngineMut<'_>,
    id: u32,
) -> Option<&'a dyn Surface> {
    engine
        .surface_object(id)
        .or_else(|| position(unplaced, id).map(|index| unplaced[index].as_ref()))
}

/// 세션 매핑 id의 객체를 가변으로 빌린다. 트리 칸 → 세션 미배치 보관 순으로 찾는다.
pub(super) fn session_object_mut<'a>(
    unplaced: &'a mut [Box<dyn Surface>],
    engine: &'a mut EngineMut<'_>,
    id: u32,
) -> Option<&'a mut (dyn Surface + 'static)> {
    if engine.surface_object(id).is_some() {
        return engine.surface_object_mut(id);
    }
    let index = position(unplaced, id)?;
    Some(unplaced[index].as_mut())
}

/// 세션 매핑 id의 객체를 `f`에 빌려준다. 트리 칸 → 세션 미배치 보관 순으로 찾는다. 미배치 객체는 `f`가
/// 세션을 함께 읽을 수 있게 그동안 보관에서 꺼냈다가 같은 자리에 되돌린다.
pub(super) fn with_session_object_mut<R>(
    sess: &mut tasty_remote::client_session::AttachClientSession,
    engine: &mut EngineMut<'_>,
    id: u32,
    f: impl FnOnce(
        &mut (dyn Surface + 'static),
        &tasty_remote::client_session::AttachClientSession,
    ) -> R,
) -> Option<R> {
    if let Some(surface) = engine.surface_object_mut(id) {
        return Some(f(surface, sess));
    }
    let index = position(&sess.state.unplaced_mirror_objects, id)?;
    let mut object = sess.state.unplaced_mirror_objects.remove(index);
    let result = f(object.as_mut(), sess);
    sess.state.unplaced_mirror_objects.insert(index, object);
    Some(result)
}
