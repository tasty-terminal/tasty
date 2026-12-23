//! 구조 저널이 중단된 뒤 원격 client가 새로 보낸 요청. 실행하지 않고 거절만 보낸다. GUI와 헤드리스가 함께 쓴다.
use crate::app::App;
use crate::remote::server;
use crate::runtime::engine::engine_access::EngineMut;
use tasty_ipc::explorer_op::{ExplorerOpMsg, RefusedOp};
use tasty_ipc::html_transfer::HtmlRequest;
use tasty_ipc::stream_hub::{
    BulkEvent, CaptureUploadMsg, GitQueryRequestMsg, InputEvent, ListDirRequestMsg,
    PUMP_MESSAGE_BUDGET, StreamHub,
};

// GUI 시험은 Linux에서만, 헤드리스 시험은 모든 OS에서 이 표본을 쓴다.
#[cfg(all(test, any(target_os = "linux", not(feature = "gui"))))]
pub(crate) mod samples;

/// 중단 회차에서 engine이 놓을 것: 끊긴 client의 점유와 버퍼, 거절한 업로드의 버퍼, 열어 둔 HTML 문서.
#[must_use = "every engine has to release these"]
#[derive(Default)]
pub(crate) struct HaltedRelease {
    disconnected: Vec<u32>,
    captures: Vec<(u32, u64)>,
    bulk: Vec<(u32, u64)>,
    /// 이미 연 HTML 문서에 온 명령과 중단 사유.
    html: Vec<(u32, HtmlRequest)>,
    refusal: String,
}

impl HaltedRelease {
    /// 점유가 풀린 surface가 있었으면 true다.
    pub(crate) fn apply(&self, engine: &mut EngineMut<'_>, hub: &StreamHub) -> bool {
        for (client, msg) in &self.html {
            engine.end_html_transfer(hub, *client, msg, &self.refusal);
        }
        let host = &mut engine.remote.host;
        for &(client, upload) in &self.captures {
            drop(host.capture_uploads.take(client, upload));
        }
        for &(client, transfer) in &self.bulk {
            drop(host.bulk_transfers.take(client, transfer));
        }
        let mut released = false;
        for &client in &self.disconnected {
            engine.forget_http_transfers(client);
            released |= engine.release_stream_client(client);
        }
        released
    }
}

impl App {
    /// 창 루프의 중단 회차에서 접수했던 HTTP 요청을 끝내고, 쌓인 스트림 메시지를 거절하고, 모든 engine에서 정리한다.
    #[cfg(feature = "gui")]
    pub(crate) fn serve_halted_stream(&mut self) {
        let release = self.refuse_halted_stream_requests();
        let hub = self.stream_hub.clone();
        let refusal = self.journal.halted_refusal().unwrap_or_default();
        let mut released = false;
        for mut engine in self.engines_mut().windowed_and_parked() {
            engine.fail_http_transfers(&hub, &refusal);
            released |= release.apply(&mut engine, &hub);
        }
        // 점유 표시가 걷힌 화면을 그린다.
        if released {
            for main in self.main_windows_iter_mut() {
                main.base.winit.request_redraw();
            }
        }
    }

    /// 쌓인 스트림 메시지를 한 회차 분량 꺼내, 기한 없이 답을 기다리는 요청을 거절한다. attach의 사유는 중단으로
    /// 취소한 attach와 같다. 입력·크기처럼 답이 없거나 요청한 쪽에 기한이 있는 메시지는 적용하지 않고 버린다.
    /// 표시를 내려야 다음 메시지가 다시 루프를 깨운다.
    /// engine이 놓을 것은 부르는 쪽이 돌려받아 적용한다.
    pub(crate) fn refuse_halted_stream_requests(&mut self) -> HaltedRelease {
        let mut release = HaltedRelease::default();
        let Some(refusal) = self.journal.halted_refusal() else {
            return release;
        };
        if !self.stream_wake.is_pending() {
            return release;
        }
        self.stream_wake.open_round();
        let hub = self.stream_hub.clone();
        let (outcome, cut) =
            hub.pump_inbound_budgeted(&self.stream_inbound_rx, PUMP_MESSAGE_BUDGET);
        for (client, op_id, _, _) in outcome.structural_ops {
            tasty_attach_host::model::refuse(&hub, client, op_id, refusal.clone());
        }
        let surfaces = outcome.attach_requests.into_iter();
        for (client, _) in surfaces.chain(outcome.workspace_attach_requests) {
            server::reject_attach(&hub, client, "engine_closed", None);
        }
        for (client, msg) in outcome.list_dir_requests {
            let ListDirRequestMsg::ListDirRequest { request_id, .. } = msg;
            // 중단 전에 접수한 조회의 답을 앞지르지 않도록 같은 줄로 답한다.
            let reason = refusal.clone();
            self.host_jobs.query(
                &hub,
                client,
                move || Err(reason),
                move |hub, result| server::push_list_dir_result(hub, client, request_id, result),
            );
        }
        for (client, msg) in outcome.git_query_requests {
            let GitQueryRequestMsg::GitQueryRequest {
                request_id, kind, ..
            } = msg;
            let reason = refusal.clone();
            self.host_jobs.query(
                &hub,
                client,
                move || Err(reason),
                move |hub, result| {
                    server::push_git_query_result(hub, client, request_id, kind, result);
                },
            );
        }
        for (client, msg) in outcome.capture_uploads {
            if let CaptureUploadMsg::CaptureCommit { upload_id, .. } = msg {
                server::push_capture_result(&hub, client, upload_id, Err(refusal.clone()));
                release.captures.push((client, upload_id));
            }
        }
        for (client, event) in outcome.bulk_events {
            // 일반 회차와 같이 bulk 연결이 보낸 것에만 답한다.
            if let BulkEvent::Commit { transfer_id } = event
                && hub.bulk_workspace(client).is_some()
            {
                server::reject_bulk_transfer(&hub, client, transfer_id, &refusal);
                release.bulk.push((client, transfer_id));
            }
        }
        for (client, event) in outcome.input_events {
            if let InputEvent::ReceiptedPaste(paste) = event {
                // 정해진 거절 사유 가운데 터미널이 입력을 받지 않았다는 값을 쓴다.
                let reason = if hub.accepts_input_receipt(client) {
                    tasty_ipc::stream::INPUT_RECEIPT_INPUT_CLOSED
                } else {
                    tasty_ipc::stream::INPUT_RECEIPT_UNSUPPORTED
                };
                hub.reply_input_receipt(client, paste.epoch, paste.sequence, Err(reason));
            }
        }
        for (client, msg) in outcome.html_requests {
            let opened = crate::remote::html_transfer::refuse_halted(&hub, client, msg, &refusal);
            release.html.extend(opened.map(|msg| (client, msg)));
        }
        for (client, msg) in outcome.graph_hops {
            crate::remote::graph_hop::refuse(&hub, client, &msg);
        }
        for (client, _) in outcome.favorite_requests {
            super::super::files::file_jobs::remote::push_favorites(
                &hub,
                client,
                Err(refusal.clone()),
            );
        }
        for (client, msg) in outcome.explorer_ops {
            match msg {
                ExplorerOpMsg::ExplorerOpRequest { op_id, .. } => {
                    super::super::files::file_jobs::remote::refuse(
                        &hub,
                        client,
                        op_id,
                        RefusedOp::Unavailable,
                    );
                }
                // 이미 시작한 파일 작업은 작업 스레드가 끝까지 실행한다. 충돌 질문의 답과 취소는 그 작업에 전한다.
                msg => self.remote_file_jobs.handle(&hub, client, false, msg),
            }
        }
        for &client in &outcome.disconnected {
            self.remote_file_jobs.forget_client(client);
            self.host_jobs.forget_client(client);
            crate::remote::agent_children::disconnect(client);
        }
        release.disconnected = outcome.disconnected;
        release.refusal = refusal;
        // 예산 때문에 남긴 메시지에는 새 깨움이 오지 않을 수 있다.
        if cut {
            self.stream_wake.notify();
        }
        release
    }
}
