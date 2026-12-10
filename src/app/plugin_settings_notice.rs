//! 플러그인 실행 시점 맞춤(`crate::app::plugin_settings_conform`)이 Tasty 알림에 남기는 경고. 정본은 tasty-page 표본
//! `plugin-settings-rules-notifications`다: 기존 알림 항목의 경고 레벨, 플러그인 기동 한 번에 종류마다 한 건, 제목의
//! `{}`는 plugin id.
//!
//! 관계 어긋남의 경고는 그 어긋남에 든 값이 바뀌거나 Tasty 가 다시 시작될 때까지 한 번이다. 기록은 이 메모리에만
//! 두고(플러그인·페이지·규칙마다 그 규칙에 든 값의 사본), 다음 판정에서 규칙이 성립하면 지운다. 그래서 값이
//! A→B→A 로 돌아와 다시 어긋나면 다시 알린다. 같은 문장을 쓰는 다른 규칙은 서로 다른 기록이다.
//!
//! 맞춤은 workspace 가 없을 때(첫 창 부팅 중)도 일어나므로 경고는 이 보류 목록에 쌓았다가 받을 workspace 가 생기면
//! 옮긴다. 보류 목록에는 상한과 되풀이 억제가 없다: 시작 때 많은 플러그인이 바뀌어도, 서로 다른 기동의 경고가 같은
//! 문구여도 하나도 버리지 않는다. 옮기는 길은 다른 플러그인 알림(`plugin_failure_notice`)과 같다.

use std::collections::BTreeMap;

use tasty_plugin_manifest::{SettingValue, SettingsItemDecl, SettingsPageContribute};

use crate::app::plugin_settings_conform::ConformedPlugin;
use crate::notification::NotificationLevel;
use crate::runtime::engine_access::EngineMut;

/// 옮기기를 기다리는 경고 하나.
#[derive(Debug, Clone, PartialEq)]
struct PendingNotice {
    title: String,
    body: String,
    /// IPC(알림 목록, `notification.created`)에 싣는 본문. `None`이면 `body`다.
    ipc_body: Option<String>,
}

/// 경고한 관계 어긋남 하나의 자리: 플러그인 id, 페이지 id, 규칙 id.
type RuleKey = (String, String, String);

/// 맞춤 경고의 보류 목록과 경고한 관계 어긋남의 기록. 호스트 서비스(`AppServices`)가 든다.
#[derive(Debug, Default)]
pub(crate) struct PluginSettingsNotices {
    pending: Vec<PendingNotice>,
    /// 경고한 어긋남마다 그때 규칙에 든 `(항목 id, 유효 값)` 사본.
    warned_rules: BTreeMap<RuleKey, Vec<(String, SettingValue)>>,
}

impl PluginSettingsNotices {
    /// 기동마다 어긋난 관계 규칙의 경고와 바꾼 값의 경고를 이 순서로 쌓는다(종류마다 한 건). 알림 목록은 최신을
    /// 위에 보이므로 두 경고가 함께 생기면 정본 표본처럼 바꾼 값의 경고가 관계 경고 위에 온다.
    pub(crate) fn started(&mut self, conformed: &[ConformedPlugin]) {
        for plugin in conformed {
            self.mismatched(plugin);
            self.replaced(std::slice::from_ref(plugin));
        }
    }

    /// 어긋난 관계 규칙의 경고. 본문은 아직 경고하지 않은 어긋남(또는 경고한 뒤 든 값이 바뀐 어긋남)의 플러그인
    /// 문장을 한 줄씩 적는다. 지금 성립한 규칙의 기록은 지운다.
    fn mismatched(&mut self, plugin: &ConformedPlugin) {
        self.warned_rules
            .retain(|(plugin_id, page_id, rule_id), _| {
                plugin_id != &plugin.plugin_id
                    || plugin
                        .mismatches
                        .iter()
                        .any(|(page, m)| page == page_id && &m.rule_id == rule_id)
            });
        let mut sentences = Vec::new();
        for (page_id, mismatch) in &plugin.mismatches {
            let key = (
                plugin.plugin_id.clone(),
                page_id.clone(),
                mismatch.rule_id.clone(),
            );
            if self
                .warned_rules
                .get(&key)
                .is_some_and(|values| same_values(values, &mismatch.values))
            {
                continue;
            }
            self.warned_rules.insert(key, mismatch.values.clone());
            sentences.push(crate::i18n::t(&mismatch.message_key).to_string());
        }
        if sentences.is_empty() {
            return;
        }
        self.pending.push(PendingNotice {
            title: crate::i18n::t_fmt("plugin_notice.settings_mismatch_title", &plugin.plugin_id),
            body: tasty_i18n::t_args(
                "plugin_notice.settings_mismatch_body",
                &[&sentences.join("\n")],
            ),
            ipc_body: None,
        });
    }

    /// 기동마다 바꾼 값의 경고를 한 건씩 쌓는다. 본문은 바꾼 값마다 한 줄(항목 이름: 전 값 → 새 값)이다.
    pub(crate) fn replaced(&mut self, conformed: &[ConformedPlugin]) {
        for plugin in conformed {
            if plugin.changes.is_empty() {
                continue;
            }
            let lines: Vec<String> = plugin
                .changes
                .iter()
                .map(|change| {
                    let item = find_item(&plugin.pages, &change.page_id, &change.item_id);
                    tasty_i18n::t_args(
                        "plugin_notice.settings_changed_item",
                        &[
                            &item
                                .map(item_label)
                                .unwrap_or_else(|| change.item_id.clone()),
                            &shown_value(item, &change.before),
                            &shown_value(item, &change.after),
                        ],
                    )
                })
                .collect();
            self.pending.push(PendingNotice {
                title: crate::i18n::t_fmt(
                    "plugin_notice.settings_changed_title",
                    &plugin.plugin_id,
                ),
                body: tasty_i18n::t_args(
                    "plugin_notice.settings_changed_body",
                    &[&lines.join("\n")],
                ),
                // 전 값·새 값은 이 플러그인의 설정값이다. 플러그인 설정 읽기가 자기 것만 허용하므로 다른 플러그인이
                // 읽는 IPC 본문에는 싣지 않는다.
                ipc_body: Some(String::new()),
            });
        }
    }

    #[cfg(any(feature = "gui", test))]
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// 쌓인 경고를 이 engine 의 첫 workspace 에 옮긴다. workspace 가 없으면 남겨 둔다. 옮긴 건수를 돌려준다.
    pub(crate) fn deliver(&mut self, engine: &mut EngineMut<'_>) -> usize {
        if self.pending.is_empty() {
            return 0;
        }
        let ws_id = engine.workspace_at(0).map(|ws| ws.id);
        self.deliver_to(engine, ws_id)
    }

    fn deliver_to(&mut self, engine: &mut EngineMut<'_>, ws_id: Option<u32>) -> usize {
        let Some(ws_id) = ws_id else {
            return 0;
        };
        let pending = std::mem::take(&mut self.pending);
        let count = pending.len();
        for notice in pending {
            crate::app::plugin_failure_notice::post_plugin_notice(
                engine,
                ws_id,
                NotificationLevel::Warning,
                notice.title,
                notice.body,
                notice.ipc_body,
            );
        }
        count
    }
}

/// 두 규칙 값 사본이 같은가(같은 NaN 둘은 같다).
fn same_values(a: &[(String, SettingValue)], b: &[(String, SettingValue)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|((ia, va), (ib, vb))| ia == ib && va.same_value(vb))
}

fn find_item<'a>(
    pages: &'a [SettingsPageContribute],
    page_id: &str,
    item_id: &str,
) -> Option<&'a SettingsItemDecl> {
    pages
        .iter()
        .filter(|page| page.id == page_id)
        .flat_map(|page| &page.items)
        .find(|item| id_and_label_key(item).0 == item_id)
}

fn id_and_label_key(item: &SettingsItemDecl) -> (&str, &str) {
    match item {
        SettingsItemDecl::FontOverride { id, label_key, .. }
        | SettingsItemDecl::Toggle { id, label_key, .. }
        | SettingsItemDecl::Select { id, label_key, .. }
        | SettingsItemDecl::Number { id, label_key, .. } => (id, label_key),
    }
}

/// 설정 페이지가 보이는 항목 이름.
fn item_label(item: &SettingsItemDecl) -> String {
    crate::i18n::t(id_and_label_key(item).1).to_string()
}

/// 값 하나를 설정 페이지가 보이는 대로: select 의 선택지 값은 그 선택지 이름, 그 밖에는 값 그대로.
fn shown_value(item: Option<&SettingsItemDecl>, value: &SettingValue) -> String {
    if let (Some(SettingsItemDecl::Select { options, .. }), SettingValue::String(s)) = (item, value)
        && let Some(option) = options.iter().find(|o| &o.value == s)
    {
        return crate::i18n::t(&option.label_key).to_string();
    }
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Integer(i) => i.to_string(),
        SettingValue::Float(f) => f.to_string(),
        SettingValue::String(s) => s.clone(),
    }
}

/// GUI 의 옮기기: 다른 플러그인 알림과 같이 포커스된 창의 engine, 없으면 첫 창 engine 에 남긴다.
#[cfg(feature = "gui")]
impl crate::app::App {
    pub(crate) fn deliver_plugin_settings_notices(&mut self) {
        if !self.services.plugin_settings_notices.has_pending() {
            return;
        }
        let focused = self
            .view
            .focused_view_id
            .filter(|wid| self.engines.of_window(*wid).is_some());
        let notices = &mut self.services.plugin_settings_notices;
        match focused {
            Some(wid) => {
                if let Some(mut engine) = self.engines.window_engine_mut(wid) {
                    notices.deliver(&mut engine);
                }
            }
            None => {
                if let Some(session) = self.engines.window_first_session_mut() {
                    notices.deliver(&mut session.borrow_mut());
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "plugin_settings_notice_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plugin_settings_relation_notice_tests.rs"]
mod relation_tests;
