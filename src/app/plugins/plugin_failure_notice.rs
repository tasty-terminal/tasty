//! 플러그인 매니저의 기동·연결 실패, 자동 비활성화, 예약 id 거부를 알림으로 남긴다. GUI와 헤드리스가 같이 쓴다.
//!
//! 알림 저장소가 준비되면 작업 공간과 무관하게 보고를 옮긴다.

use tasty_host_plugin::manager::{FailureKind, FailureReport};

use crate::notification::NotificationLevel;
use crate::plugin::PluginManager;
use crate::runtime::engine::engine_access::EngineMut;

/// 쌓인 실패 보고를 이 engine의 알림으로 옮긴다. 옮긴 건수를 돌려준다.
pub(crate) fn report_plugin_failures(mgr: &mut PluginManager, engine: &mut EngineMut<'_>) -> usize {
    if !mgr.has_failure_reports() {
        return 0;
    }
    let reports = mgr.take_failure_reports();
    let count = reports.len();
    for report in reports {
        let (level, title, body) = notice(&report);
        let plugin_id = match report {
            FailureReport::Failed { plugin_id, .. }
            | FailureReport::ReservedId { plugin_id }
            | FailureReport::AutoDisabled { plugin_id, .. } => plugin_id,
        };
        post_plugin_notice(engine, plugin_id, level, title, body, None);
    }
    count
}

/// 플러그인 알림 하나를 플러그인 ID와 함께 남긴다. 서로 다른 plugin 의 실패나 같은 plugin 의 실패와 자동
/// 비활성화는 각각 다른 사건이다. 병합 창 안에 이어 나와도 합치지 않아 제목과 본문을 잃지 않는다.
/// `ipc_body`가 있으면 알림 목록 IPC와 `NotificationCreated` 이벤트에는 `body` 대신 그것을 싣는다.
pub(crate) fn post_plugin_notice(
    engine: &mut EngineMut<'_>,
    plugin_id: String,
    level: NotificationLevel,
    title: String,
    body: String,
    ipc_body: Option<String>,
) {
    let event_body = ipc_body.clone().unwrap_or_else(|| body.clone());
    let id = engine.live.notifications.add_separate_with_ipc_body(
        crate::notification::NotificationSource::Plugin(plugin_id),
        title.clone(),
        body,
        ipc_body,
        level,
    );
    engine.enqueue_host_event(crate::state::PendingHostEvent::NotificationCreated {
        id,
        level,
        title,
        body: event_body,
        source: "plugin".to_string(),
    });
}

/// GUI pump 경로. 포커스된 창의 engine, 없으면 창 engine을 먼저 고른 첫 engine에 남긴다.
#[cfg(feature = "gui")]
impl crate::app::App {
    pub(crate) fn report_plugin_failures(&mut self) {
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        if !mgr.has_failure_reports() {
            return;
        }
        let focused = self
            .view
            .focused_view_id
            .filter(|wid| self.engines.of_window(*wid).is_some());
        match focused {
            Some(wid) => {
                if let Some(mut engine) = self.engines.window_engine_mut(wid) {
                    report_plugin_failures(mgr, &mut engine);
                }
            }
            None => {
                if let Some(session) = self.engines.window_first_session_mut() {
                    report_plugin_failures(mgr, &mut session.borrow_mut());
                }
            }
        }
    }
}

/// 한 번의 실패는 경고, 실패가 쌓여 자동으로 끈 것은 오류다. plugin 은 ID로 가리킨다
/// (매니페스트 문구를 싣지 않는다).
fn notice(report: &FailureReport) -> (NotificationLevel, String, String) {
    match report {
        FailureReport::Failed { plugin_id, failure } => {
            let body_key = match failure.kind {
                FailureKind::SpawnFailed => "plugin_notice.spawn_failed_body",
                FailureKind::ConnectFailed => "plugin_notice.connect_failed_body",
            };
            (
                NotificationLevel::Warning,
                crate::i18n::t_fmt("plugin_notice.start_failed_title", plugin_id),
                tasty_i18n::t_args(body_key, &[&failure.message, plugin_id]),
            )
        }
        FailureReport::ReservedId { plugin_id } => (
            NotificationLevel::Warning,
            crate::i18n::t_fmt("plugin_notice.reserved_id_title", plugin_id),
            crate::i18n::t("plugin_notice.reserved_id_body").to_string(),
        ),
        FailureReport::AutoDisabled {
            plugin_id,
            failure,
            failures,
        } => (
            NotificationLevel::Error,
            crate::i18n::t_fmt("plugin_notice.auto_disabled_title", plugin_id),
            tasty_i18n::t_args(
                "plugin_notice.auto_disabled_body",
                &[&failures.to_string(), &failure.message, plugin_id],
            ),
        ),
    }
}

#[cfg(test)]
#[path = "tests/plugin_failure_notice_tests.rs"]
mod tests;
