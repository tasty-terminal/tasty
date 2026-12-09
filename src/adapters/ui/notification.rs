//! Host adapter for the shared notification widgets. Only explicit user actions acknowledge items.
use crate::i18n::{t, t_fmt};
use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;
use tasty_ui_widgets::{
    NotificationAction, NotificationLabels, NotificationPanelState, NotificationRow,
    NotificationSummary, NotificationTone,
};

fn tone(level: crate::notification::NotificationLevel) -> NotificationTone {
    match level {
        crate::notification::NotificationLevel::Error => NotificationTone::Error,
        crate::notification::NotificationLevel::Warning => NotificationTone::Warning,
        crate::notification::NotificationLevel::Info => NotificationTone::Info,
    }
}

fn level_labels() -> [&'static str; 3] {
    [
        t("notification_panel.errors"),
        t("notification_panel.warnings"),
        t("notification_panel.info"),
    ]
}

fn elapsed(timestamp: std::time::Instant) -> String {
    let secs = timestamp.elapsed().as_secs();
    let (key, value) = if secs < 60 {
        ("notification_panel.elapsed_seconds", secs)
    } else if secs < 3600 {
        ("notification_panel.elapsed_minutes", secs / 60)
    } else {
        ("notification_panel.elapsed_hours", secs / 3600)
    };
    t_fmt(key, &value.to_string())
}

pub(crate) struct SummaryData {
    counts: [usize; 3],
    latest: Option<(NotificationTone, String, String)>,
    tooltip: String,
}
impl SummaryData {
    pub(crate) fn view(&self, open: bool) -> NotificationSummary<'_> {
        NotificationSummary {
            counts: self.counts,
            label: t("notification_panel.window_title"),
            tooltip: &self.tooltip,
            level_labels: level_labels(),
            latest: self
                .latest
                .as_ref()
                .map(|(tone, title, time)| (*tone, title.as_str(), time.as_str())),
            open,
            hover: false,
        }
    }
}

pub(crate) fn summary_data(engine: &EngineRead<'_>) -> SummaryData {
    let n = engine.live.notifications.unread_counts(None);
    let counts = [n.error, n.warning, n.info];
    let latest = engine
        .live
        .notifications
        .all()
        .rev()
        .find(|n| !n.read)
        .map(|n| (tone(n.level), n.title.clone(), elapsed(n.timestamp)));
    let labels = level_labels();
    let tooltip = if counts.iter().all(|n| *n == 0) {
        format!(
            "{} — {}",
            t("notification_panel.window_title"),
            t("notification_panel.no_unread")
        )
    } else {
        format!(
            "{} — {}: {} · {}: {} · {}: {}",
            t("notification_panel.window_title"),
            labels[0],
            counts[0],
            labels[1],
            counts[1],
            labels[2],
            counts[2]
        )
    };
    SummaryData {
        counts,
        latest,
        tooltip,
    }
}

/// 사이드바 알림 요약에서 연 팝업의 왼쪽 위. 팝업은 요약 옆 작업 영역 쪽에 `spacing_xs` 띄워 열린다. 왼쪽 변의
/// 사이드바는 요약 오른쪽, 오른쪽 변의 사이드바는 팝업 오른쪽 끝이 요약 왼쪽에서 `spacing_xs` 떨어진 자리다.
/// 창 안에 두는 일은 팝업 관리자가 맡는다(`clamp_to_screen`). 제 크기를 지킨 채 축마다 따로 창 안으로 밀고 창보다
/// 큰 팝업만 창 크기로 줄인다(정본 키트 `keepInRoom`). 작업 영역이 좁으면 팝업이 연 사이드바 위에 겹친다.
pub(crate) fn sidebar_popup_pos(rect: egui::Rect, side: tasty_bay_layout::BaySide) -> egui::Pos2 {
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let x = match side {
        tasty_bay_layout::BaySide::Right => {
            rect.left() - gap - th.notifications_popup_width().value()
        }
        _ => rect.right() + gap,
    };
    egui::pos2(
        x,
        (rect.bottom() - th.notifications_popup_height().value()).max(th.spacing_sm.value()),
    )
}

pub(crate) fn toggle_from_sidebar(
    state: &mut MainViewState,
    rect: egui::Rect,
    side: tasty_bay_layout::BaySide,
) {
    let pos = sidebar_popup_pos(rect, side);
    state.dispatch_intent(
        crate::intent::UiIntent::TogglePopup(
            crate::intent::OpenRequest::new(
                "notifications",
                crate::model::popup_kind::PopupScope::Window,
            )
            .at(pos)
            .focused(),
        )
        .from_user_menu("notifications.summary"),
    );
}

/// 표시할 알림과 그 출처. 팝업과 전체화면이 같은 목록을 사용한다.
pub(crate) struct PanelEntry<'a> {
    item: &'a crate::notification::Notification,
    source: String,
    closed: bool,
    time: String,
}

pub(crate) fn panel_entries<'a>(engine: &'a EngineRead<'_>) -> Vec<PanelEntry<'a>> {
    engine
        .live
        .notifications
        .all()
        .rev()
        .map(|n| {
            let ws = engine
                .workspaces()
                .into_iter()
                .find(|ws| ws.id == n.source_workspace);
            let closed =
                ws.is_none() || (n.source_surface != 0 && !engine.has_surface(n.source_surface));
            let name = ws
                .map(|ws| ws.name.as_str())
                .unwrap_or(t("notification_panel.unknown_workspace"));
            let source = if n.source_surface == 0 {
                name.to_string()
            } else {
                format!("{name} › #{}", n.source_surface)
            };
            PanelEntry {
                item: n,
                source,
                closed,
                time: elapsed(n.timestamp),
            }
        })
        .collect()
}

pub(crate) enum PanelRequest {
    Read(u64),
    ReadAll(Vec<u64>),
    Jump {
        id: u64,
        surface: u32,
        workspace: u32,
    },
}

impl PanelRequest {
    pub(crate) fn apply(self, state: &mut MainViewState, engine: &EngineRead<'_>) {
        match self {
            Self::Read(id) => mark_read(state, id),
            Self::ReadAll(ids) => state.dispatch_intent(
                crate::app::command::DomainIntent::MarkAllNotificationsRead { ids }
                    .from_user_menu("notification_panel.mark_all_read"),
            ),
            Self::Jump {
                id,
                surface,
                workspace,
            } => {
                if surface != 0 {
                    state.reveal_surface(engine, surface);
                } else if let Some(idx) = engine
                    .workspaces()
                    .into_iter()
                    .position(|ws| ws.id == workspace)
                {
                    state.switch_workspace(engine, idx);
                }
                mark_read(state, id);
            }
        }
    }
}

pub(crate) fn draw_notification_content(
    ui: &mut egui::Ui,
    entries: &[PanelEntry<'_>],
    wide: bool,
    mut submit: impl FnMut(PanelRequest),
) -> crate::adapters::ui::popup::PopupAction {
    let th = crate::theme::theme();
    let rows: Vec<_> = entries
        .iter()
        .map(|entry| NotificationRow {
            id: entry.item.id,
            tone: tone(entry.item.level),
            unread: !entry.item.read,
            title: &entry.item.title,
            body: &entry.item.body,
            source: &entry.source,
            source_closed: entry.closed,
            time: &entry.time,
        })
        .collect();
    let labels = NotificationLabels {
        levels: level_labels(),
        no_unread: t("notification_panel.no_unread"),
        empty: t("notification_panel.empty_message"),
        mark_all: t("button.mark_all_read"),
        mark_read: t("notification_panel.mark_read"),
        jump: t("button.jump_to_workspace"),
        closed: t("notification_panel.closed"),
        source_closed: t("notification_panel.source_closed"),
        more: t("notification_panel.more"),
        less: t("notification_panel.less"),
    };
    let key = ui.id().with("notification_view_state");
    let mut panel = ui
        .data(|d| d.get_temp::<NotificationPanelState>(key))
        .unwrap_or_default();
    let actions = tasty_ui_widgets::notification_panel(ui, &th, &rows, &labels, &mut panel, wide);
    ui.data_mut(|d| d.insert_temp(key, panel));
    for action in actions {
        match action {
            NotificationAction::Read(id) => submit(PanelRequest::Read(id)),
            NotificationAction::ReadAll => submit(PanelRequest::ReadAll(
                entries
                    .iter()
                    .filter(|entry| !entry.item.read)
                    .map(|entry| entry.item.id)
                    .collect(),
            )),
            NotificationAction::Jump(id) => {
                if let Some(entry) = entries.iter().find(|entry| entry.item.id == id) {
                    submit(PanelRequest::Jump {
                        id,
                        surface: entry.item.source_surface,
                        workspace: entry.item.source_workspace,
                    });
                }
            }
            NotificationAction::Toggle(_) => {}
        }
    }
    crate::adapters::ui::popup::PopupAction::None
}

fn mark_read(state: &mut MainViewState, id: u64) {
    state.dispatch_intent(
        crate::app::command::DomainIntent::MarkNotificationRead { id }
            .from_user_menu("notification_panel.mark_read"),
    );
}

pub fn notifications_popup_size() -> egui::Vec2 {
    let th = crate::theme::theme();
    egui::vec2(
        th.notifications_popup_width().value(),
        th.notifications_popup_height().value(),
    )
}
pub fn notifications_popup_sizer(
    _state: &MainViewState,
    _engine: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    notifications_popup_size()
}
