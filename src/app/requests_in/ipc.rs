//! about_to_wait와 IpcReady에서 예산 안의 IPC 회차를 처리한다.
//! 호출자 확인, App 메서드, debug·창 필요 메서드, 일반 라우팅 순서로 시도한다.

mod app_methods;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_display;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_egui_clipboard;
#[cfg(debug_assertions)]
mod debug_egui_key;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_egui_window;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_input_entry;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_intent_hold;
#[cfg(debug_assertions)]
mod debug_methods;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_remote_download;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_settings;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_toast;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_webview_snapshot;
#[cfg(all(debug_assertions, feature = "gui"))]
mod debug_window_list;
pub(in super::super) mod pin_list;
mod routing;
mod window_required;
mod window_tree;

#[cfg(all(debug_assertions, feature = "gui"))]
pub(crate) use debug_settings::warn_unknown_debug_tabs;

use crate::app::App;

/// 한 회차에서 처리한 명령의 결과를 모은다.
#[derive(Default)]
pub(crate) struct StepTally {
    processed: bool,
    tool_registry_dirty: bool,
}

impl StepTally {
    /// debug 종료 요청이면 true다.
    fn note(&mut self, step: IpcStep) -> bool {
        match step {
            #[cfg(debug_assertions)]
            IpcStep::Shutdown => {
                self.processed = true;
                return true;
            }
            IpcStep::HandledDirty => {
                self.tool_registry_dirty = true;
                self.processed = true;
            }
            IpcStep::Handled => self.processed = true,
            IpcStep::NotHandled => {}
        }
        false
    }
}

pub(crate) enum IpcStep {
    NotHandled,
    Handled,
    HandledDirty,
    /// debug 종료 요청이면 현재 IPC 루프도 끝낸다.
    #[cfg(debug_assertions)]
    Shutdown,
}

/// IpcReady가 연속으로 와도 타이머·입력·렌더 처리가 실행될 수 있도록 회차 사이를 띄운다.
/// 예산에서 잘린 회차의 재깨움은 about_to_wait 사이에 한 번만 이 간격을 건너뛴다.
/// about_to_wait 없이 이벤트만 처리하는 플랫폼 모달 루프에서도 IPC를 처리할 수 있도록
/// 이벤트 경로를 유지한다. 해당 플랫폼별 동작을 모두 실측했다는 뜻은 아니다.
pub(crate) struct IpcPacer {
    last_round_end: Option<std::time::Instant>,
    /// 예산에서 잘린 회차가 남긴 재깨움을 아직 사용하지 않았다.
    rewake_owed: bool,
    /// 직전 about_to_wait 이후 간격 예외를 한 번 사용했다.
    rewake_spent: bool,
    wake: Box<dyn Fn()>,
}

impl IpcPacer {
    pub(crate) fn new(wake: Box<dyn Fn()>) -> Self {
        Self {
            last_round_end: None,
            rewake_owed: false,
            rewake_spent: false,
            wake,
        }
    }

    pub(crate) fn event_may_run_round(&mut self, now: std::time::Instant) -> bool {
        if self.rewake_owed && !self.rewake_spent {
            self.rewake_owed = false;
            self.rewake_spent = true;
            return true;
        }
        self.last_round_end.is_none_or(|end| {
            now.saturating_duration_since(end)
                >= crate::app::requests_in::ipc_round::ROUND_TIME_BUDGET
        })
    }

    pub(crate) fn loop_reached_about_to_wait(&mut self) {
        self.rewake_spent = false;
    }

    /// 남은 명령의 wake를 이미 소비했을 수 있어 예산에서 잘렸으면 다시 깨운다.
    fn round_ended(&mut self, at: std::time::Instant, end: tasty_ipc::dispatch::RoundEnd) {
        self.last_round_end = Some(at);
        self.rewake_owed = end != tasty_ipc::dispatch::RoundEnd::Drained;
        if self.rewake_owed {
            (self.wake)();
        }
    }
}

impl App {
    /// 공용 ipc_round의 수·시간 예산으로 처리한다. 한 명령 이상 처리했으면 true다.
    /// 게이트 결과를 기다리던 요청을 먼저 진행한다. 기다리는 요청이 남아 있으면 새 명령은 그 뒤에 선다.
    pub(crate) fn process_ipc(&mut self) -> bool {
        let mut round = crate::app::requests_in::ipc_round::IpcRound::begin();
        let mut tally = StepTally::default();
        if self.advance_request_gates(&mut tally) {
            return true;
        }
        #[cfg(feature = "gui")]
        {
            let resumed = self.advance_row_waits();
            self.plugin_calls_resumed |= resumed;
        }
        while let Some(cmd) = round.next(self.hub.ipc_server.as_deref()) {
            if !self.gate_queue.is_empty() {
                self.gate_queue.park(
                    crate::app::requests_in::request_gate::Gated::Ipc {
                        cmd,
                        progress: Default::default(),
                    },
                    false,
                );
                tally.processed = true;
                continue;
            }
            // Closes admitted on any path so far must not be republished by a plugin start here.
            self.sync_closing_surfaces();
            let observed = crate::app::requests_in::ipc_round::CommandObservation::begin(
                self.services.pressure(),
                &cmd,
            );
            let step = self.ipc_dispatch_command(cmd, Default::default(), false);
            self.services.expect_no_parked_reply();
            observed.finish(self.services.slow_requests());
            if tally.note(step) {
                let end = round.finish(self.services.pressure(), self.services.dispatch());
                self.ipc_pacer.round_ended(std::time::Instant::now(), end);
                return true;
            }
        }
        let end = round.finish(self.services.pressure(), self.services.dispatch());
        self.ipc_pacer.round_ended(std::time::Instant::now(), end);
        self.finish_tally(tally)
    }

    fn finish_tally(&mut self, tally: StepTally) -> bool {
        if tally.tool_registry_dirty {
            self.refresh_tool_registry();
            self.refresh_palette_plugin_commands();
        }
        tally.processed
    }

    /// 맨 앞 요청부터 결과가 나온 요청을 진행한다. 다시 기다리게 되면 멈춘다. debug 종료 요청을 만나면 true다.
    pub(crate) fn advance_request_gates(&mut self, tally: &mut StepTally) -> bool {
        while let Some(call) = self.native_calls.next() {
            let step = call.resume(self);
            self.services.expect_no_parked_reply();
            if tally.note(step) {
                let tally = std::mem::take(tally);
                self.finish_tally(tally);
                return true;
            }
        }
        while let Some(gated) = self.gate_queue.pop_ready(&self.services) {
            match gated {
                crate::app::requests_in::request_gate::Gated::Ipc { cmd, progress } => {
                    self.sync_closing_surfaces();
                    let step = self.ipc_dispatch_command(cmd, progress, true);
                    self.services.expect_no_parked_reply();
                    if tally.note(step) {
                        let tally = std::mem::take(tally);
                        self.finish_tally(tally);
                        return true;
                    }
                }
                crate::app::requests_in::request_gate::Gated::Plugin {
                    call,
                    request,
                    progress,
                } => {
                    tally.processed = true;
                    #[cfg(feature = "gui")]
                    {
                        self.plugin_calls_resumed = true;
                    }
                    let caller = Self::plugin_caller(&call);
                    self.dispatch_plugin_call(call, caller, request, progress, true);
                }
            }
        }
        false
    }

    /// 명령을 각 단계에 전달하고 처리·재집계·종료 여부를 반환한다. 일부 응답은 비동기로 이어진다.
    /// 게이트가 writer 결과를 기다리면 명령을 보관하고, 결과가 나오면 같은 함수로 다시 들어온다.
    pub(crate) fn ipc_dispatch_command(
        &mut self,
        mut cmd: crate::ipc::server::IpcCommand,
        mut progress: crate::ipc::handler::pipeline::gate::GateProgress,
        resumed: bool,
    ) -> IpcStep {
        use crate::ipc::handler::pipeline::gate::Step;
        let caller = match super::super::requests_in::request_gate::prepare_ipc(
            &self.services,
            &self.journal,
            &mut cmd,
            &mut progress,
        ) {
            Step::Ready(Some(caller)) => caller,
            Step::Ready(None) => return IpcStep::Handled,
            Step::Pending => return self.park_ipc(cmd, progress, resumed),
        };
        use crate::ipc::handler::{AdmittedIpc, IpcAdmission};
        let decision = if let Some((state, mut engine)) =
            crate::app::window_access::engines_mut!(self)
                .sessions()
                .next()
        {
            let mut scope = crate::ipc::request_scope::GateScope::capture(state, engine.core);
            let decision = super::super::requests_in::request_gate::admit_prepared(
                &mut self.services,
                &mut engine,
                &mut scope,
                cmd,
                caller,
                &mut progress,
            );
            scope.finish().apply(state, engine.core);
            decision
        } else {
            AdmittedIpc::check(cmd, caller, |request, caller| {
                Step::Ready(crate::ipc::handler::check_without_engine(request, caller))
            })
        };
        let admitted = match decision {
            IpcAdmission::Admitted(admitted) => admitted,
            IpcAdmission::Pending(cmd) => return self.park_ipc(cmd, progress, resumed),
            IpcAdmission::Answered => return IpcStep::Handled,
        };
        self.dispatch_admitted(admitted, progress)
    }

    pub(in crate::app) fn dispatch_admitted(
        &mut self,
        admitted: crate::ipc::handler::AdmittedIpc,
        progress: crate::ipc::handler::pipeline::gate::GateProgress,
    ) -> IpcStep {
        #[cfg(feature = "gui")]
        {
            let decision = self.remote_row_use(&admitted.command().request);
            if decision != crate::app::attach::auto_attach::row_use::RowUse::Pass {
                let gated = crate::app::requests_in::request_gate::Gated::Ipc {
                    cmd: admitted.into_command(),
                    progress,
                };
                self.hold_for_remote_row(gated, decision);
                return IpcStep::Handled;
            }
        }
        let cmd = admitted.command();
        let checked = admitted.checked();
        let caller = checked.caller();
        if self.journal.admit_ipc(cmd, caller) {
            return IpcStep::Handled;
        }
        if self.defer_live_input(cmd, &checked) {
            return IpcStep::Handled;
        }
        match self.ipc_step_app_methods(cmd, caller) {
            #[cfg(debug_assertions)]
            IpcStep::Shutdown => return IpcStep::Shutdown,
            IpcStep::HandledDirty => return IpcStep::HandledDirty,
            IpcStep::Handled => return IpcStep::Handled,
            IpcStep::NotHandled => {}
        }
        if matches!(self.ipc_step_debug_layers(cmd, caller), IpcStep::Handled) {
            return IpcStep::Handled;
        }
        if matches!(self.ipc_step_routing(cmd, &checked), IpcStep::Handled) {
            return IpcStep::Handled;
        }
        IpcStep::NotHandled
    }

    fn park_ipc(
        &mut self,
        cmd: crate::ipc::server::IpcCommand,
        progress: crate::ipc::handler::pipeline::gate::GateProgress,
        resumed: bool,
    ) -> IpcStep {
        self.gate_queue.park(
            crate::app::requests_in::request_gate::Gated::Ipc { cmd, progress },
            resumed,
        );
        IpcStep::Handled
    }

    /// debug와 창 필요 단계를 같은 멱등 키 처리로 묶어 보존소를 한 번만 확인한다.
    #[cfg(debug_assertions)]
    fn ipc_step_debug_layers(
        &mut self,
        cmd: &crate::ipc::server::IpcCommand,
        caller: &crate::ipc::caller::CallerContext,
    ) -> IpcStep {
        if let Some(step) = crate::ipc::handler::pipeline::idempotency::run_app_layer(
            caller,
            cmd,
            IpcStep::Handled,
            |step| matches!(step, IpcStep::Handled),
            |relayed| self.ipc_step_debug_layers(relayed, caller),
        ) {
            return step;
        }
        if matches!(self.ipc_step_debug(cmd), IpcStep::Handled) {
            return IpcStep::Handled;
        }
        self.ipc_step_window_required(cmd)
    }

    #[cfg(not(debug_assertions))]
    fn ipc_step_debug_layers(
        &mut self,
        cmd: &crate::ipc::server::IpcCommand,
        _caller: &crate::ipc::caller::CallerContext,
    ) -> IpcStep {
        self.ipc_step_window_required(cmd)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use tasty_ipc::dispatch::RoundEnd;

    use super::IpcPacer;
    use crate::app::requests_in::ipc_round::ROUND_TIME_BUDGET;

    fn counting() -> (IpcPacer, Rc<Cell<u32>>) {
        let wakes = Rc::new(Cell::new(0));
        let seen = Rc::clone(&wakes);
        (
            IpcPacer::new(Box::new(move || seen.set(seen.get() + 1))),
            wakes,
        )
    }

    #[test]
    fn the_first_wake_may_run_a_round() {
        assert!(counting().0.event_may_run_round(Instant::now()));
    }

    #[test]
    fn a_wake_right_after_a_round_yields_to_the_rest_of_the_loop() {
        let (mut pacer, _) = counting();
        let end = Instant::now();
        pacer.round_ended(end, RoundEnd::Drained);
        assert!(!pacer.event_may_run_round(end));
        assert!(!pacer.event_may_run_round(end + ROUND_TIME_BUDGET - Duration::from_millis(1)));
    }

    #[test]
    fn a_wake_a_budget_after_the_last_round_runs_one() {
        let (mut pacer, _) = counting();
        let end = Instant::now();
        pacer.round_ended(end, RoundEnd::Drained);
        assert!(pacer.event_may_run_round(end + ROUND_TIME_BUDGET));
    }

    #[test]
    fn a_cut_round_wakes_the_loop_once_and_a_drained_round_does_not() {
        let (mut pacer, wakes) = counting();
        let now = Instant::now();
        pacer.round_ended(now, RoundEnd::Drained);
        assert_eq!(
            wakes.get(),
            0,
            "a drained round has nothing left to carry over"
        );
        pacer.round_ended(now, RoundEnd::TimeBudget);
        assert_eq!(wakes.get(), 1);
        pacer.round_ended(now, RoundEnd::CountBudget);
        assert_eq!(wakes.get(), 2, "one wake per cut round");
    }

    #[test]
    fn the_wake_after_a_cut_round_opens_a_round_inside_the_budget() {
        let (mut pacer, _) = counting();
        let end = Instant::now();
        pacer.round_ended(end, RoundEnd::TimeBudget);
        assert!(pacer.event_may_run_round(end));
        assert!(
            !pacer.event_may_run_round(end),
            "the exemption is spent by the one round it opened"
        );
    }

    #[test]
    fn a_chain_of_cut_rounds_yields_until_the_loop_reaches_about_to_wait() {
        let (mut pacer, wakes) = counting();
        let end = Instant::now();
        pacer.round_ended(end, RoundEnd::TimeBudget);
        assert!(pacer.event_may_run_round(end));
        pacer.round_ended(end, RoundEnd::TimeBudget);
        assert_eq!(wakes.get(), 2, "the second cut round still wakes the loop");
        assert!(!pacer.event_may_run_round(end), "but its wake yields");
        pacer.loop_reached_about_to_wait();
        assert!(
            pacer.event_may_run_round(end),
            "after about_to_wait it may skip again"
        );
    }
}
