//! 플러그인 프로세스의 초기화(`on_start`) 단계.
//!
//! 호스트는 프로세스마다 단계를 든다. 같은 프로세스의 첫 hello 가 초기화 끝 이벤트 기능
//! ([`tasty_plugin_protocol::CAPABILITY_START_FINISHED`])을 알리면 초기화 중, 알리지 않으면 모름이다.
//! 초기화 중일 때 끝 이벤트([`tasty_plugin_protocol::PluginEvent::StartFinished`])를 받으면 초기화 끝으로
//! 닫고, 같은 프로세스에서는 다시 열지 않는다. pump 는 호출을 분류하는 순간의 단계를 호출에 싣는다.

use std::sync::atomic::{AtomicU8, Ordering};

/// 호출을 받은 순간 그 플러그인 프로세스의 초기화 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginStartPhase {
    /// 끝 이벤트를 보내는 프로세스가 아직 끝 이벤트를 보내지 않았다.
    Starting,
    /// 끝 이벤트를 받은 뒤다.
    Finished,
    /// 끝 이벤트를 알리지 않은 프로세스이거나 hello 전이다. 경계를 알 수 없다.
    Unknown,
}

const NOT_OPENED: u8 = 0;
const STARTING: u8 = 1;
const FINISHED: u8 = 2;
const UNKNOWN: u8 = 3;

/// 프로세스 하나의 단계. pump 는 `&self` 로 이벤트를 분류하므로 내부 가변으로 둔다.
#[derive(Debug, Default)]
pub(crate) struct StartPhaseCell(AtomicU8);

impl StartPhaseCell {
    /// hello 를 받았다. 첫 hello 만 단계를 연다.
    pub(crate) fn note_hello(&self, announces_start_finished: bool) {
        let opened = if announces_start_finished {
            STARTING
        } else {
            UNKNOWN
        };
        // 이미 열렸거나 닫혔으면 그대로 둔다.
        let first = self
            .0
            .compare_exchange(NOT_OPENED, opened, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        if !first {
            tracing::debug!("repeated plugin hello does not reopen the start phase");
        }
    }

    /// 끝 이벤트를 받았다. 초기화 중일 때만 닫는다.
    pub(crate) fn note_start_finished(&self) {
        // 초기화 중이 아니면(모름·이미 끝·hello 전) 바꾸지 않는다.
        let closed = self
            .0
            .compare_exchange(STARTING, FINISHED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        if !closed {
            tracing::debug!("plugin start-finished event outside the start phase is ignored");
        }
    }

    pub(crate) fn get(&self) -> PluginStartPhase {
        match self.0.load(Ordering::SeqCst) {
            STARTING => PluginStartPhase::Starting,
            FINISHED => PluginStartPhase::Finished,
            _ => PluginStartPhase::Unknown,
        }
    }
}
