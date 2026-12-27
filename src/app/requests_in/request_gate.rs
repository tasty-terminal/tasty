//! 요청 게이트의 저장 결과를 기다리는 요청.
//!
//! 메인 루프는 writer 결과를 기다리지 않고 회차마다 맨 앞 요청만 확인한다. 맨 앞 요청이 끝나기 전에는
//! 뒤 요청을 시작하지 않으므로 IPC 명령과 plugin 호출이 접수 순서대로 실행된다. 앞 요청이 바꾼 상태를
//! 뒤 요청의 게이트가 본다(예: 세션 철회 뒤의 같은 토큰 요청).
//!
//! 예외: GUI 세션 스레드는 맨 앞 플러그인 호출이 창 스레드를 기다리는 동안 외부 요청을 먼저 처리한다.
//! 외부 요청끼리, 플러그인 호출끼리의 순서는 그대로다.

use std::collections::VecDeque;

use tasty_host_plugin::manager::PendingPluginCall;

use crate::app::services::AppServices;
use crate::ipc::caller::CallerContext;
use crate::ipc::handler::pipeline::gate::{self, GateProgress, Step};
use crate::ipc::protocol::JsonRpcRequest;
use crate::ipc::server::IpcCommand;

/// Claim and prepare an external IPC request before selecting a session or entering
/// a window handler. Pending requests keep their original progress in the gate queue.
pub(crate) fn prepare_ipc(
    services: &AppServices,
    journal: &super::super::journal::JournalApplication,
    cmd: &mut IpcCommand,
    progress: &mut GateProgress,
) -> Step<Option<CallerContext>> {
    if progress.claim_once()
        && !super::super::requests_in::ipc_round::claim_or_answer(cmd, services.dispatch())
    {
        return Step::Ready(None);
    }
    let caller = match gate::resolve_caller(services, &cmd.request, progress) {
        Step::Ready(Ok(caller)) => caller,
        Step::Ready(Err(response)) => {
            crate::ipc::server::send_response(&cmd.response_tx, response);
            return Step::Ready(None);
        }
        Step::Pending => return Step::Pending,
    };
    if let Some(response) = journal.reject_halted_request(&cmd.request) {
        crate::ipc::server::send_response(&cmd.response_tx, response);
        return Step::Ready(None);
    }
    match gate::prepare(services, &mut cmd.request, &caller, progress) {
        Step::Ready(()) => Step::Ready(Some(caller)),
        Step::Pending => Step::Pending,
    }
}

/// Admit one transport command on its engine owner. The caller keeps progress on a pending
/// decision and delivers any approval/notification effects to the source window independently.
pub(crate) fn admit_on_session(
    services: &mut AppServices,
    journal: &super::super::journal::JournalApplication,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    scope: &mut crate::ipc::request_scope::GateScope,
    mut cmd: IpcCommand,
    progress: &mut GateProgress,
) -> crate::ipc::handler::IpcAdmission {
    use crate::ipc::handler::IpcAdmission;
    let caller = match prepare_ipc(services, journal, &mut cmd, progress) {
        Step::Ready(Some(caller)) => caller,
        Step::Ready(None) => return IpcAdmission::Answered,
        Step::Pending => return IpcAdmission::Pending(cmd),
    };
    admit_prepared(
        services,
        &mut session.borrow_mut(),
        scope,
        cmd,
        caller,
        progress,
    )
}

pub(crate) fn admit_prepared(
    services: &mut AppServices,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    scope: &mut crate::ipc::request_scope::GateScope,
    cmd: IpcCommand,
    caller: CallerContext,
    progress: &mut GateProgress,
) -> crate::ipc::handler::IpcAdmission {
    crate::ipc::handler::AdmittedIpc::check(cmd, caller, |request, caller| {
        gate::decide_scoped(services, scope, engine, request, caller, progress)
    })
}

/// 게이트를 진행 중인 요청과 그 진행 상태.
pub(crate) enum Gated {
    Ipc {
        cmd: IpcCommand,
        progress: GateProgress,
    },
    Plugin {
        call: PendingPluginCall,
        request: JsonRpcRequest,
        progress: GateProgress,
    },
}

impl Gated {
    fn progress_mut(&mut self) -> &mut GateProgress {
        match self {
            Self::Ipc { progress, .. } | Self::Plugin { progress, .. } => progress,
        }
    }
}

#[derive(Default)]
pub(crate) struct GateQueue {
    waiting: VecDeque<Gated>,
}

impl GateQueue {
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    #[cfg(feature = "gui")]
    pub(in crate::app) fn front(&self) -> Option<&Gated> {
        self.waiting.front()
    }

    #[cfg(feature = "gui")]
    pub(in crate::app) fn has_ipc(&self) -> bool {
        self.waiting
            .iter()
            .any(|gated| matches!(gated, Gated::Ipc { .. }))
    }

    /// 가장 먼저 접수된 외부 요청을 꺼낸다. 그 앞의 플러그인 호출은 자리를 지킨다.
    #[cfg(feature = "gui")]
    pub(in crate::app) fn take_first_ipc(&mut self) -> Option<(IpcCommand, GateProgress)> {
        let at = self
            .waiting
            .iter()
            .position(|gated| matches!(gated, Gated::Ipc { .. }))?;
        match self.waiting.remove(at)? {
            Gated::Ipc { cmd, progress } => Some((cmd, progress)),
            Gated::Plugin { .. } => unreachable!("position matched an external request"),
        }
    }

    /// 새 요청은 뒤에 둔다. 맨 앞에서 꺼내 진행하다 다시 기다리게 된 요청은 앞자리로 돌려놓는다.
    pub(crate) fn park(&mut self, gated: Gated, resumed: bool) {
        if resumed {
            self.waiting.push_front(gated);
        } else {
            self.waiting.push_back(gated);
        }
    }

    /// 맨 앞 요청이 기다리던 결과가 나왔거나 아직 시작하지 않은 요청이면 꺼낸다.
    pub(crate) fn pop_ready(&mut self, core: &AppServices) -> Option<Gated> {
        let front = self.waiting.front_mut()?;
        if !front.progress_mut().poll(core) {
            return None;
        }
        self.waiting.pop_front()
    }

    /// 종료가 시작되면 기다리던 요청에 종료 응답을 보내고 실행하지 않는다. 정리 중인 engine을
    /// 건드리지 않기 위해서다. 이미 넣은 게이트 요청(세션 정리·rate limit 소비)은 확정될 수 있다.
    pub(crate) fn reject_all(
        &mut self,
        mut plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> usize {
        let rejected = self.waiting.len();
        for gated in self.waiting.drain(..) {
            match gated {
                Gated::Ipc { cmd, .. } => {
                    let id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
                    crate::ipc::server::send_response(
                        &cmd.response_tx,
                        crate::ipc::handler::pipeline::gate::shutting_down(id),
                    );
                }
                Gated::Plugin { call, .. } => {
                    if let Some(manager) = plugins.as_deref_mut() {
                        manager.send_plugin_call_result(
                            &call,
                            None,
                            Some("host is shutting down".to_string()),
                            Some(-32000),
                        );
                    }
                }
            }
        }
        rejected
    }
}
