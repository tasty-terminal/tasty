//! 창 egui 패스 하나의 입력 순서. 제품 패스(`GpuState::run_main_pass`)와 창 입력 시험 하네스가 이 함수 하나로
//! 패스를 연다. 그래서 몫 필터·편집 폐기 알림·Find 붙여넣기 수령·패스 닫기·그리기 중 전환 봉인의 순서는 제품과 시험이
//! 같다. 패스 입력 꺼내기(끊은 자리에서 나누고 편집 보류에 알린 뒤 도착한 붙여넣기를 합치기)와 egui 실행은 주체가 한다.
//! 몫을 여닫는 창 상태는 `InputPassState`다.

use crate::adapters::ui::overlays::fullscreen::StageId;
use crate::adapters::ui::popup::key_input::frame_keys::InputCuts;
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::state::MainViewState;

/// 패스 하나의 입력 몫을 여닫는 창 상태. 메인 창은 `MainViewState`다.
pub(crate) trait InputPassState {
    /// 이번 패스 몫을 연다(`PopupManager::begin_key_pass`).
    fn begin_key_pass(&mut self, escape_held: bool);
    /// 패스 콜백 첫머리, 위젯을 그리기 전. 닫힌 팝업 레이어의 egui 포커스를 놓는다(`PopupManager::release_closed_focus`).
    fn release_closed_focus(&mut self, ctx: &egui::Context);
    /// 패스 콜백 끝. egui 내부 패스(최대 두 번) 하나가 IME 출력을 냈으면 그 패스가 그린 몫의 노드를 그 출력의 출처로
    /// 적는다. egui 는 뒤 패스가 IME 출력을 내지 않으면 앞 패스의 출력을 최종 출력에 남긴다(`PlatformOutput::append`).
    fn note_pass_ime(&mut self, ctx: &egui::Context);
    /// egui 실행 뒤, 몫을 닫기 전. 최종 IME 출력을 낸 내부 패스의 출처를 그린 몫의 노드로 둔다.
    fn settle_ime_source(&mut self);
    /// 직전 일반 패스가 그린 Find 입력칸 id.
    fn find_fields(&self) -> &[u64];
    /// 그 몫의 노드가 지금 그리는 화면에 없으면 입력을 뺀다. 뺐으면 참이다.
    fn drop_input_without_its_node(
        &mut self,
        ctx: &egui::Context,
        events: &mut Vec<egui::Event>,
    ) -> bool;
    /// Find 입력칸이 받을 붙여넣기를 이번 패스에 넣을 수 있는지.
    fn find_paste_open(&self, ctx: &egui::Context) -> bool;
    /// egui 포커스 위젯이 든 surface 본문이 이번 몫의 키를 받는지. 거짓이면 그 위젯은 이번 패스의 키를 읽지 못한다.
    fn focus_body_takes_keys(&self, ctx: &egui::Context) -> bool;
    /// 이번 몫의 키가 egui 포커스를 움직이면 안 되는지. egui 포커스와 상관없이 움직이는 메뉴가 받거나, 그 키를 받은
    /// 팝업이 이미 닫혔으면 참이다. 참이면 그 몫의 Tab·화살표·Esc는 egui 포커스를 옮기거나 놓지 않는다.
    fn keys_leave_focus(&self) -> bool {
        false
    }
    fn scope_tab(&mut self, _ctx: &egui::Context, _events: &[egui::Event]) -> bool {
        false
    }
    /// 이번 패스가 그리는 화면(전체화면 무대).
    fn fullscreen_stage_id(&self) -> Option<StageId>;
    /// 몫을 닫고 다음 몫을 남긴다.
    fn close_input_pass(&mut self, ctx: &egui::Context);
    /// 그리기 중 전환을 처리한다.
    fn seal_after_drawing_transition(
        &mut self,
        drawn: Option<StageId>,
        cuts: &mut InputCuts,
        raw_left: usize,
    );
}

impl InputPassState for MainViewState {
    /// 메인 창의 일반·무대 패스가 모두 지나는 시작 자리다. 말풍선 표시 기록과 그린 몫의 노드는 여기서 비우고 그린
    /// 자리에서만 세운다.
    fn begin_key_pass(&mut self, escape_held: bool) {
        self.tutorial.callout_drawn = false;
        self.closed_segment_focus = None;
        self.popups.begin_key_pass(escape_held);
    }

    /// 이번 패스의 창 덮개 후보는 host 팝업과 plugin 팝업을 함께 본다(`plugin_bridge::window_covers`).
    fn release_closed_focus(&mut self, ctx: &egui::Context) {
        let covers = crate::plugin_bridge::window_covers::window_covers(self);
        self.popups.release_closed_focus(ctx, covers);
        crate::plugin_bridge::window_covers::constrain_tab(self, ctx);
    }

    /// 이 내부 패스가 IME 출력을 냈으면 지금 그린 몫의 노드(팝업 층을 그리지 않았으면 몫의 노드)를 그 출처로 남긴다.
    fn note_pass_ime(&mut self, ctx: &egui::Context) {
        if ctx.output(|o| o.ime.is_some()) {
            self.ime_output_source = Some(self.closed_segment_focus.or(self.segment_focus));
        }
    }

    fn settle_ime_source(&mut self) {
        if let Some(source) = self.ime_output_source.take() {
            self.closed_segment_focus = source;
        }
    }

    fn find_fields(&self) -> &[u64] {
        &self.find_fields
    }

    fn drop_input_without_its_node(
        &mut self,
        ctx: &egui::Context,
        events: &mut Vec<egui::Event>,
    ) -> bool {
        MainViewState::drop_input_without_its_node(self, ctx, events)
    }

    fn find_paste_open(&self, ctx: &egui::Context) -> bool {
        MainViewState::find_paste_open(self, ctx)
    }

    fn scope_tab(&mut self, ctx: &egui::Context, events: &[egui::Event]) -> bool {
        self.scope_surface_tab(ctx, events)
    }

    fn focus_body_takes_keys(&self, ctx: &egui::Context) -> bool {
        MainViewState::focus_body_takes_keys(self, ctx)
    }

    /// 키가 든 몫의 노드만 본다. 포커스가 메뉴로 옮겨 간 뒤에도 앞 노드의 몫(조합 중이던 입력칸의 확정 글자 등)은 그
    /// 노드가 받는다. 닫힌 팝업에 묶인 몫은 어느 팝업이었는지와 관계없이 어디에서도 처리하지 않는다.
    fn keys_leave_focus(&self) -> bool {
        self.popups.frame_key_owner_closed()
            || matches!(self.segment_focus, Some(crate::state::focusing::focus_node::FocusNode::Popup(node))
                if crate::adapters::ui::menus::menu_keys::holds_egui_focus(&self.popups, node))
    }

    fn fullscreen_stage_id(&self) -> Option<StageId> {
        MainViewState::fullscreen_stage_id(self)
    }

    fn close_input_pass(&mut self, ctx: &egui::Context) {
        MainViewState::close_input_pass(self, ctx);
    }

    fn seal_after_drawing_transition(
        &mut self,
        drawn: Option<StageId>,
        cuts: &mut InputCuts,
        raw_left: usize,
    ) {
        MainViewState::seal_after_drawing_transition(self, drawn, cuts, raw_left);
    }
}

/// 패스 하나를 여는 주체. 제품은 GPU 상태, 시험은 창 입력 하네스다. `S`는 몫을 여닫는 창 상태다.
pub(crate) trait InputPassHost<S> {
    /// 이 창 egui 의 Escape 눌림 기록(직전 패스가 남긴 값).
    fn escape_held(&self) -> bool;
    /// 이 창의 붙여넣기 보류.
    fn held_pastes(&mut self) -> &mut HeldPastes;
    /// 이번 패스 입력. 끊은 자리에서 나눈 직후·몫 필터 전에 편집 보류에 패스 입력을 알리고 도착한 붙여넣기를 합친다.
    fn take_input(&mut self) -> egui::RawInput;
    fn egui_ctx(&self) -> &egui::Context;
    /// 몫 필터가 이번 패스 입력을 뺐다. 편집 보류는 대상이 사라진 것으로 끝난다.
    fn input_dropped(&mut self);
    /// 붙여넣기 태그로 쓰는 egui 포커스 위젯 값.
    fn focus_tag(&self) -> u64;
    /// egui 패스를 돌린다.
    fn run(
        &mut self,
        raw_input: egui::RawInput,
        state: &mut S,
        ui: impl FnMut(&egui::Context, &mut S),
    ) -> egui::FullOutput;
    /// 끊은 자리와 아직 꺼내지 않은 원시 사건 수.
    fn cuts_and_raw_left(&mut self) -> (&mut InputCuts, usize);
}

/// Navigation keys taken out of a pass's input, each with its place in the event list.
#[derive(Default)]
struct Navigation {
    held: Vec<(usize, egui::Event)>,
    /// The window holds the keys behind a Tab until the next pass. The Tab of a menu or of a closed popup moves no egui
    /// focus, so egui asks for no next pass and the delivery has to.
    repaint: bool,
}

/// egui applies navigation to its focused widget in begin_pass, before per-body input is gated.
/// When that widget belongs to a different surface, or the keys go to a menu that keeps its own mark or to a popup
/// that closed, defer navigation until the receiver can see it. Raw input and the widget-facing list retain their order and repeat semantics.
fn take_navigation(
    events: &mut Vec<egui::Event>,
    foreign: bool,
    scoped_tab: bool,
    leave_focus: bool,
) -> Navigation {
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Escape, Tab};
    let mut held = Vec::new();
    let mut index = 0;
    events.retain(|event| {
        let navigation = foreign && matches!(
            event,
            egui::Event::Key {
                key: ArrowDown | ArrowLeft | ArrowRight | ArrowUp | Escape | Tab,
                ..
            }
        );
        let navigation = navigation || (scoped_tab && matches!(event, egui::Event::Key { key: Tab, modifiers, .. } if crate::state::focusing::surface_tab::plain_tab(*modifiers)));
        if navigation {
            held.push((index, event.clone()));
        }
        index += 1;
        !navigation
    });
    let repaint = leave_focus
        && held
            .iter()
            .any(|(_, event)| matches!(event, egui::Event::Key { key: Tab, .. }));
    Navigation { held, repaint }
}

fn deliver_navigation(ctx: &egui::Context, navigation: &mut Navigation) {
    if navigation.held.is_empty() {
        return;
    }
    if navigation.repaint {
        ctx.request_repaint();
    }
    ctx.input_mut(|input| {
        for (at, mut event) in navigation.held.drain(..) {
            if let egui::Event::Key {
                key,
                pressed,
                repeat,
                ..
            } = &mut event
            {
                if *pressed {
                    *repeat = !input.keys_down.insert(*key);
                } else {
                    input.keys_down.remove(key);
                }
            }
            input
                .events
                .insert(at.min(input.events.len()), event.clone());
            input
                .raw
                .events
                .insert(at.min(input.raw.events.len()), event);
        }
    });
}

/// 패스 하나는 입력 몫 하나다. 몫을 열고(`InputPassState::begin_key_pass`) 직전 일반 패스가 그린 Find 입력칸을 알린 뒤
/// 입력을 꺼낸다. 몫 필터(`MainViewState::drop_input_without_its_node`)가 입력을 빼거나 egui 포커스 위젯의 surface
/// 본문이 그 몫의 키를 받지 않으면(`MainViewState::focus_body_takes_keys`) 편집 보류에 알리고, 그 뒤 Find
/// 입력칸이 받을 붙여넣기를 넣는다(`HeldPastes::receive_find`). `adjust` 뒤 패스를 돌리고 몫을 닫은 다음
/// (`MainViewState::close_input_pass`) 그리기 중 전환을 봉인한다(`MainViewState::seal_after_drawing_transition`).
/// egui 호출 한 번이 끝날 때까지 테마를 고정하므로 다른 스레드가 테마를 바꿔도 그 호출 안에서 다시 도는 패스까지
/// 색이 섞이지 않는다.
pub(crate) fn run_input_pass<S: InputPassState>(
    host: &mut impl InputPassHost<S>,
    state: &mut S,
    adjust: impl FnOnce(&mut egui::RawInput),
    mut ui: impl FnMut(&egui::Context, &mut S),
) -> egui::FullOutput {
    state.begin_key_pass(host.escape_held());
    host.held_pastes().set_find_fields(state.find_fields());
    let mut raw_input = host.take_input();
    let dropped = state.drop_input_without_its_node(host.egui_ctx(), &mut raw_input.events);
    // 몫 필터가 입력을 뺐거나, egui 포커스 위젯이 이번 몫의 키를 받지 않는 surface 본문에 있으면 이 패스의 편집은
    // 대상이 사라진 것이다(본문 문이 그 위젯에서 붙여넣기를 가린다).
    let scoped_tab = state.scope_tab(host.egui_ctx(), &raw_input.events);
    let body_closed = !state.focus_body_takes_keys(host.egui_ctx());
    if dropped || body_closed {
        host.input_dropped();
    }
    let focused = host.focus_tag();
    let find_open = state.find_paste_open(host.egui_ctx());
    let found = host.held_pastes().receive_find(focused, find_open);
    raw_input
        .events
        .extend(found.into_iter().map(egui::Event::Paste));
    adjust(&mut raw_input);
    let leave_focus = state.keys_leave_focus();
    let foreign = body_closed || leave_focus;
    let mut navigation = if foreign || scoped_tab {
        take_navigation(&mut raw_input.events, foreign, scoped_tab, leave_focus)
    } else {
        Navigation::default()
    };
    let drawn = state.fullscreen_stage_id();
    let _theme = crate::theme::pin_theme();
    // egui 가 패스를 다시 돌려도(최대 두 번) 매 패스 위젯보다 먼저 닫힌 레이어의 포커스를 놓고, 패스마다 IME 출력의
    // 출처를 적는다.
    let output = host.run(raw_input, state, |ctx, state| {
        deliver_navigation(ctx, &mut navigation);
        state.release_closed_focus(ctx);
        ui(ctx, state);
        state.note_pass_ime(ctx);
    });
    state.settle_ime_source();
    state.close_input_pass(host.egui_ctx());
    let (cuts, raw_left) = host.cuts_and_raw_left();
    state.seal_after_drawing_transition(drawn, cuts, raw_left);
    output
}

#[cfg(test)]
#[path = "tests/input_pass_theme_tests.rs"]
mod theme_tests;
