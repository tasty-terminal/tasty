//! Host adapter for the shared notification widgets. Only explicit user actions acknowledge items.
use crate::i18n::{t, t_fmt};
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use tasty_ui_widgets::{
    NotificationAction, NotificationJump, NotificationLabels, NotificationPanelState,
    NotificationRow, NotificationSummary, NotificationTone,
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

/// 알림 팝업의 테두리 폭과 테두리를 포함한 바깥 크기. 정본의 크기 토큰(`notifications-popup-width`·`height`)은
/// 테두리를 포함한 바깥 크기(border-box)이고, 간격과 room도 바깥 사각형으로 잰다. 렌더러는 본문 사각형(팝업
/// `pos`·`size`, [`notifications_popup_size`]) 바깥에 테두리를 긋는다.
fn outer_size() -> (f32, egui::Vec2) {
    let th = crate::theme::theme();
    (
        th.border_width.value(),
        egui::vec2(
            th.notifications_popup_width().value(),
            th.notifications_popup_height().value(),
        ),
    )
}

/// 알림 요약에서 연 팝업 본문의 왼쪽 위(정본 키트 `placeNotifications`). 팝업 바깥 사각형(테두리 포함)은 요약에서
/// 작업 영역 쪽으로 `spacing_xs` 띄워 열린다. 왼쪽 사이드바는 요약 오른쪽, 오른쪽 사이드바는 요약 왼쪽이며 둘 다 아래
/// 변을 요약 아래 변에 맞춘다. 상단바는 요약 아래, 하단바는 요약 위이며 둘 다 왼쪽을 요약 왼쪽에 맞춘다(하단바에서
/// 연 팝업은 상태바와 작업 영역을 덮는다). room(타이틀바 아래 창) 안에 두는 일은 매 프레임
/// [`follow_notifications`]가 맡는다.
pub(crate) fn summary_popup_pos(rect: egui::Rect, side: tasty_bay_layout::BaySide) -> egui::Pos2 {
    let gap = crate::theme::theme().spacing_xs.value();
    let (border, outer) = outer_size();
    tasty_sidebar::place_notifications(side, rect, outer, gap) + egui::Vec2::splat(border)
}

/// 요약을 눌러 알림 팝업을 열거나 닫는다. 자리는 [`summary_popup_pos`]이고 팝업이 포커스를 받는다.
pub(crate) fn toggle_from_summary(
    state: &mut MainViewState,
    rect: egui::Rect,
    side: tasty_bay_layout::BaySide,
) {
    let pos = summary_popup_pos(rect, side);
    state.dispatch_intent(
        crate::intent::UiIntent::TogglePopup(
            crate::intent::OpenRequest::new(
                "notifications",
                tasty_model::popup_kind::PopupScope::Window,
            )
            .at(pos)
            .focused(),
        )
        .from_user_menu("notifications.summary"),
    );
}

/// 단축키·명령으로 연 알림 팝업 본문의 왼쪽 위. 알림 요약은 단축키를 편하게 누르는 버튼일 뿐 팝업을 여는 조건이
/// 아니다(정본 키트 `placeNotifications`). `summary`·`status_bar`는 팝업이 열린 그 패스의 값이다. 그 패스에 어느
/// 바(사이드바·상단바·하단바)가 요약을 보이게 그렸으면 요약을 누른 것과 같은 자리([`summary_popup_pos`])다. 요약을
/// 배치하지 않았거나, 요약이 있는 바가 꺼졌거나 접혔거나, 사이드바를 숨겼으면 바깥 사각형이 작업 영역 왼쪽 끝에서
/// `spacing_xs`, 아래 변이 상태바 위 끝에서 `spacing_xs` 위인 자리다. 상태바를 그리지 않은 패스면 상태바 대신
/// `room`(타이틀바 아래 창)의 왼쪽 아래 끝을 쓴다. 숨긴 바나 요약을 꺼내 보이지 않는다.
pub(crate) fn shortcut_popup_pos(
    summary: Option<(egui::Rect, tasty_bay_layout::BaySide)>,
    status_bar: Option<egui::Rect>,
    room: egui::Rect,
) -> egui::Pos2 {
    if let Some((rect, side)) = summary {
        return summary_popup_pos(rect, side);
    }
    let gap = crate::theme::theme().spacing_xs.value();
    let (border, outer) = outer_size();
    let (left, bottom) =
        status_bar.map_or((room.left(), room.bottom()), |bar| (bar.left(), bar.top()));
    tasty_sidebar::place_notifications_from_keys(left, bottom, outer, gap)
        + egui::Vec2::splat(border)
}

/// 단축키로 알림 팝업을 열거나 닫는다. 정본대로 단축키는 포커스를 주지 않는다. 자리는 요청할 때가 아니라 팝업이 열린
/// 첫 패스에 [`follow_notifications`]가 그 패스의 배치로 정한다. 같은 입력 처리에서 바를 접은 뒤 열면 직전 패스의
/// 요약 자리는 이미 사라졌고, 첫 그리기 전에는 배치가 아직 없기 때문이다.
pub(crate) fn toggle_from_shortcut(state: &mut MainViewState, action: &'static str) {
    let request = crate::intent::OpenRequest::new(
        "notifications",
        tasty_model::popup_kind::PopupScope::Window,
    );
    state.notifications_place_pending = true;
    state.dispatch_intent(crate::intent::UiIntent::TogglePopup(request).from_user_shortcut(action));
}

/// 팝업 층의 입력 판정과 그리기보다 먼저 매 프레임 부른다. 단축키가 연 팝업이 이번 패스에 처음 보이면 자리를
/// [`shortcut_popup_pos`]로 정한다. 그다음 열린 팝업의 바깥 사각형(테두리 포함)을 room(타이틀바 아래 창) 안에 둔다
/// (정본 키트 `keepInRoom`). room보다 크면 room 크기로 줄이고 본문은 팝업 안에서 스크롤한다. 전체화면으로 펼친
/// 팝업은 건드리지 않는다.
pub(crate) fn follow_notifications(ctx: &egui::Context, state: &mut MainViewState) {
    const ID: &str = "notifications";
    let open = state.popups.is_open(ID);
    let room = crate::adapters::ui::chrome::sidebar::tools::room(ctx);
    if state.notifications_place_pending {
        if open {
            let pos = shortcut_popup_pos(state.notifications_summary, state.status_bar_rect, room);
            // intent-exempt: 단축키가 연 팝업의 첫 자리를 그 패스 배치로 정한다. 포커스·선택은 바꾸지 않는다.
            for popup in state.popups.entries_of_mut(ID) {
                popup.pos = pos;
            }
            state.notifications_place_pending = false;
        } else if !state.popup_open_queued(ID) {
            state.notifications_place_pending = false;
        }
    }
    if !open {
        return;
    }
    let border = crate::theme::theme().border_width.value();
    let edge = egui::Vec2::splat(border);
    // intent-exempt: 매 프레임 room 안에 두는 위치·크기 보정이다. Intent 큐는 한 프레임 지연을 만든다.
    for popup in state.popups.entries_of_mut(ID) {
        if popup.expanded() {
            continue;
        }
        let outer = tasty_sidebar::keep_in_room(popup.pos - edge, popup.size + edge * 2.0, room);
        popup.pos = outer.min + edge;
        popup.set_needed_size(outer.size() - edge * 2.0);
    }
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
            use crate::notification::NotificationSource;
            let ws = n
                .source
                .workspace()
                .and_then(|id| engine.workspaces().into_iter().find(|ws| ws.id == id));
            let closed = (n.source.workspace().is_some() && ws.is_none())
                || n.source
                    .surface()
                    .is_some_and(|sid| !engine.has_surface(sid));
            let name = ws
                .map(|ws| ws.name.as_str())
                .unwrap_or(t("notification_panel.unknown_workspace"));
            let source = match &n.source {
                NotificationSource::Surface { surface, .. } => format!("{name} › #{surface}"),
                NotificationSource::Workspace(_) => name.to_string(),
                NotificationSource::Plugin(id) => t_fmt("notification_panel.source_plugin", id),
                NotificationSource::Host => t("notification_panel.source_host").to_string(),
                NotificationSource::None => t("notification_panel.source_none").to_string(),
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
            source_tail: match &entry.item.source {
                crate::notification::NotificationSource::Plugin(id) => Some(id.as_str()),
                _ => None,
            },
            jump: if entry.closed {
                NotificationJump::Closed
            } else if entry.item.source.workspace().is_some() {
                NotificationJump::Available
            } else {
                NotificationJump::Hidden
            },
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
    let key = ui.scope_id().with("notification_view_state");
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
                if let Some(entry) = entries.iter().find(|entry| entry.item.id == id)
                    && !entry.closed
                    && let Some(workspace) = entry.item.source.workspace()
                {
                    submit(PanelRequest::Jump {
                        id,
                        surface: entry.item.source.surface().unwrap_or(0),
                        workspace,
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

/// 알림 팝업 본문 크기: 토큰의 바깥 크기에서 양쪽 테두리 폭을 뺀 값(렌더러가 테두리를 본문 바깥에 긋는다).
pub fn notifications_popup_size() -> egui::Vec2 {
    let (border, outer) = outer_size();
    outer - egui::Vec2::splat(border * 2.0)
}
pub fn notifications_popup_sizer(
    _state: &MainViewState,
    _engine: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    notifications_popup_size()
}

#[cfg(test)]
#[path = "tests/notification_tests.rs"]
mod tests;
