//! 펼치기·접기 키 뒤에 같은 묶음으로 온 Esc 는 그 키를 그린 패스가 남긴 펼침으로 판정한다. 창 입구 맨 앞의 보류 검사
//! (`EditKeyState::hold_front`)가 egui 가 아직 처리하지 않은 앞 입력 뒤의 키를 그 입력을 가져간 패스 뒤로 미루고, 다시
//! 들어온 Esc 의 단계 4·11 이 그때의 표시 상태를 읽는다.
//!
//! 창 입구 한 사건은 제품 순서(보류 검사 → 키면 포커스 정규화 → 끊기·단계 4 → egui 게이트 → 단계 11)로 밟고
//! (`WindowInput`), 패스는 제품 패스 함수(`run_input_pass`) 안에서 창 프레임의 팝업 부분(오버레이 프레임 시작 → 결속 범위
//! 동기화 → host 팝업 층 → plugin 팝업)을 그린다. 판정은 Esc 를 판정한 그 호출의 값(그 직전 펼침, 단계 4 수신자, 단계
//! 11 직후 포커스)으로 하고, 한 행의 입력과 패스를 모두 진행해 기록을 모은 뒤 단언한다.

use egui::{Context, Event};
use tasty_plugin_manifest::{PopupContribute, PopupRendering, PopupScopeDecl, PopupSizeHint};

use super::repro::screen;
use super::{PANE_R, SURFACE_R, layout, scene, surface_rect_r};
use crate::adapters::ui::input::edit_key::LineItem;
use crate::adapters::ui::input::key_nodes::KeyDecision;
use crate::adapters::ui::input::key_route::{KeyReceiver, Routed};
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::frame::draw_popup_layer;
use crate::adapters::ui::popup::window_input_test_support::{PassHook, WindowInput};
use crate::adapters::ui::popup::{
    PopupEscape, PopupFit, PopupId, PopupInstanceId, PopupKeyboard, PopupScope, PopupState,
};
use crate::gfx::gpu::edit_keys::{EditKeyOwner, EditKeyState, HeldEvent, LineEntry};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::plugin::PluginManager;
use crate::plugin_bridge::popup_render::draw_plugin_popups;
use crate::state::RequestContext;
use crate::state::focus_node::FocusNode;

const G_ID: PopupId = "fold_escape_test";
/// plugin 팝업 P 의 인스턴스 ID.
const P: u64 = 31;

/// 창 입구에 줄 서는 사건의 대역.
#[derive(Clone, Debug)]
enum Ev {
    /// 키 사건 하나와 그 사건이 egui 에 남기는 원시 사건들(첫 사건이 판정할 키다).
    Key(Vec<Event>),
    /// 수식키 없는 Esc 누름.
    Escape,
    /// 주 버튼 누름.
    Press(egui::Pos2),
    /// 주 버튼 뗌.
    Release(egui::Pos2),
}

impl HeldEvent for Ev {
    fn press(&self) -> Option<(&winit::keyboard::Key, winit::keyboard::PhysicalKey)> {
        None
    }
    fn queues_behind_hold(&self) -> bool {
        self.is_key()
    }
    fn is_pointer(&self) -> bool {
        matches!(self, Self::Press(_) | Self::Release(_))
    }
    fn is_key(&self) -> bool {
        matches!(self, Self::Key(_) | Self::Escape)
    }
    fn interrupts_await(&self) -> bool {
        matches!(self, Self::Press(_))
    }
}

impl LineEntry<Ev> for Ev {
    fn line_item(&self, at: std::time::Instant) -> LineItem<Ev> {
        LineItem::Event(self.clone(), at)
    }
}

fn key_event(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn enter() -> Ev {
    Ev::Key(vec![key_event(egui::Key::Enter)])
}

fn space() -> Ev {
    Ev::Key(vec![key_event(egui::Key::Space), Event::Text(" ".into())])
}

/// 단축키와 겹치지 않는 무수식 글자 누름.
fn letter() -> Ev {
    Ev::Key(vec![key_event(egui::Key::Q), Event::Text("q".into())])
}

/// 펼침·접힘을 일으키는 앞 전이 입력(Enter·Space 누름, 주 버튼 누름·뗌).
fn is_fold_input(e: &Event) -> bool {
    matches!(
        e,
        Event::Key {
            key: egui::Key::Enter | egui::Key::Space,
            pressed: true,
            ..
        } | Event::PointerButton {
            button: egui::PointerButton::Primary,
            ..
        }
    )
}

/// 관찰하는 팝업 노드.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Host(PopupInstanceId),
    Plugin(u64),
}

/// Esc 한 번의 창 입구 기록.
#[derive(Clone, Debug, Default)]
struct EscapeEntry {
    /// 이 입구 앞에 그린 패스 수.
    after_passes: usize,
    /// 보류 검사가 이 Esc 를 줄에 세웠는지.
    held: bool,
    /// 창 입구에 왔을 때(보류 검사 전) 아직 패스가 꺼내지 않은 창 큐에 앞 전이 입력(Enter·Space 누름, 주 버튼
    /// 누름·뗌)이 있었는지.
    waited_fold_input: bool,
    /// 보류 검사를 지났을 때 그 직전 egui 큐의 사건 수.
    queued_before: usize,
    /// ① 판정 직전 관찰 노드의 펼침.
    expanded: Option<bool>,
    /// ② 그 호출이 단계 8·11 에 넘긴 단계 4 수신자.
    receiver: Option<KeyReceiver>,
    /// ③ 단계 11 직후 포커스 노드.
    node_after: Option<FocusNode>,
    /// ③ 단계 11 직후 host 인스턴스 포커스(host 관찰일 때).
    focused_after: Option<bool>,
    /// 그 호출이 Esc 를 egui 큐에 실었는지.
    fed: bool,
}

/// 패스 하나의 기록.
#[derive(Clone, Debug)]
struct PassEntry {
    /// 꺼낸 사건에 Enter·Space·누름·뗌이 있었는지.
    took_fold_input: bool,
    /// 몫 필터 뒤 이 패스에 실제로 든 사건에 주 버튼 누름이 있었는지.
    drawn_press: bool,
    /// 몫 필터 뒤 이 패스에 실제로 든 사건에 주 버튼 뗌이 있었는지.
    drawn_release: bool,
    /// 패스 뒤 관찰 노드의 펼침.
    expanded_after: bool,
    /// 패스 뒤 관찰 노드가 열려 있는지(host 는 인스턴스가 남았는지, plugin 은 관리자에 남았는지).
    open_after: bool,
}

struct Scene {
    state: RequestContext,
    session: crate::runtime::engine_session::EngineSession,
    mgr: PluginManager,
    ctx: Context,
    input: WindowInput,
    line: EditKeyState<Ev>,
    target: Target,
    passes: Vec<PassEntry>,
    escapes: Vec<EscapeEntry>,
    /// 글자 키가 보류 검사를 지났을 때의 단계 4 수신자.
    letter: Option<KeyReceiver>,
}

fn receiver_of(decision: KeyDecision) -> Option<KeyReceiver> {
    match decision {
        KeyDecision::Path(Routed { receiver, .. }) => Some(receiver),
        KeyDecision::Current => None,
    }
}

impl Scene {
    fn expanded(&self) -> bool {
        match self.target {
            Target::Host(g) => self.state.popups.instance(g).is_some_and(|p| p.expanded()),
            Target::Plugin(id) => self.state.popups.plugin_expanded().contains(&id),
        }
    }

    fn open(&self) -> bool {
        match self.target {
            Target::Host(g) => self.state.popups.instance(g).is_some_and(|p| p.open),
            Target::Plugin(id) => self.mgr.popup_instances().any(|(pid, _)| pid == id),
        }
    }

    fn node(&mut self) -> FocusNode {
        let engine = self.session.borrow_mut();
        self.state.focus_node(&engine.read())
    }

    /// 창 입구 한 사건: 보류 검사 → 키면 포커스 정규화 → 창 단계(`WindowInput`).
    fn enter(&mut self, ev: Ev) {
        let handed = self.state.popups.has_undrawn_handed_escape();
        let waited_fold_input =
            matches!(ev, Ev::Escape) && self.input.queue_mut().iter().any(is_fold_input);
        let held = self.line.hold_front(
            &ev,
            EditKeyOwner::Window,
            self.input.queue_mut(),
            handed,
            std::time::Instant::now(),
        );
        if held {
            if matches!(ev, Ev::Escape) {
                self.escapes.push(EscapeEntry {
                    after_passes: self.passes.len(),
                    held: true,
                    waited_fold_input,
                    ..Default::default()
                });
            }
            return;
        }
        // ① Esc 판정 직전 관찰 노드의 펼침. 아래 포커스 정규화는 펼침을 바꾸지 않는다.
        let expanded = matches!(ev, Ev::Escape).then(|| self.expanded());
        let engine = self.session.borrow_mut();
        let read = engine.read();
        if ev.is_key() {
            self.state.normalize_focus(&read);
        }
        match ev {
            Ev::Key(events) => {
                let is_letter = matches!(
                    events.first(),
                    Some(Event::Key {
                        key: egui::Key::Q,
                        ..
                    })
                );
                self.input.key_events(&mut self.state, &read, false, events);
                if is_letter {
                    self.letter = receiver_of(self.input.last_decision());
                }
            }
            Ev::Escape => {
                let queued_before = self.input.queue_mut().len();
                self.input.escape(&self.ctx, &mut self.state, &read, true);
                let receiver = receiver_of(self.input.last_escape_decision());
                let node_after = self.state.focus_node(&read);
                let focused_after = match self.target {
                    Target::Host(g) => Some(self.state.popups.is_instance_focused(g)),
                    Target::Plugin(_) => None,
                };
                self.escapes.push(EscapeEntry {
                    after_passes: self.passes.len(),
                    held: false,
                    waited_fold_input,
                    queued_before,
                    expanded,
                    receiver,
                    node_after: Some(node_after),
                    focused_after,
                    fed: self.input.escape_fed(),
                });
            }
            Ev::Press(pos) => self.input.press(&mut self.state, &read, pos),
            Ev::Release(pos) => self.input.queue_mut().push(Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }),
        }
    }

    /// 창의 egui 패스 하나. 꺼낸 몫을 보류 검사에 알리고, 패스 뒤 풀린 줄을 창 입구로 다시 보낸다.
    fn pass(&mut self) {
        let mut taken: Vec<Event> = Vec::new();
        let output = {
            let engine = self.session.borrow_mut();
            let read = engine.read();
            let mgr = &self.mgr;
            let line = &mut self.line;
            let (drawn, output) = self.input.run_pass(
                &mut self.state,
                &self.ctx,
                screen(),
                &mut HeldPastes::default(),
                &mut |hook| {
                    if let PassHook::Taken(_, events) = hook {
                        line.input_taken(events);
                        taken.clone_from(events);
                    }
                },
                |ctx, state| {
                    crate::state::webview_overlay::begin_frame(ctx, &mut state.webview_overlay);
                    crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
                        state,
                        mgr.popup_instances(),
                    );
                    draw_popup_layer(ctx, state, &read, &layout());
                    draw_plugin_popups(
                        ctx,
                        state,
                        &read,
                        Some(crate::app::plugin_display::PluginDisplay::new(mgr)),
                        Some(&layout()),
                    );
                },
            );
            (drawn, output)
        };
        let (drawn, output) = output;
        let drawn_button = |pressed: bool| {
            drawn.iter().any(|e| {
                matches!(e, Event::PointerButton { button: egui::PointerButton::Primary, pressed: p, .. } if *p == pressed)
            })
        };
        let platform = self.line.after_pass(output.platform_output, &self.ctx);
        drop(platform);
        let took_fold_input = taken.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: egui::Key::Enter | egui::Key::Space,
                    pressed: true,
                    ..
                } | Event::PointerButton { .. }
            )
        });
        self.passes.push(PassEntry {
            took_fold_input,
            drawn_press: drawn_button(true),
            drawn_release: drawn_button(false),
            expanded_after: self.expanded(),
            open_after: self.open(),
        });
        if let Some(release) = self.line.take_release(EditKeyOwner::Window) {
            for item in release.split().1 {
                if let Some(ev) = item.event().cloned() {
                    self.enter(ev);
                }
            }
        }
    }

    /// 남은 몫과 줄이 모두 빌 때까지 그린다.
    fn settle(&mut self) {
        for _ in 0..16 {
            if self.input.is_empty() && !self.line.busy() {
                return;
            }
            self.pass();
        }
        panic!("입력이 정착하지 않는다: {:?}", self.record());
    }

    /// 한 묶음: 사건을 차례로 창 입구에 넣고(그사이 패스 없음) 정착할 때까지 그린다.
    fn run(&mut self, batch: Vec<Ev>) {
        for ev in batch {
            self.enter(ev);
        }
        self.settle();
    }

    fn record(&self) -> String {
        format!(
            "passes={:?} escapes={:?} letter={:?}",
            self.passes, self.escapes, self.letter
        )
    }

    /// 보류되지 않은(실제로 판정된) Esc 기록.
    fn judged_escape(&self) -> EscapeEntry {
        let judged: Vec<&EscapeEntry> = self.escapes.iter().filter(|e| !e.held).collect();
        assert_eq!(judged.len(), 1, "Esc 판정은 한 번이다: {}", self.record());
        judged[0].clone()
    }
}

/// 빈 시험 plugin 관리자.
fn empty_manager() -> PluginManager {
    PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    )
}

/// R 범위에 접히는 host 팝업 G 하나를 포커스로 연 장면. 정착한 빈 패스 뒤 G 는 접힌 포커스 노드다.
fn host_scene(escape: PopupEscape) -> (Scene, PopupInstanceId) {
    crate::i18n::init("en");
    let (mut state, session) = scene(PANE_R);
    state.popups.register(PopupState::new(
        G_ID,
        "g",
        egui::vec2(200.0, 100.0),
        PopupScope::Window,
    ));
    let g = state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(G_ID, PopupScope::Surface(SURFACE_R)).focused(),
            true,
        )
        .expect("G 를 연다");
    {
        let p = state.popups.instance_mut(g).unwrap();
        p.close_on_outside_click = false;
        p.arrange.fit = PopupFit::Collapse;
        p.escape = escape;
        p.keyboard = PopupKeyboard::Text;
        p.size_user_overridden = true;
        // R(450 폭)보다 넓어 접히고, 창(900x700)에는 들어간다.
        p.set_needed_size(egui::vec2(700.0, 400.0));
    }
    let mut s = Scene {
        state,
        session,
        mgr: empty_manager(),
        ctx: Context::default(),
        input: WindowInput::default(),
        line: EditKeyState::default(),
        target: Target::Host(g),
        passes: Vec::new(),
        escapes: Vec::new(),
        letter: None,
    };
    s.pass();
    s.pass();
    let p = s.state.popups.instance(g).unwrap();
    assert!(p.collapsed(), "G 는 접혔다");
    assert!(!p.look.covers_scope, "G 는 덮지 않는 팝업이다");
    assert_eq!(
        s.node(),
        FocusNode::Popup(PopupNode::Host(g)),
        "G 가 포커스 노드다"
    );
    assert_eq!(
        s.state.popups.popups.iter().filter(|p| p.open).count(),
        1,
        "장면에 다른 팝업은 없다"
    );
    s.passes.clear();
    (s, g)
}

/// 접힌 G 를 펼치고 접기 버튼에 egui 키 포커스를 준 장면.
fn expanded_scene(escape: PopupEscape) -> (Scene, PopupInstanceId) {
    let (mut s, g) = host_scene(escape);
    s.state.popups.expand(g);
    // 펼친 첫 패스에 새로 생긴 덮음 막이가 층 순서 맨 위에 서고, 그 패스 끝에 창 하한이 된다. 다음 패스는 G 의
    // 레이어가 하한 아래라 포커스를 받지 못하고, 그 패스에 G 가 앞으로 올라온다. 포커스는 그다음 패스부터 받는다.
    s.pass();
    s.pass();
    s.ctx
        .memory_mut(|m| m.request_focus(egui::Id::new("popup.collapse_button").with(g.0)));
    s.pass();
    assert!(
        s.state.popups.instance(g).unwrap().expanded(),
        "G 는 펼쳤다"
    );
    assert_eq!(
        s.ctx.memory(|m| m.focused()),
        Some(egui::Id::new("popup.collapse_button").with(g.0)),
        "접기 버튼이 egui 키 포커스를 가진다"
    );
    assert_eq!(s.node(), FocusNode::Popup(PopupNode::Host(g)));
    s.passes.clear();
    (s, g)
}

/// 펼치기 입력(`fold`) 뒤 같은 묶음의 [Esc, 글자]. Esc 는 펼친 팝업의 규칙(포커스 유지, 다시 접기)이다(M1~M3·M6).
fn assert_escape_after_expand(s: &mut Scene, g: PopupInstanceId, fold: Vec<Ev>) {
    let mut batch = fold;
    batch.push(Ev::Escape);
    batch.push(letter());
    s.run(batch);
    let rec = s.record();
    let fold_pass = s
        .passes
        .iter()
        .position(|p| p.took_fold_input)
        .unwrap_or_else(|| panic!("앞 입력을 가져간 패스가 있다: {rec}"));
    let first = s.escapes.first().cloned().unwrap_or_default();
    assert!(
        first.after_passes == 0 && first.waited_fold_input,
        "첫 Esc 는 패스 전에 왔고 그때 창 큐에 앞 전이 입력이 있었다: {rec}"
    );
    assert!(
        first.held,
        "escape behind a waiting fold input was not held(첫 Esc 앞 창 큐에 앞 전이 입력이 있었는데 보류 검사가 줄에 세우지 않았다): {rec}"
    );
    assert!(
        s.passes[fold_pass].expanded_after,
        "앞 입력의 패스가 G 를 펼친다: {rec}"
    );
    let esc = s.judged_escape();
    assert!(
        esc.after_passes > fold_pass,
        "escape judged before the fold pass(Esc 판정은 앞 입력의 패스 뒤다): {rec}"
    );
    assert_eq!(
        esc.queued_before, 0,
        "escape judged before the fold pass(Esc 판정 때 창 큐에 앞 입력이 남지 않았다): {rec}"
    );
    assert_eq!(
        esc.expanded,
        Some(true),
        "escape judged before the fold pass: {rec}"
    );
    assert_eq!(
        esc.receiver,
        Some(KeyReceiver::Popup(g)),
        "Esc 의 단계 4 수신자는 G 다: {rec}"
    );
    assert_eq!(
        esc.focused_after,
        Some(true),
        "escape released the focus of an expanded popup: {rec}"
    );
    let p = s.state.popups.instance(g).expect("G 는 열려 있다");
    assert!(
        p.collapsed(),
        "expanded popup stayed expanded after escape: {rec}"
    );
    assert!(
        s.passes.iter().all(|p| p.open_after),
        "G 는 닫히지 않는다: {rec}"
    );
    assert_eq!(
        s.node(),
        FocusNode::Popup(PopupNode::Host(g)),
        "G 가 포커스 노드다: {rec}"
    );
    assert_eq!(
        s.letter,
        Some(KeyReceiver::Popup(g)),
        "뒤 글자는 G 가 받는다: {rec}"
    );
}

/// M0. Given 접힌 G(Close)가 포커스 노드, When [Esc, 글자], Then Esc 는 접힌 팝업 규칙으로 G 를 닫고 글자는 R 터미널이 받는다.
#[test]
fn m0_an_escape_alone_closes_a_collapsed_popup() {
    let (mut s, g) = host_scene(PopupEscape::Close);
    s.run(vec![Ev::Escape, letter()]);
    let rec = s.record();
    let esc = s.judged_escape();
    assert_eq!(
        esc.expanded,
        Some(false),
        "escape judged before the fold pass: {rec}"
    );
    assert_eq!(esc.receiver, Some(KeyReceiver::Popup(g)), "{rec}");
    assert_eq!(
        esc.focused_after,
        Some(false),
        "단계 11 이 G 의 포커스를 푼다: {rec}"
    );
    assert_closed_by_the_escape_pass(&s, &esc);
    assert!(
        s.state.popups.instance(g).is_none(),
        "collapsed popup was not closed by escape: {rec}"
    );
    assert_eq!(
        s.letter,
        Some(KeyReceiver::Surface(SURFACE_R)),
        "뒤 글자는 R 터미널이 받는다: {rec}"
    );
}

/// G 를 닫은 패스가 Esc 판정 뒤 첫 패스(그 Esc 를 그린 패스)다. 이 장면에서 G 를 닫는 길은 그 패스의 중앙 단계 닫기
/// (`CloseBy(Escape)`)뿐이다(바깥 클릭 닫기를 껐고 범위 대상 R 은 남는다). 닫기 요청은 팝업 층 안에서 바로 적용된다.
fn assert_closed_by_the_escape_pass(s: &Scene, esc: &EscapeEntry) {
    let rec = s.record();
    let closed_at = s
        .passes
        .iter()
        .position(|p| !p.open_after)
        .unwrap_or_else(|| panic!("collapsed popup was not closed by escape: {rec}"));
    assert_eq!(
        closed_at, esc.after_passes,
        "Esc 를 그린 패스가 G 를 닫는다: {rec}"
    );
}

/// M1. Given 접힌 G(Close), When [Enter, Esc, 글자], Then Esc 는 펼친 G 의 규칙이다.
#[test]
fn m1_an_escape_after_enter_follows_the_expanded_popup() {
    let (mut s, g) = host_scene(PopupEscape::Close);
    assert_escape_after_expand(&mut s, g, vec![enter()]);
}

/// M2. M1 과 같고 선언이 Unfocus 다.
#[test]
fn m2_an_escape_after_enter_follows_the_expanded_unfocus_popup() {
    let (mut s, g) = host_scene(PopupEscape::Unfocus);
    assert_escape_after_expand(&mut s, g, vec![enter()]);
}

/// M3. M1 과 같고 펼치기 키가 Space 다.
#[test]
fn m3_an_escape_after_space_follows_the_expanded_popup() {
    let (mut s, g) = host_scene(PopupEscape::Close);
    assert_escape_after_expand(&mut s, g, vec![space()]);
}

/// M6. M1 과 같고 펼치기가 보기 버튼 완결 클릭이다. 창의 누름 판정도 G 를 대상으로 본다.
#[test]
fn m6_an_escape_after_a_view_button_click_follows_the_expanded_popup() {
    let (mut s, g) = host_scene(PopupEscape::Close);
    let at = s
        .state
        .popups
        .instance(g)
        .unwrap()
        .collapsed_frame()
        .expect("G 는 보기 버튼 프레임이 있다")
        .rect
        .center();
    assert!(surface_rect_r().contains(at));
    s.enter(Ev::Press(at));
    assert_eq!(
        s.node(),
        FocusNode::Popup(PopupNode::Host(g)),
        "창의 누름 판정이 G 를 대상으로 본다"
    );
    assert_escape_after_expand(&mut s, g, vec![Ev::Release(at)]);
    let rec = s.record();
    let expand_pass = s
        .passes
        .iter()
        .position(|p| p.expanded_after)
        .unwrap_or_else(|| panic!("G 를 펼친 패스가 있다: {rec}"));
    let p = &s.passes[expand_pass];
    assert!(
        p.drawn_press && p.drawn_release,
        "G 를 처음 펼친 패스에 주 버튼 누름과 뗌이 둘 다 들었다: {rec}"
    );
}

/// 접기 버튼 Enter 뒤 같은 묶음의 [Esc, 글자]. Esc 는 접힌 팝업 규칙이다(M4·M5). 접은 뒤 기록을 돌려준다.
fn escape_after_refold(s: &mut Scene, g: PopupInstanceId) -> EscapeEntry {
    s.run(vec![enter(), Ev::Escape, letter()]);
    let rec = s.record();
    let fold_pass = s
        .passes
        .iter()
        .position(|p| p.took_fold_input)
        .unwrap_or_else(|| panic!("앞 입력을 가져간 패스가 있다: {rec}"));
    let first = s.escapes.first().cloned().unwrap_or_default();
    assert!(
        first.after_passes == 0 && first.waited_fold_input,
        "첫 Esc 는 패스 전에 왔고 그때 창 큐에 앞 전이 입력이 있었다: {rec}"
    );
    assert!(
        first.held,
        "escape behind a waiting fold input was not held(첫 Esc 앞 창 큐에 앞 전이 입력이 있었는데 보류 검사가 줄에 세우지 않았다): {rec}"
    );
    assert!(
        !s.passes[fold_pass].expanded_after,
        "앞 입력의 패스가 G 를 접는다: {rec}"
    );
    let esc = s.judged_escape();
    assert!(
        esc.after_passes > fold_pass,
        "escape judged before the fold pass(Esc 판정은 앞 입력의 패스 뒤다): {rec}"
    );
    assert_eq!(
        esc.queued_before, 0,
        "escape judged before the fold pass(Esc 판정 때 창 큐에 앞 입력이 남지 않았다): {rec}"
    );
    assert_eq!(
        esc.expanded,
        Some(false),
        "escape judged before the fold pass: {rec}"
    );
    assert_eq!(
        esc.receiver,
        Some(KeyReceiver::Popup(g)),
        "Esc 의 단계 4 수신자는 G 다: {rec}"
    );
    assert_eq!(
        esc.focused_after,
        Some(false),
        "단계 11 이 G 의 포커스를 푼다: {rec}"
    );
    assert_eq!(
        s.letter,
        Some(KeyReceiver::Surface(SURFACE_R)),
        "뒤 글자는 R 터미널이 받는다: {rec}"
    );
    esc
}

/// M4. Given 펼친 G(Unfocus)의 접기 버튼이 키 포커스, When [Enter, Esc, 글자], Then G 는 접힌 채 포커스를 잃는다.
#[test]
fn m4_an_escape_after_the_collapse_key_follows_the_collapsed_unfocus_popup() {
    let (mut s, g) = expanded_scene(PopupEscape::Unfocus);
    escape_after_refold(&mut s, g);
    let rec = s.record();
    let p = s.state.popups.instance(g).expect("G 는 열려 있다");
    assert!(p.collapsed(), "G 는 접혔다: {rec}");
    assert!(
        !s.state.popups.is_instance_focused(g),
        "G 는 포커스가 없다: {rec}"
    );
    assert!(
        s.passes.iter().all(|p| p.open_after),
        "G 는 닫히지 않는다: {rec}"
    );
}

/// M5. M4 와 같고 선언이 Close 다. Esc 는 접힌 G 를 닫는다.
#[test]
fn m5_an_escape_after_the_collapse_key_closes_the_collapsed_popup() {
    let (mut s, g) = expanded_scene(PopupEscape::Close);
    let esc = escape_after_refold(&mut s, g);
    let rec = s.record();
    assert_closed_by_the_escape_pass(&s, &esc);
    assert!(
        s.state.popups.instance(g).is_none(),
        "collapsed popup was not closed by escape: {rec}"
    );
}

/// R 범위에 결속된 plugin 팝업 P. R(450 폭)보다 넓어 기본 `Collapse`로 접힌다.
fn plugin_popup(
    escape: tasty_plugin_protocol::popup_decl::PopupEscape,
) -> tasty_host_plugin::PopupInstance {
    let layout = tasty_plugin_manifest::PopupLayout {
        escape,
        ..Default::default()
    };
    tasty_host_plugin::PopupInstance {
        plugin_id: "com.example.fold".into(),
        popup_id: "fold".into(),
        contribute: PopupContribute {
            id: "fold".into(),
            trigger: tasty_plugin_manifest::PopupTrigger::Ipc,
            size_hint: Some(PopupSizeHint {
                width: 700,
                height: 400,
            }),
            anchor: crate::plugin::manifest::PopupAnchor::ScreenCenter,
            scope: PopupScopeDecl::Surface,
            dismiss_on_outside_click: false,
            rendering: PopupRendering::EguiMesh,
            layout,
        },
        z_seq: 1,
    }
}

/// 접힌 plugin 팝업 P 하나가 포커스 노드인 장면.
fn plugin_scene(escape: tasty_plugin_protocol::popup_decl::PopupEscape) -> Scene {
    crate::i18n::init("en");
    let (mut state, session) = scene(PANE_R);
    state
        .popups
        .mount_plugin_for_test(P, PopupScope::Surface(SURFACE_R));
    let mut mgr = empty_manager();
    mgr.insert_popup_instance_for_test(P, plugin_popup(escape));
    let mut s = Scene {
        state,
        session,
        mgr,
        ctx: Context::default(),
        input: WindowInput::default(),
        line: EditKeyState::default(),
        target: Target::Plugin(P),
        passes: Vec::new(),
        escapes: Vec::new(),
        letter: None,
    };
    s.pass();
    s.state.popups.set_focus(Some(PopupNode::Plugin(P)));
    s.pass();
    assert!(!s.expanded(), "P 는 펼치지 않았다");
    assert!(s.plugin_button_drawn(), "P 는 접힌 보기 버튼으로 그려진다");
    assert_eq!(
        s.node(),
        FocusNode::Popup(PopupNode::Plugin(P)),
        "P 가 포커스 노드다"
    );
    assert!(
        !s.state.popups.popups.iter().any(|p| p.open),
        "장면에 다른 팝업은 없다"
    );
    s.passes.clear();
    s
}

impl Scene {
    /// 이번 패스에 P 의 접힌 보기 버튼(셸이 아니라 버튼 프레임 크기)이 그려졌는지.
    fn plugin_button_drawn(&self) -> bool {
        let (label, icon) = crate::adapters::ui::popup::display::collapsed_frames(&self.ctx);
        self.state.webview_overlay.targets.iter().any(|t| {
            t.kind == crate::state::webview_overlay::TargetKind::PluginPopup
                && [label, icon]
                    .iter()
                    .any(|f| (t.rect.size() - *f).length() < 0.5)
        })
    }

    /// 정착한 뒤 빈 패스 하나를 그려 P 의 표시를 본다.
    fn plugin_settled_view(&mut self) -> (bool, bool) {
        self.pass();
        (self.plugin_button_drawn(), self.expanded())
    }
}

/// 펼치기 Enter 뒤 같은 묶음의 [Esc, 글자]. Esc 는 펼친 P 의 규칙(P 가 받아 다시 접기)이다(P1·P2).
fn assert_plugin_escape_after_expand(s: &mut Scene) {
    s.run(vec![enter(), Ev::Escape, letter()]);
    let rec = s.record();
    let fold_pass = s
        .passes
        .iter()
        .position(|p| p.took_fold_input)
        .unwrap_or_else(|| panic!("앞 입력을 가져간 패스가 있다: {rec}"));
    let first = s.escapes.first().cloned().unwrap_or_default();
    assert!(
        first.after_passes == 0 && first.waited_fold_input,
        "첫 Esc 는 패스 전에 왔고 그때 창 큐에 앞 전이 입력이 있었다: {rec}"
    );
    assert!(
        first.held,
        "escape behind a waiting fold input was not held(첫 Esc 앞 창 큐에 앞 전이 입력이 있었는데 보류 검사가 줄에 세우지 않았다): {rec}"
    );
    assert!(
        s.passes[fold_pass].expanded_after,
        "앞 입력의 패스가 P 를 펼친다: {rec}"
    );
    let esc = s.judged_escape();
    assert!(
        esc.after_passes > fold_pass,
        "escape judged before the fold pass(Esc 판정은 앞 입력의 패스 뒤다): {rec}"
    );
    assert_eq!(
        esc.queued_before, 0,
        "escape judged before the fold pass(Esc 판정 때 창 큐에 앞 입력이 남지 않았다): {rec}"
    );
    assert_eq!(
        esc.expanded,
        Some(true),
        "escape judged before the fold pass: {rec}"
    );
    assert_eq!(
        esc.receiver,
        Some(KeyReceiver::PluginPopup(P)),
        "plugin path read the fold as collapsed: {rec}"
    );
    assert_eq!(
        esc.node_after,
        Some(FocusNode::Popup(PopupNode::Plugin(P))),
        "단계 11 뒤 P 가 포커스 노드다: {rec}"
    );
    assert_eq!(
        s.letter,
        Some(KeyReceiver::PluginPopup(P)),
        "뒤 글자는 P 가 받는다: {rec}"
    );
    assert!(
        s.passes.iter().all(|p| p.open_after),
        "P 는 관리자에 남는다: {rec}"
    );
    assert!(
        !s.state.plugin_popup_closes.iter().any(|(id, _)| *id == P),
        "P 의 닫기 요청이 없다: {rec}"
    );
    let (button, expanded) = s.plugin_settled_view();
    assert!(
        !expanded && button,
        "expanded popup stayed expanded after escape: {rec}"
    );
    assert_eq!(
        s.node(),
        FocusNode::Popup(PopupNode::Plugin(P)),
        "P 가 포커스 노드다: {rec}"
    );
}

/// P0. Given 접힌 P(Ignore) 단독, When Esc, Then 접힌 Ignore 는 Esc 를 받지 않는다. 경로를 올라가 받는 노드가 없어
/// 버린다. egui 에 싣지 않고 P 에 넘기지 않으며 P 는 접힌 채 포커스를 지닌다.
#[test]
fn p0_a_collapsed_ignore_plugin_popup_does_not_take_an_escape() {
    let mut s = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Ignore);
    s.enter(Ev::Escape);
    let rec = s.record();
    let esc = s.judged_escape();
    assert_eq!(esc.expanded, Some(false), "{rec}");
    assert_eq!(
        esc.receiver,
        Some(KeyReceiver::Drop),
        "plugin path read the fold as collapsed: {rec}"
    );
    assert!(!esc.fed, "Esc 를 egui 에 싣지 않는다: {rec}");
    assert!(
        !s.state.popups.has_undrawn_handed_escape(),
        "넘길 Esc 가 없다: {rec}"
    );
    assert_eq!(
        esc.node_after,
        Some(FocusNode::Popup(PopupNode::Plugin(P))),
        "P 가 포커스 노드다: {rec}"
    );
    let (button, expanded) = s.plugin_settled_view();
    assert!(button && !expanded, "P 는 접힌 채 열려 있다: {rec}");
    assert_eq!(s.node(), FocusNode::Popup(PopupNode::Plugin(P)), "{rec}");
}

/// P1. Given 접힌 P(Close), When [Enter, Esc, 글자], Then Esc 는 펼친 P 가 받아 다시 접는다(닫지 않는다).
#[test]
fn p1_an_escape_after_enter_refolds_a_close_plugin_popup() {
    let mut s = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close);
    assert_plugin_escape_after_expand(&mut s);
}

/// P2. Given 접힌 P(Ignore), When [Enter, Esc, 글자], Then 펼친 Ignore 는 Esc 의 수신자라 P 가 받아 다시 접는다.
#[test]
fn p2_an_escape_after_enter_reaches_an_expanded_ignore_plugin_popup() {
    let mut s = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Ignore);
    assert_plugin_escape_after_expand(&mut s);
}

/// Expanding a nested popup covers the window; its logical parent remains the
/// restoration owner and does not receive events from under that cover.
#[test]
fn expanded_child_keeps_its_owner_out_of_the_key_path_until_folded() {
    use crate::adapters::ui::popup::{
        display::PopupDisplay, explorer_conflict::EXPLORER_CONFLICT_POPUP_ID,
    };
    use crate::input::tree::{KeyPath, dispatch::at_popup};
    use crate::intent::OpenRequest;
    let (mut state, session) = crate::state::tests::test_state();
    let core = &session.core_state;
    let parent = PopupNode::Host(
        state
            .popups
            .open_centered_focused("command_palette", PopupScope::Window)
            .unwrap(),
    );
    let request = OpenRequest::new(EXPLORER_CONFLICT_POPUP_ID, PopupScope::Window).focused();
    let (Some(child @ PopupNode::Host(id)), _) =
        at_popup(&mut state, parent, |cx| cx.open_own(&request, true)).unwrap()
    else {
        panic!("expected new host child")
    };
    let path = |state: &crate::state::MainViewState| {
        KeyPath::capture(state, core, FocusNode::Popup(child))
            .popup_nodes()
            .collect::<Vec<_>>()
    };
    assert_eq!(path(&state), [child, parent]);
    state.popups.instance_mut(id).unwrap().display = PopupDisplay::Collapsed(None);
    state.popups.expand(id);
    assert_eq!(path(&state), [child]);
    assert_eq!(state.popups.input_branch(child).len(), 2);
}
