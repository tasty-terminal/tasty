//! Resolve View-dependent notification text only after the corresponding projection is published.
use crate::core::host_event::PendingHostEvent;

pub(super) enum Notification {
    Ready(PendingHostEvent),
    TabName { tab_id: u32, user_direct: bool },
}

impl Notification {
    pub(super) fn resolve(
        self,
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        presentation: &dyn crate::model::StructurePresentation,
    ) -> Option<PendingHostEvent> {
        match self {
            Self::Ready(event) => Some(event),
            Self::TabName {
                tab_id,
                user_direct,
            } => {
                let pane = engine.find_pane_by_id(engine.find_pane_for_tab(tab_id)?)?;
                let tab = pane.tabs.iter().find(|tab| tab.id == tab_id)?;
                Some(PendingHostEvent::TabRenamed {
                    tab_id,
                    title: engine.tab_display_name(tab, presentation.surface_id(tab)),
                    user_direct,
                })
            }
        }
    }
}

#[cfg(feature = "gui")]
impl super::JournalApplication {
    /// 이 surface를 만드는 요청이 끝나지 않았거나 그 생성 알림이 아직 engine 큐로 옮겨지지 않았는가. 생성은 처음
    /// 만든 engine의 큐로 가므로, 그사이 surface가 옮겨 갔어도 같은 답이 되게 engine은 묻지 않는다.
    pub(crate) fn creation_unannounced(&self, surface: u32) -> bool {
        self.commands.pending.values().any(|pending| {
            pending
                .created
                .as_ref()
                .is_some_and(|created| created.surface == surface)
        }) || self
            .commands
            .completed_host_events
            .iter()
            .any(|(_, event)| {
                matches!(
                    event,
                    Notification::Ready(PendingHostEvent::SurfaceCreated { surface_id, .. })
                        if *surface_id == surface
                )
            })
    }
}
