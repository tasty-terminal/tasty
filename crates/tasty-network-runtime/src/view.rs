//! 주 스레드가 읽는 네트워크 상태의 사본.
//!
//! 이 crate를 쓰는 프로그램의 주 스레드(화면을 그리거나 명령을 처리하는 스레드)는 네트워크 스레드가 파일을
//! 읽고 쓰거나 다른 머신을 기다리는 동안 쥐는 잠금을 기다리지 않고, 네트워크 상태 파일을 읽거나 쓰지 않는다.
//! 소속, 그래프, "위로 올릴 목록", 받은 항목 목록은 네트워크 스레드가 파일을 읽거나 쓴 직후에 이 사본으로
//! 내보내고, 주 스레드의 조회는 이 사본에서 답한다. 사본의 잠금은 값을 바꿔 넣거나 복제하는 동안에만 쥔다.
//!
//! 프로그램이 [`mark_main_thread`]로 주 스레드를 알리면, 그 스레드가 파일이나 느린 잠금에 닿을 때 debug
//! 빌드는 그 자리에서 멈춘다.

use std::cell::Cell;
use std::sync::{Arc, Mutex, MutexGuard};

use tasty_network_nodes::upward::{Inbox, Outbox};
use tasty_network_nodes::{Graph, Membership};
use tasty_utils::local_path::LocalPathExt as _;

use crate::service::lock;
use crate::store::{FAILED_GRAPH_FILE, GRAPH_FILE, load_graph, load_membership};
use crate::{NetworkNodes, Refusal};

thread_local! {
    static MAIN: Cell<bool> = const { Cell::new(false) };
}

/// 부른 스레드가 이 프로그램의 주 스레드임을 알린다.
pub fn mark_main_thread() {
    MAIN.with(|main| main.set(true));
}

/// 주 스레드가 해서는 안 되는 일(`what`)의 들머리에서 부른다.
pub(crate) fn off_main(what: &str) {
    if MAIN.with(Cell::get) {
        tracing::error!(
            what,
            "the main thread reached network state it must not wait on"
        );
        debug_assert!(false, "the main thread reached {what}");
    }
}

/// 파일을 읽고 쓰거나 다른 머신을 기다리는 동안 쥐는 잠금을 잡는다. 주 스레드는 잡지 않는다.
pub(crate) fn lock_io<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    off_main("a lock that is held across file or network waits");
    lock(mutex)
}

/// 네트워크 상태의 사본. 읽지 못한 값은 그 까닭을 든다.
pub(crate) struct View {
    /// 시작할 때의 파일 읽기가 끝났다.
    pub(crate) loaded: bool,
    /// 이 기기의 ID. 기기 키는 처음 쓸 때 파일에서 읽으므로 시작할 때 네트워크 쪽에서 읽어 둔다.
    pub(crate) device_id: Result<String, Refusal>,
    pub(crate) membership: Result<Option<Membership>, Refusal>,
    pub(crate) graph: Result<Option<Arc<Graph>>, Refusal>,
    pub(crate) failed_graph: Result<Option<Arc<Graph>>, Refusal>,
    pub(crate) outbox: Result<Arc<Outbox>, Refusal>,
    pub(crate) inbox: Result<Arc<Inbox>, Refusal>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            loaded: false,
            device_id: Err(Refusal::new(
                "no_device_key",
                "the device key is not read yet",
            )),
            membership: Ok(None),
            graph: Ok(None),
            failed_graph: Ok(None),
            outbox: Ok(Arc::default()),
            inbox: Ok(Arc::default()),
        }
    }
}

impl NetworkNodes {
    /// 사본에서 값을 읽는다. 시작할 때의 파일 읽기가 끝나기 전이면 `state_loading`으로 거절한다.
    pub(crate) fn seen<T>(
        &self,
        pick: impl FnOnce(&View) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let view = lock(&self.inner.view);
        if !view.loaded {
            return Err(Refusal::new(
                "state_loading",
                "the network state is still being read from the data folder; ask again",
            ));
        }
        pick(&view)
    }

    /// 사본을 고친다.
    pub(crate) fn publish(&self, change: impl FnOnce(&mut View)) {
        change(&mut lock(&self.inner.view));
    }

    /// 이 기기의 ID(사본). 주 스레드가 부르는 자리에서 쓴다.
    pub(crate) fn seen_device_id(&self) -> Result<String, Refusal> {
        self.seen(|view| view.device_id.clone())
    }

    /// 이 기기의 ID. 아직 읽지 못했거나 기기 키를 쓸 수 없으면 없다. 기다리지 않는다.
    pub fn known_device_id(&self) -> Option<String> {
        self.seen_device_id().ok()
    }

    /// 저장된 그래프의 사본.
    pub(crate) fn shown_graph(&self) -> Result<Option<Arc<Graph>>, Refusal> {
        self.seen(|view| view.graph.clone())
    }

    /// 시작할 때 네트워크 상태 파일을 읽어 사본을 채운다. 따로 띄운 스레드에서 돈다.
    pub(crate) fn load_view(&self) {
        let device_id = self.device_id();
        self.publish(|view| view.device_id = device_id);
        match self.dir() {
            Err(refusal) => self.publish(|view| {
                view.membership = Err(refusal.clone());
                view.graph = Err(refusal.clone());
                view.failed_graph = Err(refusal);
            }),
            Ok(dir) => {
                {
                    let path = dir.join_local(crate::store::MEMBERSHIP_FILE);
                    let _held = lock_io(&self.inner.membership_file);
                    let read = load_membership(&path).map_err(|error| {
                        Refusal::new(
                            "membership_unreadable",
                            format!("{}: {error}", path.display()),
                        )
                    });
                    // 소속을 벗다가 꺼졌으면 하위에 보내려던 해제가 남아 있다. 소속이 그대로면 버리고,
                    // 지워졌으면 다시 보낼 기록으로 옮긴다.
                    if let Ok(own) = &read {
                        self.settle_staged(own.is_some());
                    }
                    self.publish(|view| view.membership = read);
                }
                for (file, failed) in [(GRAPH_FILE, false), (FAILED_GRAPH_FILE, true)] {
                    let path = dir.join_local(file);
                    let read =
                        load_graph(&path)
                            .map(|graph| graph.map(Arc::new))
                            .map_err(|error| {
                                Refusal::new(
                                    "graph_unreadable",
                                    format!("{}: {error}", path.display()),
                                )
                            });
                    let flow = read.as_ref().ok().cloned().flatten().filter(|_| !failed);
                    self.publish(|view| {
                        if failed {
                            view.failed_graph = read;
                        } else {
                            view.graph = read;
                        }
                    });
                    if !failed {
                        // 꺼지기 전에 내려보내지 못한 해제와 적어 둔 해제를 다시 보낸다.
                        self.recover_releases(flow.as_deref());
                    }
                }
            }
        }
        // 목록은 처음 쓸 때 파일을 읽고 사본을 내보낸다. 읽지 못한 까닭도 사본에 남는다.
        for read in [
            self.with_outbox(|_| ((), false)),
            self.with_inbox(|_| ((), false)),
        ] {
            if let Err(refusal) = read {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
            }
        }
        // 받은 답을 옮기다 꺼졌으면 마저 옮긴다.
        self.keep_answers();
        self.forget_closed();
        self.publish(|view| view.loaded = true);
        self.start_local_runs_later();
        self.refresh_polling();
        // 꺼져 있는 동안 설정 파일에서 자기 마스터를 거부 목록에 넣었을 수 있다.
        self.leave_rejected_master();
        // 내려보내다 꺼진 마스터는 구성 적용을 마저 내려보낸다.
        self.resume_applies_later();
    }

    /// 시작할 때의 파일 읽기가 끝날 때까지 기다린다.
    #[cfg(test)]
    pub(crate) fn wait_loaded(&self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !lock(&self.inner.view).loaded {
            assert!(std::time::Instant::now() < until, "the state did not load");
            tasty_utils::time::sleep(std::time::Duration::from_millis(1));
        }
    }
}
