//! 모달을 제외한 MainView와 engine의 대상 자원을 찾는다.
//!
//! engine 세션은 모두 App의 [`EngineRegistry`] 안 루트(창·parked·임시 등) 하나가 소유한다.
//! 어느 루트에 있든 [`EngineId`]로 식별한다. engine만 다루는 순회는
//! [`EngineScan`]·[`EngineScanMut`]을 거친다. 창 View 작업이 함께 필요한 창 루프와
//! 창 ID로 고른 engine 접근은 `window_pairs`·`window_pair`로 MainView와 engine을 함께 빌린다.
//! engine 소유 구조가 바뀌면 이 두 타입과 [`engines_mut!`]를 함께 고친다.

use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use std::collections::{HashMap, HashSet};

use winit::window::WindowId;

use crate::app::App;
use crate::app::engine_registry::{EngineRegistry, ResolvedRoot, SplitById};
use crate::core::layout_persistence::LayoutSlotId;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::MainViewState;
use crate::view;
use crate::view::main::MainView;

type ViewMap = HashMap<WindowId, Box<dyn view::ui::View>>;

/// App의 View·engine 필드만 가변으로 빌린다.
/// `&mut self` 메서드와 달리 같은 함수에서 `self.services` 같은 다른 필드를 함께 빌릴 수 있다.
macro_rules! engines_mut {
    ($app:expr) => {
        $crate::app::window_access::EngineScanMut::from_fields(
            &mut $app.view.views,
            &mut $app.engines,
        )
    };
}
pub(crate) use engines_mut;

/// 창·parked·임시 engine을 읽기 전용으로 순회한다.
///
/// 방문 순서는 창(`views` 순회 순서) → parked(보관 순서) → 임시 engine이다.
/// 한 engine은 세 관계 중 한 곳에만 있으므로 [`all`](Self::all)은 각 engine을 정확히 한 번 방문한다.
/// 모달 View는 engine이 없어 건너뛴다.
#[derive(Clone, Copy)]
pub(crate) struct EngineScan<'a> {
    views: &'a ViewMap,
    engines: &'a EngineRegistry,
}

impl<'a> EngineScan<'a> {
    pub(crate) fn from_fields(views: &'a ViewMap, engines: &'a EngineRegistry) -> Self {
        Self { views, engines }
    }

    /// 창 engine과 그 창의 ID.
    pub(crate) fn windows(self) -> impl Iterator<Item = (WindowId, EngineRef<'a>)> {
        self.engines.windows_in(self.views.keys().copied())
    }

    /// 창 MainView와 그 engine.
    pub(crate) fn window_pairs(
        self,
    ) -> impl Iterator<Item = (WindowId, &'a MainView, EngineRef<'a>)> {
        let engines = self.engines;
        self.views.iter().filter_map(move |(wid, w)| {
            let main = w.as_main()?;
            engines.window_engine(*wid).map(|e| (*wid, main, e))
        })
    }

    /// 창 ID로 고른 MainView와 그 engine.
    pub(crate) fn window_pair(self, wid: WindowId) -> Option<(&'a MainView, EngineRef<'a>)> {
        let main = self.views.get(&wid)?.as_main()?;
        self.engines.window_engine(wid).map(|e| (main, e))
    }

    /// 창과 parked 항목의 MainViewState·engine 쌍. 창 → parked 순서다.
    pub(crate) fn sessions(self) -> impl Iterator<Item = (&'a MainViewState, EngineRef<'a>)> {
        self.window_pairs()
            .map(|(_, m, e)| (&m.state, e))
            .chain(self.parked_sessions())
    }

    pub(crate) fn parked(self) -> impl Iterator<Item = EngineRef<'a>> {
        self.engines.parked_engines().map(|(_, e)| e)
    }

    /// parked engine과 그 id. 보관 순서다.
    pub(crate) fn parked_with_ids(self) -> impl Iterator<Item = (EngineId, EngineRef<'a>)> {
        self.engines.parked_engines()
    }

    pub(crate) fn parked_sessions(
        self,
    ) -> impl Iterator<Item = (&'a MainViewState, EngineRef<'a>)> {
        self.engines.parked_sessions().map(|(_, s, e)| (s, e))
    }

    pub(crate) fn parked_count(self) -> usize {
        self.engines.parked_count()
    }

    /// 창에 배정되기 전의 임시 engine.
    pub(crate) fn pending(self) -> Option<EngineRef<'a>> {
        self.engines.pending()
    }

    /// 공개된 창 engine을 우선하고, 첫 부팅처럼 창이 없을 때만 임시 engine을 쓴다.
    pub(crate) fn primary(self) -> Option<EngineRef<'a>> {
        self.windows()
            .next()
            .map(|(_, engine)| engine)
            .or_else(|| self.pending())
    }

    /// 창 → parked 순서. 임시 engine은 제외한다.
    pub(crate) fn windowed_and_parked(self) -> impl Iterator<Item = EngineRef<'a>> {
        self.windows().map(|(_, e)| e).chain(self.parked())
    }

    /// 창 → parked → 임시 순서로 모든 engine을 한 번씩 방문한다.
    pub(crate) fn all(self) -> impl Iterator<Item = EngineRef<'a>> {
        self.windowed_and_parked().chain(self.pending())
    }
}

/// [`EngineScanMut`]이 한 번에 나눠 빌린 필드. engine 참조는 루트별로 한 번만 꺼낸다.
struct SplitMut<'a> {
    views: &'a mut ViewMap,
    windows: HashMap<WindowId, (EngineId, EngineMut<'a>)>,
    parked: Vec<(EngineId, &'a mut MainViewState, EngineMut<'a>)>,
    pending: Option<EngineMut<'a>>,
}

/// 창·parked·임시 engine을 가변으로 순회한다. 순서와 1회 방문 성질은 [`EngineScan`]과 같다.
/// 메서드는 핸들을 소비한다. 한 함수에서 여러 번 쓰려면 [`reborrow`](Self::reborrow)한다.
pub(crate) struct EngineScanMut<'a> {
    views: &'a mut ViewMap,
    engines: &'a mut EngineRegistry,
}

impl<'a> EngineScanMut<'a> {
    /// [`engines_mut!`]가 쓴다. 호출부에서 필드를 직접 넘기지 않는다.
    pub(crate) fn from_fields(views: &'a mut ViewMap, engines: &'a mut EngineRegistry) -> Self {
        Self { views, engines }
    }

    pub(crate) fn reborrow(&mut self) -> EngineScanMut<'_> {
        EngineScanMut {
            views: self.views,
            engines: self.engines,
        }
    }

    fn split(self) -> SplitMut<'a> {
        let SplitById {
            windows,
            parked,
            pending,
        } = self.engines.split_by_id();
        SplitMut {
            views: self.views,
            windows,
            parked,
            pending,
        }
    }

    /// 창 MainView와 그 engine. 창 순회 순서다.
    pub(crate) fn window_pairs(
        self,
    ) -> impl Iterator<Item = (WindowId, &'a mut MainView, EngineMut<'a>)> {
        let SplitMut {
            views, mut windows, ..
        } = self.split();
        views.iter_mut().filter_map(move |(wid, w)| {
            if !windows.contains_key(wid) {
                return None;
            }
            let main = w.as_main_mut()?;
            windows.remove(wid).map(|(_, e)| (*wid, main, e))
        })
    }

    /// [`window_pairs`](Self::window_pairs)에 engine id를 더한다. 사건을 engine 기준으로 되돌려 보낼 때 쓴다.
    pub(crate) fn window_entries(
        self,
    ) -> impl Iterator<Item = (EngineId, &'a mut MainView, EngineMut<'a>)> {
        let SplitMut {
            views, mut windows, ..
        } = self.split();
        views.iter_mut().filter_map(move |(wid, w)| {
            if !windows.contains_key(wid) {
                return None;
            }
            let main = w.as_main_mut()?;
            windows.remove(wid).map(|(id, e)| (id, main, e))
        })
    }

    /// 창 ID로 고른 MainView와 그 engine.
    pub(crate) fn window_pair(self, wid: WindowId) -> Option<(&'a mut MainView, EngineMut<'a>)> {
        let main = self.views.get_mut(&wid)?.as_main_mut()?;
        self.engines.window_engine_mut(wid).map(|e| (main, e))
    }

    /// 창과 parked 항목의 MainViewState·engine 쌍. 창 → parked 순서다.
    pub(crate) fn sessions(self) -> impl Iterator<Item = (&'a mut MainViewState, EngineMut<'a>)> {
        let SplitMut {
            views,
            mut windows,
            parked,
            ..
        } = self.split();
        let windowed: Vec<(&'a mut MainViewState, EngineMut<'a>)> = views
            .iter_mut()
            .filter_map(|(wid, w)| {
                if !windows.contains_key(wid) {
                    return None;
                }
                let main = w.as_main_mut()?;
                windows.remove(wid).map(|(_, e)| (&mut main.state, e))
            })
            .collect();
        windowed
            .into_iter()
            .chain(parked.into_iter().map(|(_, state, e)| (state, e)))
    }

    pub(crate) fn parked(self) -> impl Iterator<Item = EngineMut<'a>> {
        self.engines.parked_engines_mut()
    }

    /// parked 항목의 id·MainViewState·engine. id는 `DispatchSource::Engine`에 싣는 값이다.
    pub(crate) fn parked_sessions_with_ids(
        self,
    ) -> impl Iterator<Item = (EngineId, &'a mut MainViewState, EngineMut<'a>)> {
        self.engines.parked_sessions_mut()
    }

    /// parked 항목의 MainViewState·engine 쌍. 보관 순서다.
    pub(crate) fn parked_sessions(
        self,
    ) -> impl Iterator<Item = (&'a mut MainViewState, EngineMut<'a>)> {
        self.engines.parked_sessions_mut().map(|(_, s, e)| (s, e))
    }

    /// id로 parked 항목을 찾는다. 사이에 다른 항목을 보관하거나 꺼내도 같은 engine을 가리킨다.
    pub(crate) fn parked_session(
        self,
        id: EngineId,
    ) -> Option<(&'a mut MainViewState, EngineMut<'a>)> {
        self.engines.parked_session_mut(id)
    }

    /// 가장 먼저 보관한 parked 항목. 대상 없는 요청의 기본 engine이다. workflow workspace 의 engine 은
    /// 창이 없어도 늘 보관돼 있으므로 기본 engine 으로 고르지 않는다.
    pub(crate) fn first_parked_session(self) -> Option<(&'a mut MainViewState, EngineMut<'a>)> {
        self.parked_sessions()
            .find(|(_, engine)| !engine.persistence.is_workflow())
    }

    /// 요청 대상 자원을 가진 parked 항목. 창의 소유 판정과 같은 `engine_has_resource`를 쓴다.
    pub(crate) fn parked_session_with_resource(
        self,
        rid: crate::core::request_target::ResourceId,
    ) -> Option<(&'a mut MainViewState, EngineMut<'a>)> {
        self.parked_sessions()
            .find(|(_, e)| crate::core::request_target::engine_has_resource(&e.as_ref(), rid))
    }

    /// 창 → 임시 순서. parked engine은 제외한다.
    pub(crate) fn windows_and_pending(self) -> impl Iterator<Item = EngineMut<'a>> {
        let SplitMut {
            views,
            mut windows,
            pending,
            ..
        } = self.split();
        let views: &'a ViewMap = views;
        let windowed: Vec<EngineMut<'a>> = views
            .keys()
            .filter_map(|wid| windows.remove(wid).map(|(_, e)| e))
            .collect();
        windowed.into_iter().chain(pending)
    }

    /// 창 → parked 순서. 임시 engine은 제외한다.
    pub(crate) fn windowed_and_parked(self) -> impl Iterator<Item = EngineMut<'a>> {
        let SplitMut {
            views,
            mut windows,
            parked,
            ..
        } = self.split();
        let views: &'a ViewMap = views;
        let windowed: Vec<EngineMut<'a>> = views
            .keys()
            .filter_map(|wid| windows.remove(wid).map(|(_, e)| e))
            .collect();
        windowed
            .into_iter()
            .chain(parked.into_iter().map(|(_, _, e)| e))
    }

    /// 요청이 가리킨 engine과 그 MainViewState. 창이 있으면 그 창의 ViewBase도 준다.
    pub(crate) fn resolve(self, id: EngineId) -> Option<DispatchCtx<'a>> {
        match self.engines.resolve_root(id)? {
            ResolvedRoot::Window(wid, engine) => {
                let MainView { state, base, .. } = self.views.get_mut(&wid)?.as_main_mut()?;
                Some(DispatchCtx {
                    state,
                    engine,
                    view: Some(base),
                })
            }
            ResolvedRoot::Parked(state, engine) => Some(DispatchCtx {
                state,
                engine,
                view: None,
            }),
        }
    }

    /// 마지막 창을 닫거나 백그라운드로 보낼 때 창 관계를 parked로 바꾼다. 뒤에 붙인다.
    pub(crate) fn park(self, wid: WindowId, view_restore: MainViewState) -> Option<EngineId> {
        self.engines.park(wid, view_restore)
    }

    /// 새 창에 넘길 parked 항목을 가장 먼저 보관한 것부터 임시 관계로 옮긴다.
    pub(crate) fn unpark_first_main(self) -> Option<(EngineId, MainViewState)> {
        self.engines.unpark_first_main()
    }
}

/// [`EngineScanMut::resolve`]가 준 요청 대상. 창이 없는 parked engine이면 `view`가 없다.
pub(crate) struct DispatchCtx<'a> {
    pub(crate) state: &'a mut MainViewState,
    pub(crate) engine: EngineMut<'a>,
    pub(crate) view: Option<&'a mut view::ViewBase>,
}

impl App {
    pub(crate) fn engines(&self) -> EngineScan<'_> {
        EngineScan::from_fields(&self.view.views, &self.engines)
    }

    pub(crate) fn engines_mut(&mut self) -> EngineScanMut<'_> {
        engines_mut!(self)
    }

    /// 요청한 engine이 창에 있으면 그 창을 다시 그리게 한다. parked engine이면 아무것도 하지 않는다.
    pub(crate) fn mark_source_window_dirty(
        &mut self,
        source: crate::app::dispatch_domain::DispatchSource,
    ) {
        if let Some(wid) = self.engines.window_of(source.engine())
            && let Some(w) = self.view.views.get_mut(&wid)
        {
            w.mark_dirty();
        }
    }
}

impl App {
    pub(crate) fn focused_window(&self) -> Option<&view::main::MainView> {
        self.view
            .focused_view_id
            .and_then(|id| self.view.views.get(&id))
            .and_then(|w| w.as_main())
    }

    /// 포커스된 MainView와 그 engine.
    pub(crate) fn focused_pair(&self) -> Option<(&MainView, EngineRef<'_>)> {
        self.engines().window_pair(self.view.focused_view_id?)
    }

    pub(crate) fn focused_window_mut(&mut self) -> Option<&mut view::main::MainView> {
        self.view
            .focused_view_id
            .and_then(|id| self.view.views.get_mut(&id))
            .and_then(|w| w.as_main_mut())
    }

    /// 안내는 포커스가 모달에 있어도 다른 MainView에 표시할 수 있다. 포커스 창이 작업 공간 창이면 그 창, 아니면
    /// 첫 메인 창이다.
    pub(crate) fn notice_window_mut(&mut self) -> Option<&mut view::main::MainView> {
        let id = self.notice_window_id()?;
        self.view.views.get_mut(&id).and_then(|w| w.as_main_mut())
    }

    /// `notice_window_mut`의 대상 창 ID. 포커스 창은 engine이 붙은 작업 공간 창일 때만 쓴다.
    pub(crate) fn notice_window_id(&self) -> Option<WindowId> {
        let focused = self.focused_window().and(self.view.focused_view_id);
        view::main::role::focused_or_first_main(focused, &self.window_roles())
    }

    /// 창마다 역할(작업 공간 창이 아니면 `None`). 순서는 창 맵의 순회 순서다.
    pub(crate) fn window_roles(&self) -> Vec<(WindowId, Option<view::main::role::WindowRole>)> {
        self.view
            .views
            .iter()
            .map(|(id, w)| (*id, w.window_role()))
            .collect()
    }

    pub(crate) fn main_windows_iter_mut(
        &mut self,
    ) -> impl Iterator<Item = &mut view::main::MainView> {
        self.view.views.values_mut().filter_map(|w| w.as_main_mut())
    }

    /// 역할이 Main인 창 수. 디스플레이 윈도우는 세지 않는다.
    pub(crate) fn main_window_count(&self) -> usize {
        view::main::role::count_in(
            view::main::role::RoleScope::MainOnly,
            self.view.views.values().map(|w| w.window_role()),
        )
    }

    /// 작업 공간을 가진 창(메인·디스플레이) 수. 마지막 창 판정이 쓴다.
    pub(crate) fn workspace_window_count(&self) -> usize {
        view::main::role::count_in(
            view::main::role::RoleScope::Workspace,
            self.view.views.values().map(|w| w.window_role()),
        )
    }

    /// `target`을 닫은 뒤 남는 작업 공간 창 수. `target`과 함께 닫히는 창은 세지 않는다.
    pub(crate) fn remaining_workspace_windows_after_close(&self, target: WindowId) -> usize {
        view::main::role::remaining_after_close(
            &self.windows_closing_with(target),
            &self.window_roles(),
        )
    }

    /// `target`과, `target`을 닫으면 이어서 닫히는 창: 연결된 디스플레이 창과 닫히는 창이 주인인 플러그인 창.
    fn windows_closing_with(&self, target: WindowId) -> Vec<WindowId> {
        let mut closing = vec![target];
        let mut next = 0;
        while let Some(&window) = closing.get(next) {
            next += 1;
            let followers = self
                .linked_windows(window)
                .into_iter()
                .chain(self.plugin_windows.owned_by(window));
            for follower in followers {
                if !closing.contains(&follower) {
                    closing.push(follower);
                }
            }
        }
        closing
    }

    /// 닫기 요청(일반·halt)의 입구 판정. `target`이 창 맵에 없으면(이미 닫힌 창의 늦은 `CloseWindow`, IPC
    /// `window.close`가 먼저 지운 창) 셈을 하지 않고 요청을 버린다. 종료 흐름에도, 닫기 통지에도 가지 않는다.
    pub(crate) fn close_request_targets_an_open_window(&self, target: WindowId) -> bool {
        let open = self.view.views.contains_key(&target);
        if !open {
            tracing::debug!(window = ?target, "close request for a window that is already closed; ignored");
        }
        open
    }

    /// `target`을 닫아도 작업 공간 창이 남는지. 일반 닫기·halt 닫기는 남지 않으면 종료 흐름으로 가고, IPC 닫기는
    /// 거절한다.
    pub(crate) fn close_keeps_a_workspace_window(&self, target: WindowId) -> bool {
        self.remaining_workspace_windows_after_close(target) > 0
    }

    /// 새 engine이 공용 레지스트리·ID 발급기를 공유할 기존 engine을 찾는다. 창을 먼저, parked를 나중에 본다.
    pub(crate) fn any_main_engine(&self) -> Option<EngineRef<'_>> {
        self.engines().windowed_and_parked().next()
    }

    /// 점유를 별도로 관리하지 않고 살아 있는 engine의 슬롯을 모은다.
    /// 창에 등록되기 전 임시 engine도 포함해야 중복 배정을 피할 수 있다.
    /// 기록을 읽지 못한 슬롯도 점유로 세어 그 원본 위에 새 engine을 열지 않는다.
    pub(crate) fn occupied_layout_slots(&self) -> HashSet<LayoutSlotId> {
        let mut occupied = occupied_slots(self.engines());
        occupied.extend(self.engines.retiring_slots());
        occupied.extend(self.journal.damaged_layout_slots());
        occupied
    }

    /// 빈 슬롯을 고르기만 한다. engine이 만들어져야 실제 점유로 센다.
    pub(crate) fn claim_free_layout_slot(&self) -> LayoutSlotId {
        let mut slots = crate::core::layout_persistence::list_slots();
        slots.retain(|slot| !self.journal.layout_slot_retired(*slot));
        slots.extend(self.journal.known_layout_slots());
        slots.sort_unstable();
        slots.dedup();
        pick_free_slot(&slots, &self.occupied_layout_slots())
    }

    pub(crate) fn find_main_with_surface(&self, surface_id: u32) -> Option<WindowId> {
        self.engines()
            .windows()
            .find(|(_, e)| e.has_surface(surface_id))
            .map(|(wid, _)| wid)
    }

    pub(crate) fn find_main_with_workspace(&self, workspace_id: u32) -> Option<WindowId> {
        self.engines()
            .windows()
            .find(|(_, e)| e.has_workspace(workspace_id))
            .map(|(wid, _)| wid)
    }

    /// mirror workspace가 임시 engine, 창, parked engine 중 하나에 남아 있으면 세션을 유지한다.
    /// cleanup_mirror_workspace·mirror_output_host는 창과 parked만 찾으므로 이 함수의 범위가 더 넓다.
    /// mirror workspace가 임시 engine에만 있으면 세션은 유지되지만 정리와 출력 적용은 그 engine을 찾지 못한다.
    /// install_new_mirror는 실제 창에만 mirror를 만든다.
    /// parked 조회는 find_parked_with_workspace를 공유하지만 창 있는 engine의 순회는 별도다.
    /// 창과 parked의 범위가 세 경로에서 같은지 자동 비교하는 검사는 없어 함께 검토해야 한다.
    pub(crate) fn mirror_workspace_engine_alive(&self, workspace_id: u32) -> bool {
        let engines = self.engines();
        self.engines
            .pending_id()
            .and_then(|id| self.engines.get(id))
            .is_some_and(|e| e.core.has_workspace(workspace_id))
            || any_engine_has_workspace(
                engines.windows().map(|(_, e)| e.core),
                engines.parked_with_ids().map(|(id, e)| (id, e.core)),
                workspace_id,
            )
    }

    pub(crate) fn find_main_with_resource(
        &self,
        rid: crate::core::request_target::ResourceId,
    ) -> Option<WindowId> {
        self.engines
            .sessions
            .window_with_resource(self.view.views.keys().copied(), rid)
    }
}

/// 이름이 일치하는 창이 없으면 Ok(None), 하나면 해당 창, 여럿이면 Err다.
pub(super) fn find_workspace_by_name<'a>(
    windows: impl Iterator<Item = (WindowId, &'a crate::core::CoreState)>,
    target: &str,
) -> Result<Option<WindowId>, String> {
    let mut matches: Vec<WindowId> = Vec::new();
    for (wid, engine) in windows {
        if engine.workspaces().into_iter().any(|ws| ws.name == target) {
            matches.push(wid);
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches[0])),
        n => Err(format!(
            "workspace name '{target}' matches {n} windows, use --surface or a numeric --workspace ID instead"
        )),
    }
}

/// 창과 parked engine 양쪽을 확인한다. parked 조회는 mirror 적용·정리 경로와 공유한다.
fn any_engine_has_workspace<'a>(
    mut main: impl Iterator<Item = &'a crate::core::CoreState>,
    parked: impl IntoIterator<Item = (EngineId, &'a crate::core::CoreState)>,
    workspace_id: u32,
) -> bool {
    main.any(|e| e.has_workspace(workspace_id))
        || super::attach::attach_client::find_parked_with_workspace(parked, workspace_id).is_some()
}

/// 모든 engine의 슬롯을 모은다. 창·parked·임시 engine을 [`EngineScan::all`]로 한 번씩 본다.
fn occupied_slots(engines: EngineScan<'_>) -> HashSet<LayoutSlotId> {
    engines.all().filter_map(|e| e.persistence.slot).collect()
}

/// 저장된 레이아웃을 우선 복원하도록 오름차순 files의 첫 미점유 슬롯을 고른다.
/// 모두 점유 중이면 files와 occupied의 최댓값 다음 번호를 쓴다.
/// 아직 파일이 없는 engine의 슬롯도 중복 배정을 피하려고 포함하며, 둘 다 비었으면 1이다.
fn pick_free_slot(files: &[LayoutSlotId], occupied: &HashSet<LayoutSlotId>) -> LayoutSlotId {
    if let Some(free) = files.iter().find(|s| !occupied.contains(s)) {
        return *free;
    }
    let max = files
        .iter()
        .chain(occupied.iter())
        .copied()
        .max()
        .unwrap_or(0);
    max + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named_fixture(
        name: &str,
    ) -> (
        crate::state::RequestContext,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        use tasty_core::DomainEvent as E;
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1_000_000);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id,
                name: name.into(),
                category: 0,
                index: 0,
                pane: id,
            },
            E::TabCreated {
                id,
                pane: id,
                index: 0,
                name: "Terminal".into(),
                surface: tasty_core::SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            },
        ]))
    }
    fn engine_with_workspace_name(
        name: &str,
    ) -> crate::runtime::engine::engine_session::EngineSession {
        named_fixture(name).1
    }

    #[test]
    fn ambiguous_workspace_name_across_windows_returns_error() {
        let mut e1_session = engine_with_workspace_name("main");
        let e1 = e1_session.borrow_mut();
        let mut e2_session = engine_with_workspace_name("main");
        let e2 = e2_session.borrow_mut();
        let w1 = WindowId::from(1u64);
        let w2 = WindowId::from(2u64);

        let err = find_workspace_by_name([(w1, &*e1.core), (w2, &*e2.core)].into_iter(), "main")
            .expect_err("이름이 같은 창이 둘이면 Err여야 한다");
        assert!(
            err.contains("main"),
            "에러 메시지에 workspace 이름이 포함돼야 한다: {err}"
        );
        assert!(
            err.contains('2'),
            "에러 메시지에 매칭 개수가 포함돼야 한다: {err}"
        );
        assert!(
            err.contains("--workspace ID") && !err.contains("--workspace-id"),
            "에러 메시지는 추천 표기 --workspace 를 안내해야 한다: {err}"
        );
    }

    #[test]
    fn unique_workspace_name_still_resolves() {
        let mut e1_session = engine_with_workspace_name("main");
        let e1 = e1_session.borrow_mut();
        let mut e2_session = engine_with_workspace_name("other");
        let e2 = e2_session.borrow_mut();
        let w1 = WindowId::from(1u64);
        let w2 = WindowId::from(2u64);

        assert_eq!(
            find_workspace_by_name([(w1, &*e1.core), (w2, &*e2.core)].into_iter(), "other"),
            Ok(Some(w2))
        );
    }

    #[test]
    fn no_match_returns_ok_none() {
        let mut e1_session = engine_with_workspace_name("main");
        let e1 = e1_session.borrow_mut();
        let w1 = WindowId::from(1u64);

        assert_eq!(
            find_workspace_by_name([(w1, &*e1.core)].into_iter(), "nonexistent"),
            Ok(None)
        );
    }

    /// 이름 순서대로 park한 registry와 각 id.
    fn parked(names: &[&str]) -> (EngineRegistry, Vec<EngineId>) {
        let mut reg = EngineRegistry::default();
        let ids = names
            .iter()
            .map(|name| {
                let (state, engine_session) = named_fixture(name);
                reg.park_for_test(state, engine_session)
            })
            .collect();
        (reg, ids)
    }

    fn engine_mut(reg: &mut EngineRegistry, id: EngineId) -> EngineMut<'_> {
        reg.get_mut(id).expect("registry에 있는 engine")
    }

    fn parked_pairs(
        reg: &EngineRegistry,
    ) -> impl Iterator<Item = (EngineId, &crate::core::CoreState)> {
        reg.parked_sessions().map(|(id, _, e)| (id, e.core))
    }

    #[test]
    fn workspace_in_windowed_engine_is_not_orphaned() {
        let mut windowed_session = engine_with_workspace_name("mirror");
        let windowed = windowed_session.borrow_mut();
        let ws = windowed
            .workspace_at(0)
            .expect("workspace index is valid")
            .id;
        assert!(any_engine_has_workspace(
            [&*windowed.core].into_iter(),
            std::iter::empty(),
            ws
        ));
    }

    #[test]
    fn workspace_only_in_parked_engine_is_not_orphaned() {
        let (reg, ids) = parked(&["mirror"]);
        let ws = reg
            .get(ids[0])
            .expect("engine")
            .workspace_at(0)
            .expect("workspace index is valid")
            .id;
        assert!(any_engine_has_workspace(
            std::iter::empty(),
            parked_pairs(&reg),
            ws
        ));
    }

    #[test]
    fn workspace_in_later_parked_engine_is_not_orphaned() {
        let (reg, ids) = parked(&["first", "second"]);
        // 첫 engine과 겹치지 않는 ID를 두 번째 engine에만 만든다.
        let first = reg.get(ids[0]).unwrap().workspace_at(0).unwrap().id;
        let target = reg.get(ids[1]).unwrap().workspace_at(0).unwrap().id;
        assert_ne!(first, target);
        assert!(any_engine_has_workspace(
            std::iter::empty(),
            parked_pairs(&reg),
            target
        ));
    }

    #[test]
    fn workspace_in_no_engine_is_orphaned() {
        let mut windowed_session = engine_with_workspace_name("local");
        let windowed = windowed_session.borrow_mut();
        let (reg, ids) = parked(&["other"]);
        let missing = windowed
            .workspace_at(0)
            .expect("workspace index is valid")
            .id
            + reg
                .get(ids[0])
                .expect("engine")
                .workspace_at(0)
                .expect("workspace index is valid")
                .id
            + 1_000;
        assert!(!any_engine_has_workspace(
            [&*windowed.core].into_iter(),
            parked_pairs(&reg),
            missing
        ));
    }

    fn names<'a>(engines: impl Iterator<Item = EngineRef<'a>>) -> Vec<String> {
        engines
            .map(|e| {
                e.workspace_at(0)
                    .expect("workspace index is valid")
                    .name
                    .clone()
            })
            .collect()
    }

    fn with_pending(
        reg: &mut EngineRegistry,
        engine: crate::runtime::engine::engine_session::EngineSession,
    ) -> EngineId {
        reg.insert_pending(engine)
            .unwrap_or_else(|_| panic!("임시 engine이 이미 있다"))
    }

    #[test]
    fn scan_visits_parked_then_pending_once_each() {
        let (mut reg, _) = parked(&["p0", "p1"]);
        with_pending(&mut reg, engine_with_workspace_name("tmp"));
        let views = HashMap::new();
        let scan = EngineScan::from_fields(&views, &reg);
        assert_eq!(names(scan.all()), ["p0", "p1", "tmp"]);
        assert_eq!(names(scan.windowed_and_parked()), ["p0", "p1"]);
        assert_eq!(names(scan.parked()), ["p0", "p1"]);
        assert_eq!(scan.parked_count(), 2);
        assert_eq!(
            names(scan.primary().into_iter()),
            ["tmp"],
            "창이 없으면 임시 engine을 쓴다"
        );
    }

    #[test]
    fn scan_without_pending_has_no_primary() {
        let (reg, _) = parked(&["p0"]);
        let views = HashMap::new();
        let scan = EngineScan::from_fields(&views, &reg);
        assert!(scan.primary().is_none(), "primary는 parked를 보지 않는다");
        assert_eq!(names(scan.all()), ["p0"]);
    }

    #[test]
    fn occupied_slots_counts_each_engine_once() {
        let (mut reg, ids) = parked(&["p0", "p1"]);
        engine_mut(&mut reg, ids[0]).persistence.slot = Some(4);
        engine_mut(&mut reg, ids[1]).persistence.slot = Some(2);
        let mut pending_session = engine_with_workspace_name("tmp");
        let pending = pending_session.borrow_mut();
        pending.persistence.slot = Some(7);
        with_pending(&mut reg, pending_session);
        let views = HashMap::new();
        let scan = EngineScan::from_fields(&views, &reg);
        assert_eq!(occupied_slots(scan), slots(&[2, 4, 7]));
        assert_eq!(
            scan.all().filter(|e| e.persistence.slot.is_some()).count(),
            3,
            "슬롯을 가진 engine이 각각 한 번만 보인다"
        );
    }

    /// View가 없는 창 관계는 창 순회에 나오지 않는다. 창 순회는 View 목록이 정한다.
    #[test]
    fn window_relation_without_a_view_is_not_scanned() {
        let mut reg = EngineRegistry::default();
        let id = with_pending(&mut reg, engine_with_workspace_name("w"));
        reg.attach_window(
            WindowId::from(1u64),
            id,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        let views = HashMap::new();
        let scan = EngineScan::from_fields(&views, &reg);
        assert!(scan.windows().next().is_none());
        assert!(scan.all().next().is_none());
    }

    #[test]
    fn scan_mut_keeps_order_and_excludes_by_place() {
        let (mut reg, _) = parked(&["p0", "p1"]);
        with_pending(&mut reg, engine_with_workspace_name("tmp"));
        let mut views = HashMap::new();
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        let visit = |it: &mut dyn Iterator<Item = EngineMut<'_>>| -> Vec<String> {
            it.map(|e| {
                e.workspace_at(0)
                    .expect("workspace index is valid")
                    .name
                    .clone()
            })
            .collect()
        };
        assert_eq!(
            visit(&mut scan.reborrow().windowed_and_parked()),
            ["p0", "p1"]
        );
        assert_eq!(visit(&mut scan.reborrow().windows_and_pending()), ["tmp"]);
        assert_eq!(visit(&mut scan.reborrow().parked()), ["p0", "p1"]);
        let sessions: Vec<String> = scan
            .reborrow()
            .sessions()
            .map(|(_, e)| {
                e.workspace_at(0)
                    .expect("workspace index is valid")
                    .name
                    .clone()
            })
            .collect();
        assert_eq!(
            sessions,
            ["p0", "p1"],
            "sessions는 임시 engine을 넣지 않는다"
        );
        assert_eq!(
            scan.reborrow().windows_and_pending().next().map(|e| e
                .workspace_at(0)
                .expect("workspace index is valid")
                .name
                .clone()),
            Some("tmp".to_string())
        );
    }

    /// `resolve`는 parked 루트에는 View 없이 닿고, 창 루트는 그 창의 MainView가 있을 때만 닿는다.
    /// 임시·철거 대기 루트와 없는 id에는 닿지 않는다. (MainView를 가진 창 갈래는 창 View가 필요해
    /// 이 시험 밖이다.)
    #[test]
    fn resolve_reaches_only_window_and_parked_roots() {
        let (mut reg, ids) = parked(&["p0", "p1"]);
        let windowed = with_pending(&mut reg, engine_with_workspace_name("w"));
        reg.attach_window(
            WindowId::from(1u64),
            windowed,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        let retiring = with_pending(&mut reg, engine_with_workspace_name("r"));
        assert!(reg.begin_retiring_pending(retiring));
        let pending = with_pending(&mut reg, engine_with_workspace_name("tmp"));
        let gone = crate::runtime::engine::engine_session::EngineId::for_test();
        let mut views = HashMap::new();
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        let ctx = scan.reborrow().resolve(ids[1]).expect("parked 루트");
        assert!(ctx.view.is_none());
        assert_eq!(
            ctx.engine.workspace_at(0).map(|w| w.name.clone()),
            Some("p1".into())
        );
        assert!(
            scan.reborrow().resolve(windowed).is_none(),
            "창 View가 없는 창 루트"
        );
        assert!(scan.reborrow().resolve(pending).is_none(), "임시 루트");
        assert!(
            scan.reborrow().resolve(retiring).is_none(),
            "철거 대기 루트"
        );
        assert!(scan.reborrow().resolve(gone).is_none(), "없는 id");
    }

    #[test]
    fn park_appends_and_unpark_takes_the_oldest() {
        let (mut reg, ids) = parked(&["p0"]);
        let mut views = HashMap::new();
        let (state, engine_session) = named_fixture("p1");
        let p1 = with_pending(&mut reg, engine_session);
        let w = WindowId::from(1u64);
        reg.attach_window(
            w,
            p1,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        assert_eq!(scan.reborrow().park(w, state), Some(p1));
        let (first, _) = scan.reborrow().unpark_first_main().expect("보관한 항목");
        assert_eq!(first, ids[0]);
        assert!(
            scan.reborrow().unpark_first_main().is_none(),
            "임시 engine이 창에 붙기 전에는 다음 항목을 꺼내지 않는다"
        );
        reg.attach_window(
            WindowId::from(2u64),
            first,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        let (second, _) = scan.reborrow().unpark_first_main().expect("보관한 항목");
        assert_eq!(second, p1);
        reg.attach_window(
            WindowId::from(3u64),
            second,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        assert!(
            EngineScanMut::from_fields(&mut views, &mut reg)
                .unpark_first_main()
                .is_none()
        );
    }

    #[test]
    fn parked_session_lookups_find_the_engine_by_id() {
        let (mut reg, ids) = parked(&["p0", "p1"]);
        // 첫 항목과 겹치지 않는 ID를 두 번째 항목에만 둔다.
        let first = reg.get(ids[0]).unwrap().workspace_at(0).unwrap().id;
        let target = reg.get(ids[1]).unwrap().workspace_at(0).unwrap().id;
        assert_ne!(first, target);
        let mut other = EngineRegistry::default();
        let unknown = with_pending(&mut other, engine_with_workspace_name("x"));
        let mut views = HashMap::new();
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        let (_, e) = scan
            .reborrow()
            .parked_session(ids[1])
            .expect("두 번째 항목");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p1"
        );
        let (_, e) = scan.reborrow().first_parked_session().expect("첫 항목");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p0"
        );
        assert!(scan.reborrow().parked_session(unknown).is_none());
        let rid = crate::core::request_target::ResourceId {
            kind: crate::core::request_target::Kind::Workspace,
            id: u64::from(target),
        };
        let (_, e) = scan
            .parked_session_with_resource(rid)
            .expect("workspace를 가진 parked 항목");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p1"
        );
    }

    /// 보관 순서가 바뀌어도 id는 처음 가리킨 engine을 계속 가리킨다.
    #[test]
    fn engine_id_survives_park_and_unpark_of_other_engines() {
        let (mut reg, ids) = parked(&["p0", "p1"]);
        let mut views = HashMap::new();
        let (p0, view_restore) = EngineScanMut::from_fields(&mut views, &mut reg)
            .unpark_first_main()
            .expect("가장 먼저 보관한 항목");
        assert_eq!(p0, ids[0]);
        let (_, e) = EngineScanMut::from_fields(&mut views, &mut reg)
            .parked_session(ids[1])
            .expect("앞 항목을 꺼낸 뒤에도 같은 id로 찾는다");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p1"
        );

        let w = WindowId::from(1u64);
        reg.attach_window(
            w,
            p0,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
        let mut scan = EngineScanMut::from_fields(&mut views, &mut reg);
        scan.reborrow().park(w, view_restore);
        let (_, e) = scan
            .reborrow()
            .parked_session(p0)
            .expect("다시 보관한 engine은 원래 id를 유지한다");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p0"
        );
        let (_, e) = scan
            .reborrow()
            .parked_session(ids[1])
            .expect("뒤에 보관한 항목이 있어도 같은 engine");
        assert_eq!(
            e.workspace_at(0).expect("workspace index is valid").name,
            "p1"
        );
    }

    fn slots(v: &[LayoutSlotId]) -> HashSet<LayoutSlotId> {
        v.iter().copied().collect()
    }

    #[test]
    fn picks_lowest_free_slot() {
        assert_eq!(pick_free_slot(&[1, 2, 3], &slots(&[1])), 2);
    }

    #[test]
    fn allocates_new_slot_when_all_occupied() {
        assert_eq!(pick_free_slot(&[1, 2], &slots(&[1, 2])), 3);
    }

    #[test]
    fn starts_at_one_when_nothing_exists() {
        assert_eq!(pick_free_slot(&[], &slots(&[])), 1);
    }

    #[test]
    fn prefers_existing_slot_file_over_lower_unused_number() {
        assert_eq!(pick_free_slot(&[2, 3], &slots(&[])), 2);
    }

    #[test]
    fn new_slot_exceeds_both_files_and_occupancy() {
        assert_eq!(pick_free_slot(&[1, 2], &slots(&[1, 2, 5])), 6);
    }
}

// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(preset_shutdown_tests 와 같다).
#[cfg(all(test, target_os = "linux", feature = "gui"))]
#[path = "tests/window_access_role_tests.rs"]
pub(super) mod role_tests;
