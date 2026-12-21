//! 화면이 mirror로 바로 보내는 서피스 닫기(`Intent::ForwardMirror`)가 저장된 원격 행을 비울 때 확인을 거치는지
//! 실제 `App` dispatch로 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).

use crate::adapters::ui::popup::kinds::confirm_close_remote::{
    CONFIRM_CLOSE_REMOTE_POPUP_ID, CloseResend, PendingCloseRemote,
};
use crate::app::App;
use crate::app::attach::attach_client::workspace_close::SavedRowClose;
use crate::app::attach::auto_attach::test_rig::{ROW, app_with_saved_row, event_loop};
use crate::app::dispatch_domain::DispatchSource;
use crate::intent::{DispatchedIntent, Intent, UiIntent};
use crate::ipc::stream::StructuralOp;
use tasty_remote::client_session::SessionState;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 시험 장치의 행이 가진 유일한 surface.
const ROW_SURFACE: u32 = 9_003;
/// 화면이 넘기는 로컬 포커스 후보.
const CANDIDATES: [u32; 2] = [7, 8];

/// 연결된 저장 행을 둔 App. 행 engine 은 창 없이 park 해 확인 대화를 열 화면 상태를 갖는다.
fn connected_row(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> App {
    let mut app = app_with_saved_row(event_loop, Some(SessionState::Connected));
    let (state, _) = crate::state::tests::test_state();
    app.engines
        .park(winit::window::WindowId::from(u64::MAX - 2), state)
        .expect("the row's window is parked");
    app
}

fn row_engine(app: &App) -> crate::runtime::engine::engine_session::EngineId {
    app.saved_remote_row_engine(ROW).expect("the row engine")
}

fn forward(op: StructuralOp) -> Intent {
    Intent::ForwardMirror {
        op,
        close_focus_candidates: CANDIDATES.to_vec(),
    }
}

fn dispatch(app: &mut App, intent: DispatchedIntent) {
    let engine = row_engine(app);
    app.dispatch_domain_intent(DispatchSource::Engine(engine), intent)
        .expect("dispatched");
}

/// journal 에 들인 mirror 구조 요청(op, 포커스 후보).
fn forwarded(app: &App) -> Vec<(serde_json::Value, serde_json::Value)> {
    app.journal
        .pending_requests()
        .into_iter()
        .filter(|(method, _)| method == "intent.remote-structural")
        .map(|(_, params)| {
            (
                params["op"].clone(),
                params["close_focus_candidates"].clone(),
            )
        })
        .collect()
}

/// 행 engine 의 화면 상태가 연 원격 닫기 확인. 다른 요청은 버린다.
fn opened_confirm(app: &mut App) -> Option<PendingCloseRemote> {
    let engine = row_engine(app);
    let context = app.engines_mut().resolve(engine).expect("the parked row");
    context
        .state
        .take_pending_intents()
        .into_iter()
        .find_map(|intent| match intent.body {
            Intent::Ui(UiIntent::ReopenPopup(request))
                if request.id == CONFIRM_CLOSE_REMOTE_POPUP_ID =>
            {
                request.payload.peek(|payload| {
                    crate::adapters::ui::popup::kinds::confirm_close_remote::pending_of(payload)
                        .cloned()
                })
            }
            _ => None,
        })
}

fn close_surface() -> StructuralOp {
    StructuralOp::CloseSurface {
        surface_id: ROW_SURFACE,
    }
}

/// Given 연결된 저장 행의 마지막 surface, When 화면이 그 서피스 닫기를 보내면, Then 보내지 않고 확인을 연다.
/// 취소하면(확인을 버리면) 아무것도 보내지 않고 행의 트리도 그대로다. 확인하면 같은 요청이 같은 포커스
/// 후보와 함께 한 번 나간다.
#[test]
fn the_last_surface_close_of_a_saved_row_asks_before_it_is_sent() {
    alone!("the_last_surface_close_of_a_saved_row_asks_before_it_is_sent");
    let event_loop = event_loop();
    let mut app = connected_row(&event_loop);
    dispatch(
        &mut app,
        forward(close_surface()).from_user_menu("mirror.structural"),
    );
    assert!(
        forwarded(&app).is_empty(),
        "nothing is sent before the confirm"
    );
    let pending = opened_confirm(&mut app).expect("the confirm opens");
    assert_eq!(
        pending.close,
        SavedRowClose {
            row: ROW,
            last: true
        }
    );
    let CloseResend::Forward {
        op,
        close_focus_candidates,
    } = &pending.resend
    else {
        panic!(
            "the confirm holds the forwarded request: {:?}",
            pending.resend
        );
    };
    assert_eq!(op, &close_surface());
    assert_eq!(close_focus_candidates, &CANDIDATES);

    // 취소: 담아 둔 요청을 버린다.
    assert!(forwarded(&app).is_empty(), "a cancel sends nothing");
    let engine = row_engine(&app);
    assert!(
        app.engines
            .get(engine)
            .and_then(|session| session.core.find_workspace_index_for_surface(ROW_SURFACE))
            .is_some(),
        "the row keeps its surface"
    );

    // 확인: 이 팝업 출처로 다시 보낸 요청은 묻지 않고 한 번 나간다.
    let resend = {
        let context = app.engines_mut().resolve(engine).expect("the parked row");
        crate::adapters::ui::popup::kinds::confirm_close_remote::confirm(context.state, &pending);
        context.state.take_pending_intents()
    };
    assert_eq!(resend.len(), 1);
    for intent in resend {
        dispatch(&mut app, intent);
    }
    assert!(
        opened_confirm(&mut app).is_none(),
        "the resend is not asked again"
    );
    assert_eq!(
        forwarded(&app),
        [(
            serde_json::to_value(close_surface()).unwrap(),
            serde_json::json!(CANDIDATES)
        )]
    );
}

/// Given 연결된 저장 행, When 에이전트 출처로 마지막 서피스 닫기가 오거나, 화면이 탭·pane 닫기를 보내면,
/// Then 묻지 않고 그대로 보낸다. 탭·pane 닫기는 그 부모의 마지막이면 서버가 적용하지 않는다.
#[test]
fn agent_closes_and_forwarded_tab_or_pane_closes_are_sent_without_asking() {
    alone!("agent_closes_and_forwarded_tab_or_pane_closes_are_sent_without_asking");
    let event_loop = event_loop();
    let mut app = connected_row(&event_loop);
    dispatch(&mut app, forward(close_surface()).from_agent_ipc());
    for op in [
        StructuralOp::CloseTab {
            anchor_surface_id: ROW_SURFACE,
        },
        StructuralOp::ClosePane {
            anchor_surface_id: ROW_SURFACE,
        },
    ] {
        dispatch(&mut app, forward(op).from_user_menu("mirror.structural"));
    }
    assert!(opened_confirm(&mut app).is_none());
    assert_eq!(forwarded(&app).len(), 3);
}

/// Given 탭이 둘인 저장 행, When 화면이 한 탭의 서피스 닫기를 보내면, Then workspace 가 남으므로 묻지 않고
/// 보낸다.
#[test]
fn a_surface_close_that_leaves_another_tab_is_sent_without_asking() {
    alone!("a_surface_close_that_leaves_another_tab_is_sent_without_asking");
    const TWO_TABS: u32 = 9_400;
    let event_loop = event_loop();
    let mut app = connected_row(&event_loop);
    let mut row = crate::model::Workspace::new_with_terminal_marker(
        TWO_TABS,
        "remote two tabs".to_string(),
        TWO_TABS + 1,
        TWO_TABS + 2,
        TWO_TABS + 3,
    );
    row.mirror = true;
    row.remote_row = Some(crate::app::attach::auto_attach::test_rig::binding());
    let extra = crate::model::Pane::new_with_terminal_marker(1, TWO_TABS + 12, TWO_TABS + 13);
    let tab = extra.tabs.into_iter().next().expect("one tab");
    row.pane_layout_mut()
        .find_pane_mut(TWO_TABS + 1)
        .expect("the row's pane")
        .tabs
        .push(tab);
    let engine = row_engine(&app);
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(row);
    dispatch(
        &mut app,
        forward(StructuralOp::CloseSurface {
            surface_id: TWO_TABS + 3,
        })
        .from_user_menu("mirror.structural"),
    );
    assert!(opened_confirm(&mut app).is_none());
    assert_eq!(forwarded(&app).len(), 1);
}

/// 원격 구조 요청 가운데 원격 닫기 확인을 거쳐 다시 보낸 출처(마지막 surface 닫기로 분류할 것)의 수.
fn confirmed_forwards(app: &App) -> (usize, usize) {
    let origins: Vec<_> = app
        .journal
        .pending_intent_origins()
        .into_iter()
        .filter(|(method, _)| method == "intent.remote-structural")
        .map(|(_, origin)| {
            crate::adapters::ui::popup::kinds::confirm_close_remote::is_confirmed(&origin)
        })
        .collect();
    (
        origins.iter().filter(|confirmed| **confirmed).count(),
        origins.len(),
    )
}

/// Given 연결된 저장 행, When 확인에서 다시 보낸 마지막 서피스 닫기가 Domain 요청으로도 화면의 mirror
/// 요청으로도 오면, Then 둘 다 확인을 거친 출처로 journal 에 들어가 마지막 surface 닫기로 분류된다. 확인 없이
/// 나간 요청(에이전트 출처)은 그 출처가 아니다.
#[test]
fn both_confirmed_resends_reach_the_journal_as_confirmed() {
    alone!("both_confirmed_resends_reach_the_journal_as_confirmed");
    let event_loop = event_loop();
    let mut app = connected_row(&event_loop);
    dispatch(
        &mut app,
        crate::app::command::DomainIntent::CloseSurface {
            surface_id: ROW_SURFACE,
            presentation: None,
        }
        .from_user_menu(CONFIRM_CLOSE_REMOTE_POPUP_ID),
    );
    dispatch(
        &mut app,
        forward(close_surface()).from_user_menu(CONFIRM_CLOSE_REMOTE_POPUP_ID),
    );
    dispatch(&mut app, forward(close_surface()).from_agent_ipc());
    assert!(opened_confirm(&mut app).is_none());
    assert_eq!(confirmed_forwards(&app), (2, 3));
}
