use super::*;
use crate::app::dispatch::host_events::{
    compositions_living_elsewhere, observe_window_focus, take_current_host_events,
};
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::MainViewState;

const SID: u32 = 1;
const HERE: ImeRoute = ImeRoute::To(InputDestination::Terminal(SID));

#[derive(Debug, PartialEq)]
pub(crate) enum Seen {
    Start(u32),
    End(u32),
}

fn seen(out: &mut Vec<PendingHostEvent>) -> Vec<Seen> {
    std::mem::take(out)
        .into_iter()
        .map(|event| match event {
            PendingHostEvent::ImeCompositionStart { surface_id } => Seen::Start(surface_id),
            PendingHostEvent::ImeCompositionEnd { surface_id } => Seen::End(surface_id),
            other => panic!("unexpected event {other:?}"),
        })
        .collect()
}

fn preedit(text: &str) -> Ime {
    assert!(!text.is_empty());
    Ime::Preedit(text.into(), Some((text.len(), text.len())))
}

/// 조합을 유지한 채 표시만 지운다.
fn blank_held() -> Ime {
    Ime::Preedit(String::new(), Some((0, 0)))
}

/// 조합이 끝났다.
fn blank_done() -> Ime {
    Ime::Preedit(String::new(), None)
}

fn commit(text: &str) -> Ime {
    Ime::Commit(text.into())
}

fn feed(
    events: &mut CompositionEvents,
    session: &EngineSession,
    steps: &[(ImeRoute, Ime)],
) -> Vec<Seen> {
    feed_on(false, events, session, steps)
}

fn feed_on(
    wayland: bool,
    events: &mut CompositionEvents,
    session: &EngineSession,
    steps: &[(ImeRoute, Ime)],
) -> Vec<Seen> {
    let mut out = Vec::new();
    for (route, event) in steps {
        events.observe(&session.read(), *route, event, wayland, &mut out);
    }
    seen(&mut out)
}

/// 창이 받은 것처럼 `to`에서 조합을 시작한다.
pub(crate) fn compose(state: &mut MainViewState, engine: &EngineRead<'_>, to: InputDestination) {
    receive(state, engine, to, &preedit("ㅎ"));
}

/// `to`에 글자를 확정한다.
pub(crate) fn commit_to(state: &mut MainViewState, engine: &EngineRead<'_>, to: InputDestination) {
    receive(state, engine, to, &commit("하"));
}

/// 입력기가 떠난 조합에 뒤늦게 보낼 수 있는 사건을 모두 `to`로 보낸다.
pub(crate) fn finish_late(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    to: InputDestination,
) {
    for event in [blank_held(), blank_done(), commit("하"), Ime::Disabled] {
        receive(state, engine, to, &event);
    }
}

fn receive(state: &mut MainViewState, engine: &EngineRead<'_>, to: InputDestination, event: &Ime) {
    let out = &mut state.pending_host_events;
    state
        .ime_composition
        .observe(engine, ImeRoute::To(to), event, false, out);
}

/// App이 창마다 도는 감지 단계와 발행을 한 번 돌려 나간 조합 이벤트만 꺼낸다.
pub(crate) fn told(state: &mut MainViewState, engine: &mut EngineMut<'_>) -> Vec<Seen> {
    observe_window_focus(state, engine);
    let mut events = take_current_host_events(engine);
    events.retain(|event| {
        matches!(
            event,
            PendingHostEvent::ImeCompositionStart { .. }
                | PendingHostEvent::ImeCompositionEnd { .. }
        )
    });
    seen(&mut events)
}

/// 조합 하나는 중간 변경과 관계없이 시작 한 번과 끝 한 번이다. 조합 없이 온 확정은 조합이 아니다.
#[test]
fn one_composition_starts_and_ends_once() {
    let (_state, session) = crate::state::tests::test_state();
    let mut events = CompositionEvents::default();
    let steps = [
        (HERE, Ime::Enabled),
        (HERE, preedit("ㅎ")),
        (HERE, preedit("하")),
        (HERE, preedit("한")),
        (HERE, blank_done()),
        (HERE, commit("한")),
        (HERE, blank_done()),
        (HERE, commit("。")),
    ];
    assert_eq!(
        feed(&mut events, &session, &steps),
        [Seen::Start(SID), Seen::End(SID)]
    );
    // 조합을 비우면 다음 사건이 없어도 끝난다.
    let steps = [(HERE, preedit("ㄴ")), (HERE, blank_done())];
    assert_eq!(
        feed(&mut events, &session, &steps),
        [Seen::Start(SID), Seen::End(SID)]
    );
    // 빈 Preedit 없이 바로 확정해도 끝난다.
    let steps = [(HERE, preedit("ㄱ")), (HERE, commit("ㄱ"))];
    assert_eq!(
        feed(&mut events, &session, &steps),
        [Seen::Start(SID), Seen::End(SID)]
    );
}

/// X11과 Windows에서는 표시만 지운 빈 Preedit 뒤에도 조합이 이어지고, 끝을 알린 빈 Preedit이나 확정에서 끝난다.
/// 표시를 지운 조합도 입력기가 꺼지거나 갈래가 바뀌면 끝난다.
#[test]
fn a_blank_preedit_ends_the_composition_only_when_it_says_so() {
    let (_state, session) = crate::state::tests::test_state();
    let mut events = CompositionEvents::default();
    let once = [Seen::Start(SID), Seen::End(SID)];
    for last in [blank_done(), commit("하"), Ime::Disabled] {
        assert_eq!(feed(&mut events, &session, &[(HERE, blank_held())]), []);
        let steps = [
            (HERE, preedit("ㅎ")),
            (HERE, blank_held()),
            (HERE, preedit("하")),
            (HERE, blank_held()),
        ];
        assert_eq!(
            feed(&mut events, &session, &steps),
            [Seen::Start(SID)],
            "{last:?}"
        );
        assert_eq!(
            feed(&mut events, &session, &[(HERE, last.clone())]),
            [Seen::End(SID)],
            "{last:?}"
        );
    }
    let steps = [(HERE, preedit("ㅎ")), (ImeRoute::Dropped, blank_held())];
    assert_eq!(feed(&mut events, &session, &steps), once);
}

/// Wayland에서는 빈 Preedit 뒤에 끝을 알리는 사건이 오지 않으므로 어느 모양이든 바로 끝낸다.
#[test]
fn any_blank_preedit_ends_the_composition_on_wayland() {
    let (_state, session) = crate::state::tests::test_state();
    let mut events = CompositionEvents::default();
    for blank in [blank_held(), blank_done()] {
        let steps = [(HERE, preedit("ㅎ")), (HERE, blank)];
        assert_eq!(
            feed_on(true, &mut events, &session, &steps),
            [Seen::Start(SID), Seen::End(SID)]
        );
    }
}

/// 조합 중에 창을 보관하면 보관된 동안 끝이 한 번 나가고, 다시 연 창의 다음 조합은 새로 시작한다.
#[test]
fn parking_a_window_ends_its_composition() {
    use crate::app::engine_registry::EngineRegistry;
    let (mut state, session) = crate::state::tests::test_state();
    let surface = session
        .read()
        .workspace_at(0)
        .expect("workspace")
        .all_surface_ids()[0];
    let to = InputDestination::Terminal(surface);
    let mut registry = EngineRegistry::default();
    let id = registry
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("no pending engine"));
    let window = winit::window::WindowId::from(7u64);
    registry.attach_window(window, id, state.window_focus.clone());
    {
        let mut engine = registry.get_mut(id).expect("attached");
        compose(&mut state, &engine.read(), to);
        assert_eq!(told(&mut state, &mut engine), [Seen::Start(surface)]);
    }
    registry.park(window, state).expect("parked");
    {
        let (state, mut engine) = registry.parked_session_mut(id).expect("parked");
        assert_eq!(told(state, &mut engine), [Seen::End(surface)]);
        assert_eq!(told(state, &mut engine), []);
    }
    let (id, mut state) = registry.unpark_first_main().expect("unparked");
    let again = winit::window::WindowId::from(8u64);
    registry.attach_window(again, id, state.window_focus.clone());
    let mut engine = registry.get_mut(id).expect("attached again");
    compose(&mut state, &engine.read(), to);
    assert_eq!(told(&mut state, &mut engine), [Seen::Start(surface)]);
}

/// 입력기를 끄면 다음 사건이 없어도 끝난다. 다시 켠 뒤 조합 없이 온 확정은 앞 조합의 끝이 아니다.
#[test]
fn turning_the_input_method_off_ends_the_composition_at_once() {
    let (_state, session) = crate::state::tests::test_state();
    let mut events = CompositionEvents::default();
    let steps = [(HERE, preedit("ㅎ")), (HERE, Ime::Disabled)];
    assert_eq!(
        feed(&mut events, &session, &steps),
        [Seen::Start(SID), Seen::End(SID)]
    );
    let steps = [
        (HERE, Ime::Enabled),
        (HERE, blank_done()),
        (HERE, commit("한")),
    ];
    assert_eq!(feed(&mut events, &session, &steps), []);
}

/// 팝업·입력칸이 받는 조합은 알리지 않고, 조합 중에 갈래가 바뀌면 끝낸다.
#[test]
fn compositions_outside_surfaces_are_silent() {
    let (_state, session) = crate::state::tests::test_state();
    let mut events = CompositionEvents::default();
    for route in [
        ImeRoute::Egui,
        ImeRoute::Closed,
        ImeRoute::Dropped,
        ImeRoute::To(InputDestination::Overlay),
        ImeRoute::To(InputDestination::Other(None)),
    ] {
        let steps = [(route, preedit("비")), (route, commit("비밀"))];
        assert_eq!(feed(&mut events, &session, &steps), [], "{route:?}");
        let steps = [(HERE, preedit("ㅎ")), (route, preedit("비"))];
        assert_eq!(
            feed(&mut events, &session, &steps),
            [Seen::Start(SID), Seen::End(SID)],
            "{route:?}"
        );
    }
}

/// 터미널도 mesh도 아닌 surface 가운데 플러그인 WebView만 대상이고 호스트 surface는 아니다.
#[test]
fn only_plugin_surfaces_among_the_others_are_told() {
    let (_state, mut session) = crate::state::tests::two_pane_fixture();
    session.install_surface_object(
        101,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            101,
            "html",
            "com.tasty.html".into(),
            "html".into(),
        )),
    );
    session.install_surface_object(201, Box::new(crate::model::EmptySurface::new(201)));
    let mut events = CompositionEvents::default();
    for (surface, told) in [(101, vec![Seen::Start(101), Seen::End(101)]), (201, vec![])] {
        let to = ImeRoute::To(InputDestination::Other(Some(surface)));
        let steps = [(to, preedit("ㅎ")), (to, commit("하"))];
        assert_eq!(feed(&mut events, &session, &steps), told, "{surface}");
    }
}

/// 조합 중인 surface가 다른 engine으로 옮겨 가면 이 창의 조합이 끝나고, 옮겨 간 surface의 끝은 버려지지 않는다.
/// 어느 engine에도 없으면 닫힌 것이므로 끝을 내지 않는다.
#[test]
fn a_composition_on_a_moved_surface_still_ends() {
    let (mut state, mut here) = crate::state::tests::test_state();
    let (_other_state, elsewhere) = crate::state::tests::two_pane_fixture();
    for (surface, lives) in [(201, true), (9_999, false)] {
        assert!(!here.core_state.has_surface(surface));
        let to = InputDestination::Terminal(surface);
        compose(&mut state, &here.read(), to);
        assert_eq!(seen(&mut state.pending_host_events), [Seen::Start(surface)]);

        observe_window_focus(&mut state, &mut here.borrow_mut());
        for (engine, moved) in compositions_living_elsewhere(|| [&here, &elsewhere].into_iter()) {
            assert_eq!(engine, here.id);
            here.runtime.departed_surfaces.push(moved);
        }
        let ended = if lives {
            vec![Seen::End(surface)]
        } else {
            vec![]
        };
        assert_eq!(told(&mut state, &mut here.borrow_mut()), ended, "{surface}");
        // 한 번 끝난 조합은 다시 끝나지 않는다.
        assert_eq!(told(&mut state, &mut here.borrow_mut()), []);
    }
}
