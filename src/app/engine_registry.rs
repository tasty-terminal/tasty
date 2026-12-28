//! App이 소유한 모든 engine 세션의 유일한 원본. 세션은 루트 하나가 값으로 소유한다.
//!
//! 루트는 창(창 ID), 창 없는 루트 parked·임시(pending)·retiring, 그리고 세션 없이 채택 프로세스만 든
//! unreturned다. 창을 열거나 닫으면 세션이 루트 사이로 옮겨 간다. 창의 workspace는 창 루트가 소유한
//! 세션에서 닿고, engine id → 루트는 `root_of` 색인 한 번이다.
//! MainView는 engine을 소유하거나 id를 들지 않고 자기 창 ID로 이 registry의 창 루트를 조회한다.
//! 규칙은 [App·Engine·View 상태 소유권](../../docs/dev-guide/app-state-ownership.md)를 따른다.

use std::collections::{HashMap, VecDeque};

use winit::window::WindowId;

use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use crate::runtime::engine::engine_session::{EngineId, EngineSession};
use crate::state::MainViewState;

/// UI-thread state associated with an attached window or a parked session.
/// The order and lifetime of engine sessions come solely from SessionRoots.
#[derive(Default)]
struct ViewBindings {
    focus: HashMap<WindowId, crate::state::focusing::focus_node::WindowFocus>,
    parked: VecDeque<(EngineId, MainViewState)>,
}

impl ViewBindings {
    fn parked_pairs_mut<'a>(
        &'a mut self,
        sessions: &'a mut VecDeque<Box<EngineSession>>,
    ) -> impl Iterator<Item = (&'a mut MainViewState, &'a mut EngineSession)> {
        debug_assert_eq!(self.parked.len(), sessions.len());
        self.parked
            .iter_mut()
            .zip(sessions)
            .map(|((id, view), session)| {
                debug_assert_eq!(*id, session.id);
                (view, session.as_mut())
            })
    }
}

/// 철거를 기다리는 창 없는 루트.
struct RetiringRoot {
    session: Box<EngineSession>,
    view: RetiringView,
}

/// engine 세션을 소유한 루트. `root_of`가 engine id마다 이 값 하나를 든다.
/// `Unreturned`는 세션 없이 채택 프로세스만 든 루트라 engine을 소유하지 않는다(루트 열거에만 나온다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootId {
    Window(WindowId),
    Parked(EngineId),
    Pending(EngineId),
    Retiring(EngineId),
    Unreturned,
}

/// [`EngineRegistry::resolve_root`]가 찾은 요청 대상. 창 루트이거나 parked 루트다.
pub(crate) enum ResolvedRoot<'a> {
    Window(WindowId, EngineMut<'a>),
    Parked(&'a mut MainViewState, EngineMut<'a>),
}

/// [`EngineRegistry::split_by_id`]의 결과. 창별 engine, parked 항목(보관 순서), 임시 engine이다.
pub(crate) struct SplitById<'a> {
    pub(crate) windows: HashMap<WindowId, (EngineId, EngineMut<'a>)>,
    pub(crate) parked: Vec<(EngineId, &'a mut MainViewState, EngineMut<'a>)>,
    pub(crate) pending: Option<EngineMut<'a>>,
}

pub(crate) enum RetiringView {
    Discard,
    Releasing,
    Preserve {
        navigation: Box<crate::state::navigation::NavigationState>,
        checkpoint: Option<u64>,
    },
}

#[derive(Default)]
pub(crate) struct EngineRegistry {
    // Drop UI state before releasing the engine resources it used to display.
    views: ViewBindings,
    pub(super) sessions: SessionRoots,
}

#[derive(Default)]
pub(super) struct SessionRoots {
    /// 창 루트.
    windows: HashMap<WindowId, Box<EngineSession>>,
    /// 창 없는 루트: 보관. 보관 순서다. 새 창은 가장 먼저 보관한 항목을 받는다.
    parked: VecDeque<Box<EngineSession>>,
    /// 창 없는 루트: 창에 배정되기 전의 engine.
    pending: Option<Box<EngineSession>>,
    /// 창 없는 루트: 철거 대기. 확정 완료까지 세션을 소유한다.
    retiring: HashMap<EngineId, RetiringRoot>,
    /// 창 없는 루트: 원 standalone 등록으로 돌아가지 못한 채 engine이 해제된 채택 프로세스.
    /// 종료하지 않고 App이 끝날 때까지 보관한다. workspace 자식이 없다.
    unreturned: Vec<crate::runtime::journaling::resource_retirement::UnreturnedStandalone>,
    /// 부모 색인: engine → 그 세션을 소유한 루트. 위 루트 넷과 같은 연산 안에서 고친다.
    root_of: HashMap<EngineId, RootId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowAttachment {
    pub(crate) window: WindowId,
    pub(super) engine: EngineId,
    generation: u64,
}

impl WindowAttachment {
    pub(super) fn current(&self, roots: &SessionRoots) -> bool {
        roots.windows.get(&self.window).is_some_and(|session| {
            session.id == self.engine && session.window_generation == self.generation
        })
    }
}

/// 서로 다른 창에 붙은 표식 `count`개. 창을 만들지 않고 전환 목록을 채우는 시험이 쓴다.
#[cfg(test)]
pub(crate) fn test_attachments(count: u64) -> Vec<WindowAttachment> {
    (1..=count)
        .map(|n| WindowAttachment {
            window: WindowId::from(n),
            engine: EngineId::for_test(),
            generation: 1,
        })
        .collect()
}

mod terminal_output;
pub(super) use terminal_output::SessionOutput;

struct DispatchSessions<'a> {
    windows: HashMap<WindowId, (EngineId, EngineMut<'a>)>,
    parked: Vec<(EngineId, EngineMut<'a>)>,
    pending: Option<EngineMut<'a>>,
}

impl SessionRoots {
    pub(super) fn initial_session(&mut self) -> Option<&mut EngineSession> {
        self.pending.as_deref_mut()
    }
    pub(super) fn insert_initial(&mut self, engine: EngineSession) {
        assert!(self.pending.is_none());
        self.root_of.insert(engine.id, RootId::Pending(engine.id));
        self.pending = Some(Box::new(engine));
    }
    pub(super) fn publish_initial(&mut self) {
        let session = self.pending.take().expect("initial engine");
        self.root_of.insert(session.id, RootId::Parked(session.id));
        self.parked.push_front(session);
    }
    pub(super) fn reclaim_initial(&mut self) {
        let session = self.parked.pop_front().expect("published initial engine");
        self.root_of.insert(session.id, RootId::Pending(session.id));
        self.pending = Some(session);
    }

    /// Poll child effects once on every root before dispatch, including sessions that are
    /// retiring. Native views and engine-only events use the same session borrows.
    fn split_for_dispatch(&mut self) -> DispatchSessions<'_> {
        let SessionRoots {
            windows,
            parked,
            pending,
            retiring,
            unreturned: _,
            root_of: _,
        } = self;
        for root in retiring.values_mut() {
            root.session.borrow_mut();
        }
        DispatchSessions {
            windows: windows
                .iter_mut()
                .map(|(wid, session)| (*wid, (session.id, session.borrow_mut())))
                .collect(),
            parked: parked
                .iter_mut()
                .map(|session| (session.id, session.borrow_mut()))
                .collect(),
            pending: pending.as_deref_mut().map(EngineSession::borrow_mut),
        }
    }

    /// 창 engine과 그 창 ID. `order`는 창 순회 순서다.
    pub(crate) fn windows_in<'a>(
        &'a self,
        order: impl Iterator<Item = WindowId> + 'a,
    ) -> impl Iterator<Item = (WindowId, EngineRef<'a>)> + 'a {
        order.filter_map(move |wid| {
            self.windows
                .get(&wid)
                .map(|session| (wid, EngineSession::as_ref(session)))
        })
    }

    /// Match the order of the GUI-wide IPC lookup: windows, parked sessions, then
    /// the opening session. Retiring resources are no longer valid inheritance sources.
    pub(super) fn named_cwd(
        &self,
        windows: impl Iterator<Item = WindowId>,
        surface: u32,
    ) -> Option<Option<std::path::PathBuf>> {
        crate::ipc::handler::structure::workspace::named_source_in(
            self.windows_in(windows)
                .map(|(_, engine)| engine)
                .chain(self.parked.iter().map(|session| session.as_ref().as_ref()))
                .chain(self.pending.as_deref().map(EngineSession::as_ref)),
            surface,
        )
    }

    /// 루트 다섯 종류를 창 → parked → 임시 → retiring → unreturned 순서로 열거한다.
    /// 각 루트가 소유한 세션을 함께 낸다. unreturned 루트는 세션이 없다.
    pub(crate) fn roots(&self) -> impl Iterator<Item = (RootId, Option<&EngineSession>)> {
        let windows = self
            .windows
            .iter()
            .map(|(wid, session)| (RootId::Window(*wid), Some(session.as_ref())));
        let parked = self
            .parked
            .iter()
            .map(|session| (RootId::Parked(session.id), Some(session.as_ref())));
        let pending = self
            .pending
            .as_deref()
            .map(|session| (RootId::Pending(session.id), Some(session)));
        let retiring = self
            .retiring
            .iter()
            .map(|(id, root)| (RootId::Retiring(*id), Some(&*root.session)));
        let unreturned = (!self.unreturned.is_empty()).then_some((RootId::Unreturned, None));
        windows
            .chain(parked)
            .chain(pending)
            .chain(retiring)
            .chain(unreturned)
    }

    pub(super) fn unordered(&self) -> impl Iterator<Item = &EngineSession> {
        self.roots().filter_map(|(_, session)| session)
    }

    /// 모든 세션. engine id 발급 순서다. 세션이 루트 사이를 옮겨도 순서는 바뀌지 않는다.
    pub(super) fn ordered(&self) -> impl Iterator<Item = &EngineSession> {
        let mut sessions: Vec<&EngineSession> = self.unordered().collect();
        sessions.sort_unstable_by_key(|session| session.id);
        sessions.into_iter()
    }

    /// Publication borrows every live, parked and opening owner as one application batch.
    /// Sort by engine identity so rebinding a window never reorders a publication batch.
    pub(super) fn ordered_mut(&mut self) -> Vec<&mut EngineSession> {
        let mut sessions: Vec<&mut EngineSession> = self.unordered_mut().collect();
        sessions.sort_unstable_by_key(|session| session.id);
        sessions
    }

    fn unordered_mut(&mut self) -> impl Iterator<Item = &mut EngineSession> {
        let SessionRoots {
            windows,
            parked,
            pending,
            retiring,
            ..
        } = self;
        windows
            .values_mut()
            .map(Box::as_mut)
            .chain(parked.iter_mut().map(Box::as_mut))
            .chain(pending.as_deref_mut())
            .chain(retiring.values_mut().map(|root| &mut *root.session))
    }

    pub(super) fn journal_engine(
        &self,
        window: Option<WindowId>,
        resource: Option<crate::core::request_target::ResourceId>,
    ) -> Option<EngineId> {
        window
            .and_then(|id| self.windows.get(&id).map(|session| session.id))
            .or_else(|| {
                // 대상을 정하지 않은 요청은 workflow workspace 의 engine 으로 가지 않는다.
                self.parked
                    .iter()
                    .find(|session| match resource {
                        None => !session.persistence.is_workflow(),
                        Some(target) => crate::core::request_target::engine_has_resource(
                            &EngineSession::as_ref(session),
                            target,
                        ),
                    })
                    .map(|session| session.id)
            })
    }

    /// `workspace` 가 숫자나 숫자 문자열로 준 id 이고 보관 중인 engine 이 그 workspace 를 가졌으면 그 engine.
    /// 창이 가진 workspace 는 창 쪽 판정이 먼저 찾는다.
    pub(super) fn parked_with_workspace_target(
        &self,
        params: &serde_json::Value,
    ) -> Option<EngineId> {
        let id = super::requests_in::request_owner::named_workspace(params)?.id?;
        self.parked
            .iter()
            .find(|session| session.core_state.has_workspace(id))
            .map(|session| session.id)
    }

    pub(super) fn root_of(&self, id: EngineId) -> Option<RootId> {
        self.root_of.get(&id).copied()
    }

    pub(super) fn get(&self, id: EngineId) -> Option<&EngineSession> {
        match *self.root_of.get(&id)? {
            RootId::Window(wid) => self.windows.get(&wid).map(Box::as_ref),
            RootId::Parked(_) => self
                .parked
                .iter()
                .find(|session| session.id == id)
                .map(Box::as_ref),
            RootId::Pending(_) => self.pending.as_deref(),
            RootId::Retiring(_) => self.retiring.get(&id).map(|root| &*root.session),
            RootId::Unreturned => None,
        }
    }

    pub(super) fn get_mut(&mut self, id: EngineId) -> Option<&mut EngineSession> {
        match *self.root_of.get(&id)? {
            RootId::Window(wid) => self.windows.get_mut(&wid).map(Box::as_mut),
            RootId::Parked(_) => self
                .parked
                .iter_mut()
                .find(|session| session.id == id)
                .map(Box::as_mut),
            RootId::Pending(_) => self.pending.as_deref_mut(),
            RootId::Retiring(_) => self.retiring.get_mut(&id).map(|root| &mut *root.session),
            RootId::Unreturned => None,
        }
    }
}

impl EngineRegistry {
    #[cfg(feature = "gui")]
    pub(super) fn parked_popup_views_mut(&mut self) -> impl Iterator<Item = &mut MainViewState> {
        self.views.parked.iter_mut().map(|(_, view)| view)
    }

    /// Presentation receives a read capability without borrowing the session mutably.
    pub(crate) fn read(
        &self,
        id: EngineId,
    ) -> Option<crate::runtime::engine::engine_read::EngineRead<'_>> {
        self.session(id).map(EngineSession::read)
    }
    pub(crate) fn window_read(
        &self,
        window: WindowId,
    ) -> Option<crate::runtime::engine::engine_read::EngineRead<'_>> {
        self.read(self.of_window(window)?)
    }

    /// engine을 소유한 루트. 세션이 없으면 None이다.
    pub(crate) fn root_of(&self, id: EngineId) -> Option<RootId> {
        self.sessions.root_of(id)
    }

    fn session(&self, id: EngineId) -> Option<&EngineSession> {
        self.sessions.get(id)
    }

    /// 새 engine을 임시 루트로 넣는다. 이미 임시 engine이 있으면 넣지 않고 되돌려준다.
    pub(crate) fn insert_pending(
        &mut self,
        session: EngineSession,
    ) -> Result<EngineId, EngineSession> {
        if self.sessions.pending.is_some() {
            return Err(session);
        }
        let id = session.id;
        self.sessions.root_of.insert(id, RootId::Pending(id));
        self.sessions.pending = Some(Box::new(session));
        Ok(id)
    }

    /// Failed OS/View assembly releases its pending relation while retaining the execution owner.
    pub(crate) fn begin_retiring_pending(&mut self, id: EngineId) -> bool {
        if self.pending_id() != Some(id) {
            return false;
        }
        let Some(session) = self.sessions.pending.take() else {
            return false;
        };
        self.retire(session, RetiringView::Discard);
        true
    }

    pub(crate) fn pending_id(&self) -> Option<EngineId> {
        self.sessions.pending.as_ref().map(|session| session.id)
    }

    pub(crate) fn pending(&self) -> Option<EngineRef<'_>> {
        self.sessions.pending.as_deref().map(EngineSession::as_ref)
    }

    pub(crate) fn pending_mut(&mut self) -> Option<EngineMut<'_>> {
        self.sessions
            .pending
            .as_deref_mut()
            .map(EngineSession::borrow_mut)
    }

    /// 임시 또는 parked 루트의 engine을 창 루트로 옮긴다. 둘 어디에도 없는 id면 아무것도 하지 않는다.
    pub(crate) fn attach_window(
        &mut self,
        wid: WindowId,
        id: EngineId,
        focus: crate::state::focusing::focus_node::WindowFocus,
    ) {
        let session = if self.pending_id() == Some(id) {
            self.sessions.pending.take()
        } else {
            self.sessions
                .parked
                .iter()
                .position(|session| session.id == id)
                .and_then(|at| {
                    let (view_id, _) = self
                        .views
                        .parked
                        .remove(at)
                        .expect("parked engine has view state");
                    debug_assert_eq!(view_id, id);
                    self.sessions.parked.remove(at)
                })
        };
        let Some(mut session) = session else {
            return;
        };
        session.window_generation = session
            .window_generation
            .checked_add(1)
            .expect("window attachment generation exhausted");
        self.sessions.root_of.insert(id, RootId::Window(wid));
        self.views.focus.insert(wid, focus);
        let replaced = self.sessions.windows.insert(wid, session);
        debug_assert!(replaced.is_none(), "창 하나에 engine 둘을 붙였다");
    }

    /// 창 루트의 세션을 parked 루트로 옮긴다. View 복원 자료를 parked 뒤에 붙인다.
    pub(crate) fn park(&mut self, wid: WindowId, mut state: MainViewState) -> Option<EngineId> {
        let session = self.sessions.windows.remove(&wid)?;
        self.views.focus.remove(&wid);
        end_view_bound_runs(&mut state);
        // 보관한 창에는 입력기 사건이 오지 않는다. 쌓은 끝은 보관된 동안 나간다.
        state.ime_composition.finish(&mut state.pending_host_events);
        let id = session.id;
        self.sessions.root_of.insert(id, RootId::Parked(id));
        self.views.parked.push_back((id, state));
        self.sessions.parked.push_back(session);
        Some(id)
    }

    /// 임시 루트의 세션을 창 없이 parked 루트로 옮긴다. 창을 만들지 않고 연 engine 이 쓴다.
    pub(crate) fn park_pending(&mut self, state: MainViewState) -> Option<EngineId> {
        let session = self.sessions.pending.take()?;
        let id = session.id;
        self.sessions.root_of.insert(id, RootId::Parked(id));
        self.views.parked.push_back((id, state));
        self.sessions.parked.push_back(session);
        Some(id)
    }

    /// 가장 먼저 보관한 메인 창의 세션을 임시 루트로 옮기고 View 복원 자료를 돌려준다.
    /// 이미 임시 engine이 있으면 옮기지 않는다.
    pub(crate) fn unpark_first_main(&mut self) -> Option<(EngineId, MainViewState)> {
        let id = self
            .sessions
            .parked
            .iter()
            .find(|s| s.persistence.display.is_none())?
            .id;
        self.unpark_engine(id)
    }

    pub(crate) fn unpark_engine(&mut self, id: EngineId) -> Option<(EngineId, MainViewState)> {
        if self.sessions.pending.is_some() {
            return None;
        }
        let at = self.sessions.parked.iter().position(|s| s.id == id)?;
        let session = self.sessions.parked.remove(at)?;
        let (view_id, state) = self
            .views
            .parked
            .remove(at)
            .expect("parked engine has view state");
        debug_assert_eq!(view_id, id);
        self.sessions.root_of.insert(id, RootId::Pending(id));
        self.sessions.pending = Some(session);
        Some((id, state))
    }

    /// Keep the sole resource owner while its slot retirement is awaiting durable publication.
    pub(crate) fn begin_retiring_window(&mut self, wid: WindowId) -> Option<EngineId> {
        let session = self.sessions.windows.remove(&wid)?;
        self.views.focus.remove(&wid);
        Some(self.retire(session, RetiringView::Discard))
    }

    fn retire(&mut self, session: Box<EngineSession>, view: RetiringView) -> EngineId {
        let id = session.id;
        self.sessions.root_of.insert(id, RootId::Retiring(id));
        self.sessions
            .retiring
            .insert(id, RetiringRoot { session, view });
        id
    }

    pub(crate) fn is_retiring_display(&self, id: EngineId) -> bool {
        self.sessions.retiring.contains_key(&id)
    }
    pub(crate) fn mark_retiring_release(&mut self, id: EngineId) {
        if let Some(root) = self.sessions.retiring.get_mut(&id) {
            root.view = RetiringView::Releasing;
        }
    }
    pub(crate) fn releasing_ids(&self) -> Vec<EngineId> {
        self.sessions
            .retiring
            .iter()
            .filter_map(|(id, root)| matches!(root.view, RetiringView::Releasing).then_some(*id))
            .collect()
    }
    pub(crate) fn has_releasing(&self) -> bool {
        self.sessions
            .retiring
            .values()
            .any(|root| matches!(root.view, RetiringView::Releasing))
    }

    /// The released session is dropped by the caller, so unreturned processes move here first.
    pub(crate) fn finish_retiring(&mut self, id: EngineId) -> Option<EngineSession> {
        let RetiringRoot { mut session, .. } = self.sessions.retiring.remove(&id)?;
        self.sessions.root_of.remove(&id);
        if let Some(release) = session.engine_release.as_mut() {
            self.sessions
                .unreturned
                .retain_mut(|kept| !kept.has_exited());
            self.sessions
                .unreturned
                .extend(release.take_unreturned_standalones());
        }
        Some(*session)
    }
    #[cfg(all(test, unix))]
    pub(crate) fn unreturned_process_ids(&self) -> Vec<Option<u32>> {
        self.sessions
            .unreturned
            .iter()
            .map(crate::runtime::journaling::resource_retirement::UnreturnedStandalone::process_id)
            .collect()
    }

    pub(crate) fn preserve_closed_view(
        &mut self,
        wid: WindowId,
        navigation: crate::state::navigation::NavigationState,
    ) -> Option<EngineId> {
        let session = self.sessions.windows.remove(&wid)?;
        self.views.focus.remove(&wid);
        Some(self.retire(
            session,
            RetiringView::Preserve {
                navigation: Box::new(navigation),
                checkpoint: None,
            },
        ))
    }
    pub(crate) fn preserved_closes(
        &self,
    ) -> Vec<(
        EngineId,
        crate::state::navigation::NavigationState,
        Option<u64>,
    )> {
        self.sessions
            .retiring
            .iter()
            .filter_map(|(id, root)| match &root.view {
                RetiringView::Preserve {
                    navigation,
                    checkpoint,
                } => Some((*id, navigation.as_ref().clone(), *checkpoint)),
                _ => None,
            })
            .collect()
    }
    pub(crate) fn mark_closed_view_checkpoint(&mut self, id: EngineId, sequence: u64) {
        if let Some(RetiringRoot {
            view: RetiringView::Preserve { checkpoint, .. },
            ..
        }) = self.sessions.retiring.get_mut(&id)
        {
            *checkpoint = Some(sequence);
        }
    }

    pub(crate) fn retiring_slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.sessions
            .retiring
            .values()
            .filter_map(|root| root.session.persistence.slot)
    }

    pub(super) fn attached_window(&self, id: WindowId) -> Option<WindowAttachment> {
        let session = self.sessions.windows.get(&id)?;
        Some(WindowAttachment {
            window: id,
            engine: session.id,
            generation: session.window_generation,
        })
    }

    pub(crate) fn of_window(&self, wid: WindowId) -> Option<EngineId> {
        self.sessions.windows.get(&wid).map(|session| session.id)
    }

    /// engine이 연결된 창. parked·임시 engine이면 None이다.
    pub(crate) fn window_of(&self, id: EngineId) -> Option<WindowId> {
        match self.root_of(id)? {
            RootId::Window(wid) => Some(wid),
            _ => None,
        }
    }

    pub(crate) fn get(&self, id: EngineId) -> Option<EngineRef<'_>> {
        self.session(id).map(EngineSession::as_ref)
    }

    pub(crate) fn get_mut(&mut self, id: EngineId) -> Option<EngineMut<'_>> {
        self.session_mut(id).map(EngineSession::borrow_mut)
    }

    pub(crate) fn roots(&self) -> impl Iterator<Item = (RootId, Option<&EngineSession>)> {
        self.sessions.roots()
    }

    pub(crate) fn graph_sessions(&self) -> impl Iterator<Item = &EngineSession> {
        self.all_sessions().filter(|session| {
            matches!(
                self.root_of(session.id),
                Some(RootId::Window(_) | RootId::Parked(_))
            )
        })
    }

    /// [`Self::all_sessions`]와 같은 engine을 순서 없이 본다. 매 회차 묻는 곳이 정렬 목록을 만들지 않게 한다.
    pub(crate) fn sessions_in_any_order(&self) -> impl Iterator<Item = &EngineSession> {
        self.sessions.unordered()
    }

    /// [`Self::sessions_in_any_order`]의 가변판. 순서가 결과에 드러나지 않는 일에만 쓴다.
    #[cfg(feature = "gui")]
    pub(crate) fn sessions_in_any_order_mut(&mut self) -> impl Iterator<Item = &mut EngineSession> {
        self.sessions.unordered_mut()
    }

    pub(crate) fn all_sessions(&self) -> impl Iterator<Item = &EngineSession> {
        self.sessions.ordered()
    }

    pub(crate) fn all_sessions_mut(&mut self) -> impl Iterator<Item = &mut EngineSession> {
        self.sessions.ordered_mut().into_iter()
    }

    /// 창 세션을 먼저 고른 첫 세션. 루트 종류 순서(창 → parked → 임시 → retiring)이고, 같은 종류
    /// 안에서는 발급 순서다. 포커스된 창이 없을 때 플러그인 실패 알림을 받을 engine을 고른다.
    pub(crate) fn window_first_session_mut(&mut self) -> Option<&mut EngineSession> {
        let rank = |root: RootId| match root {
            RootId::Window(_) => 0,
            RootId::Parked(_) => 1,
            RootId::Pending(_) => 2,
            RootId::Retiring(_) | RootId::Unreturned => 3,
        };
        let (_, id) = self
            .roots()
            .filter_map(|(root, session)| Some((rank(root), session?.id)))
            .min()?;
        self.session_mut(id)
    }

    pub(crate) fn journal_binding(
        &self,
        id: EngineId,
    ) -> Option<&crate::runtime::journaling::journal_product::EngineBinding> {
        self.session(id)?.journal_binding.as_ref()
    }

    pub(crate) fn session_mut(&mut self, id: EngineId) -> Option<&mut EngineSession> {
        self.sessions.get_mut(id)
    }

    pub(crate) fn window_engine(&self, wid: WindowId) -> Option<EngineRef<'_>> {
        self.sessions
            .windows
            .get(&wid)
            .map(|session| EngineSession::as_ref(session))
    }

    pub(crate) fn window_engine_mut(&mut self, wid: WindowId) -> Option<EngineMut<'_>> {
        self.sessions
            .windows
            .get_mut(&wid)
            .map(|session| session.borrow_mut())
    }

    #[cfg(feature = "gui")]
    pub(super) fn parked_view_mut(&mut self, id: EngineId) -> Option<&mut MainViewState> {
        self.views
            .parked
            .iter_mut()
            .find(|(key, _)| *key == id)
            .map(|(_, view)| view)
    }

    pub(crate) fn parked_count(&self) -> usize {
        self.sessions.parked.len()
    }

    pub(super) fn parked_engines(&self) -> impl Iterator<Item = (EngineId, EngineRef<'_>)> {
        self.sessions
            .parked
            .iter()
            .map(|session| (session.id, EngineSession::as_ref(session)))
    }

    pub(super) fn parked_engines_mut(&mut self) -> impl Iterator<Item = EngineMut<'_>> {
        self.sessions
            .parked
            .iter_mut()
            .map(|session| session.borrow_mut())
    }

    /// parked 항목의 id·View 복원 자료·engine. 보관 순서다.
    pub(crate) fn parked_sessions(
        &self,
    ) -> impl Iterator<Item = (EngineId, &MainViewState, EngineRef<'_>)> {
        self.views
            .parked
            .iter()
            .zip(&self.sessions.parked)
            .map(|((id, view), session)| {
                debug_assert_eq!(*id, session.id);
                (*id, view, EngineSession::as_ref(session))
            })
    }

    /// parked 항목을 가변으로 순회한다. 한 engine은 한 루트에만 있으므로 각 참조를 한 번만 넘긴다.
    pub(crate) fn parked_sessions_mut(
        &mut self,
    ) -> impl Iterator<Item = (EngineId, &mut MainViewState, EngineMut<'_>)> {
        self.views
            .parked_pairs_mut(&mut self.sessions.parked)
            .map(|(state, session)| (session.id, state, session.borrow_mut()))
    }

    /// id로 parked 항목을 찾는다.
    pub(crate) fn parked_session_mut(
        &mut self,
        id: EngineId,
    ) -> Option<(&mut MainViewState, EngineMut<'_>)> {
        let (view, session) = self
            .views
            .parked_pairs_mut(&mut self.sessions.parked)
            .find(|(_, session)| session.id == id)?;
        Some((view, session.borrow_mut()))
    }

    pub(crate) fn windows_in<'a>(
        &'a self,
        order: impl Iterator<Item = WindowId> + 'a,
    ) -> impl Iterator<Item = (WindowId, EngineRef<'a>)> + 'a {
        self.sessions.windows_in(order)
    }

    /// 루트별 가변 참조. 창 루프가 창 순서대로 꺼낸다.
    /// 모든 세션의 자식 터미널 효과를 이때 한 번씩 거둔다(철거 대기 세션 포함).
    pub(crate) fn split_by_id(&mut self) -> SplitById<'_> {
        let sessions = self.sessions.split_for_dispatch();
        debug_assert_eq!(self.views.parked.len(), sessions.parked.len());
        SplitById {
            windows: sessions.windows,
            parked: self
                .views
                .parked
                .iter_mut()
                .zip(sessions.parked)
                .map(|((view_id, view), (id, engine))| {
                    debug_assert_eq!(*view_id, id);
                    (id, view, engine)
                })
                .collect(),
            pending: sessions.pending,
        }
    }

    /// 요청이 가리킨 engine의 창 루트 또는 parked 루트. 그 밖의 루트면 None이다.
    /// 지금까지처럼 이때 모든 세션의 자식 터미널 효과를 세션마다 한 번 거둔다. 대상 세션은 아래에서
    /// 가변 참조를 꺼낼 때 거두므로 앞 순회에서 뺀다.
    pub(crate) fn resolve_root(&mut self, id: EngineId) -> Option<ResolvedRoot<'_>> {
        let target = self
            .root_of(id)
            .filter(|root| matches!(root, RootId::Window(_) | RootId::Parked(_)));
        for session in self.all_sessions_mut() {
            if target.is_none() || session.id != id {
                session.borrow_mut();
            }
        }
        match target? {
            RootId::Window(wid) => {
                let session = self.sessions.windows.get_mut(&wid)?;
                Some(ResolvedRoot::Window(wid, session.borrow_mut()))
            }
            RootId::Parked(_) => {
                let (state, session) = self.parked_session_mut(id)?;
                Some(ResolvedRoot::Parked(state, session))
            }
            RootId::Pending(_) | RootId::Retiring(_) | RootId::Unreturned => None,
        }
    }

    /// engine 안 화면 트리 노드에서 그 engine을 소유한 루트까지의 경로. core 경로(노드 → workspace)와
    /// 그 끝 workspace의 부모인 루트다.
    #[cfg(test)]
    pub(crate) fn path_to_root(
        &self,
        engine: EngineId,
        node: tasty_core::TreeNodeId,
    ) -> Option<(tasty_core::TreePath, RootId)> {
        let path = self.session(engine)?.core_state.path_to_root(node)?;
        Some((path, self.root_of(engine)?))
    }

    /// 창·parked·임시 관계에 있는 id 목록.
    #[cfg(test)]
    pub(crate) fn relation_ids(&self) -> RelationIds {
        RelationIds {
            windows: self
                .sessions
                .windows
                .values()
                .map(|session| session.id)
                .collect(),
            parked: self
                .sessions
                .parked
                .iter()
                .map(|session| session.id)
                .collect(),
            pending: self.pending_id(),
        }
    }

    /// 시험용. 창 루트가 든 포커스 칸 핸들.
    #[cfg(test)]
    pub(crate) fn window_focus(
        &self,
        wid: WindowId,
    ) -> Option<&crate::state::focusing::focus_node::WindowFocus> {
        self.views.focus.get(&wid)
    }

    /// 시험용. 창을 거쳐 parked로 옮기는 실제 전이를 그대로 밟는다.
    #[cfg(test)]
    pub(crate) fn park_for_test(
        &mut self,
        state: MainViewState,
        session: EngineSession,
    ) -> EngineId {
        let wid = WindowId::from(u64::MAX - self.all_sessions().count() as u64);
        let id = self
            .insert_pending(session)
            .unwrap_or_else(|_| panic!("시험 중 임시 engine이 남아 있다"));
        self.attach_window(wid, id, state.window_focus.clone());
        self.park(wid, state);
        id
    }

    #[cfg(test)]
    pub(crate) fn session_ids(&self) -> impl Iterator<Item = EngineId> + '_ {
        self.all_sessions().map(|session| session.id)
    }
}

/// 관계별 engine id. 한 id는 셋 중 정확히 한 곳에 나온다.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct RelationIds {
    pub(crate) windows: Vec<EngineId>,
    pub(crate) parked: Vec<EngineId>,
    pub(crate) pending: Option<EngineId>,
}

/// parked 자료가 남아 있어도 그것을 보여 주던 View는 사라졌으므로, 그 View의 선택을 기다리던
/// 요청은 지금 끝낸다. 복원한 창의 picker는 그대로 쓸 수 있고 그 선택은 결과를 남기지 않는다.
fn end_view_bound_runs(state: &mut MainViewState) {
    let pickers = crate::adapters::ui::popup::kinds::file_handler_picker::pickers_mut(state)
        .filter_map(|picker| picker.run.take())
        .collect::<Vec<_>>();
    for guard in pickers {
        crate::request_runs::finish(
            guard.take(),
            crate::request_runs::RunState::Cancelled,
            PICKER_VIEW_GONE,
            serde_json::Value::Null,
        );
    }
}

const PICKER_VIEW_GONE: &str = "the window showing the file handler picker was closed";

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn test_engine(
        slot: Option<u32>,
    ) -> (
        MainViewState,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        let (state, mut engine_session) = crate::state::tests::test_state();
        let engine = engine_session.borrow_mut();
        engine.persistence.slot = slot;
        (state, engine_session)
    }

    fn wid(n: u64) -> WindowId {
        WindowId::from(n)
    }

    /// 한 id는 창·parked·임시 중 정확히 한 곳에 있고, 관계의 합집합이 sessions 키와 같다.
    fn assert_relations_partition_sessions(reg: &EngineRegistry) {
        let r = reg.relation_ids();
        let mut seen = HashSet::new();
        for id in r
            .windows
            .iter()
            .chain(r.parked.iter())
            .chain(r.pending.iter())
        {
            assert!(seen.insert(*id), "{id:?}가 두 관계에 동시에 있다: {r:?}");
        }
        let keys: HashSet<EngineId> = reg.session_ids().collect();
        assert_eq!(seen, keys, "관계의 합집합과 sessions 키가 다르다: {r:?}");
    }

    fn slots(reg: &EngineRegistry) -> Vec<u32> {
        let mut v: Vec<u32> = reg
            .session_ids()
            .filter_map(|id| reg.get(id).and_then(|e| e.persistence.slot))
            .collect();
        v.sort_unstable();
        v
    }

    /// 창 하나를 여는 경로와 같다. parked가 있으면 그것을, 없으면 새 engine을 임시로 둔 뒤 창에 붙인다.
    fn open_window(reg: &mut EngineRegistry, w: WindowId, fresh: EngineSession) -> EngineId {
        let id = match reg.unpark_first_main() {
            Some((id, _)) => id,
            None => reg
                .insert_pending(fresh)
                .unwrap_or_else(|_| panic!("임시 engine이 남아 있다")),
        };
        reg.attach_window(
            w,
            id,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        id
    }

    #[test]
    fn an_engine_owner_can_update_a_parked_terminal_on_another_thread() {
        let mut registry = EngineRegistry::default();
        let (view, mut session) = test_engine(Some(1));
        let sid = view.focused_surface_id(&session.core_state).unwrap();
        session
            .runtime
            .terminals
            .insert(sid, tasty_terminal::Terminal::new_detached(40, 2), None);
        let window = wid(12);
        let engine = open_window(&mut registry, window, session);
        assert_eq!(registry.park(window, view), Some(engine));

        // Only the real execution roots cross the thread boundary. The parked
        // UI state stays on its own thread and is reunited with the same engine.
        let roots = &mut registry.sessions;
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    roots
                        .get_mut(engine)
                        .unwrap()
                        .runtime
                        .terminals
                        .get_mut(sid)
                        .unwrap()
                        .feed_bytes(b"owner thread output");
                })
                .join()
                .unwrap();
        });
        let (restored, state) = registry.unpark_first_main().unwrap();
        assert_eq!(restored, engine);
        registry.attach_window(window, restored, state.window_focus.clone());
        let terminal = registry
            .session(restored)
            .unwrap()
            .runtime
            .terminals
            .get(sid)
            .unwrap();
        assert!(terminal.screen_text(true).contains("owner thread output"));
        assert!(
            registry
                .window_focus(window)
                .unwrap()
                .same_slot(&state.window_focus)
        );
    }

    #[test]
    fn parking_a_window_ends_the_run_its_open_picker_was_holding() {
        let mut reg = EngineRegistry::default();
        let (mut state, engine) = test_engine(Some(1));
        open_window(&mut reg, wid(1), engine);
        let run =
            crate::request_runs::begin("file_handler.dispatch", None, serde_json::Value::Null);
        let data = crate::state::FileHandlerPickerData {
            origin_surface_id: None,
            result_place: Default::default(),
            dispatch_origin: crate::file::dispatch::FileDispatchOrigin::Agent,
            target: crate::file::format::FileTarget::new("/tmp/park-picker.txt").into(),
            target_display: "/tmp/park-picker.txt".to_string(),
            detector: None,
            candidates: vec![],
            candidates_are_fallback: false,
            recent: vec![],
            default_handler: None,
            selected: None,
            result: None,
            ignore_size_limit: false,
            run: Some(crate::request_runs::RunGuard::new(run, "picker dropped")),
            remote_host: None,
            remote_reconnecting: false,
            opened_in: None,
            row_link: None,
        };
        crate::adapters::ui::popup::kinds::file_handler_picker::open_for_test(
            &mut state,
            tasty_model::popup_kind::PopupScope::Window,
            data,
        );
        let window_key = state.window_key.get();
        assert!(reg.park(wid(1), state).is_some());
        let ended = crate::request_runs::lookup(run, None).unwrap();
        assert_eq!(ended["state"], "cancelled");
        assert_eq!(ended["result"], PICKER_VIEW_GONE);
        // 복원한 창에서 picker를 계속 쓸 수 있다.
        let (_, restored) = reg.unpark_first_main().unwrap();
        assert_eq!(window_key, restored.window_key.get());
        let (_, picker) =
            crate::adapters::ui::popup::kinds::file_handler_picker::open_pickers(&restored)
                .next()
                .unwrap();
        assert!(picker.run.is_none());
    }

    #[test]
    fn main_reopen_skips_parked_displays_and_preserves_their_view() {
        let mut reg = EngineRegistry::default();
        let mut display = test_engine(None).1;
        display.persistence.display = Some(crate::runtime::journaling::layout_stream::DisplayId(4));
        let d = open_window(&mut reg, wid(1), display);
        let m = open_window(&mut reg, wid(2), test_engine(Some(1)).1);
        reg.park(wid(1), test_engine(None).0);
        reg.park(wid(2), test_engine(None).0);
        assert_eq!(reg.unpark_first_main().unwrap().0, m);
        assert!(reg.unpark_engine(d).is_none());
        reg.attach_window(
            wid(3),
            m,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        assert!(reg.unpark_first_main().is_none());
        assert_eq!(reg.unpark_engine(d).unwrap().0, d);
        assert_relations_partition_sessions(&reg);
    }

    #[test]
    fn transitions_keep_every_engine_in_exactly_one_relation() {
        let mut reg = EngineRegistry::default();
        assert_relations_partition_sessions(&reg);

        let a = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let b = open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        assert_relations_partition_sessions(&reg);
        assert_eq!(slots(&reg), [1, 2]);

        // 최소화(macOS)는 모든 창을 park한다. engine은 registry에 남아 슬롯을 유지한다.
        assert_eq!(reg.park(wid(1), test_engine(None).0), Some(a));
        assert_eq!(reg.park(wid(2), test_engine(None).0), Some(b));
        assert_relations_partition_sessions(&reg);
        assert_eq!(reg.parked_count(), 2);
        assert_eq!(slots(&reg), [1, 2], "park는 슬롯 점유를 바꾸지 않는다");

        // 복원은 가장 먼저 보관한 engine을 받는다.
        assert_eq!(open_window(&mut reg, wid(3), test_engine(Some(9)).1), a);
        assert_relations_partition_sessions(&reg);
        assert_eq!(slots(&reg), [1, 2], "unpark는 새 engine을 만들지 않는다");

        // 임시 engine이 남아 있으면 unpark하지 않는다.
        let pending = reg
            .insert_pending(test_engine(Some(5)).1)
            .unwrap_or_else(|_| panic!("임시 engine 없음"));
        assert!(reg.unpark_first_main().is_none());
        assert!(reg.insert_pending(test_engine(None).1).is_err());
        assert_relations_partition_sessions(&reg);
        reg.attach_window(
            wid(4),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );

        // Retirement first removes the View relation; the process owner remains until release.
        assert_eq!(reg.begin_retiring_window(wid(3)), Some(a));
        assert!(reg.session_mut(a).is_some());
        reg.mark_retiring_release(a);
        let retired = reg.finish_retiring(a).expect("released owner");
        assert_eq!(retired.id, a);
        assert!(reg.begin_retiring_window(wid(3)).is_none());
        assert_relations_partition_sessions(&reg);
        assert_eq!(slots(&reg), [2, 5]);
        assert_eq!(reg.window_of(pending), Some(wid(4)));
        assert_eq!(reg.window_of(b), None, "parked engine은 창이 없다");
    }

    /// 종료 저장은 창 engine과 parked engine을 한 번씩 본다. 두 집합은 겹치지 않고 임시 engine은 없다.
    /// 루트 열거의 engine 합집합이 모든 세션이고, 한 engine은 한 루트에만 있으며 `root_of`가 열거와 같다.
    fn assert_every_engine_under_one_root(reg: &EngineRegistry, step: &str) {
        let mut seen = HashSet::new();
        for (root, session) in reg.roots() {
            match session {
                Some(session) => {
                    assert!(
                        seen.insert(session.id),
                        "{step}: {:?}가 두 루트에 있다",
                        session.id
                    );
                    assert_eq!(reg.root_of(session.id), Some(root), "{step}");
                }
                None => assert_eq!(root, RootId::Unreturned, "{step}"),
            }
        }
        let indexed: HashSet<EngineId> = reg.sessions.root_of.keys().copied().collect();
        assert_eq!(seen, indexed, "{step}: root_of와 루트 열거가 다르다");
        let sessions: HashSet<EngineId> = reg.session_ids().collect();
        assert_eq!(seen, sessions, "{step}");
    }

    /// 모든 루트의 모든 workspace·pane·surface 노드의 경로 끝이 그 engine을 소유한 루트다.
    fn assert_every_workspace_path_ends_at_its_root(reg: &EngineRegistry, step: &str) {
        let mut checked = 0;
        for (root, session) in reg.roots() {
            let Some(session) = session else {
                continue;
            };
            let core = &session.core_state;
            let mut nodes = Vec::new();
            for workspace in &core.workspaces() {
                nodes.extend(core.node_of_workspace(workspace.id));
                for pane in workspace.pane_layout().all_pane_ids() {
                    nodes.extend(core.node_of_pane(pane));
                }
                for surface in workspace.all_surface_ids() {
                    nodes.extend(core.node_of_surface(surface));
                }
            }
            assert!(!nodes.is_empty(), "{step}: 시험 engine에 workspace가 없다");
            for node in nodes {
                let (path, end) = reg.path_to_root(session.id, node).expect("트리의 노드");
                assert!(
                    path.last().map(|node| node.kind()) == Some(tasty_core::NodeKind::Workspace),
                    "{step}: {node:?}"
                );
                assert_eq!(end, root, "{step}: {node:?}의 경로가 다른 루트에서 끝난다");
                checked += 1;
            }
        }
        assert!(
            checked > 0 || reg.roots().all(|(_, s)| s.is_none()),
            "{step}"
        );
    }

    /// 창 생성 → 보관 → 다시 열기 → 배정 전 → 철거 대기 → 철거 완료, 배정 전 실패, 닫은 창 보존을 밟으며
    /// 매 단계 `check`를 부른다.
    fn walk_transitions(check: impl Fn(&EngineRegistry, &str)) {
        let mut reg = EngineRegistry::default();
        check(&reg, "empty");
        let a = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let b = open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        check(&reg, "two windows");
        reg.park(wid(1), test_engine(None).0);
        check(&reg, "parked one");
        reg.park(wid(2), test_engine(None).0);
        check(&reg, "parked both");
        assert_eq!(open_window(&mut reg, wid(3), test_engine(None).1), a);
        check(&reg, "reopened");
        let pending = reg
            .insert_pending(test_engine(Some(5)).1)
            .unwrap_or_else(|_| panic!("임시 engine 없음"));
        check(&reg, "pending");
        assert!(reg.begin_retiring_pending(pending));
        check(&reg, "pending failed");
        assert_eq!(reg.begin_retiring_window(wid(3)), Some(a));
        check(&reg, "retiring window");
        reg.mark_retiring_release(a);
        check(&reg, "releasing");
        assert!(reg.finish_retiring(a).is_some());
        assert!(reg.finish_retiring(pending).is_some());
        check(&reg, "retired");
        assert_eq!(open_window(&mut reg, wid(4), test_engine(None).1), b);
        check(&reg, "reopened parked");
        assert_eq!(
            reg.preserve_closed_view(wid(4), Default::default()),
            Some(b)
        );
        check(&reg, "preserved close");
        assert!(reg.finish_retiring(b).is_some());
        check(&reg, "preserved close finished");
    }

    #[test]
    fn every_engine_sits_under_exactly_one_root_across_transitions() {
        walk_transitions(assert_every_engine_under_one_root);
    }

    #[test]
    fn every_workspace_path_ends_at_its_engine_root() {
        walk_transitions(|reg, step| {
            assert_every_engine_under_one_root(reg, step);
            assert_every_workspace_path_ends_at_its_root(reg, step);
        });
    }

    /// 세션이 루트 사이를 옮겨도 남은 세션끼리의 순회 순서는 바뀌지 않는다. 공유·가변 순회 순서는 같다.
    #[test]
    fn all_sessions_order_survives_transitions() {
        let before = std::cell::RefCell::new(Vec::<EngineId>::new());
        walk_transitions(|reg, step| {
            let now: Vec<EngineId> = reg.session_ids().collect();
            let kept: Vec<EngineId> = before
                .borrow()
                .iter()
                .copied()
                .filter(|id| now.contains(id))
                .collect();
            let common: Vec<EngineId> =
                now.iter().copied().filter(|id| kept.contains(id)).collect();
            assert_eq!(common, kept, "{step}");
            *before.borrow_mut() = now;
        });
        let mut reg = EngineRegistry::default();
        open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        let opened: Vec<EngineId> = reg.session_ids().collect();
        reg.park(wid(1), test_engine(None).0);
        let shared: Vec<EngineId> = reg.session_ids().collect();
        let exclusive: Vec<EngineId> = reg.all_sessions_mut().map(|s| s.id).collect();
        assert_eq!(shared, opened, "보관해도 순서가 같다");
        assert_eq!(exclusive, shared);
    }

    /// 창 세션이 있으면 먼저 오래된 세션이 parked여도 창 세션을 고른다. 창이 없으면 parked, 임시 순이다.
    #[test]
    fn child_graph_keeps_parked_windows_in_order_and_excludes_pending_engines() {
        let mut reg = EngineRegistry::default();
        let a = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let b = open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        reg.park(wid(1), test_engine(None).0);
        let _pending = reg
            .insert_pending(test_engine(Some(3)).1)
            .unwrap_or_else(|_| panic!("pending engine"));
        assert_eq!(
            reg.graph_sessions().map(|s| s.id).collect::<Vec<_>>(),
            vec![a, b]
        );
    }

    #[test]
    fn window_first_session_prefers_a_window_over_an_older_parked_session() {
        let mut reg = EngineRegistry::default();
        assert!(reg.window_first_session_mut().is_none());
        let a = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let b = open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        reg.park(wid(1), test_engine(None).0);
        let pick = |reg: &mut EngineRegistry| reg.window_first_session_mut().map(|s| s.id);
        assert_eq!(pick(&mut reg), Some(b), "창 b가 parked a보다 먼저다");
        reg.park(wid(2), test_engine(None).0);
        assert_eq!(
            pick(&mut reg),
            Some(a),
            "창이 없으면 parked 중 먼저 발급된 a"
        );
        let pending = reg
            .insert_pending(test_engine(Some(5)).1)
            .unwrap_or_else(|_| panic!("임시 engine 없음"));
        assert_eq!(pick(&mut reg), Some(a), "parked가 임시보다 먼저다");
        assert!(reg.begin_retiring_pending(pending));
        assert_eq!(pick(&mut reg), Some(a), "parked가 철거 대기보다 먼저다");
        assert!(reg.finish_retiring(pending).is_some());
        assert_eq!(open_window(&mut reg, wid(3), test_engine(None).1), a);
        assert_eq!(pick(&mut reg), Some(a), "다시 연 창 a");
    }

    #[test]
    fn a_parked_engine_is_found_by_its_workspace_as_a_number_or_as_text() {
        let mut reg = EngineRegistry::default();
        let id = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let workspace = reg
            .get(id)
            .and_then(|e| e.core.workspace_at(0))
            .expect("workspace")
            .id;
        let params = [
            serde_json::json!({ "workspace": workspace }),
            serde_json::json!({ "workspace": workspace.to_string() }),
        ];
        for params in &params {
            assert_eq!(
                reg.sessions.parked_with_workspace_target(params),
                None,
                "창에 있는 동안은 창 쪽이 찾는다: {params}"
            );
        }
        reg.park(wid(1), test_engine(None).0);
        for params in &params {
            assert_eq!(
                reg.sessions.parked_with_workspace_target(params),
                Some(id),
                "{params}"
            );
        }
        for other in [
            serde_json::json!({ "workspace": workspace + 1 }),
            serde_json::json!({ "workspace": "no-such" }),
            serde_json::json!({}),
        ] {
            assert_eq!(
                reg.sessions.parked_with_workspace_target(&other),
                None,
                "{other}"
            );
        }
    }

    #[test]
    fn quit_flush_targets_are_windows_and_parked_without_duplicates() {
        let mut reg = EngineRegistry::default();
        let a = open_window(&mut reg, wid(1), test_engine(Some(1)).1);
        let b = open_window(&mut reg, wid(2), test_engine(Some(2)).1);
        let c = open_window(&mut reg, wid(3), test_engine(Some(3)).1);
        reg.park(wid(2), test_engine(None).0);
        let r = reg.relation_ids();
        let targets: Vec<EngineId> = r.windows.iter().chain(r.parked.iter()).copied().collect();
        let unique: HashSet<EngineId> = targets.iter().copied().collect();
        assert_eq!(targets.len(), unique.len(), "같은 engine을 두 번 저장한다");
        assert_eq!(unique, HashSet::from([a, b, c]));
        assert!(r.pending.is_none());
    }
}
