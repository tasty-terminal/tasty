//! 탐색기 칸의 보조 버튼 클릭이 여는 메뉴. 실제 탐색기 surface 로 `draw_egui_panels` 를 돌고 그 프레임이
//! 세운 메뉴 요청(`pending_native_menu`)을 본다. 빈 영역 메뉴를 열지 않는 폴더의 판정은
//! `ExplorerView::opens_empty_area_menu` 다.

use egui::{Event, PointerButton, pos2, vec2};
use tasty_type_geometry::length::PhysicalPx;
use tasty_utils::local_path::LocalPathExt as _;

use crate::adapters::ui::surface::explorer::view::LoadState;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::{PendingNativeMenu, RequestContext};
use tasty_model::{ExplorerPanel, ExplorerTab, PhysicalRect};

const W: f32 = 800.0;
const H: f32 = 600.0;

fn pane_rects(pane: u32) -> Vec<(u32, PhysicalRect)> {
    vec![(
        pane,
        PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(W),
            height: PhysicalPx(H),
        },
    )]
}

/// 한 프레임 입력. `click` 이 있으면 그 자리에 보조 버튼 누름·뗌을 그 프레임에 넣는다.
fn input(click: Option<egui::Pos2>) -> egui::RawInput {
    let events = match click {
        Some(at) => {
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![Event::PointerMoved(at), button(true), button(false)]
        }
        None => Vec::new(),
    };
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(W, H))),
        events,
        ..Default::default()
    }
}

/// 한 프레임을 그린다. `click` 이 있으면 그 자리에 보조 버튼 누름·뗌을 그 프레임에 넣는다.
fn frame(
    ctx: &egui::Context,
    state: &mut RequestContext,
    session: &mut EngineSession,
    pane: u32,
    click: Option<egui::Pos2>,
) {
    let engine = session.borrow_mut();
    let read = engine.read();
    ctx.run_pass(input(click), |ctx| {
        crate::adapters::ui::draw_egui_panels(ctx, state, &read, &pane_rects(pane), 1.0);
    })
    .textures_delta
    .clear();
}

/// `at` 을 우클릭한 프레임이 세운 메뉴 요청.
fn right_click_at(
    ctx: &egui::Context,
    state: &mut RequestContext,
    session: &mut EngineSession,
    pane: u32,
    at: egui::Pos2,
) -> Option<PendingNativeMenu> {
    state.dialogs.pending_native_menu = None;
    frame(ctx, state, session, pane, Some(at));
    state.dialogs.pending_native_menu.take()
}

/// 칸 가운데(본문 상태 화면)를 우클릭한 프레임이 세운 메뉴 요청.
fn right_click(
    ctx: &egui::Context,
    state: &mut RequestContext,
    session: &mut EngineSession,
    pane: u32,
) -> Option<PendingNativeMenu> {
    right_click_at(ctx, state, session, pane, pos2(W / 2.0, H / 2.0))
}

fn set_state(state: &mut RequestContext, sid: u32, load: LoadState) {
    state
        .explorer_views
        .get_mut(sid)
        .expect("그린 탐색기에는 view 가 있다")
        .state = load;
}

fn panel_mut(session: &mut EngineSession, sid: u32) -> &mut ExplorerPanel {
    session
        .surface_object_mut(sid)
        .expect("탐색기 surface")
        .as_any_mut()
        .downcast_mut::<ExplorerPanel>()
        .expect("ExplorerPanel")
}

/// 실패 문구에 쓸 메뉴 요청 종류. `PendingNativeMenu` 는 `Debug` 가 없다.
fn kind(menu: &Option<PendingNativeMenu>) -> &'static str {
    match menu {
        None => "none",
        Some(PendingNativeMenu::Explorer { .. }) => "Explorer",
        Some(PendingNativeMenu::ExplorerFavorite { .. }) => "ExplorerFavorite",
        Some(PendingNativeMenu::Surface { .. }) => "Surface",
        Some(_) => "other",
    }
}

/// 빈 영역 메뉴 요청이면 그 폴더.
fn empty_area_cwd(menu: Option<PendingNativeMenu>, sid: u32) -> Option<std::path::PathBuf> {
    match menu {
        Some(PendingNativeMenu::Explorer {
            surface_id,
            paths,
            cwd,
            ..
        }) if surface_id == sid && paths.is_empty() => Some(cwd),
        other => panic!("빈 영역 탐색기 메뉴가 아니다: {}", kind(&other)),
    }
}

/// Given 권한 거부 폴더를 보이는 로컬 탐색기, When 상태 화면을 우클릭한다, Then 메뉴 요청이 없다.
/// 같은 칸이 읽은 폴더·불러오는 중·읽기 오류면 같은 클릭이 현재 폴더의 빈 영역 메뉴를 연다.
#[test]
fn a_permission_denied_folder_opens_no_menu_where_other_states_open_the_empty_area_menu() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &mut session, sid, None);

    for load in [
        LoadState::Ok,
        LoadState::Loading,
        LoadState::Error("boom".into()),
    ] {
        set_state(&mut state, sid, load.clone());
        let menu = right_click(&ctx, &mut state, &mut session, sid);
        assert_eq!(empty_area_cwd(menu, sid), Some(root.clone()), "{load:?}");
    }

    set_state(&mut state, sid, LoadState::NoPermission);
    let menu = right_click(&ctx, &mut state, &mut session, sid);
    assert!(
        menu.is_none(),
        "권한 거부 폴더에서 메뉴 요청: {}",
        kind(&menu)
    );
}

/// Given 탐색기 칸 하나, When 앞선 메뉴 생산자 없이 빈 슬롯으로 fallback 만 칸 가운데 우클릭을 처리한다,
/// Then 뷰가 아직 없거나 읽은 폴더·불러오는 중·읽기 오류면 그 칸 현재 폴더의 빈 영역 메뉴, 권한 거부면 메뉴가 없다.
/// 그린 프레임에서는 표면 전체 처리가 칸 전체에서 먼저 메뉴를 만들므로, fallback 의 판정은 여기서 따로 본다.
#[test]
fn the_fallback_alone_opens_the_empty_area_menu_unless_the_folder_is_permission_denied() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let ctx = tasty_egui_theme::new_context();
    let infos = [super::EguiPanelInfo {
        pane_id: sid,
        surface_id: Some(sid),
        logical_x: 0.0,
        logical_y: 0.0,
        logical_w: W,
        logical_h: H,
        explorer_cwd: Some(root.clone()),
        workflow_poll: None,
        webview_inset: [0.0; 3],
    }];
    let fallback = |state: &mut RequestContext| {
        state.dialogs.pending_native_menu = None;
        ctx.run_pass(input(Some(pos2(W / 2.0, H / 2.0))), |ctx| {
            super::emit_surface_menu_fallback(state, ctx, &infos);
        })
        .textures_delta
        .clear();
        state.dialogs.pending_native_menu.take()
    };

    assert!(
        state.explorer_views.get(sid).is_none(),
        "아직 그리지 않았다"
    );
    assert_eq!(
        empty_area_cwd(fallback(&mut state), sid),
        Some(root.clone()),
        "뷰가 없는 칸"
    );

    frame(&ctx, &mut state, &mut session, sid, None);
    for load in [
        LoadState::Ok,
        LoadState::Loading,
        LoadState::Error("boom".into()),
    ] {
        set_state(&mut state, sid, load.clone());
        assert_eq!(
            empty_area_cwd(fallback(&mut state), sid),
            Some(root.clone()),
            "{load:?}"
        );
    }

    set_state(&mut state, sid, LoadState::NoPermission);
    let menu = fallback(&mut state);
    assert!(
        menu.is_none(),
        "권한 거부 폴더에서 fallback 메뉴 요청: {}",
        kind(&menu)
    );
}

/// Given 권한 거부 폴더를 보이고 즐겨찾기 하나가 있는 탐색기, When 사이드바 세로줄을 위에서 아래로 우클릭한다,
/// Then 트리의 현재 폴더 행은 그 폴더 하나의 메뉴, 즐겨찾기 행은 즐겨찾기 메뉴를 그대로 연다.
#[test]
fn tree_rows_and_favorites_keep_their_menus_on_a_permission_denied_folder() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let favorite = root.join_local("fav");
    session.runtime.explorer_favorites = crate::core::shared_list::Replica::new(
        std::sync::Arc::new(crate::core::shared_list::SharedList::from(
            crate::core::explorer_favorites::ExplorerFavorites {
                items: vec![crate::core::explorer_favorites::ExplorerFavorite {
                    label: "fav".into(),
                    path: favorite.clone(),
                }],
            },
        )),
    );
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &mut session, sid, None);
    set_state(&mut state, sid, LoadState::NoPermission);

    let (mut tree_row, mut favorite_row) = (false, false);
    for y in (0..H as u32).step_by(2) {
        match right_click_at(&ctx, &mut state, &mut session, sid, pos2(20.0, y as f32)) {
            Some(PendingNativeMenu::Explorer {
                surface_id, paths, ..
            }) if surface_id == sid && paths == [root.clone()] => tree_row = true,
            Some(PendingNativeMenu::ExplorerFavorite {
                surface_id, path, ..
            }) if surface_id == sid && path == favorite => favorite_row = true,
            _ => {}
        }
    }
    assert!(tree_row, "트리의 현재 폴더 행 메뉴가 없다");
    assert!(favorite_row, "즐겨찾기 행 메뉴가 없다");
}

/// Given 내부 탭 A 가 권한 거부, B 가 읽은 폴더이고 B 를 보던 탭, When A 로 바꾼 첫 프레임에 우클릭한다,
/// Then 메뉴 요청이 없다. 판정은 그 프레임에 A 로 맞춘 뷰를 본다.
#[test]
fn the_first_frame_on_a_permission_denied_inner_tab_opens_no_menu() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let other = root.join_local("other");
    *panel_mut(&mut session, sid) = ExplorerPanel::from_tabs(
        sid,
        vec![
            ExplorerTab::new(root.clone()),
            ExplorerTab::new(other.clone()),
        ],
        0,
    );
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &mut session, sid, None);
    set_state(&mut state, sid, LoadState::NoPermission);

    panel_mut(&mut session, sid).active = 1;
    frame(&ctx, &mut state, &mut session, sid, None);
    set_state(&mut state, sid, LoadState::Ok);
    let menu = right_click(&ctx, &mut state, &mut session, sid);
    assert_eq!(empty_area_cwd(menu, sid), Some(other), "B 는 읽은 폴더");

    panel_mut(&mut session, sid).active = 0;
    let menu = right_click(&ctx, &mut state, &mut session, sid);
    assert!(
        menu.is_none(),
        "A 로 바꾼 첫 프레임의 메뉴 요청: {}",
        kind(&menu)
    );
}

/// Given mirror 탐색기의 목록 요청이 `permission denied` 로 실패했다, When 우클릭한다, Then 메뉴 요청이 없다.
/// 같은 요청이 성공했으면 빈 영역 메뉴다.
#[test]
fn a_mirror_folder_the_server_refused_opens_no_menu() {
    for refused in [false, true] {
        let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(true);
        let ctx = tasty_egui_theme::new_context();
        frame(&ctx, &mut state, &mut session, sid, None);
        let request_id = state
            .take_pending_intents()
            .into_iter()
            .find_map(|intent| match intent.body {
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::ListDirectory { request, .. },
                ) => Some(request.request_id),
                _ => None,
            })
            .expect("mirror 탐색기가 목록을 요청했다");
        let result = if refused {
            Err("permission denied".to_string())
        } else {
            Ok((Vec::new(), None))
        };
        {
            let engine = session.borrow_mut();
            let read = engine.read();
            let panel = read
                .find_surface_by_id(sid)
                .and_then(|surface| surface.explorer())
                .expect("탐색기 패널");
            assert!(
                state
                    .explorer_views
                    .apply_remote_list_dir_result(sid, request_id, panel, result)
            );
        }

        let menu = right_click(&ctx, &mut state, &mut session, sid);
        if refused {
            assert!(
                menu.is_none(),
                "권한 거부 mirror 폴더의 메뉴 요청: {}",
                kind(&menu)
            );
        } else {
            assert_eq!(empty_area_cwd(menu, sid), Some(root));
        }
    }
}

/// Given 탐색기가 아닌 비터미널 칸, When 우클릭한다, Then fallback 은 일반 surface 메뉴를 연다.
#[test]
fn a_non_explorer_surface_falls_back_to_the_surface_menu() {
    use tasty_core::DomainEvent as E;
    let id = 700_101;
    let model = crate::state::tests::test_model(vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id,
            name: "Empty".into(),
            category: 0,
            index: 0,
            pane: id,
        },
        E::TabCreated {
            id,
            pane: id,
            index: 0,
            name: "Empty".into(),
            surface: tasty_core::SurfaceSpec {
                id,
                kind: "empty".into(),
                data: None,
            },
        },
    ]);
    let (mut state, mut session) = crate::state::tests::test_state_from_model(model);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &mut session, id, None);
    let menu = right_click(&ctx, &mut state, &mut session, id);
    assert!(
        matches!(menu, Some(PendingNativeMenu::Surface { surface_id, .. }) if surface_id == id),
        "{}",
        kind(&menu)
    );
}

#[test]
fn held_explorer_preview_paints_without_exposing_input_or_context_menus() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let ctx = tasty_egui_theme::new_context();
    let grant = session
        .live
        .occupancy
        .acquire_workspace(sid, &[], &[sid], 42)
        .unwrap()
        .granted_seq;
    assert!(session.live.summarizes(sid));
    assert!(right_click(&ctx, &mut state, &mut session, sid).is_none());
    assert!(state.explorer_views.get(sid).is_none());
    session.live.occupancy.set_readonly_view(sid, grant, true);
    assert!(!session.live.summarizes(sid));
    assert!(session.live.suppresses_body_input(sid));
    assert!(right_click(&ctx, &mut state, &mut session, sid).is_none());
    set_state(&mut state, sid, LoadState::Ok);
    assert!(right_click(&ctx, &mut state, &mut session, sid).is_none());
    assert!(state.surface_body_areas.is_empty());
    session.live.occupancy.set_readonly_view(sid, grant, false);
    assert!(session.live.summarizes(sid));
    session.live.occupancy.force_detach_workspace(sid).unwrap();
    assert_eq!(
        empty_area_cwd(right_click(&ctx, &mut state, &mut session, sid), sid),
        Some(root)
    );
}

/// Given 탐색기 칸 위에 뜬 팝업, When 팝업 위를 우클릭한다, Then 가려진 칸의 메뉴 요청이 없다. 팝업을 벗어난 자리를
/// 우클릭하면 그 칸의 메뉴가 열린다.
#[test]
fn a_right_click_on_a_popup_opens_no_menu_of_the_covered_explorer() {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
    let ctx = tasty_egui_theme::new_context();
    let covered = egui::Rect::from_center_size(pos2(W / 2.0, H / 2.0), vec2(200.0, 100.0));
    let mut run = |state: &mut RequestContext, click: Option<egui::Pos2>| {
        state.dialogs.pending_native_menu = None;
        let engine = session.borrow_mut();
        let read = engine.read();
        ctx.run_pass(input(click), |ctx| {
            crate::adapters::ui::draw_egui_panels(ctx, state, &read, &pane_rects(sid), 1.0);
            egui::Area::new(egui::Id::unique("covering_popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(covered.min)
                .show(ctx, |ui| {
                    ui.allocate_response(covered.size(), egui::Sense::click())
                });
        })
        .textures_delta
        .clear();
        state.dialogs.pending_native_menu.take()
    };
    run(&mut state, None);
    run(&mut state, None);
    set_state(&mut state, sid, LoadState::Ok);
    let menu = run(&mut state, Some(covered.center()));
    assert!(menu.is_none(), "covered: {}", kind(&menu));
    let beside = covered.center_bottom() + vec2(0.0, 60.0);
    let menu = run(&mut state, Some(beside));
    assert_eq!(empty_area_cwd(menu, sid), Some(root));
}
