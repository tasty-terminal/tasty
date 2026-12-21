//! 메인 창의 plugin Window 덮개 아래 창 위젯은 egui 포커스를 받지 않는다. 창 하한은 host 와 plugin 의 창 덮개
//! 후보 가운데 맨 위(z 최대)의 덮음 막이 레이어다. 패스 시작은 그 패스 후보로 하한을 다시 정하고(`release_closed_focus`),
//! 메인 창 패스 끝(plugin 팝업을 그린 뒤)이 다음 패스 하한을 등록한다(`finish_pass_focus`).
//!
//! 장면은 제품 패스 순서로 그린다: 창 입력 큐(`WindowInput`)가 몫을 열고 패스 시작 보정을 부른 뒤, 창 위젯(입력칸
//! 둘) → plugin 범위 동기화 → host 팝업 층 → plugin 팝업 층 → 메인 창 패스 끝(`Scene::pass`).

use super::tests::{instance, layout_with_surface};
use super::*;
use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
use crate::adapters::ui::popup::{PopupCloseReason as HostClose, PopupInstanceId, defs};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::intent::OpenRequest;
use egui::{Key, LayerId, Modifiers, Order};

/// 창 위젯 입력칸 둘. 덮개가 없으면 Tab 이 A → B 순서로 돈다.
pub(crate) const SIDE_A: &str = "plugin_cover_floor_side_a";
pub(crate) const SIDE_B: &str = "plugin_cover_floor_side_b";

const SIZE: Vec2 = Vec2::new(1280.0, 900.0);
pub(crate) fn screen() -> Rect {
    Rect::from_min_size(Pos2::ZERO, SIZE)
}

pub(crate) fn key(k: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// plugin 인스턴스 `id` 의 셸과 덮음 막이 레이어. 그리는 자리와 따로 계산한다.
pub(crate) fn plugin_shell(id: u64) -> LayerId {
    LayerId::new(Order::Foreground, Id::unique("plugin_mesh_popup").with(id))
}

pub(crate) fn plugin_block(id: u64) -> LayerId {
    LayerId::new(
        Order::Foreground,
        plugin_shell(id)
            .id
            .with(crate::adapters::ui::popup::key_input::focus::COVER_BLOCK),
    )
}

/// host 인스턴스의 Area 레이어(그리는 자리 `draw::area_id_of` 와 따로 계산한다).
pub(crate) fn host_area(id: crate::adapters::ui::popup::PopupId, iid: PopupInstanceId) -> LayerId {
    LayerId::new(Order::Foreground, Id::unique("popup").with(id).with(iid.0))
}

/// host 인스턴스의 덮음 막이 레이어.
pub(crate) fn host_block(id: crate::adapters::ui::popup::PopupId, iid: PopupInstanceId) -> LayerId {
    LayerId::new(
        Order::Foreground,
        host_area(id, iid)
            .id
            .with(crate::adapters::ui::popup::key_input::focus::COVER_BLOCK),
    )
}

/// 패스 하나에서 본 값.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    /// 위젯을 그리는 때(패스 시작 보정 뒤) egui 가 읽는 창 하한.
    pub(crate) start_floor: Option<LayerId>,
    /// 위젯을 그리기 전(패스 시작 보정 뒤)의 egui 포커스. 지난 패스의 예약은 이때 이미 적용돼 있다.
    pub(crate) start_focus: Option<Id>,
    /// 패스 끝 등록 뒤의 다음 패스 하한.
    pub(crate) end_floor: Option<LayerId>,
    /// plugin 셸 접기 버튼 등록 직후·뒤 창 위젯 등록 전의 egui 포커스.
    pub(crate) focus_before_late: Option<Id>,
    /// plugin 덮개 뒤에 그린 창 위젯(attach 대기 타일과 같은 자리, Middle)의 버튼 id.
    pub(crate) late: Option<Id>,
    /// 창 내용 자리 Foreground Area(`Scene::window_area`)를 그리기 직전 egui 가 그 레이어의 입력을 허용하는지.
    pub(crate) window_area_allowed: Option<bool>,
    /// 창 내용 자리 Foreground Area 의 버튼 id.
    pub(crate) window_area_button: Option<Id>,
    window_area_clicked: bool,
}

/// 메인 창 장면. host 정의를 모두 등록하고 plugin 매니저는 비어 있다.
pub(crate) struct Scene {
    pub(crate) state: crate::state::RequestContext,
    pub(crate) session: crate::runtime::engine::engine_session::EngineSession,
    pub(crate) mgr: crate::plugin::PluginManager,
    pub(crate) ctx: Context,
    pub(crate) input: WindowInput,
    pub(crate) sid: u32,
    /// 포커스 surface 범위 사각형. `None` 이면 그 surface 가 이 프레임 배치에 보이지 않는다.
    pub(crate) surface: Option<Rect>,
    /// plugin 덮개 뒤에 창 위젯 하나를 그린다(`Seen::late`).
    late: bool,
    /// 무대 화면을 그린다.
    pub(crate) stage: bool,
    /// 창 입력칸 바로 뒤, 팝업 층보다 앞에 이 id 의 Foreground Area(버튼 하나)를 그린다. 제품의 강제 해제 버튼
    /// Area 처럼 팝업 층보다 먼저 그리는 창 Foreground 레이어 자리다.
    pub(crate) window_area: Option<Id>,
    side: [String; 2],
}

impl Scene {
    pub(crate) fn new() -> Self {
        crate::i18n::init("en");
        let (mut state, session) = crate::state::tests::test_state();
        let sid = state
            .focused_surface_id(&session.core_state)
            .expect("surface");
        for def in defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let mgr = empty_manager();
        Self {
            state,
            session,
            mgr,
            ctx: tasty_egui_theme::new_context(),
            input: WindowInput::default(),
            sid,
            surface: Some(screen()),
            late: false,
            stage: false,
            window_area: None,
            side: Default::default(),
        }
    }

    pub(crate) fn layout(&self) -> LayoutContext {
        match self.surface {
            Some(rect) => layout_with_surface(self.sid, rect),
            None => LayoutContext {
                surface_rects: Vec::new(),
                ..layout_with_surface(self.sid, screen())
            },
        }
    }

    /// plugin 덮개 `id` 를 넣는다. Window 선언은 이 창에 결속한다. 넣기만 하고 포커스 노드는 바꾸지 않는다(passive).
    pub(crate) fn add_plugin(&mut self, id: u64, decl: PopupScopeDecl, covers: bool) {
        let surface = (decl == PopupScopeDecl::Surface).then_some(self.sid);
        let mut inst = instance(decl, PopupAnchor::ScreenCenter);
        inst.contribute.dismiss_on_outside_click = false;
        inst.contribute.layout.covers_scope = covers;
        let scope = surface.map_or(PopupScope::Window, PopupScope::Surface);
        self.state.popups.mount_plugin_for_test(id, scope);
        self.mgr.insert_popup_instance_for_test(id, inst);
    }

    /// 사용자가 이 창에서 연 것처럼 plugin 덮개 `id` 를 넣고 포커스 노드로 한다(`focus_opened_popup`).
    pub(crate) fn open_plugin_by_user(&mut self, id: u64) {
        self.add_plugin(id, PopupScopeDecl::Window, true);
        crate::plugin_bridge::popup_scope::focus_opened_popup(
            &mut self.state,
            &self.mgr,
            id,
            crate::plugin_bridge::popup_scope::PopupOpener::UserCommand,
        );
    }

    /// plugin 인스턴스 `id` 가 패스 사이에 매니저에서 사라진다(닫힘·열기 실패와 같은 결과). 제품의 닫기는 App 한
    /// 곳에서만 하므로, 남은 인스턴스로 매니저를 다시 채운다.
    pub(crate) fn close_plugin(&mut self, id: u64) {
        self.state.popups.detach_plugin(id);
        let rest: Vec<(u64, tasty_host_plugin::PopupInstance)> = self
            .mgr
            .popup_instances()
            .filter(|(i, _)| *i != id)
            .map(|(i, inst)| (i, inst.clone()))
            .collect();
        self.mgr = empty_manager();
        for (i, inst) in rest {
            self.mgr.insert_popup_instance_for_test(i, inst);
        }
    }

    pub(crate) fn open_host(&mut self, id: crate::adapters::ui::popup::PopupId) -> PopupInstanceId {
        self.state
            .popups
            .open_request(
                &OpenRequest::new(id, crate::adapters::ui::popup::PopupScope::Window)
                    .centered()
                    .focused(),
                true,
            )
            .unwrap_or_else(|| panic!("{id} opens"))
    }

    pub(crate) fn close_host(&mut self, iid: PopupInstanceId) {
        self.state.popups.close_instance(iid, HostClose::Command);
    }

    pub(crate) fn normalize(&mut self) {
        let engine = self.session.borrow_mut();
        self.state.normalize_focus(&engine.read());
    }

    /// 제품 순서의 메인 창 패스 하나. `after` 는 plugin 팝업 층과 패스 끝 등록 뒤(제품의 층 정렬 자리)에 돈다.
    pub(crate) fn pass_with(
        &mut self,
        mut after: impl FnMut(&Context, &mut crate::state::RequestContext),
    ) -> Seen {
        let layout = self.layout();
        let cover_layout = self.layout();
        let stage = self.stage;
        let late = self.late;
        let window_area = self.window_area;
        let Self {
            state,
            session,
            mgr,
            ctx,
            input,
            side,
            ..
        } = self;
        if stage {
            prepare_stage(state);
        } else {
            prepare_pass(state, Some(cover_layout), mgr);
        }
        let engine = session.borrow_mut();
        let read = engine.read();
        let mut seen = Seen::default();
        let mut held = HeldPastes::default();
        input
            .run_pass(
                state,
                ctx,
                screen(),
                &mut held,
                &mut |_| {},
                |ctx, state| {
                    seen.start_floor = ctx.memory(|m| m.top_modal_layer());
                    seen.start_focus = ctx.memory(|m| m.focused());
                    let take = state.surfaces_take_keys();
                    crate::adapters::ui::popup::key_input::body_keys::with_body_keys(
                        ctx,
                        take,
                        || {
                            ctx.root_ui(|root_ui| {
                                egui::CentralPanel::default().show(root_ui, |ui| {
                                    let [a, b] = side;
                                    ui.add(egui::TextEdit::singleline(a).id(Id::unique(SIDE_A)));
                                    ui.add(egui::TextEdit::singleline(b).id(Id::unique(SIDE_B)));
                                })
                            });
                        },
                    );
                    if let Some(id) = window_area {
                        seen.window_area_allowed =
                            Some(ctx.memory(|m| {
                                m.allows_interaction(LayerId::new(Order::Foreground, id))
                            }));
                        egui::Area::new(id)
                            .order(Order::Foreground)
                            .fixed_pos(Pos2::new(8.0, 860.0))
                            .show(ctx, |ui| {
                                let response = ui.button("x");
                                seen.window_area_button = Some(response.id);
                                seen.window_area_clicked = response.clicked();
                            });
                    }
                    if stage {
                        // 무대 패스는 팝업 층과 패스 끝 등록을 그리지 않는다.
                        after(ctx, state);
                        return;
                    }
                    crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
                        state,
                        mgr.popup_instances(),
                    );
                    let manager = Some(PluginDisplay::new(mgr));
                    let prepared = prepare_plugin_popups(ctx, state, manager, Some(&layout));
                    crate::adapters::ui::popup::frame::draw_popup_layer(ctx, state, &read, &layout);
                    draw_prepared_plugin_popups(
                        ctx,
                        state,
                        &read,
                        manager,
                        Some(&layout),
                        prepared,
                    );
                    seen.focus_before_late = ctx.memory(|m| m.focused());
                    end_pass(ctx, state);
                    if late {
                        egui::Area::new(Id::unique("plugin_cover_floor_late_area"))
                            .order(Order::Middle)
                            .fixed_pos(Pos2::new(8.0, 860.0))
                            .show(ctx, |ui| {
                                seen.late = Some(ui.button("late").id);
                            });
                    }
                    after(ctx, state);
                    crate::adapters::ui::popup::order_drawn_popups(ctx, state);
                },
            )
            .1
            .textures_delta
            .clear();
        // 패스 안의 `top_modal_layer` 는 그 패스가 읽는 하한이다. 패스 끝 등록은 egui 패스가 끝난 뒤에 보인다.
        seen.end_floor = ctx.memory(|m| m.top_modal_layer());
        seen
    }

    pub(crate) fn pass(&mut self) -> Seen {
        self.pass_with(|_, _| {})
    }

    /// 남은 몫이 없을 때까지 패스를 돌리고 빈 패스 하나를 더 그린다.
    pub(crate) fn drain(&mut self) -> Seen {
        loop {
            let more = !self.input.is_empty();
            let seen = self.pass();
            if !more {
                return seen;
            }
        }
    }

    /// 두 빈 패스로 안정화하고 포커스 노드를 정리한다.
    pub(crate) fn settle(&mut self) {
        self.drain();
        self.drain();
        self.normalize();
    }

    /// 창이 받은 키 하나를 창 입력 큐로 넣는다. egui 에 넣었으면 참이다. 창 입력칸은 egui 로 그리는 surface 의 위젯
    /// 자리라, 포커스 노드가 surface 면 키는 egui 로 간다(`egui_surface`).
    pub(crate) fn feed(&mut self, event: egui::Event) -> bool {
        let engine = self.session.borrow_mut();
        self.input
            .key(&mut self.state, &engine.read(), true, event)
            .is_some()
    }

    /// 키 하나를 넣고 그 몫의 패스를 돈다. 그 몫의 첫 패스 값을 돌려준다.
    pub(crate) fn press(&mut self, event: egui::Event) -> Seen {
        assert!(self.feed(event), "the key reaches egui");
        let first = self.pass();
        self.drain();
        first
    }

    pub(crate) fn press_tab(&mut self) -> Seen {
        self.press(tab())
    }

    pub(crate) fn focused(&self) -> Option<Id> {
        self.ctx.memory(|m| m.focused())
    }

    /// 지금 egui 포커스가 창 위젯 입력칸인지.
    pub(crate) fn on_side(&self) -> bool {
        matches!(self.focused(), Some(f) if f == Id::unique(SIDE_A) || f == Id::unique(SIDE_B))
    }
}

/// 제품 `run_egui_frame` 이 egui 패스 앞에 두는 이번 프레임 창 덮개 후보 입력.
fn prepare_pass(
    state: &mut crate::state::RequestContext,
    layout: Option<LayoutContext>,
    mgr: &crate::plugin::PluginManager,
) {
    let instances: Vec<_> = PluginDisplay::new(mgr)
        .local_popups(&state.popups)
        .map(|(id, inst, _, _)| (id, inst))
        .collect();
    crate::plugin_bridge::window_covers::prepare(state, layout, instances.into_iter());
}

fn prepare_stage(state: &mut crate::state::RequestContext) {
    crate::plugin_bridge::window_covers::prepare_stage(state);
}

/// 제품 메인 창 패스 끝(plugin 팝업을 그린 뒤 한 번).
fn end_pass(ctx: &Context, state: &mut crate::state::RequestContext) {
    let drawn = std::mem::take(&mut state.plugin_drawn_covers);
    state.popups.finish_pass_focus(ctx, &drawn);
    state.plugin_drawn_covers = drawn;
}

fn empty_manager() -> crate::plugin::PluginManager {
    crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    )
}

const P: u64 = 42;
const Q: u64 = 43;

/// Tab 을 `n` 번 치는 동안 창 위젯이 포커스를 얻은 차례.
fn side_hits(scene: &mut Scene, event: impl Fn() -> egui::Event, n: usize) -> Vec<usize> {
    let mut hits = Vec::new();
    for step in 0..n {
        scene.press(event());
        if scene.on_side() {
            hits.push(step);
        }
    }
    hits
}

fn tab() -> egui::Event {
    key(Key::Tab, Modifiers::NONE)
}

fn shift_tab() -> egui::Event {
    key(Key::Tab, Modifiers::SHIFT)
}

/// T-PC-1: Given 메인 창에 plugin Window 덮개가 그려져 포커스 노드다, When Tab 을 거듭 치면, Then 덮인 창 입력칸은
/// 포커스를 얻지 않는다. 패스 시작 하한과 패스 끝 하한은 그 plugin 덮개의 막이다.
#[test]
fn tab_under_a_plugin_window_cover_stays_off_the_window_widgets() {
    let mut s = Scene::new();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    let hits = side_hits(&mut s, tab, 4);
    assert!(
        hits.is_empty(),
        "Tab moved to a covered window widget at {hits:?}"
    );
    let seen = s.pass();
    assert_eq!(seen.start_floor, Some(plugin_block(P)), "start floor");
    assert_eq!(seen.end_floor, Some(plugin_block(P)), "end floor");
}

/// T-PC-2: Given 같은 장면에서 덮개를 열기 전 패스의 마지막 관심 위젯이 `SIDE_B` 다, When Shift+Tab 을 거듭 치면,
/// Then 창 입력칸은 포커스를 얻지 않는다.
#[test]
fn shift_tab_under_a_plugin_window_cover_stays_off_the_window_widgets() {
    let mut s = Scene::new();
    s.settle();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    let hits = side_hits(&mut s, shift_tab, 4);
    assert!(
        hits.is_empty(),
        "Shift+Tab moved to a covered window widget at {hits:?}"
    );
}

/// T-PC-2b 한 갈래에서 본 값.
struct ShiftTabRun {
    /// Shift+Tab 직전 포커스(예약 갈래의 접기 버튼).
    before: Option<Id>,
    /// 매 패스 마지막에 그린 허용 위젯 `X`(예약 갈래만).
    x: Option<Id>,
    first: Seen,
    second: Seen,
    in_pass_end: Option<Id>,
    next_pass: Option<Id>,
}

/// 하한 아래 창 입력칸인지.
fn is_side(f: Option<Id>) -> bool {
    matches!(f, Some(f) if f == Id::unique(SIDE_A) || f == Id::unique(SIDE_B))
}

/// 예약 갈래: Tab 으로 펼친 셸의 접기 버튼에 포커스를 두고 한 패스 더 그린 뒤 그 포커스를 돌려준다.
fn focus_the_fold_button_under(
    s: &mut Scene,
    mut each: impl FnMut(&Context, &mut crate::state::RequestContext),
    x: &std::cell::Cell<Option<Id>>,
) -> Option<Id> {
    let mut fold = None;
    for _ in 0..6 {
        assert!(s.feed(tab()), "Tab reaches egui");
        s.pass_with(&mut each);
        if s.focused().is_some_and(|f| Some(f) != x.get()) && !s.on_side() {
            fold = s.focused();
            break;
        }
    }
    assert_eq!(fold, Some(fold_button(P)), "Tab reached the fold button");
    assert!(
        s.pass_with(&mut each).late.is_some(),
        "the late widget is drawn"
    );
    assert_eq!(
        s.focused(),
        fold,
        "the fold button keeps focus before Shift+Tab"
    );
    fold
}

/// T-PC-2b 장면 하나: 펼친 plugin 셸과 뒤 창 위젯(Middle)을 그리고, `reserved` 면 접기 버튼에 포커스를 둔 뒤(다른
/// 허용 위젯 `X` 를 매 패스 마지막에 그려 직전 관심 대상으로 둔다) Shift+Tab 을 치고 두 패스를 그린다.
fn shift_tab_run(reserved: bool) -> ShiftTabRun {
    const X: &str = "plugin_cover_floor_allowed_last";
    let mut s = Scene::new();
    s.late = true;
    let x = std::cell::Cell::new(None);
    let mut extra = |ctx: &Context, _: &mut crate::state::RequestContext| {
        if reserved {
            egui::Area::new(Id::unique(X))
                .order(Order::Tooltip)
                .fixed_pos(Pos2::new(1200.0, 860.0))
                .show(ctx, |ui| x.set(Some(ui.button("x").id)));
        }
    };
    for _ in 0..3 {
        s.pass_with(&mut extra);
    }
    s.normalize();
    s.add_plugin(P, PopupScopeDecl::Surface, false);
    s.state.popups.expand_plugin(P);
    s.pass_with(&mut extra);
    let before = if reserved {
        focus_the_fold_button_under(&mut s, &mut extra, &x)
    } else {
        assert_eq!(s.focused(), None, "no focus before Shift+Tab");
        None
    };
    assert!(s.feed(shift_tab()), "Shift+Tab reaches egui");
    let first = s.pass_with(&mut extra);
    let in_pass_end = s.focused();
    let second = s.pass_with(&mut extra);
    let next_pass = s.focused();
    assert_eq!(first.start_floor, Some(plugin_block(P)), "start floor");
    assert_eq!(
        second.start_floor,
        Some(plugin_block(P)),
        "next start floor"
    );
    assert!(first.late.is_some(), "the late window widget is drawn");
    ShiftTabRun {
        before,
        x: x.get(),
        first,
        second,
        in_pass_end,
        next_pass,
    }
}

/// 세 시점(예약 패스 끝, 다음 패스 위젯 전, 다음 패스 뒤) 모두 뒤 창 위젯·덮인 창 입력칸이 포커스가 아니다.
fn assert_no_covered_focus(run: &ShiftTabRun) {
    for (row, f) in [
        ("pass end", run.in_pass_end),
        ("next pass start", run.second.start_focus),
        ("next pass", run.next_pass),
    ] {
        assert_ne!(
            f, run.first.late,
            "{row}: the late window widget took focus"
        );
        assert!(
            !is_side(f),
            "{row}: Shift+Tab gave a covered window widget focus"
        );
    }
}

/// T-PC-2b(i)(기록 행): Given 펼친 plugin 셸(접기 버튼은 하한 위)과 plugin 뒤에 그리는 창 위젯(Middle)이 있고 포커스가
/// 없다, When Shift+Tab 을 치면, Then 그 패스 안 즉시 배정은 하한 위 펼친 셸의 위젯(접기 버튼)으로 가고 다음 패스에도
/// 그대로다. 뒤 창 위젯·덮인 창 입력칸은 포커스를 얻지 않는다.
#[test]
fn shift_tab_after_the_first_cover_pass_keeps_the_late_window_widget_unfocused() {
    let run = shift_tab_run(false);
    assert!(
        run.first.focus_before_late.is_some() && run.in_pass_end == run.first.focus_before_late,
        "Shift+Tab went to {:?}, not the expanded shell ({:?})",
        run.in_pass_end,
        run.first.focus_before_late
    );
    assert_eq!(
        run.second.start_focus, run.in_pass_end,
        "the focus before the next pass"
    );
    assert_eq!(
        run.next_pass, run.in_pass_end,
        "the focus moved on the next pass"
    );
    assert_no_covered_focus(&run);
}

/// T-PC-2b(ii)(기록 행): Given 같은 장면에서 하한 위 접기 버튼이 포커스이고 다른 허용 위젯 `X`(Tooltip 층)를 매 패스
/// 마지막에 그려 직전 관심 대상이다, When Shift+Tab 을 치면, Then egui 는 다음 패스 예약(`id_next_frame`)을 건다. 예약
/// 패스 끝의 포커스는 접기 버튼이고, 다음 패스는 위젯을 그리기 전에 이미 `X` 로 예약이 적용돼 있다. 뒤 창 위젯·덮인
/// 창 입력칸은 포커스를 얻지 않는다. egui 는 역방향 순회에 지난 관심 위젯을 지금 하한으로 다시 보지 않는다.
#[test]
fn shift_tab_from_the_fold_button_reserves_the_last_allowed_widget() {
    let run = shift_tab_run(true);
    assert!(run.x.is_some(), "X is drawn");
    assert_eq!(
        run.in_pass_end, run.before,
        "the focus stays until the reservation applies"
    );
    assert_eq!(
        run.second.start_focus, run.x,
        "the reserved focus before any widget of the next pass"
    );
    assert_eq!(
        run.next_pass, run.x,
        "the reserved focus after the next pass"
    );
    assert_no_covered_focus(&run);
}

/// Given `keyboard: none` 선언인 창 덮개, When 그리면, Then 창 하한이 없고 Tab 은 창 입력칸을 돈다. 포커스를 받지 않는
/// host 덮개와 같다(`PopupManager::host_window_covers`).
#[test]
fn a_plugin_cover_without_keys_puts_no_window_floor() {
    use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard};
    let mut scene = Scene::new();
    scene.add_plugin(1, PopupScopeDecl::Window, true);
    scene
        .state
        .popups
        .set_plugin_keys(1, (PopupKeyboard::None, PopupEscape::Close));
    scene.settle();
    let seen = scene.pass();
    assert_eq!((seen.start_floor, seen.end_floor), (None, None));
    assert_eq!(scene.state.popups.focus(), None);
    scene.press_tab();
    assert!(
        scene
            .ctx
            .memory(|m| m.focused())
            .is_some_and(|id| [SIDE_A, SIDE_B].map(Id::unique).contains(&id)),
        "Tab reaches the window widgets"
    );
}

/// T-PC-3a: Given passive 로 넣은 plugin Window 덮개를 입력 없는 패스로 처음 그렸다, When 바로 다음 몫에 Tab 을
/// 치면, Then 그 몫의 시작 하한은 plugin 막이고 창 입력칸은 포커스를 얻지 않는다.
#[test]
fn a_passive_plugin_cover_floors_the_next_input_pass() {
    let mut s = Scene::new();
    s.settle();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.pass();
    let seen = s.press(tab());
    assert_eq!(seen.start_floor, Some(plugin_block(P)));
    assert!(!s.on_side(), "Tab focused {:?}", s.focused());
}

/// T-PC-3b: Given passive 로 넣은 plugin Window 덮개, When 그리기 전에 Tab 을 큐에 넣고 패스를 돌면, Then 그 Tab
/// 의 수신자를 기록하고(수신자가 창이어도) 그 몫부터 창 입력칸은 포커스를 얻지 않는다.
#[test]
fn a_tab_queued_before_a_passive_cover_is_drawn_stays_off_the_window_widgets() {
    let mut s = Scene::new();
    s.settle();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    assert!(s.feed(tab()), "Tab reaches egui");
    // 기록: 그리기 전 Tab 의 수신자는 창(egui surface)이다.
    let receiver = format!("{:?}", s.input.last_decision());
    assert!(receiver.contains("EguiSurface"), "receiver {receiver}");
    let seen = s.pass();
    let first_focus = s.focused();
    s.drain();
    assert_eq!(
        seen.start_floor,
        Some(plugin_block(P)),
        "first drawn pass floor"
    );
    assert!(
        !matches!(first_focus, Some(f) if f == Id::unique(SIDE_A) || f == Id::unique(SIDE_B)),
        "first pass Tab focused {first_focus:?}"
    );
    assert!(
        !s.on_side(),
        "after the first pass Tab focused {:?}",
        s.focused()
    );
    s.press(tab());
    assert!(!s.on_side(), "next pass Tab focused {:?}", s.focused());
}

/// T-PC-3c: Given 사용자가 plugin Window 덮개를 열어 포커스 노드다(아직 그리지 않았다), When 바로 Tab 을 치면, Then
/// 그 몫(첫 그리기 몫)의 시작 하한은 plugin 막이고 창 입력칸은 포커스를 얻지 않는다. 이미 있는 Foreground 창 위젯
/// (포커스 받는 버튼)이 새 막이가 순서에 없는 첫 패스에 허용되고 둘째 패스에 막히는지, 첫 패스와 둘째 패스 뒤의 실제
/// 포커스와 함께 기록한다.
#[test]
fn a_tab_right_after_a_user_open_stays_off_the_window_widgets() {
    let mut s = Scene::new();
    let fg = LayerId::new(Order::Foreground, Id::unique("plugin_cover_floor_status"));
    let allowed = std::cell::RefCell::new(Vec::<bool>::new());
    let fg_button = std::cell::Cell::new(None);
    // 상태 막대 같은 Foreground 창 위젯(포커스 받는 버튼) 레이어를 순서에 올린다.
    let mut status = |ctx: &Context, _: &mut crate::state::RequestContext| {
        allowed
            .borrow_mut()
            .push(ctx.memory(|m| m.allows_interaction(fg)));
        egui::Area::new(fg.id)
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(8.0, 860.0))
            .show(ctx, |ui| fg_button.set(Some(ui.button("status").id)));
    };
    for _ in 0..3 {
        s.pass_with(&mut status);
    }
    s.normalize();
    allowed.borrow_mut().clear();
    s.open_plugin_by_user(P);
    assert!(s.feed(tab()), "Tab reaches egui");
    let receiver = format!("{:?}", s.input.last_decision());
    assert!(receiver.contains("PluginPopup(42)"), "receiver {receiver}");
    let first = s.pass_with(&mut status);
    let first_focus = s.focused();
    s.pass_with(&mut status);
    let second_focus = s.focused();
    assert!(fg_button.get().is_some(), "the status button is drawn");
    // 기록(알려진 한계): 이미 순서에 있는 Foreground 창 위젯은 새 막이가 순서에 없는 첫 패스에 허용되고 둘째 패스에
    // 막힌다. 이 장면의 첫 패스 Tab 은 그 버튼이 아닌 다른 위젯에 포커스를 주고, 그 포커스는 둘째 패스 뒤에 없다.
    assert_eq!(
        *allowed.borrow(),
        vec![true, false],
        "status allowed per pass"
    );
    assert!(
        first_focus.is_some() && first_focus != fg_button.get(),
        "focus after the first pass {first_focus:?} (status button {:?})",
        fg_button.get()
    );
    assert_eq!(second_focus, None, "focus after the second pass");
    assert_eq!(
        first.start_floor,
        Some(plugin_block(P)),
        "first drawn pass floor"
    );
    for f in [first_focus, second_focus] {
        assert!(
            !matches!(f, Some(f) if f == Id::unique(SIDE_A) || f == Id::unique(SIDE_B)),
            "Tab focused a covered window input {f:?}"
        );
    }
}

/// T-PC-6: Given 포커스를 받지 않은 plugin Surface 덮개만 있다, When Tab 을 치면, Then 막이는 그려지지만 창 하한은
/// 없고 Tab 은 창 입력칸으로 간다.
#[test]
fn a_plugin_surface_cover_puts_no_window_floor() {
    let mut s = Scene::new();
    s.surface = Some(Rect::from_min_size(
        Pos2::new(600.0, 0.0),
        Vec2::new(680.0, 900.0),
    ));
    s.add_plugin(P, PopupScopeDecl::Surface, true);
    s.settle();
    let seen = s.pass();
    assert!(
        s.state
            .plugin_popup_layers
            .iter()
            .any(|(_, layer)| *layer == plugin_block(P)),
        "the surface cover block is drawn"
    );
    assert_eq!(seen.end_floor, None, "end floor");
    assert_eq!(seen.start_floor, None, "start floor");
    // Normalization can focus a cover over the only surface. Exercise
    // navigation outside it after focus has moved to the window.
    s.state.popups.set_focus(None);
    assert!(s.state.live_key_owner().is_none());
    s.press(tab());
    assert_eq!(s.focused(), Some(Id::unique(SIDE_A)));
}

/// T-PC-7: Given T-PC-1 장면(포커스 없음), When plugin 덮개가 닫히면, Then 다음 몫의 시작 하한은 없고 첫 Tab 은
/// `SIDE_A`, 둘째 Tab 은 `SIDE_B` 로 간다.
#[test]
fn closing_the_plugin_cover_returns_tab_to_the_window_widgets() {
    let mut s = Scene::new();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    s.close_plugin(P);
    s.normalize();
    let seen = s.press(tab());
    assert_eq!(seen.start_floor, None, "start floor after the close");
    assert_eq!(s.focused(), Some(Id::unique(SIDE_A)), "first Tab");
    s.press(tab());
    assert_eq!(s.focused(), Some(Id::unique(SIDE_B)), "second Tab");
}

/// 펼친 plugin 셸의 접기 버튼에 Tab 으로 포커스를 둔다. 닿았으면 그 버튼 id 를 돌려준다.
fn focus_fold_button(s: &mut Scene) -> Option<Id> {
    for _ in 0..4 {
        s.press(tab());
        if s.focused().is_some() && !s.on_side() {
            return s.focused();
        }
    }
    None
}

/// T-PC-8: Given 펼친 Window 배치 plugin 의 접기 버튼이 egui 포커스다, When 그 인스턴스가 닫히면, Then 첫 Tab 은
/// `SIDE_A` 로 간다(닫힌 셸의 묵은 포커스가 남지 않는다).
#[test]
fn closing_an_expanded_plugin_with_a_focused_fold_button_returns_tab_to_the_window() {
    let mut s = Scene::new();
    s.add_plugin(P, PopupScopeDecl::Surface, false);
    s.state.popups.expand_plugin(P);
    s.settle();
    let fold = focus_fold_button(&mut s);
    assert!(fold.is_some(), "Tab reached the fold button");
    s.close_plugin(P);
    s.normalize();
    let seen = s.press(tab());
    assert_eq!(seen.start_floor, None, "start floor after the close");
    assert_eq!(s.focused(), Some(Id::unique(SIDE_A)), "first Tab");
}

/// T-PC-9(iii)·10: Given 펼친 plugin Surface 팝업이 창 하한이다, When 패스 사이에 다시 접거나 그 범위를 숨기면,
/// Then 다음 몫의 시작 하한은 없고 첫 Tab 은 창 입력칸으로 간다.
#[test]
fn refolding_or_hiding_an_expanded_plugin_cover_returns_tab_to_the_window() {
    for hide in [false, true] {
        let mut s = Scene::new();
        s.surface = Some(Rect::from_min_size(
            Pos2::new(600.0, 0.0),
            Vec2::new(680.0, 900.0),
        ));
        s.add_plugin(P, PopupScopeDecl::Surface, false);
        s.state.popups.expand_plugin(P);
        s.settle();
        assert_eq!(
            s.pass().end_floor,
            Some(plugin_block(P)),
            "hide={hide}: the expanded floor"
        );
        if hide {
            s.surface = None;
        } else {
            s.state.popups.refold_plugin(P);
        }
        s.normalize();
        let seen = s.press(tab());
        assert_eq!(seen.start_floor, None, "hide={hide}: start floor");
        assert!(
            s.on_side(),
            "hide={hide}: first Tab focused {:?}",
            s.focused()
        );
    }
}

/// T-PC-11(a)(b)(e): 위 하한이 빠지면 패스 시작 하한이 바로 아래 살아 있는 덮개로 간다. (a) host 덮개 위 plugin
/// 하한 제거 → host 막이 (b) plugin 위 plugin 제거 → 아래 plugin 막이 (e) host 하한 아래 plugin 덮개가 있고 host 를
/// 닫음 → plugin 막이.
#[test]
fn removing_the_top_cover_floors_the_next_pass_on_the_cover_below() {
    use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
    // (a)
    let mut s = Scene::new();
    let palette = s.open_host(COMMAND_PALETTE_POPUP_ID);
    s.settle();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    assert_eq!(
        s.pass().end_floor,
        Some(plugin_block(P)),
        "(a) plugin floor"
    );
    s.close_plugin(P);
    s.normalize();
    assert_eq!(
        s.pass().start_floor,
        Some(host_block(COMMAND_PALETTE_POPUP_ID, palette)),
        "(a) start floor"
    );
    // (b)
    let mut s = Scene::new();
    s.add_plugin(Q, PopupScopeDecl::Window, true);
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    assert_eq!(
        s.pass().end_floor,
        Some(plugin_block(P)),
        "(b) top plugin floor"
    );
    s.close_plugin(P);
    s.normalize();
    assert_eq!(
        s.pass().start_floor,
        Some(plugin_block(Q)),
        "(b) start floor"
    );
    // (e)
    let mut s = Scene::new();
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    let palette = s.open_host(COMMAND_PALETTE_POPUP_ID);
    s.settle();
    assert_eq!(
        s.pass().end_floor,
        Some(host_block(COMMAND_PALETTE_POPUP_ID, palette)),
        "(e) host floor"
    );
    s.close_host(palette);
    s.normalize();
    assert_eq!(
        s.pass().start_floor,
        Some(plugin_block(P)),
        "(e) start floor"
    );
    let hits = side_hits(&mut s, tab, 2);
    assert!(
        hits.is_empty(),
        "(e) Tab moved to a covered window widget at {hits:?}"
    );
}

/// T-PC-11(c): Given plugin 하한 하나, When 패스 사이에 그것을 닫고 새 host Window 덮개(아직 안 그림)를 열면, Then
/// 그 몫의 시작 하한은 새 덮개의 막이다(이번 후보의 z 최대). 대조: 이미 순서에 있던 Foreground 창 위젯이 그 첫
/// 패스에 다시 허용되는지 기록한다.
#[test]
fn a_cover_opened_with_the_plugin_close_floors_its_first_pass() {
    use crate::adapters::ui::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID;
    let mut s = Scene::new();
    let fg = LayerId::new(Order::Foreground, Id::unique("plugin_cover_floor_status"));
    let mut allowed = Vec::new();
    s.pass_with(|ctx, _| {
        egui::Area::new(fg.id)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                ui.label("status");
            });
    });
    s.add_plugin(P, PopupScopeDecl::Window, true);
    s.settle();
    s.close_plugin(P);
    let c = s.open_host(REMOTE_TOOL_POPUP_ID);
    s.normalize();
    let first = s.pass_with(|ctx, _| allowed.push(ctx.memory(|m| m.allows_interaction(fg))));
    // 기록(알려진 한계): 새 덮개 C 가 순서에 없는 첫 패스에는 이미 순서에 있던 Foreground 창 위젯이 허용된다.
    assert_eq!(
        allowed,
        [true],
        "foreground window widget allowed in the first pass"
    );
    assert_eq!(first.start_floor, Some(host_block(REMOTE_TOOL_POPUP_ID, c)));
    assert_eq!(first.end_floor, Some(host_block(REMOTE_TOOL_POPUP_ID, c)));
}

/// T-PC-11(d): Given 펼친 plugin Window 배치 덮개가 하한이다, When 같은 인스턴스를 다시 접어 좁은 범위로 돌리면,
/// Then 다음 몫 시작 하한은 없다. 대조: 이 장면의 surface 는 보인다(접힌 셸은 그 surface 안에 그린다).
#[test]
fn refolding_the_expanded_plugin_clears_the_floor() {
    let mut s = Scene::new();
    s.surface = Some(Rect::from_min_size(
        Pos2::new(600.0, 0.0),
        Vec2::new(680.0, 900.0),
    ));
    s.add_plugin(P, PopupScopeDecl::Surface, false);
    s.state.popups.expand_plugin(P);
    s.settle();
    assert_eq!(s.pass().end_floor, Some(plugin_block(P)));
    s.state.popups.refold_plugin(P);
    let seen = s.pass();
    assert_eq!(seen.start_floor, None);
    assert!(
        s.state
            .plugin_popup_layers
            .iter()
            .any(|(_, layer)| *layer == plugin_shell(P)),
        "대조: the folded shell is still drawn"
    );
}

/// 좁은 surface 에서 덮지 않고 접힌 plugin `P` 를 키 주인으로 두 패스 넘게 그린다(셸이 층 순서에 든다). 보기 버튼에
/// Tab 으로 egui 포커스를 두고 그 id 를 돌려준다.
fn collapsed_plugin_with_a_focused_view_button(
    s: &mut Scene,
    mut each: impl FnMut(&Context, &mut crate::state::RequestContext),
) -> Id {
    s.surface = Some(Rect::from_min_size(
        Pos2::new(100.0, 100.0),
        Vec2::new(200.0, 120.0),
    ));
    s.add_plugin(P, PopupScopeDecl::Surface, false);
    s.state.popups.set_focus(Some(
        crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(P),
    ));
    for _ in 0..3 {
        s.pass_with(&mut each);
    }
    assert!(!s.state.popups.plugin_is_expanded(P), "drawn collapsed");
    assert!(
        s.ctx
            .memory(|m| m.layer_ids().any(|l| l == plugin_shell(P))),
        "the collapsed shell is in the layer order"
    );
    for _ in 0..4 {
        assert!(s.feed(tab()), "Tab reaches egui");
        s.pass_with(&mut each);
        if s.focused().is_some() && !s.on_side() {
            return s.focused().expect("view button");
        }
    }
    panic!("Tab did not reach the view button: {:?}", s.focused());
}

/// 층 순서에서 `a` 가 `b` 보다 위인지.
fn ordered_above(ctx: &Context, a: LayerId, b: LayerId) -> bool {
    ctx.memory(|m| {
        let at = |l: LayerId| m.layer_ids().position(|x| x == l);
        matches!((at(a), at(b)), (Some(a), Some(b)) if a > b)
    })
}

/// Enter 로 접힌 `P` 를 펼치고, 처음 펼쳐 그린 패스(막이가 처음 보여 셸 위에 선다)까지 그린다.
fn expand_by_key(s: &mut Scene, mut each: impl FnMut(&Context, &mut crate::state::RequestContext)) {
    assert!(
        s.feed(key(Key::Enter, Modifiers::NONE)),
        "Enter reaches egui"
    );
    s.pass_with(&mut each);
    assert!(s.state.popups.plugin_is_expanded(P), "Enter expands");
    s.pass_with(&mut each);
    assert!(
        ordered_above(&s.ctx, plugin_shell(P), plugin_block(P)),
        "the first expanded pass puts the shell over its block"
    );
}

fn fold_button(id: u64) -> Id {
    Id::unique("plugin_popup.collapse_button").with(id)
}

/// T-PC-18: Given 접힌 채 두 패스 넘게 그린 plugin(보기 버튼 포커스)을 키로 펼쳐 창을 덮게 됐고 처음 펼친 패스에
/// 막이가 셸 위에 섰다, When 바로 다음 입력 몫에 Tab 을 치면, Then 그 패스 시작이 셸을 막이 위로 옮겨 하한은 막이이고
/// 접기 버튼이 포커스를 얻고 창 입력칸은 얻지 않는다. 다음 패스도 하한은 막이이고 접기 버튼은 포커스를 지킨다.
#[test]
fn the_first_tab_after_expanding_a_drawn_collapsed_plugin_reaches_its_fold_button() {
    let mut s = Scene::new();
    collapsed_plugin_with_a_focused_view_button(&mut s, |_, _| {});
    expand_by_key(&mut s, |_, _| {});
    let seen = s.press_tab();
    assert_eq!(s.focused(), Some(fold_button(P)), "first Tab");
    let next = s.pass();
    assert_eq!(
        s.focused(),
        Some(fold_button(P)),
        "the fold button keeps focus"
    );
    assert!(!s.on_side(), "a covered window widget took focus");
    assert_eq!(seen.start_floor, Some(plugin_block(P)), "transition floor");
    assert_eq!(next.start_floor, Some(plugin_block(P)), "settled floor");
}

/// T-PC-18b: Given T-PC-18 장면에서 처음 펼친 패스 다음 패스에 덮개를 누른다(누름은 plugin 레이어를 함께 올린다),
/// When 그 다음 몫에 Tab 을 치면, Then 누름 패스 시작이 셸을 막이 위로 옮겨 함께 올린 뒤에도 셸이 막이 위에 남고,
/// 두 패스 하한은 막이이며 접기 버튼이 포커스를 얻고 그 뒤 패스에도 지킨다. 창 입력칸은 얻지 않는다.
#[test]
fn a_press_on_the_correction_pass_keeps_the_fold_button_reachable() {
    let mut s = Scene::new();
    collapsed_plugin_with_a_focused_view_button(&mut s, |_, _| {});
    expand_by_key(&mut s, |_, _| {});
    {
        let core = &s.session.core_state;
        s.input
            .press(&mut s.state, core, Pos2::new(SIZE.x / 2.0, SIZE.y / 2.0));
    }
    let pressed = s.pass();
    assert!(
        ordered_above(&s.ctx, plugin_shell(P), plugin_block(P)),
        "the press pass keeps the shell over the block"
    );
    let seen = s.press_tab();
    assert_eq!(s.focused(), Some(fold_button(P)), "first Tab");
    s.pass();
    assert_eq!(
        s.focused(),
        Some(fold_button(P)),
        "the fold button keeps focus"
    );
    assert!(!s.on_side(), "a covered window widget took focus");
    assert_eq!(
        pressed.start_floor,
        Some(plugin_block(P)),
        "press pass floor"
    );
    assert_eq!(seen.start_floor, Some(plugin_block(P)), "Tab pass floor");
}

/// T-PC-18c(기록 행): Given 접힌 셸이 층 순서에 든 뒤 창 범위 Foreground 위젯 레이어(상태 막대 같은 자리)를 하나 더
/// 순서에 넣었다(셸 위), When 키로 펼친 뒤 전이 패스에 Tab 을 치면, Then 그 위젯 레이어가 셸과 막이 사이에
/// 끼는지, 입력 허용과 Tab 포커스를 기록한다. 그 다음 패스의 허용도 기록한다.
#[test]
fn a_window_foreground_layer_between_the_shell_and_the_block_is_recorded_on_the_transition_pass() {
    const FG: &str = "plugin_cover_floor_window_foreground";
    let fg_layer = LayerId::new(Order::Foreground, Id::unique(FG));
    let allowed = std::cell::RefCell::new(Vec::<bool>::new());
    let fg_button = std::cell::Cell::new(None);
    let mut s = Scene::new();
    let mut quiet = |_: &Context, _: &mut crate::state::RequestContext| {};
    collapsed_plugin_with_a_focused_view_button(&mut s, &mut quiet);
    let mut fg = |ctx: &Context, _: &mut crate::state::RequestContext| {
        allowed
            .borrow_mut()
            .push(ctx.memory(|m| m.allows_interaction(fg_layer)));
        egui::Area::new(Id::unique(FG))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(8.0, 860.0))
            .show(ctx, |ui| {
                fg_button.set(Some(ui.button("fg").id));
            });
    };
    s.pass_with(&mut fg);
    s.pass_with(&mut fg);
    assert!(
        ordered_above(&s.ctx, plugin_shell(P), fg_layer),
        "the visible popup is above the window foreground widget"
    );
    expand_by_key(&mut s, &mut fg);
    // 펼친 패스에서도 창 위젯은 셸 아래에 남는다.
    assert!(
        ordered_above(&s.ctx, plugin_shell(P), fg_layer),
        "the shell went over the window foreground layer"
    );
    allowed.borrow_mut().clear();
    assert!(s.feed(tab()), "Tab reaches egui");
    let seen = s.pass_with(&mut fg);
    let transition_focus = s.focused();
    s.pass_with(&mut fg);
    assert_eq!(seen.start_floor, Some(plugin_block(P)), "transition floor");
    // 기록: 전이 패스와 다음 패스 모두 창 Foreground 레이어는 막히고, Tab 은 접기 버튼으로 간다.
    assert_eq!(
        *allowed.borrow(),
        vec![false, false],
        "fg allowed on (transition, next)"
    );
    assert_eq!(transition_focus, Some(fold_button(P)), "transition Tab");
    assert_ne!(
        transition_focus,
        fg_button.get(),
        "the window foreground widget took Tab"
    );
}

/// T-PC-18d: Given 접힌 채 그린 plugin(보기 버튼 포커스)을 키로 펼치고, 처음 펼친 패스에 팝업 층보다 먼저 그리는
/// 창 Foreground Area X 를 처음 그렸다(층 순서가 셸 < X < 막이), When 바로 다음 입력 몫에 Tab 을 치면, Then 그 패스
/// 시작이 셸을 막이 바로 위로 옮겨 X 는 막이 아래라 입력이 막히고, Tab 은 X 가 아닌 접기 버튼으로 간다. 다음 패스도
/// X 는 막히고 접기 버튼이 포커스를 지킨다.
#[test]
fn a_window_area_first_drawn_on_the_expanded_pass_is_blocked_on_the_next_pass() {
    let x = Id::unique("plugin_cover_floor_window_area");
    let x_layer = LayerId::new(Order::Foreground, x);
    let mut s = Scene::new();
    collapsed_plugin_with_a_focused_view_button(&mut s, |_, _| {});
    assert!(
        s.feed(key(Key::Enter, Modifiers::NONE)),
        "Enter reaches egui"
    );
    s.pass();
    assert!(s.state.popups.plugin_is_expanded(P), "Enter expands");
    s.window_area = Some(x);
    s.pass();
    assert!(
        ordered_above(&s.ctx, plugin_shell(P), plugin_block(P))
            && ordered_above(&s.ctx, plugin_block(P), x_layer),
        "the expanded pass places both the shell and cover above the window area"
    );
    assert!(s.feed(tab()), "Tab reaches egui");
    let transition = s.pass();
    let transition_focus = s.focused();
    let next = s.pass();
    assert_eq!(
        transition.start_floor,
        Some(plugin_block(P)),
        "transition floor"
    );
    assert_eq!(
        transition.window_area_allowed,
        Some(false),
        "the window area is blocked on the transition pass"
    );
    assert_eq!(transition_focus, Some(fold_button(P)), "transition Tab");
    assert_ne!(
        transition_focus, transition.window_area_button,
        "the window area took Tab"
    );
    assert_eq!(
        next.window_area_allowed,
        Some(false),
        "the window area is blocked on the next pass"
    );
    assert_eq!(
        s.focused(),
        Some(fold_button(P)),
        "the fold button keeps focus"
    );
    assert!(!s.on_side(), "a covered window widget took focus");
}

/// The host sees a newly placed cover immediately. Hiding its scope or closing it
/// between the two draws also removes both the visible shell and the input barrier.
#[test]
fn host_hit_testing_and_plugin_paint_share_the_current_placement() {
    let mut scene = Scene::new();
    scene.add_plugin(P, PopupScopeDecl::Surface, true);
    let shown = scene.surface;
    let point = shown.unwrap().center();
    for (visible, close_during_pass) in [(true, false), (false, false), (true, true)] {
        scene.surface = if visible { shown } else { None };
        let layout = scene.layout();
        let manager = Some(PluginDisplay::new(&scene.mgr));
        let state = &mut scene.state;
        let engine = scene.session.read();
        scene
            .ctx
            .run_pass(Default::default(), |ctx| {
                let prepared = prepare_plugin_popups(ctx, state, manager, Some(&layout));
                assert_eq!(state.popup_pointer_target(point).is_some(), visible);
                assert_eq!(!state.popup_paint.plugin.covers.is_empty(), visible);
                if visible {
                    let region = state.popup_pointer_target(point).unwrap();
                    let node = crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(P);
                    assert_eq!(
                        region.live_owner(&state.popups),
                        Some((node, state.popups.plugin_node_key(P).unwrap()))
                    );
                    if close_during_pass {
                        state.popups.detach_plugin(P);
                        state.popups.mount_plugin_for_test(P, PopupScope::Window);
                        assert!(
                            region.live_owner(&state.popups).is_none(),
                            "the same plugin id now names another node"
                        );
                    }
                }
                draw_prepared_plugin_popups(ctx, state, &engine, manager, Some(&layout), prepared);
                let drawn = visible && !close_during_pass;
                assert_eq!(state.popup_pointer_target(point).is_some(), drawn);
                assert_eq!(!state.plugin_popup_layers.is_empty(), drawn);
                assert_eq!(!state.popup_paint.plugin.covers.is_empty(), drawn);
            })
            .textures_delta
            .clear();
    }
}

#[test]
fn window_buttons_cannot_take_a_click_before_or_after_a_cover_opens() {
    fn click(s: &mut Scene, pos: Pos2) -> bool {
        s.input.queue_mut().push(egui::Event::PointerMoved(pos));
        s.pass();
        s.input.press(&mut s.state, &s.session.core_state, pos);
        s.pass();
        s.input.queue_mut().push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        s.pass().window_area_clicked
    }

    for before in [true, false] {
        let mut s = Scene::new();
        let id = Id::unique("window_button_behind_cover");
        let layer = LayerId::new(Order::Foreground, id);
        if before {
            s.window_area = Some(id);
            s.settle();
        }
        s.open_plugin_by_user(P);
        s.settle();
        s.window_area = Some(id);
        s.settle();
        let button = s.pass().window_area_button.unwrap();
        let point = s.ctx.read_response(button).unwrap().rect.center();
        assert!(
            ordered_above(&s.ctx, plugin_block(P), layer),
            "before={before}"
        );
        assert!(
            !click(&mut s, point),
            "covered button received click, before={before}"
        );
        assert!(ordered_above(&s.ctx, plugin_block(P), layer));
        s.close_plugin(P);
        s.settle();
        let unblocked = s.pass();
        assert_eq!(unblocked.window_area_allowed, Some(true));
        let response = s
            .ctx
            .read_response(unblocked.window_area_button.unwrap())
            .unwrap();
        let exposed = response.rect.center();
        assert_eq!(
            s.ctx.layer_id_at(exposed),
            Some(layer),
            "button is topmost after closing"
        );
        assert!(
            click(&mut s, exposed),
            "uncovered button missed click, before={before}, covered={point:?}, exposed={exposed:?}"
        );
    }
}

#[test]
fn a_focused_partial_cover_from_a_plugin_releases_tab_when_closed() {
    let mut s = Scene::new();
    s.surface = Some(Rect::from_min_size(
        Pos2::new(600.0, 0.0),
        Vec2::new(680.0, 900.0),
    ));
    s.add_plugin(P, PopupScopeDecl::Surface, true);
    crate::plugin_bridge::popup_scope::focus_opened_popup(
        &mut s.state,
        &s.mgr,
        P,
        crate::plugin_bridge::popup_scope::PopupOpener::UserCommand,
    );
    s.settle();
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        s.input.queue_mut().push(key(Key::Tab, modifiers));
        let seen = s.pass();
        assert_eq!(seen.start_floor, Some(plugin_block(P)));
        assert_eq!(seen.end_floor, None);
        assert!(!s.on_side());
    }
    s.close_plugin(P);
    s.settle();
    s.press_tab();
    assert!(s.on_side());
}
