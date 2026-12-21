//! 작업 스레드가 남긴 시스템 알림을 알림 저장소로 옮긴다.

use super::super::App;
use crate::app::dispatch_domain::DispatchSource;
use crate::runtime::engine::engine_session::EngineId;

impl App {
    /// surface를 지정한 알림은 그 surface의 workspace가 받는다. 나머지와 surface가 사라진 알림은
    /// 포커스 창, 없으면 첫 창이 받는다. 창이 없으면 다음 회차까지 그대로 둔다.
    pub(crate) fn poll_system_notices(&mut self) {
        let Some(fallback) = self
            .notice_window_id()
            .and_then(|wid| self.engines.of_window(wid))
        else {
            return;
        };
        for notice in crate::system_notice::take() {
            if notice.source == "settings-file-writer" {
                self.toast_settings_result(
                    notice.body.clone(),
                    crate::adapters::ui::ToastKind::Warning,
                );
            }
            let (engine_id, ws_id, surface_id, belonging) = notice_placement(
                self.surface_notice_target(notice.surface_id),
                fallback,
                notice.surface_id,
            );
            let intent = crate::app::command::DomainIntent::PushNotification {
                level: notice.level,
                ws_id,
                surface_id,
                title: notice.title,
                body: notice.body,
                source: notice.source.to_string(),
                merge: crate::app::command::NotificationMerge::Separate,
                terminal_event: false,
                belonging,
                sound: true,
            }
            .from_system();
            if let Err(e) = self.dispatch_domain_intent(DispatchSource::Engine(engine_id), intent) {
                tracing::warn!("system notice not stored: {e}");
            }
        }
    }

    fn surface_notice_target(&self, surface_id: u32) -> Option<(EngineId, u32)> {
        if surface_id == 0 {
            return None;
        }
        self.engines.all_sessions().find_map(|session| {
            let engine = session.as_ref();
            let (index, _) = engine.core.find_workspace_index_for_surface(surface_id)?;
            Some((session.id, engine.core.workspace_at(index)?.id))
        })
    }
}
/// 살아 있는 화면만 출처가 된다. 나머지는 창의 엔진만 지정한다.
fn notice_placement(
    surface_target: Option<(EngineId, u32)>,
    fallback: EngineId,
    surface_id: u32,
) -> (
    EngineId,
    u32,
    u32,
    crate::app::command::NotificationBelonging,
) {
    use crate::app::command::NotificationBelonging;
    match surface_target {
        Some((engine, ws_id)) => (engine, ws_id, surface_id, NotificationBelonging::Workspace),
        None => (fallback, 0, 0, NotificationBelonging::Placed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::command::NotificationBelonging;

    /// Given 시스템 사건, When 지정 surface가 살아 있다/사라졌다(또는 지정이 없다), Then 그
    /// workspace에 속하거나 대체 엔진에 저장한다.
    #[test]
    fn a_system_notice_belongs_only_to_the_workspace_of_its_live_surface() {
        let (placed_on, owner) = (EngineId::for_test(), EngineId::for_test());
        let fallback = placed_on;
        assert_eq!(
            notice_placement(Some((owner, 20)), fallback, 7),
            (owner, 20, 7, NotificationBelonging::Workspace)
        );
        for surface_id in [7, 0] {
            assert_eq!(
                notice_placement(None, fallback, surface_id),
                (placed_on, 0, 0, NotificationBelonging::Placed)
            );
        }
    }
}
