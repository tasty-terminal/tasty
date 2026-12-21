//! attach mirror 객체의 세 자리(준비 칸, engine 미배치 보관, 트리 칸)를 한 장의 id 키 저장소처럼 다룬다.
//!
//! attach 한 호출(새 연결·재연결·구조 delta)은 시작에 [`MirrorObjects`]를 열고, 병합·fallback·Explorer
//! 설치가 이 묶음으로 객체를 읽고 넣고 뺀다. 한 id의 객체는 세 자리 중 한 곳에만 있다.
//! - 읽기는 준비 칸 → engine 조회(트리 칸 → 미배치 보관) 순으로 처음 찾은 객체다.
//! - 빼기는 세 자리 모두에서 뺀다.
//! - 바꿔 끼우기는 옛 객체를 세 자리에서 빼 해제하고, 새 객체를 [`MirrorObjects::put`] 규칙으로 둔다.
//! - 있으면 두기는 세 자리 어디든 객체가 있으면 새로 만들지 않는다.
//!
//! 미배치 보관은 engine의 `EngineRuntime::unplaced_mirror_objects`다. 그 engine의 attach 세션 모두의 매핑
//! id 객체가 함께 들고, engine 조회·종료 순회·engine 철거가 이전 객체 맵처럼 읽는다.
//!
//! mirror workspace를 트리에 넣기 직전 [`MirrorObjects::place`]가 준비 칸과 미배치 보관의 객체를 그
//! workspace의 같은 id 빈 칸으로 옮긴다. 호출의 모든 반환 경로에서 [`MirrorObjects::finish`]가 준비 칸의
//! 객체와, 열 때 이 세션 몫이던 미배치 객체를 그 시점 세션 매핑으로 나눠 매핑 id는 미배치 보관에 두고
//! 나머지는 해제한다. 해제할 객체 중 live 문서 mirror(`RemoteSurface`)는 plugin 쪽 surface가 있으므로
//! engine 고아 객체 보관으로 넘겨 engine 철거가 철거 확인까지 맡게 한다.

use std::collections::{HashMap, HashSet};

use crate::plugin_bridge::remote_surface::RemoteSurface;
use crate::runtime::engine::engine_access::EngineMut;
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
    /// 열 때 미배치 보관에 있던 이 세션 몫의 id(열 때 세션 매핑에 든 id). 마무리가 매핑에서 빠진 것을 나눈다.
    opened: HashSet<u32>,
}

impl MirrorObjects {
    /// 호출 시작의 세션 매핑(`remote_to_local`)으로 연다. 새 연결은 빈 매핑이다.
    pub(super) fn open(engine: &EngineMut<'_>, remote_to_local: &HashMap<u32, u32>) -> Self {
        let mapped: HashSet<u32> = remote_to_local.values().copied().collect();
        let opened = engine
            .runtime
            .unplaced_mirror_objects
            .iter()
            .filter_map(|object| object.surface_id())
            .filter(|id| mapped.contains(id))
            .collect();
        Self {
            prepared: Vec::new(),
            opened,
        }
    }

    pub(super) fn get<'a>(&'a self, engine: &'a EngineMut<'_>, id: u32) -> Option<&'a dyn Surface> {
        if let Some(index) = position(&self.prepared, id) {
            return Some(self.prepared[index].as_ref());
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
    pub(super) fn place(&mut self, engine: &mut EngineMut<'_>, workspace: &mut Workspace) {
        let (prepared, unplaced) = (
            &mut self.prepared,
            &mut engine.runtime.unplaced_mirror_objects,
        );
        if prepared.is_empty() && unplaced.is_empty() {
            return;
        }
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

    /// 남은 객체를 나눈다. 준비 칸의 객체와, 열 때 이 세션 몫이던 미배치 객체 중 `remote_to_local` 값에 든
    /// id는 미배치 보관에 두고, 나머지는 해제한다. 해제할 객체 중 `RemoteSurface`는 engine 고아 객체 보관으로
    /// 넘긴다.
    pub(super) fn finish(self, engine: &mut EngineMut<'_>, remote_to_local: &HashMap<u32, u32>) {
        let mapped: HashSet<u32> = remote_to_local.values().copied().collect();
        let unplaced = &mut engine.runtime.unplaced_mirror_objects;
        let mut leaving = Vec::new();
        let mut index = 0;
        while index < unplaced.len() {
            let gone = unplaced[index]
                .surface_id()
                .is_some_and(|id| self.opened.contains(&id) && !mapped.contains(&id));
            if gone {
                leaving.push(unplaced.remove(index));
            } else {
                index += 1;
            }
        }
        for object in self.prepared {
            if object.surface_id().is_some_and(|id| mapped.contains(&id)) {
                engine.runtime.unplaced_mirror_objects.push(object);
            } else {
                leaving.push(object);
            }
        }
        for object in leaving {
            if object.as_any().is::<RemoteSurface>() {
                engine.runtime.orphan_objects.push(object);
            }
        }
    }
}
