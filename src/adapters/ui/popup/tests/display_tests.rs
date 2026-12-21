//! 좁은 범위 팝업의 접기·펼침 전이를 관리자 층에서 확인한다. L(surface 1)과 R(surface 2)을 나란히 둔다.

use super::super::*;
use super::PopupDisplay;
use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::layout_context::SurfaceOwner;
use crate::intent::OpenRequest;

const POP: PopupId = "display_test";
const CHILD: PopupId = "display_test_child";
const L: u32 = 1;
const R: u32 = 2;

fn screen() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))
}

/// R의 폭이 `r_width`인 배치. L이 나머지를 쓴다.
fn layout(r_width: f32) -> LayoutContext {
    let split = 800.0 - r_width;
    let l = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(split, 600.0));
    let r = egui::Rect::from_min_max(egui::pos2(split, 0.0), egui::pos2(800.0, 600.0));
    LayoutContext {
        active_workspace: 0,
        active_workspace_id: 1,
        pane_rects: vec![(10, l), (20, r)],
        surface_rects: vec![(L, l), (R, r)],
        active_tab_ids: vec![(10, 100), (20, 200)],
        workspace_rect: Some(screen()),
        surface_owners: vec![
            SurfaceOwner {
                surface: L,
                tab: 100,
                pane: 10,
            },
            SurfaceOwner {
                surface: R,
                tab: 200,
                pane: 20,
            },
        ],
        tab_content_rects: vec![(10, l), (20, r)],
    }
}

fn popup(id: PopupId, size: egui::Vec2, covers: bool, headless: bool) -> PopupState {
    let mut p = PopupState::new(id, "t", size, PopupScope::Window)
        .with_instances(PopupInstances::PerScopeTarget);
    p.arrange.fit = PopupFit::Collapse;
    p.look = p.look.covering(covers);
    p.declared_look = p.look;
    p.headless = headless;
    p
}

fn manager(covers: bool, headless: bool) -> PopupManager {
    let mut mgr = PopupManager::new();
    mgr.register(popup(POP, egui::vec2(300.0, 200.0), covers, headless));
    mgr.register(popup(CHILD, egui::vec2(260.0, 160.0), true, false));
    mgr
}

fn open_in_r(mgr: &mut PopupManager) -> PopupInstanceId {
    mgr.open_request(
        &OpenRequest::new(POP, PopupScope::Surface(R)).focused(),
        true,
    )
    .unwrap()
}

/// 한 프레임 그린다. 그린 콘텐츠의 id를 돌려준다.
fn frame(
    mgr: &mut PopupManager,
    ctx: &egui::Context,
    r_width: f32,
    events: Vec<egui::Event>,
) -> (Vec<PopupId>, PopupDrawResult) {
    let layout = layout(r_width);
    let raw = egui::RawInput {
        screen_rect: Some(screen()),
        events,
        ..Default::default()
    };
    let mut drawn = Vec::new();
    let mut result = None;
    ctx.run_pass(raw, |ctx| {
        result = Some(mgr.draw(ctx, &mut |cx, _| drawn.push(cx.id), Some(&layout), &[]));
    })
    .textures_delta
    .clear();
    (drawn, result.unwrap())
}

fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), button(true), button(false)]
}

fn display(mgr: &PopupManager, iid: PopupInstanceId) -> PopupDisplay {
    mgr.instance(iid).unwrap().display
}

/// 접힌 팝업의 보기 버튼을 누르고 한 프레임 더 돌려 펼친다.
fn press_show_button(mgr: &mut PopupManager, ctx: &egui::Context, iid: PopupInstanceId, w: f32) {
    let at = mgr
        .instance(iid)
        .unwrap()
        .collapsed_frame()
        .unwrap()
        .rect
        .center();
    // egui는 직전 프레임의 hover로 누름 대상을 정하므로 포인터를 먼저 옮긴다.
    frame(mgr, ctx, w, vec![egui::Event::PointerMoved(at)]);
    frame(mgr, ctx, w, click(at));
    frame(mgr, ctx, w, vec![]);
}

/// Given R이 팝업보다 좁을 때, When 그리면, Then 접혀 보기 버튼 프레임이 R 안에 있고 콘텐츠는 그리지 않는다.
/// When R을 넓히면, Then 다시 범위 안에 그대로 그린다.
#[test]
fn a_popup_wider_than_its_surface_collapses_and_returns_when_it_fits() {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    let (drawn, result) = frame(&mut mgr, &ctx, 200.0, vec![]);
    let frame_rect = mgr.instance(iid).unwrap().collapsed_frame().unwrap().rect;
    assert!(layout(200.0).surface_rects[1].1.contains_rect(frame_rect));
    assert!(drawn.is_empty(), "접힌 팝업은 콘텐츠를 그리지 않는다");
    assert_eq!(
        result.hit_rects.iter().map(|o| o.rect).collect::<Vec<_>>(),
        [frame_rect]
    );
    let (drawn, _) = frame(&mut mgr, &ctx, 500.0, vec![]);
    assert_eq!(display(&mgr, iid), PopupDisplay::Fits);
    assert_eq!(drawn, [POP]);
}

/// Given 접힌 팝업, When 보기 버튼을 누르면, Then 창 위로 펼쳐 배치 범위가 Window가 되고 창 전체를 덮으며
/// 포커스를 갖는다. 논리 범위는 R 그대로다. When R을 넓혀도 펼친 채다.
#[test]
fn the_show_button_expands_the_popup_over_the_window() {
    let mut mgr = manager(false, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    let p = mgr.instance(iid).unwrap();
    assert!(p.expanded() && mgr.is_instance_focused(iid));
    assert_eq!(p.placement_scope(), PopupScope::Window);
    assert_eq!(*p.scope(), PopupScope::Surface(R));
    let (drawn, result) = frame(&mut mgr, &ctx, 500.0, vec![]);
    assert!(mgr.instance(iid).unwrap().expanded());
    assert_eq!(drawn, [POP]);
    assert_eq!(
        result.covers.iter().map(|c| c.rect).collect::<Vec<_>>(),
        [screen()],
        "덮지 않는 팝업도 펼치면 창을 덮는다"
    );
    let rect = mgr.instance(iid).unwrap().popup_rect();
    let mut room = screen();
    room.min.y += crate::theme::theme().titlebar_height.value();
    assert_eq!(rect.center(), room.center());
}

/// Given 펼친 팝업, When Esc(다시 접기)를 하면, Then 닫히지 않고 포커스·인스턴스가 그대로이며 범위 판정으로
/// 돌아간다(좁으면 접힘, 넓으면 그대로).
#[test]
fn escape_folds_an_expanded_popup_back_without_closing_it() {
    for (width, collapsed) in [(200.0, true), (500.0, false)] {
        let mut mgr = manager(true, false);
        let iid = open_in_r(&mut mgr);
        let ctx = tasty_egui_theme::new_context();
        frame(&mut mgr, &ctx, 200.0, vec![]);
        press_show_button(&mut mgr, &ctx, iid, 200.0);
        assert!(mgr.refold(iid));
        let (_, result) = frame(&mut mgr, &ctx, width, vec![]);
        assert!(result.closed.is_empty());
        assert!(mgr.take_closed_queue().is_empty());
        let p = mgr.instance(iid).unwrap();
        assert!(p.open && mgr.is_instance_focused(iid));
        assert_eq!(p.collapsed(), collapsed, "{width}");
        assert!(!mgr.refold(iid), "펼치지 않은 팝업은 다시 접을 것이 없다");
    }
}

/// Given 펼친 팝업, When 제목줄의 접기 버튼을 누르면, Then 다시 접힌다.
#[test]
fn the_shrink_button_folds_the_popup_back() {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    frame(&mut mgr, &ctx, 200.0, vec![]);
    let shrink = mgr.instance(iid).unwrap().collapse_btn_rect().unwrap();
    let close = mgr.instance(iid).unwrap().close_btn_rect();
    assert!(shrink.max.x < close.min.x, "접기 버튼은 닫기 왼쪽이다");
    frame(&mut mgr, &ctx, 200.0, click(shrink.center()));
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// Given 키 주인인 접힌 팝업, When Enter를 누르면, Then 펼친다.
#[test]
fn enter_on_the_focused_show_button_expands() {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(mgr.instance(iid).unwrap().expanded());
}

/// Given 덮는 팝업이 R에서 접혀 있을 때, When R 범위 안·프레임 밖을 누르면, Then 그 팝업 것이다(덮음 유지).
/// When L을 누르면, Then 팝업은 그대로다.
#[test]
fn a_collapsed_covering_popup_still_covers_its_scope() {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    let (_, result) = frame(&mut mgr, &ctx, 200.0, vec![]);
    assert_eq!(
        result.covers.iter().map(|c| c.rect).collect::<Vec<_>>(),
        [layout(200.0).surface_rects[1].1]
    );
    let (_, result) = frame(&mut mgr, &ctx, 200.0, click(egui::pos2(100.0, 300.0)));
    assert!(!result.hovered);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// Given 덮는 팝업이 R에서 접혀 있을 때, When R에 불투명 모드 페이지가 보이면, Then 펼친 갈래처럼 scrim을
/// 칠하지 않는다. 페이지가 없으면 칠한다.
#[test]
fn a_collapsed_popup_skips_its_scrim_over_an_opaque_page_like_a_drawn_one() {
    let mut mgr = manager(true, false);
    open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    let r = layout(200.0).surface_rects[1].1;
    let (_, result) = frame(&mut mgr, &ctx, 200.0, vec![]);
    assert_eq!(result.overlay_targets.len(), 1);
    assert_eq!(result.overlay_targets[0].scrim, Some(r));
    tasty_egui_theme::overlay_edge::set_opaque_pages(&ctx, vec![r.shrink(10.0)]);
    let (_, result) = frame(&mut mgr, &ctx, 200.0, vec![]);
    assert_eq!(result.overlay_targets.len(), 1);
    assert_eq!(result.overlay_targets[0].scrim, None);
}

/// Given 아이콘 프레임보다 좁은 R에 접힌 팝업, When 그리면, Then 포인터 판정에 넘기는 상자는 R로 자른 버튼
/// 프레임이다. 그리지 않는 R 밖 부분은 L의 포인터를 막지 않는다.
#[test]
fn the_pointer_box_of_a_collapsed_popup_is_clipped_to_its_scope() {
    let mut mgr = manager(false, false);
    open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    let r = layout(20.0).surface_rects[1].1;
    let (_, result) = frame(&mut mgr, &ctx, 20.0, vec![]);
    assert_eq!(result.hit_rects.len(), 1);
    let hit = result.hit_rects[0].rect;
    assert!(r.contains_rect(hit), "{hit:?} in {r:?}");
    assert!(hit.width() < 38.0);
}

/// Given 아이콘 프레임보다 좁은 L(폭 0 포함)에 접힌 팝업과, 잘려 나간 프레임 자리에 놓인 다른 egui 버튼, When 그 자리를
/// 클릭하면, Then 아래 버튼이 눌린다. L 안의 프레임을 클릭하면 팝업이 펼쳐지고 아래 버튼은 눌리지 않는다.
#[test]
fn a_collapsed_popup_leaves_clicks_on_its_cut_off_part_to_the_widget_below() {
    for l_width in [20.0, 0.0] {
        let mut mgr = manager(false, false);
        let request = OpenRequest::new(POP, PopupScope::Surface(L)).focused();
        let iid = mgr.open_request(&request, true).unwrap();
        let ctx = tasty_egui_theme::new_context();
        let layout = layout(800.0 - l_width);
        let scope = layout.surface_rects[0].1;
        let mut click_at = |at: Option<egui::Pos2>| {
            let mut clicked = false;
            let mut run = |events| {
                let raw = egui::RawInput {
                    screen_rect: Some(screen()),
                    events,
                    ..Default::default()
                };
                ctx.run_pass(raw, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let below = ui.interact(
                                screen(),
                                egui::Id::unique("below"),
                                egui::Sense::click(),
                            );
                            clicked |= below.clicked();
                        })
                    });
                    mgr.draw(ctx, &mut |_, _| {}, Some(&layout), &[]);
                })
                .textures_delta
                .clear();
            };
            for _ in 0..3 {
                run(vec![]);
            }
            if let Some(at) = at {
                let events = click(at);
                run(vec![events[0].clone()]);
                run(vec![events[1].clone()]);
                run(vec![events[2].clone()]);
            }
            let popup = mgr.instance(iid).unwrap();
            (clicked, popup.expanded(), popup.collapsed_frame())
        };
        let (_, _, frame) = click_at(None);
        let frame = frame.expect("collapsed").rect;
        assert!(frame.max.x > scope.max.x + 2.0, "{frame:?} {scope:?}");
        let cut = egui::pos2((frame.max.x + scope.max.x) / 2.0, frame.center().y);
        let (below, expanded, _) = click_at(Some(cut));
        assert_eq!(
            (below, expanded),
            (true, false),
            "cut part, width {l_width}"
        );
        if l_width > 0.0 {
            let shown = frame.intersect(scope).center();
            let (below, expanded, _) = click_at(Some(shown));
            assert_eq!((below, expanded), (false, true), "shown part");
        }
    }
}

/// Given 자기 제목줄이 없는 팝업, When 펼치면, Then 접기 버튼만 담은 host 제목줄을 받아 그만큼 커진다.
#[test]
fn a_headless_popup_gets_a_host_bar_when_expanded() {
    let mut mgr = manager(true, true);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    let p = mgr.instance(iid).unwrap();
    assert!(p.has_title_bar());
    assert_eq!(p.collapse_btn_rect(), Some(p.close_btn_rect()));
    assert_eq!(p.size.y, 200.0 + title_bar_height().value());
}

/// Given 펼친 부모가 연 자식, Then 자식도 펼친다. When 자식에서 Esc를 하면, Then 묶음의 뿌리(부모)부터 접힌다.
#[test]
fn a_child_of_an_expanded_parent_expands_and_folds_with_it() {
    let mut mgr = manager(true, false);
    let parent = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, parent, 200.0);
    let child = mgr
        .open_request(
            &OpenRequest {
                parent: Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(parent)),
                ..OpenRequest::new(CHILD, PopupScope::Surface(R)).focused()
            },
            true,
        )
        .unwrap();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(child).unwrap().expanded());
    assert!(mgr.refold(child));
    let (_, drawn) = frame(&mut mgr, &ctx, 200.0, vec![]);
    let hidden = crate::adapters::ui::popup::key_input::focus::PopupNode::Host(child);
    assert!(mgr.instance(child).unwrap().box_rect().is_none());
    assert!(!drawn.covers.iter().chain(&drawn.hit_rects).any(|region| {
        region
            .live_owner(&mgr)
            .is_some_and(|(owner, _)| owner == hidden)
    }));
    assert!(mgr.instance(parent).unwrap().collapsed());
    assert!(mgr.instance(child).unwrap().collapsed());
    // 그리지 않는 자식은 키를 갖지 않는다. 키 주인은 보이는 부모 보기 버튼이다.
    assert!(!mgr.is_instance_focused(child));
    assert!(mgr.is_instance_focused(parent));
    assert_eq!(
        mgr.focused_dismissal_target().map(|(_, iid, _)| iid),
        Some(parent)
    );
}

/// Given 범위에 들어가는 부모가 연 큰 자식, Then 자식만 접힌다. When 자식을 펼쳤다 Esc를 하면, Then 자식만
/// 다시 접히고 부모는 그대로다(N1).
#[test]
fn a_child_too_big_for_a_fitting_parent_folds_alone() {
    let mut mgr = PopupManager::new();
    mgr.register(popup(POP, egui::vec2(150.0, 100.0), true, false));
    mgr.register(popup(CHILD, egui::vec2(300.0, 200.0), true, false));
    let parent = open_in_r(&mut mgr);
    let child = mgr
        .open_request(
            &OpenRequest {
                parent: Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(parent)),
                ..OpenRequest::new(CHILD, PopupScope::Surface(R)).focused()
            },
            true,
        )
        .unwrap();
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert_eq!(display(&mgr, parent), PopupDisplay::Fits);
    assert!(mgr.instance(child).unwrap().collapsed());
    press_show_button(&mut mgr, &ctx, child, 200.0);
    assert!(mgr.instance(child).unwrap().expanded());
    assert_eq!(display(&mgr, parent), PopupDisplay::Fits);
    assert!(mgr.refold(child));
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(child).unwrap().collapsed());
    assert_eq!(display(&mgr, parent), PopupDisplay::Fits);
}

/// Given 범위에 맞춰 줄이는 팝업(검색창)과 창 범위 팝업, Then 좁아도 접지 않는다.
#[test]
fn shrinking_and_window_popups_never_collapse() {
    let mut mgr = manager(true, false);
    mgr.get_mut(POP).expect("registered").arrange.fit = PopupFit::Shrink;
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert_eq!(display(&mgr, iid), PopupDisplay::Fits);

    let mut mgr = manager(true, false);
    let iid = mgr
        .open_request(&OpenRequest::new(POP, PopupScope::Window).focused(), true)
        .unwrap();
    let small = tasty_egui_theme::new_context();
    frame(&mut mgr, &small, 200.0, vec![]);
    assert_eq!(display(&mgr, iid), PopupDisplay::Fits);
}

/// Given 펼친 팝업, When 닫고 다시 열면, Then 처음부터 판정한다(펼친 상태가 남지 않는다).
#[test]
fn reopening_starts_from_the_fit_check() {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    mgr.close(POP);
    let again = open_in_r(&mut mgr);
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(again).unwrap().collapsed());
}

/// Given 창보다 큰 팝업, When 펼치면, Then 프레임은 창 안에 들어가 접기·닫기 버튼이 창 안이고, 내용은 필요 크기를
/// 유지해 넘친 만큼만 잘린다(사용자 결정 2026-11-19).
#[test]
fn an_expanded_popup_larger_than_the_window_fits_its_frame_and_keeps_its_content_size() {
    let mut mgr = PopupManager::new();
    let needed = egui::vec2(1000.0, 700.0);
    mgr.register(popup(POP, needed, true, false));
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    frame(&mut mgr, &ctx, 200.0, vec![]);
    let p = mgr.instance(iid).unwrap();
    let rect = p.popup_rect();
    assert!(screen().contains_rect(rect), "{rect:?}");
    assert!(screen().contains_rect(p.close_btn_rect()));
    assert!(screen().contains_rect(p.collapse_btn_rect().unwrap()));
    assert_eq!(p.needed_size(), needed);
    assert_eq!(rect.size() + p.expanded_overflow(), needed);
    assert!(p.expanded_overflow().x > 0.0 || p.expanded_overflow().y > 0.0);
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// 키 주인인 접힌 팝업을 한 프레임 그린다.
fn collapsed_owner() -> (PopupManager, egui::Context, PopupInstanceId) {
    let mut mgr = manager(true, false);
    let iid = open_in_r(&mut mgr);
    let ctx = tasty_egui_theme::new_context();
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
    (mgr, ctx, iid)
}

/// 키 주인인 접힌 팝업의 보기 버튼에 egui 키 포커스를 준다(Tab). 접힘 Area 자체도 클릭을 받아 포커스 순서에
/// 들므로 그 Area 를 건너뛸 때까지 Tab 을 보낸다.
fn collapsed_with_button_focus() -> (PopupManager, egui::Context, PopupInstanceId) {
    let (mut mgr, ctx, iid) = collapsed_owner();
    let area = super::super::draw::area_id_of(POP, iid).with("move");
    let mut focused = None;
    for _ in 0..4 {
        frame(
            &mut mgr,
            &ctx,
            200.0,
            vec![key(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        frame(&mut mgr, &ctx, 200.0, vec![]);
        focused = ctx.memory(|m| m.focused());
        if focused.is_some_and(|id| id != area) {
            break;
        }
    }
    assert!(
        focused.is_some_and(|id| id != area),
        "보기 버튼이 egui 포커스다: {focused:?}"
    );
    assert!(mgr.instance(iid).unwrap().collapsed());
    (mgr, ctx, iid)
}

/// T-5-1: Given 키 주인인 접힌 팝업, When Enter 를 누르면, Then 펼친다.
#[test]
fn enter_expands_a_collapsed_popup() {
    let (mut mgr, ctx, iid) = collapsed_owner();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    assert!(mgr.instance(iid).unwrap().expanded());
}

/// T-5-3s: Given 키 주인인 접힌 팝업, When Space 를 누르면, Then 펼친다.
#[test]
fn space_expands_a_collapsed_popup() {
    let (mut mgr, ctx, iid) = collapsed_owner();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Space, egui::Modifiers::NONE)],
    );
    assert!(mgr.instance(iid).unwrap().expanded());
}

/// T-5-2: Given 키 주인인 접힌 팝업, When Shift+Enter 를 누르면, Then 펼치지 않는다.
#[test]
fn shift_enter_does_not_expand_a_collapsed_popup() {
    let (mut mgr, ctx, iid) = collapsed_owner();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Enter, egui::Modifiers::SHIFT)],
    );
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// T-5-3: Given 보기 버튼이 egui 포커스인 접힌 키 주인, When Ctrl+Enter 를 누르면(egui 가 키로 만든 클릭), Then
/// 펼치지 않는다.
#[test]
fn ctrl_enter_on_the_focused_button_does_not_expand() {
    let (mut mgr, ctx, iid) = collapsed_with_button_focus();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Enter, egui::Modifiers::CTRL)],
    );
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// T-5-3a: Given 보기 버튼이 egui 포커스인 접힌 키 주인, When Alt+Space 를 누르면, Then 펼치지 않는다.
#[test]
fn alt_space_does_not_expand_a_collapsed_popup() {
    let (mut mgr, ctx, iid) = collapsed_with_button_focus();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Space, egui::Modifiers::ALT)],
    );
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// Cmd+Enter 누름.
#[cfg(target_os = "macos")]
fn command_enter(_ctx: &egui::Context) -> egui::Event {
    key(
        egui::Key::Enter,
        egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND,
    )
}

/// Cmd(Super)+Enter 누름. 비-macOS 는 Super 를 egui 수식키에 싣지 않으므로 사건 수식키는 없고 `super_held` 로 남긴다.
#[cfg(not(target_os = "macos"))]
fn command_enter(ctx: &egui::Context) -> egui::Event {
    tasty_key_match::note_modifiers(ctx, winit::keyboard::ModifiersState::SUPER);
    key(egui::Key::Enter, egui::Modifiers::NONE)
}

/// T-5-3m: Given 키 주인인 접힌 팝업, When Cmd(비-macOS Super)+Enter 를 누르면, Then 펼치지 않는다.
#[test]
fn command_enter_does_not_expand_a_collapsed_popup() {
    let (mut mgr, ctx, iid) = collapsed_owner();
    let press = command_enter(&ctx);
    frame(&mut mgr, &ctx, 200.0, vec![press]);
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// 키 주인인 펼친 팝업의 접기 버튼에 egui 키 포커스를 준다.
fn expanded_with_fold_focus() -> (PopupManager, egui::Context, PopupInstanceId) {
    let (mut mgr, ctx, iid) = collapsed_owner();
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().expanded());
    let id = egui::Id::unique("popup.collapse_button").with(iid.0);
    ctx.memory_mut(|m| m.request_focus(id));
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(ctx.memory(|m| m.has_focus(id)), "접기 버튼이 egui 포커스다");
    (mgr, ctx, iid)
}

/// T-5-5: Given 접기 버튼이 egui 포커스인 펼친 키 주인, When Enter 를 누르면, Then 접힌다.
#[test]
fn enter_folds_from_the_focused_fold_button() {
    let (mut mgr, ctx, iid) = expanded_with_fold_focus();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().collapsed());
}

/// T-5-6: Given 접기 버튼이 egui 포커스인 펼친 키 주인, When Shift+Enter 를 누르면, Then 접히지 않는다.
#[test]
fn shift_enter_does_not_fold() {
    let (mut mgr, ctx, iid) = expanded_with_fold_focus();
    frame(
        &mut mgr,
        &ctx,
        200.0,
        vec![key(egui::Key::Enter, egui::Modifiers::SHIFT)],
    );
    frame(&mut mgr, &ctx, 200.0, vec![]);
    assert!(mgr.instance(iid).unwrap().expanded());
}

/// 본문에 버튼 하나를 그리는 프레임. 버튼 id 와 눌림을 돌려준다.
fn frame_with_button(
    mgr: &mut PopupManager,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Option<(egui::Id, bool)> {
    let layout = layout(200.0);
    let raw = egui::RawInput {
        screen_rect: Some(screen()),
        events,
        ..Default::default()
    };
    let mut button = None;
    ctx.run_pass(raw, |ctx| {
        mgr.draw(
            ctx,
            &mut |_, ui| {
                let r = ui.button("x");
                button = Some((r.id, r.clicked()));
            },
            Some(&layout),
            &[],
        );
    })
    .textures_delta
    .clear();
    button
}

/// T-5-7: Given 펼친 키 주인 본문의 다른 버튼이 egui 포커스일 때, When Enter 를 누르면, Then 그 버튼이 받고 팝업은
/// 접히지 않는다.
#[test]
fn enter_on_another_control_is_not_taken_by_the_fold_button() {
    let (mut mgr, ctx, iid) = collapsed_owner();
    press_show_button(&mut mgr, &ctx, iid, 200.0);
    let (id, _) = frame_with_button(&mut mgr, &ctx, vec![]).expect("본문을 그린다");
    ctx.memory_mut(|m| m.request_focus(id));
    frame_with_button(&mut mgr, &ctx, vec![]);
    assert!(ctx.memory(|m| m.has_focus(id)), "본문 버튼이 egui 포커스다");
    let (_, clicked) = frame_with_button(
        &mut mgr,
        &ctx,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    )
    .expect("본문을 그린다");
    frame_with_button(&mut mgr, &ctx, vec![]);
    assert!(clicked, "본문 버튼이 Enter 를 받는다");
    assert!(
        mgr.instance(iid).unwrap().expanded(),
        "접기 버튼은 Enter 를 가져가지 않는다"
    );
}

#[path = "collapsed_hit_tests.rs"]
mod collapsed_hit_tests;
