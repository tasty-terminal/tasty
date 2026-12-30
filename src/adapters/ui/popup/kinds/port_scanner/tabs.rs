//! 팝업을 새로 열면 버리는 탭·입력 상태와 즐겨찾기 행의 화면 표시.
use super::*;
use crate::app::engine_action::EngineAction;
use crate::core::port_favorites::{PortFavorite, contains_port, parse_port_draft};
use crate::i18n::t_fmt;
use tasty_ui_widgets::{
    FavoriteFocus, FavoriteNote, FavoriteStatus, PortFavoriteRow, PortsFavorites,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum PortsTab {
    #[default]
    Favorites,
    Tasty,
    All,
}

impl PortsTab {
    pub(super) const ORDER: [Self; 3] = [Self::Favorites, Self::Tasty, Self::All];
    pub(super) fn scope(self) -> ScanScope {
        match self {
            Self::Tasty => ScanScope::Tasty,
            Self::Favorites | Self::All => ScanScope::System,
        }
    }
}

#[derive(Clone, Default)]
pub struct PortScannerUi {
    pub(super) tab: PortsTab,
    pub(super) draft: String,
    pub(super) duplicate: Option<u16>,
    pub(super) open_state_filter: Option<HashSet<PortState>>,
    pub(super) focus: Option<FavoriteFocus>,
    pub(super) scroll_to_end: bool,
}

impl PortScannerUi {
    pub(super) fn switch(&mut self, ui: &egui::Ui, filter: &mut FilterState, tab: PortsTab) {
        self.tab = tab;
        filter.selected_port = None;
        self.open_state_filter = None;
        egui::Popup::close_id(ui.ctx(), egui::Id::unique(STATE_FILTER_POPUP_ID));
        egui::Popup::close_id(
            ui.ctx(),
            egui::Id::unique(COLUMN_CHOOSER_POPUP_ID).with(ui.layer_id()),
        );
        ui.ctx().request_repaint();
    }

    pub(super) fn submit(&mut self, items: &[PortFavorite], port: u16) -> Option<EngineAction> {
        self.focus = Some(FavoriteFocus::Field);
        if contains_port(items, port) {
            self.duplicate = Some(port);
            return None;
        }
        self.draft.clear();
        self.duplicate = None;
        self.scroll_to_end = true;
        Some(EngineAction::AddPortNumberFavorite { port })
    }

    pub(super) fn remove(&mut self, items: &[PortFavorite], i: usize) -> EngineAction {
        let item = &items[i];
        self.focus = Some(match items.len().checked_sub(2) {
            Some(last) => FavoriteFocus::Delete(i.min(last)),
            None => FavoriteFocus::Field,
        });
        match item.addr {
            Some(address) => EngineAction::RemovePortFavorite {
                address,
                port: item.port,
            },
            None => {
                if self.duplicate == Some(item.port) {
                    self.duplicate = None;
                }
                EngineAction::RemovePortNumberFavorite { port: item.port }
            }
        }
    }
}

impl FavoriteRowView {
    pub(super) fn into_row(self, label: &str) -> PortFavoriteRow {
        let (status, hit) = match &self.probe {
            FavoriteProbe::Pending => (FavoriteStatus::Checking, None),
            FavoriteProbe::Failed => (FavoriteStatus::Failed, None),
            FavoriteProbe::Observed(Some(m)) if m.state.is_listen() => {
                (FavoriteStatus::Open, Some(m))
            }
            FavoriteProbe::Observed(_) => (FavoriteStatus::Closed, None),
        };
        let mut parts = Vec::new();
        let key = if let Some(addr) = &self.addr_display {
            if !label.is_empty() {
                parts.push(label.to_owned());
            }
            if let Some(m) = hit {
                if let Some(name) = &m.process_name
                    && name != label
                    && !name.is_empty()
                {
                    parts.push(name.clone());
                }
                if let Some(pid) = m.pid {
                    parts.push(pid.to_string());
                }
                if let Some(ws) = &m.workspace_name
                    && !ws.is_empty()
                {
                    parts.push(ws.clone());
                }
            }
            format_host_port(addr, self.port)
        } else {
            self.port.to_string()
        };
        PortFavoriteRow {
            port: self.port,
            address: self.addr_display,
            detail: parts.join(" · "),
            status,
            remove: t_fmt("port_scanner.remove_favorite", &key),
        }
    }
}

pub(super) fn favorites_widget<'a>(
    rows: &'a [PortFavoriteRow],
    state: &PortScannerUi,
    duplicate: Option<&'a str>,
    reduced_motion: bool,
) -> PortsFavorites<'a> {
    let note = if !state.draft.trim().is_empty() && parse_port_draft(&state.draft).is_none() {
        FavoriteNote::Invalid(t("port_scanner.add_invalid"))
    } else if let Some(text) = duplicate {
        FavoriteNote::Duplicate(text)
    } else {
        FavoriteNote::Hint(t("port_scanner.add_hint_range"))
    };
    PortsFavorites {
        placeholder: t("port_scanner.add_placeholder"),
        add: t("port_scanner.add_button"),
        note,
        empty_title: t("port_scanner.favorites_empty_title"),
        empty_sub: t("port_scanner.favorites_empty_sub"),
        any_address: t("port_scanner.any_address"),
        open: t("port_scanner.state_open"),
        closed: t("port_scanner.state_closed"),
        checking: t("port_scanner.state_checking"),
        failed: t("port_scanner.state_failed"),
        rows,
        focus: state.focus,
        scroll_to_end: state.scroll_to_end,
        reduced_motion,
    }
}

pub(super) fn draw_body(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
) -> Option<PortScannerAction> {
    if props.tab == PortsTab::Favorites {
        let mut draft = props.draft.to_owned();
        let out = props.favorites.show(ui, props.theme, &mut draft);
        if let Some(i) = out.removed {
            return Some(PortScannerAction::RemoveFavorite(i));
        }
        if out.submitted
            && let Some(port) = parse_port_draft(&draft)
        {
            return Some(PortScannerAction::AddNumberFavorite(port, draft));
        }
        return out.changed.then_some(PortScannerAction::EditDraft(draft));
    }
    let state = match props.view_state {
        PortScannerViewState::Loading => CenterState::loading(props.label_loading),
        PortScannerViewState::Failed => CenterState::error(props.label_failed)
            .sub_line(Some(props.label_failed_sub))
            .action(props.label_retry, None),
        PortScannerViewState::Ready { rows, .. } if !props.scope_empty => {
            return draw_ready_body(ui, props, rows);
        }
        PortScannerViewState::Ready { .. } => CenterState::empty(
            icons::PORT,
            if props.tab == PortsTab::All {
                props.label_no_ports_system_empty
            } else {
                props.label_no_ports_tasty_empty
            },
        ),
    };
    state
        .show_in(ui, props.theme, ui.available_rect_before_wrap())
        .action_clicked
        .then_some(PortScannerAction::Refresh)
}

pub(super) fn table_rows(
    scan: &PortScanState,
    filter_state: &FilterState,
    favorites: &[PortFavorite],
) -> (Vec<PortRowView>, usize) {
    // 푸터 total은 상태 필터 적용 후·검색 전 개수다. 선택은 포트 번호로 유지한다.
    match scan {
        PortScanState::Ready { rows, .. } => {
            let state_rows: Vec<&PortRowView> = rows
                .iter()
                .filter(|r| filter_state.visible_states.contains(&r.state))
                .collect();
            let state_total = state_rows.len();
            let mut v: Vec<PortRowView> = state_rows
                .into_iter()
                .filter(|r| matches_query(r, &filter_state.query))
                .cloned()
                .collect();
            sort_rows(&mut v, filter_state.sort_key, filter_state.sort_dir);
            for row in &mut v {
                if let Ok(addr) = row.addr_display.parse::<IpAddr>() {
                    row.favorited = favorites
                        .iter()
                        .any(|favorite| favorite.addr == Some(addr) && favorite.port == row.port);
                }
            }
            (v, state_total)
        }
        _ => (Vec::new(), 0),
    }
}

pub(super) fn favorite_rows(
    scan: &PortScanState,
    favorites: &[PortFavorite],
) -> Vec<PortFavoriteRow> {
    let probe = match scan {
        PortScanState::Idle | PortScanState::Loading { .. } => FavoriteScan::Pending,
        PortScanState::Failed(_) => FavoriteScan::Failed,
        PortScanState::Ready { rows, .. } => FavoriteScan::Ready(rows),
    };
    build_favorite_rows(favorites, probe)
        .into_iter()
        .zip(favorites)
        .map(|(row, item)| row.into_row(&item.label))
        .collect()
}

pub(super) fn view_state<'a>(
    tab: PortsTab,
    scan: &PortScanState,
    filtered_rows: &'a [PortRowView],
    state_total: usize,
    favorite_rows: &[PortFavoriteRow],
) -> PortScannerViewState<'a> {
    match scan {
        PortScanState::Idle | PortScanState::Loading { .. } => PortScannerViewState::Loading,
        // Scope counts are search-independent: `total` = state-filtered count
        // (state pass, before search — per design), `listening` = scope-wide
        // LISTEN-only count for the header tag (independent of the state filter).
        PortScanState::Ready {
            rows,
            scope: observed,
        } => {
            debug_assert_eq!(*observed, tab.scope());
            PortScannerViewState::Ready {
                rows: filtered_rows,
                total: state_total,
                listening: if tab != PortsTab::Favorites {
                    rows.iter().filter(|r| r.state.is_listen()).count()
                } else {
                    favorite_rows
                        .iter()
                        .filter(|r| r.status == FavoriteStatus::Open)
                        .count()
                },
            }
        }
        PortScanState::Failed(_reason) => PortScannerViewState::Failed,
    }
}
