//! 플러그인 설정 항목 사이 관계 규칙과 설정 창 전체의 Save. 정본은 tasty-page 표본
//! `plugin-settings-rules-save`다.
//!
//! - Save 판정([`check_save`]): 저장 후보(열 때 값·창 편집본·지금 엔진 값의 3-way 병합 결과)로 창이 탭으로
//!   보이는 페이지(category appearance·plugin) 전부를 판정한다. 어긋나면 앱이 창을 닫지 않고 아무것도 적용하지
//!   않는다. 창의 열 때 값·편집본·초안은 바꾸지 않는다.
//! - 창 밖 값: 창이 보이는 페이지의 항목 가운데 후보 값이 푸터 편집본 값과 다른 항목은 창이 열린 동안 다른
//!   경로가 바꾼 값이다. 막힌 뒤 창은 그 키를 열 때 값 그대로 두는 동안 그 값을 초안에 겹쳐 판정하므로(다음
//!   Save 의 병합이 그 값을 고르므로) 개수·행·표지·Show 가 후보를 따른다. 창 밖 줄과 알림의 둘째 문장은 그
//!   값이 지금 어긋난 규칙에 들 때만 붙는다.
//! - 표시: 패스 시작 때 한 번 창 전체를 판정해 L1 탭·L2 항목의 표지를 정한다. 푸터 알림은 막힌 Save 뒤에
//!   나오고, 그 Save 의 판정(푸터 사본으로 만든 후보의 어긋난 항목)을 개수와 Show 대상으로 보인다. 그 뒤 창의
//!   플러그인 값이 바뀌면 창 판정을 따르고 개수가 0 이 되면 사라진다(같은 패스 본문 편집은 그 Save 뒤의
//!   편집이 아니다, 계획 1.5 (ㄱ)). Show 는 창 순서(L1, L2, 행)로 다음 어긋난 항목을 연다.

use std::cell::RefCell;

use tasty_host_plugin::SettingsPageEntry;
use tasty_plugin_manifest::{
    RelationMismatch, SettingValue, SettingsCategory, SettingsItemDecl, SettingsPageContribute,
    judge_relations,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::{AppearanceSubTab, PluginSubTab, SettingsTab, SettingsUiState};
use crate::i18n::{t, t_count};
use crate::plugin_bridge::setting_value::{
    neutral_setting_value, same_stored_value, stored_plugin_values,
};
use crate::settings::{PluginSettingValue, Settings};

/// 창 안의 항목 하나.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemKey {
    pub plugin_id: String,
    pub page_id: String,
    pub item_id: String,
}

/// 막힌 Save 가 찾은, 창이 열린 동안 다른 경로가 바꾼 저장값 하나.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OutsideValue {
    plugin_id: String,
    storage_key: String,
    /// 창을 열 때의 저장값.
    opened: Option<PluginSettingValue>,
    /// Save 때 후보의 저장값.
    value: Option<PluginSettingValue>,
}

/// 막힌 Save 의 결과: 어긋난 페이지와 창 밖 값.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Blocked {
    /// 어긋난 항목(창 순서, 항목마다 한 번).
    pub items: Vec<ItemKey>,
    pub outside: Vec<OutsideValue>,
    /// 어긋난 규칙에 든 항목 가운데 창 밖 값이 있는가(알림의 둘째 문장).
    pub outside_in_rules: bool,
}

/// Save 판정. `blocked` 가 비면 `settings` 를 그대로 적용한다(병합을 두 번 하지 않는다).
pub(crate) struct SaveCheck {
    pub settings: Settings,
    pub conflicts: Vec<String>,
    pub blocked: Option<Blocked>,
}

/// 창이 탭으로 보이는 category 의 페이지를 창 순서(Appearance L1 이 Plugins L1 보다 앞, 그 안은 목록 순서)로.
fn window_pages(pages: &[SettingsPageEntry]) -> impl Iterator<Item = &SettingsPageEntry> {
    [SettingsCategory::Appearance, SettingsCategory::Plugin]
        .into_iter()
        .flat_map(move |c| pages.iter().filter(move |e| e.page.category == c))
}

/// 어긋난 require 항목 id 를 페이지의 행 순서로, 항목마다 한 번.
fn unmet_in_row_order(page: &SettingsPageContribute, broken: &[RelationMismatch]) -> Vec<String> {
    page.items
        .iter()
        .map(item_id)
        .filter(|id| broken.iter().any(|m| m.unmet_items.iter().any(|u| u == id)))
        .map(str::to_owned)
        .collect()
}

fn item_id(item: &SettingsItemDecl) -> &str {
    match item {
        SettingsItemDecl::FontOverride { id, .. }
        | SettingsItemDecl::Toggle { id, .. }
        | SettingsItemDecl::Select { id, .. }
        | SettingsItemDecl::Number { id, .. } => id,
    }
}

fn storage_key(item: &SettingsItemDecl) -> &str {
    match item {
        SettingsItemDecl::FontOverride { storage_key, .. }
        | SettingsItemDecl::Toggle { storage_key, .. }
        | SettingsItemDecl::Select { storage_key, .. }
        | SettingsItemDecl::Number { storage_key, .. } => storage_key,
    }
}

fn effective_in(
    settings: &Settings,
    plugin_id: &str,
    item: &SettingsItemDecl,
) -> Option<SettingValue> {
    let stored = settings
        .plugin_setting(plugin_id, storage_key(item))
        .map(neutral_setting_value);
    item.effective_value(stored.as_ref())
}

/// 푸터 Save 가 닫기를 확정하기 직전의 판정. `edited` 는 푸터가 그 시점 초안을 복사한 모달 설정, `current` 는
/// 지금 엔진 값(없으면 `edited` 가 후보다). 창이 보이는 페이지의 모든 항목 가운데 후보 유효 값이 `edited` 의
/// 유효 값과 다른 항목을 창 밖 값으로 모은다(어긋난 규칙 밖의 값도. 막힌 뒤 창이 후보대로 판정하게 한다).
pub(crate) fn check_save(
    opened: &Settings,
    edited: &Settings,
    current: Option<&Settings>,
    pages: &[SettingsPageEntry],
) -> SaveCheck {
    let (settings, conflicts) = match current {
        Some(current) => {
            let merged = crate::settings::merge::merge_settings_edit(opened, edited, current);
            (merged.settings, merged.conflicts)
        }
        None => (edited.clone(), Vec::new()),
    };
    let mut blocked = Blocked::default();
    for entry in window_pages(pages) {
        let plugin_id = entry.plugin_id.as_str();
        let broken = judge_relations(&entry.page, stored_plugin_values(&settings, plugin_id));
        for id in unmet_in_row_order(&entry.page, &broken) {
            blocked.items.push(ItemKey {
                plugin_id: plugin_id.to_owned(),
                page_id: entry.page.id.clone(),
                item_id: id,
            });
        }
        // 어긋난 규칙 밖의 값도 모은다. 창 밖에서 규칙을 풀어 준 값이면 막힌 뒤 창이 그 규칙을 세지 않는다.
        for item in &entry.page.items {
            if same_effective(
                effective_in(&settings, plugin_id, item),
                effective_in(edited, plugin_id, item),
            ) {
                continue;
            }
            blocked.outside_in_rules |= broken
                .iter()
                .any(|m| m.values.iter().any(|(id, _)| id == item_id(item)));
            let key = storage_key(item);
            let outside = OutsideValue {
                plugin_id: plugin_id.to_owned(),
                storage_key: key.to_owned(),
                opened: opened.plugin_setting(plugin_id, key).cloned(),
                value: settings.plugin_setting(plugin_id, key).cloned(),
            };
            if !blocked.outside.contains(&outside) {
                blocked.outside.push(outside);
            }
        }
    }
    let blocked = (!blocked.items.is_empty()).then_some(blocked);
    SaveCheck {
        settings,
        conflicts,
        blocked,
    }
}

/// 설정 창의 관계 규칙 상태. 막힌 Save 의 결과와, 패스마다 다시 세는 창 전체의 어긋남.
#[derive(Default)]
pub(crate) struct RelationState {
    outside: Vec<OutsideValue>,
    /// 막힌 Save 뒤 알림이 떠 있는가. 개수가 0 이 되면 내려간다.
    notice: bool,
    /// Show 가 마지막으로 연 항목.
    last_shown: Option<ItemKey>,
    /// Show 가 연 항목. 그 컨트롤이 보이게 굴려 포커스를 넣을 때까지 남고, 넣었거나 행에 컨트롤이 없거나 그
    /// 페이지를 떠나면 비운다.
    focus: RefCell<Option<ItemKey>>,
    /// 이번 패스의 어긋난 항목(창 순서). 표지가 따른다.
    items: Vec<ItemKey>,
    /// 이번 패스에 창 밖 줄을 단 항목이 있는가.
    outside_shown: bool,
    /// 막힌 Save 의 판정과 그때 창의 플러그인 값. 창의 플러그인 값이 그대로인 동안 알림은 이 판정을 보인다.
    saved: Option<SavedNotice>,
    /// 알림의 개수와 Show 대상(창 순서)과 둘째 문장 여부.
    notice_items: Vec<ItemKey>,
    notice_outside: bool,
}

/// 막힌 Save 가 알림에 넘긴 것.
struct SavedNotice {
    items: Vec<ItemKey>,
    outside_in_rules: bool,
    /// 막힐 때 창의 플러그인 값(같은 패스 본문 편집까지 든 초안).
    draft: PluginValues,
}

type PluginValues =
    std::collections::BTreeMap<String, std::collections::BTreeMap<String, PluginSettingValue>>;

// 아래 비교는 저장값이 바뀌었는가를 가른다. 파생 `PartialEq` 는 NaN 저장값을 자신과 다르게 보므로 같은 NaN 둘을
// 같게 보는 비교(`same_stored_value`, `SettingValue::same_value`)를 쓴다.

/// 두 플러그인 값 묶음이 같은가.
fn same_plugin_values(a: &PluginValues, b: &PluginValues) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((ka, va), (kb, vb))| {
            ka == kb
                && va.len() == vb.len()
                && va
                    .iter()
                    .zip(vb)
                    .all(|((ka, a), (kb, b))| ka == kb && same_stored_value(a, b))
        })
}

/// 두 저장값(없을 수 있음)이 같은가.
fn same_stored(a: Option<&PluginSettingValue>, b: Option<&PluginSettingValue>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_stored_value(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// 두 유효 값(없을 수 있음)이 같은가.
fn same_effective(a: Option<SettingValue>, b: Option<SettingValue>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.same_value(&b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

impl RelationState {
    /// 창의 판정에 쓰는 저장값: 초안 값이되, 막힌 Save 가 찾은 창 밖 값은 초안이 그 키를 열 때 값 그대로
    /// 두는 동안 그 값이다(다음 Save 의 병합도 그 값을 고른다).
    fn value(&self, draft: &Settings, plugin_id: &str, key: &str) -> Option<SettingValue> {
        let raw = draft.plugin_setting(plugin_id, key);
        match self.outside_for(draft, plugin_id, key) {
            Some(o) => o.value.as_ref(),
            None => raw,
        }
        .map(neutral_setting_value)
    }

    fn outside_for(&self, draft: &Settings, plugin_id: &str, key: &str) -> Option<&OutsideValue> {
        let raw = draft.plugin_setting(plugin_id, key);
        self.outside.iter().find(|o| {
            o.plugin_id == plugin_id && o.storage_key == key && same_stored(o.opened.as_ref(), raw)
        })
    }

    /// 한 페이지의 판정과 행 표시. 페이지를 그릴 때 행 루프 앞에서 한 번 부른다.
    pub(crate) fn page<'a>(
        &'a self,
        draft: &Settings,
        plugin_id: &'a str,
        page: &'a SettingsPageContribute,
    ) -> PageRelations<'a> {
        let broken = judge_relations(page, |key| self.value(draft, plugin_id, key));
        let outside = page
            .items
            .iter()
            .filter(|item| {
                broken
                    .iter()
                    .any(|m| m.values.iter().any(|(id, _)| id == item_id(item)))
                    && self
                        .outside_for(draft, plugin_id, storage_key(item))
                        .is_some()
            })
            .map(|item| item_id(item).to_owned())
            .collect();
        PageRelations {
            state: self,
            plugin_id,
            page_id: &page.id,
            broken,
            outside,
        }
    }

    /// 패스 시작 때 창 전체를 판정한다. 개수가 0 이면 알림을 내린다.
    fn judge_window(&mut self, draft: &Settings, pages: &[SettingsPageEntry]) {
        let mut items = Vec::new();
        let mut outside_shown = false;
        for entry in window_pages(pages) {
            let view = self.page(draft, &entry.plugin_id, &entry.page);
            outside_shown |= !view.outside.is_empty();
            for id in unmet_in_row_order(&entry.page, &view.broken) {
                items.push(ItemKey {
                    plugin_id: entry.plugin_id.clone(),
                    page_id: entry.page.id.clone(),
                    item_id: id,
                });
            }
        }
        self.items = items;
        self.outside_shown = outside_shown;
        if self
            .saved
            .as_ref()
            .is_some_and(|s| !same_plugin_values(&s.draft, &draft.plugin_settings))
        {
            self.saved = None;
        }
        (self.notice_items, self.notice_outside) = match &self.saved {
            Some(s) => (s.items.clone(), s.outside_in_rules),
            None => (self.items.clone(), self.outside_shown),
        };
        if self.notice_items.is_empty() {
            self.notice = false;
        }
    }

    /// 막힌 Save 를 받는다. 알림을 올리고 창 밖 값을 바꿔 두며, 알림이 보일 그 Save 의 판정을 지금 초안과 함께
    /// 둔다.
    pub(crate) fn blocked(&mut self, blocked: Blocked, draft: &Settings) {
        self.saved = Some(SavedNotice {
            items: blocked.items,
            outside_in_rules: blocked.outside_in_rules,
            draft: draft.plugin_settings.clone(),
        });
        self.outside = blocked.outside;
        self.notice = true;
        self.last_shown = None;
    }

    /// Show 의 포커스 요청이 가리키는 페이지가 지금 보이지 않으면 요청을 비운다.
    fn keep_focus_only_on(&self, shown: Option<(&str, &str)>) {
        let mut focus = self.focus.borrow_mut();
        if focus
            .as_ref()
            .is_some_and(|k| shown != Some((k.plugin_id.as_str(), k.page_id.as_str())))
        {
            *focus = None;
        }
    }

    /// 창 순서에서 마지막으로 연 항목의 다음(끝이면 처음).
    fn next_item(&mut self) -> Option<ItemKey> {
        let at = self
            .last_shown
            .as_ref()
            .and_then(|last| self.notice_items.iter().position(|i| i == last));
        let next = match at {
            Some(i) => self
                .notice_items
                .get(i + 1)
                .or_else(|| self.notice_items.first()),
            None => self.notice_items.first(),
        }?
        .clone();
        self.last_shown = Some(next.clone());
        *self.focus.borrow_mut() = Some(next.clone());
        Some(next)
    }

    /// 이 L1 탭에 어긋난 항목이 있는가.
    pub(super) fn tab_marked(&self, tab: SettingsTab, pages: &[SettingsPageEntry]) -> bool {
        let category = match tab {
            SettingsTab::Appearance => SettingsCategory::Appearance,
            SettingsTab::Plugins => SettingsCategory::Plugin,
            _ => return false,
        };
        self.items.iter().any(|i| {
            pages.iter().any(|e| {
                e.page.category == category && e.plugin_id == i.plugin_id && e.page.id == i.page_id
            })
        })
    }

    /// 이 L2 항목(플러그인 페이지)에 어긋난 항목이 있는가.
    pub(super) fn entry_marked(&self, plugin_id: &str, page_id: &str) -> bool {
        self.items
            .iter()
            .any(|i| i.plugin_id == plugin_id && i.page_id == page_id)
    }
}

/// 한 페이지의 판정 결과와 그 행에 그릴 것.
pub(crate) struct PageRelations<'a> {
    state: &'a RelationState,
    plugin_id: &'a str,
    page_id: &'a str,
    broken: Vec<RelationMismatch>,
    outside: Vec<String>,
}

impl PageRelations<'_> {
    /// 행 아래 줄: 이 항목이 거짓인 require 항목인 규칙의 문장(선언 순서, `accent-danger-raised`), 그 뒤 창
    /// 밖에서 바뀐 값이면 그 안내(`text-secondary`).
    pub(crate) fn lines(&self, item_id: &str) -> Vec<tasty_ui_widgets::RowLine<'_>> {
        use tasty_ui_widgets::{RowLine, RowLineTone};
        let mut lines: Vec<RowLine<'_>> = self
            .broken
            .iter()
            .filter(|m| m.unmet_items.iter().any(|i| i == item_id))
            .map(|m| RowLine {
                text: t(&m.message_key),
                tone: RowLineTone::Danger,
            })
            .collect();
        if self.outside.iter().any(|i| i == item_id) {
            lines.push(RowLine {
                text: t("settings.relation.changed_outside"),
                tone: RowLineTone::Secondary,
            });
        }
        lines
    }

    /// Show 가 이 항목을 열었으면 `give` 로 포커스를 넣게 하고 참을 돌려준다. 요청은 `give` 가 참을 돌려줄
    /// 때(포커스를 넣었거나 넣을 컨트롤이 없을 때) 비운다. 컨트롤이 아직 화면 밖이면 굴린 뒤의 패스가 다시
    /// 넣는다.
    pub(crate) fn take_focus(&self, item_id: &str, give: impl FnOnce() -> bool) -> bool {
        let here = self.state.focus.borrow().as_ref().is_some_and(|k| {
            k.plugin_id == self.plugin_id && k.page_id == self.page_id && k.item_id == item_id
        });
        if here && give() {
            *self.state.focus.borrow_mut() = None;
        }
        here
    }
}

impl SettingsUiState {
    /// 패스 시작 때 창 전체의 관계를 판정하고(표지·푸터 개수), 떠난 페이지의 Show 포커스 요청을 비운다.
    pub(super) fn judge_relations_for_pass(&mut self) {
        if let Some(draft) = &self.draft {
            self.relation.judge_window(draft, &self.settings_pages);
        }
        let shown = match (
            &self.active_tab,
            &self.appearance_sub_tab,
            &self.plugin_sub_tab,
        ) {
            (SettingsTab::Appearance, AppearanceSubTab::Plugin { plugin_id, page_id }, _)
            | (SettingsTab::Plugins, _, Some(PluginSubTab::Plugin { plugin_id, page_id })) => {
                Some((plugin_id.as_str(), page_id.as_str()))
            }
            _ => None,
        };
        self.relation.keep_focus_only_on(shown);
    }

    /// 막힌 Save 를 받는다.
    pub(crate) fn save_blocked(&mut self, blocked: Blocked) {
        self.save_waits = false;
        match &self.draft {
            Some(draft) => self.relation.blocked(blocked, draft),
            None => self.relation.blocked(blocked, &Settings::default()),
        }
    }

    /// Show: 다음 어긋난 항목의 탭과 페이지를 연다. 그 행이 그려질 때 컨트롤에 포커스가 들어간다.
    fn show_next_mismatch(&mut self) {
        let Some(next) = self.relation.next_item() else {
            return;
        };
        let Some(entry) = self
            .settings_pages
            .iter()
            .find(|e| e.plugin_id == next.plugin_id && e.page.id == next.page_id)
        else {
            return;
        };
        self.l2_filter.clear();
        match entry.page.category {
            SettingsCategory::Appearance => {
                self.active_tab = SettingsTab::Appearance;
                self.appearance_sub_tab = AppearanceSubTab::Plugin {
                    plugin_id: next.plugin_id,
                    page_id: next.page_id,
                };
            }
            _ => {
                self.active_tab = SettingsTab::Plugins;
                self.plugin_sub_tab = Some(PluginSubTab::Plugin {
                    plugin_id: next.plugin_id,
                    page_id: next.page_id,
                });
            }
        }
    }
}

/// 푸터의 Cancel 왼쪽 알림. 막힌 Save 뒤 어긋남이 남아 있는 동안 그린다.
pub(super) fn draw_footer_notice(ui: &mut egui::Ui, th: &Theme, ui_state: &mut SettingsUiState) {
    let show = with_footer_notice(ui_state, |notice| {
        tasty_ui_widgets::save_blocked_notice(ui, th, notice)
    });
    if show == Some(true) {
        ui_state.show_next_mismatch();
        ui.ctx().request_repaint();
    }
}

/// `width`에 그릴 푸터 알림의 높이. 알림이 없으면 `None`.
pub(super) fn footer_notice_height(
    ui: &egui::Ui,
    th: &Theme,
    ui_state: &SettingsUiState,
    width: LogicalPx,
) -> Option<LogicalPx> {
    with_footer_notice(ui_state, |notice| {
        tasty_ui_widgets::save_blocked_notice_height(ui, th, notice, width)
    })
}

/// 설정 창과 마법사에서 같은 항목 수와 사유를 보인다.
pub(crate) fn save_blocked_message(count: usize) -> String {
    t_count(
        "settings.relation.save_blocked",
        count as u64,
        &[&count.to_string()],
    )
}

/// 푸터에 보일 알림을 만들어 넘긴다. 보일 것이 없으면 부르지 않는다.
fn with_footer_notice<R>(
    ui_state: &SettingsUiState,
    read: impl FnOnce(&tasty_ui_widgets::SaveBlockedNotice<'_>) -> R,
) -> Option<R> {
    if !ui_state.relation.notice || ui_state.relation.notice_items.is_empty() {
        return None;
    }
    let message = save_blocked_message(ui_state.relation.notice_items.len());
    let any_outside = ui_state.relation.notice_outside;
    Some(read(&tasty_ui_widgets::SaveBlockedNotice {
        message: &message,
        outside: any_outside.then(|| t("settings.relation.save_blocked_outside")),
        // ja·zh-Hans 는 마침표(。) 뒤에 띄우지 않는다.
        joiner: if message.ends_with('。') { "" } else { " " },
        show: t("settings.relation.show"),
    }))
}

/// L2 항목마다 표지를 붙이는가(플러그인 페이지에 어긋난 항목이 있을 때).
pub(super) fn l2_marks(sections: &[super::L2Section], relation: &RelationState) -> Vec<bool> {
    sections
        .iter()
        .map(|s| match &s.select {
            super::L2Select::Plugin(PluginSubTab::Plugin { plugin_id, page_id })
            | super::L2Select::Appearance(AppearanceSubTab::Plugin { plugin_id, page_id }) => {
                relation.entry_marked(plugin_id, page_id)
            }
            _ => false,
        })
        .collect()
}

/// L1 탭 라벨 뒤 표지 폭(표지가 없으면 0).
pub(super) fn l1_mark_width(th: &Theme, marked: bool) -> f32 {
    if marked {
        tasty_ui_widgets::relation_mark_width(th)
    } else {
        0.0
    }
}

/// `right` 에서 끝나는 표지를 세로 가운데 `center_y` 에 그린다.
pub(super) fn paint_mark(
    ui: &egui::Ui,
    th: &Theme,
    id: egui::Id,
    right: f32,
    center_y: f32,
    active: bool,
) {
    let size = th.icon_glyph_size_xs.value();
    let rect = egui::Rect::from_min_size(
        egui::pos2(right - size, center_y - size * 0.5),
        egui::Vec2::splat(size),
    );
    tasty_ui_widgets::paint_relation_mark(
        ui,
        th,
        id,
        rect,
        active,
        t("settings.relation.tab_mark"),
    );
}

#[cfg(test)]
#[path = "tests/plugin_rules_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/plugin_rules_save_tests.rs"]
pub(crate) mod save_tests;

#[cfg(test)]
#[path = "tests/plugin_rules_nan_tests.rs"]
mod nan_tests;

#[cfg(test)]
#[path = "tests/footer_height_tests.rs"]
mod footer_height_tests;
