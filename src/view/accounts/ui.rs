//! 계정 창의 페이지 목록·선택과 그리기. 모양은 `tasty_ui_widgets::accounts_window` 하나이고 본문은 고른 플러그인
//! 페이지가 채운다.

use tasty_ui_widgets::{AccountsPageState, AccountsWindow, AccountsWindowCopy, accounts_window};

use crate::i18n::t;
use crate::plugin_bridge::popup_render::page::MeshPage;

/// 페이지의 정체. 선택과 마지막 페이지 기억이 이 값을 쓴다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountPageKey {
    pub(crate) plugin: String,
    pub(crate) page: String,
}

/// 목록 한 줄. `title`은 이미 번역한 문구다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountPageRow {
    pub(crate) key: AccountPageKey,
    pub(crate) title: String,
    pub(crate) plugin_name: String,
    pub(crate) popup: String,
}

/// 번역한 제목, 같으면 플러그인 id 순서.
pub(crate) fn sort_rows(rows: &mut [AccountPageRow]) {
    rows.sort_by(|a, b| {
        (&a.title, &a.key.plugin, &a.key.page).cmp(&(&b.title, &b.key.plugin, &b.key.page))
    });
}

/// 고른 페이지의 본문.
pub(crate) enum PageSlot {
    /// 아직 열지 않았다. App 이 다음 회차에 연다.
    Unopened,
    Open(Box<MeshPage>),
    /// 열지 못했거나, 플러그인이 멈췄거나 스스로 닫았다. 다시 시도를 눌러야 다시 연다.
    Stopped,
}

/// 목록·선택·본문.
pub(crate) struct AccountsState {
    rows: Vec<AccountPageRow>,
    selected: usize,
    pub(crate) slot: PageSlot,
}

impl AccountsState {
    /// `last`는 지난번에 보던 페이지다. 없어졌으면 첫 페이지를 고른다.
    pub(crate) fn new(rows: Vec<AccountPageRow>, last: Option<&AccountPageKey>) -> Self {
        let selected = last
            .and_then(|key| rows.iter().position(|row| row.key == *key))
            .unwrap_or(0);
        Self {
            rows,
            selected,
            slot: PageSlot::Unopened,
        }
    }

    pub(crate) fn selected_row(&self) -> Option<&AccountPageRow> {
        self.rows.get(self.selected)
    }

    /// 목록을 바꾼다. 고른 페이지가 남아 있으면 그대로 두고, 사라졌으면 같은 자리로 온 다음 페이지를, 마지막이었으면
    /// 앞 페이지를 고른다. 선택이 바뀌어 거둘 본문을 돌려준다. 목록이 그대로면 `changed`가 거짓이다.
    pub(crate) fn set_rows(&mut self, rows: Vec<AccountPageRow>) -> RowsChange {
        if rows == self.rows {
            return RowsChange::default();
        }
        let old = self.selected_row().cloned();
        self.rows = rows;
        let kept = old
            .as_ref()
            .and_then(|old| self.rows.iter().position(|row| row.key == old.key));
        self.selected = kept.unwrap_or(self.selected.min(self.rows.len().saturating_sub(1)));
        // 같은 페이지라도 선언이 다른 팝업을 가리키게 됐으면 본문을 새로 연다.
        let same = kept.is_some()
            && old.map(|old| old.popup) == self.selected_row().map(|row| row.popup.clone());
        RowsChange {
            changed: true,
            closed: if same { None } else { self.take_page() },
        }
    }

    /// 다른 페이지를 고른다. 거둘 본문을 돌려준다.
    pub(crate) fn pick(&mut self, index: usize) -> Option<MeshPage> {
        if index == self.selected || index >= self.rows.len() {
            return None;
        }
        self.selected = index;
        self.take_page()
    }

    /// 본문을 거두고 다시 열 수 있는 상태로 둔다.
    pub(crate) fn take_page(&mut self) -> Option<MeshPage> {
        match std::mem::replace(&mut self.slot, PageSlot::Unopened) {
            PageSlot::Open(page) => Some(*page),
            PageSlot::Unopened | PageSlot::Stopped => None,
        }
    }

    pub(crate) fn page(&self) -> Option<&MeshPage> {
        match &self.slot {
            PageSlot::Open(page) => Some(page),
            _ => None,
        }
    }

    pub(crate) fn page_mut(&mut self) -> Option<&mut MeshPage> {
        match &mut self.slot {
            PageSlot::Open(page) => Some(page),
            _ => None,
        }
    }
}

/// [`AccountsState::set_rows`]의 결과.
#[derive(Default)]
pub(crate) struct RowsChange {
    pub(crate) changed: bool,
    pub(crate) closed: Option<MeshPage>,
}

/// 한 패스의 결과.
#[derive(Default)]
pub(crate) struct AccountsPanelOutput {
    pub(crate) picked: Option<usize>,
    pub(crate) close: bool,
    pub(crate) retry: bool,
    /// 페이지로 보낼 context.
    pub(crate) context: Option<tasty_plugin_protocol::PopupSetContextParams>,
    pub(crate) ime: Option<egui::output::IMEOutput>,
    /// 이번에 본문을 그린 자리.
    pub(crate) region: Option<(u64, tasty_model::PhysicalRect)>,
    pub(crate) close_rect: Option<egui::Rect>,
}

/// 창 전체를 그린다.
pub(crate) fn draw_accounts_panel(
    ctx: &egui::Context,
    state: &mut AccountsState,
    os_close: bool,
) -> AccountsPanelOutput {
    let theme = crate::theme::theme();
    let titles: Vec<&str> = state.rows.iter().map(|row| row.title.as_str()).collect();
    let stopped_body = state
        .rows
        .get(state.selected)
        .map(|row| crate::i18n::t_fmt("accounts_window.stopped_body", &row.plugin_name))
        .unwrap_or_default();
    let page_state = match &state.slot {
        PageSlot::Open(page) if page.has_frame() => AccountsPageState::Ready,
        PageSlot::Open(_) | PageSlot::Unopened => AccountsPageState::Loading,
        PageSlot::Stopped => AccountsPageState::Stopped {
            body: &stopped_body,
        },
    };
    let view = AccountsWindow {
        copy: AccountsWindowCopy {
            title: t("accounts_window.title"),
            empty_title: t("accounts_window.empty_title"),
            empty_body: t("accounts_window.empty_body"),
            loading: t("accounts_window.loading"),
            stopped_title: t("accounts_window.stopped_title"),
            retry: t("accounts_window.retry"),
            close: t("accounts_window.close"),
        },
        titles: &titles,
        selected: state.selected,
        page: page_state,
        os_close,
        list_focused: false,
    };
    let slot = &mut state.slot;
    let mut result = AccountsPanelOutput::default();
    ctx.root_ui(|root_ui| {
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(root_ui, |ui| {
                let rect = ui.max_rect();
                let drawn = accounts_window(ui, &theme, rect, view, |ui, area| {
                    if let PageSlot::Open(page) = &mut *slot {
                        page.paint(ui, area);
                    }
                });
                if let (Some(area), PageSlot::Open(page)) = (drawn.page, &mut *slot) {
                    if page.has_frame() {
                        result.region = Some((
                            page.instance(),
                            crate::plugin_bridge::mesh_region_of(area, ctx.pixels_per_point()),
                        ));
                    }
                    result.context = page.context(ctx, ui.layer_id(), area);
                    result.ime = page.ime_output(ctx, area);
                }
                result.picked = drawn.picked;
                result.close = drawn.close;
                result.retry = drawn.retry;
                result.close_rect = drawn.close_rect;
            })
    });
    result
}

#[cfg(test)]
#[path = "tests/ui_tests.rs"]
mod tests;
