//! Save 판정 순수 함수(R-T15·R-T16·R-T17)와 설정 창의 관계 상태(창 밖 값 겹치기·개수·표지·Show 순서).

use super::*;
use tasty_plugin_manifest::{SelectOptionDecl, SettingsConditionDecl, SettingsRuleDecl};

const PLUGIN: &str = "probe-plugin";
const RULE: &str = "probe.rule.bypass_needs_inherit";

fn condition(item: &str, equals: toml::Value) -> SettingsConditionDecl {
    SettingsConditionDecl {
        item: item.into(),
        equals: Some(equals),
        one_of: None,
    }
}

/// codex 꼴 한 페이지: 우회 toggle 이 켜지면 승인 정책(저장 키가 항목 id 와 다름)과 샌드박스가 `inherit`.
fn codex(page_id: &str, category: SettingsCategory) -> SettingsPageEntry {
    codex_of(PLUGIN, page_id, category)
}

/// [`codex`] 와 같은 페이지를 `plugin_id` 플러그인이 낸다.
fn codex_of(plugin_id: &str, page_id: &str, category: SettingsCategory) -> SettingsPageEntry {
    let option = |value: &str| SelectOptionDecl {
        value: value.into(),
        label_key: format!("probe.option.{value}"),
    };
    let select = |id: &str, key: &str| SettingsItemDecl::Select {
        id: id.into(),
        label_key: format!("probe.row.{id}"),
        storage_key: key.into(),
        options: ["inherit", "on_request", "never"].map(option).to_vec(),
        default: "inherit".into(),
    };
    SettingsPageEntry {
        plugin_id: plugin_id.into(),
        page: SettingsPageContribute {
            id: page_id.into(),
            title_key: "probe.page".into(),
            category,
            items: vec![
                select("approval", "default_approval_policy"),
                select("sandbox", "default_sandbox_mode"),
                SettingsItemDecl::Toggle {
                    id: "auto_bypass".into(),
                    label_key: "probe.row.bypass".into(),
                    storage_key: "auto_bypass".into(),
                    default: false,
                },
            ],
            rules: vec![SettingsRuleDecl {
                id: "bypass-needs-inherit".into(),
                message_key: RULE.into(),
                when: condition("auto_bypass", toml::Value::Boolean(true)),
                require: vec![
                    condition("approval", toml::Value::String("inherit".into())),
                    condition("sandbox", toml::Value::String("inherit".into())),
                ],
            }],
        },
    }
}

fn plugin_page() -> Vec<SettingsPageEntry> {
    vec![codex("page", SettingsCategory::Plugin)]
}

fn with(pairs: &[(&str, PluginSettingValue)]) -> Settings {
    let mut s = Settings::default();
    for (k, v) in pairs {
        s.set_plugin_setting(PLUGIN, k, v.clone());
    }
    s
}

fn on() -> (&'static str, PluginSettingValue) {
    ("auto_bypass", PluginSettingValue::Bool(true))
}

fn off() -> (&'static str, PluginSettingValue) {
    ("auto_bypass", PluginSettingValue::Bool(false))
}

fn approval(v: &str) -> (&'static str, PluginSettingValue) {
    (
        "default_approval_policy",
        PluginSettingValue::Text(v.into()),
    )
}

fn item(page: &str, id: &str) -> ItemKey {
    ItemKey {
        plugin_id: PLUGIN.into(),
        page_id: page.into(),
        item_id: id.into(),
    }
}

fn blocked_items(check: &SaveCheck) -> Vec<ItemKey> {
    check
        .blocked
        .as_ref()
        .map(|b| b.items.clone())
        .unwrap_or_default()
}

/// R-T15: 열기 전부터 어긋난 값만 있고 아무것도 고치지 않은 Save 도 막힌다. 어긋남 없는 값·규칙 없는
/// 페이지는 지금처럼 병합 결과를 그대로 낸다.
#[test]
fn values_broken_before_the_window_opened_still_block() {
    let broken = with(&[on(), approval("never")]);
    let check = check_save(&broken, &broken, Some(&broken), &plugin_page());
    assert_eq!(blocked_items(&check), [item("page", "approval")]);

    let fine = with(&[on()]);
    let check = check_save(&fine, &fine, Some(&fine), &plugin_page());
    assert!(check.blocked.is_none());
    assert_eq!(check.settings.plugin_settings, fine.plugin_settings);

    let mut pages = plugin_page();
    pages[0].page.rules.clear();
    assert!(
        check_save(&broken, &broken, Some(&broken), &pages)
            .blocked
            .is_none()
    );
}

/// R-T16: 창이 탭으로 보이지 않는 category 의 페이지는 어긋나도 막지 않는다. 판정은 넘겨받은 페이지 목록(창을
/// 열 때의 스냅샷)만 본다.
#[test]
fn only_pages_the_window_shows_are_judged() {
    let broken = with(&[on(), approval("never")]);
    for (category, blocks) in [
        (SettingsCategory::Plugin, true),
        (SettingsCategory::Appearance, true),
        (SettingsCategory::General, false),
        (SettingsCategory::Keybindings, false),
    ] {
        let pages = vec![codex("page", category.clone())];
        let check = check_save(&broken, &broken, Some(&broken), &pages);
        assert_eq!(check.blocked.is_some(), blocks, "{category:?}");
    }
    assert!(
        check_save(&broken, &broken, Some(&broken), &[])
            .blocked
            .is_none()
    );
}

/// R-T17: 판정 대상은 병합 후보다.
#[test]
fn save_judges_the_merged_candidate() {
    let pages = plugin_page();
    // (가) 창은 우회만 켬, 다른 경로는 승인 정책만 never → 후보가 어긋나 막히고 승인 정책이 창 밖 값이다.
    let opened = with(&[]);
    let edited = with(&[on()]);
    let current = with(&[approval("never")]);
    let check = check_save(&opened, &edited, Some(&current), &pages);
    let blocked = check.blocked.expect("(가) blocks");
    assert_eq!(blocked.items, [item("page", "approval")]);
    assert_eq!(
        blocked.outside,
        [OutsideValue {
            plugin_id: PLUGIN.into(),
            storage_key: "default_approval_policy".into(),
            opened: None,
            value: Some(PluginSettingValue::Text("never".into())),
        }],
        "the toggle the window turned on is not an outside value"
    );
    // 판정은 창의 값을 바꾸지 않는다.
    assert_eq!(opened.plugin_settings, with(&[]).plugin_settings);
    assert_eq!(edited.plugin_settings, with(&[on()]).plugin_settings);

    // (나) 열 때 어긋남, 열린 동안 다른 경로가 풀었음 → 후보가 맞아 막지 않고 풀린 값이 저장된다(다).
    let opened = with(&[on(), approval("never")]);
    let current = with(&[on(), approval("inherit")]);
    let check = check_save(&opened, &opened, Some(&current), &pages);
    assert!(check.blocked.is_none(), "(나)");
    assert_eq!(
        check
            .settings
            .plugin_setting(PLUGIN, "default_approval_policy"),
        Some(&PluginSettingValue::Text("inherit".into()))
    );

    // (라) 같은 키를 창과 다른 경로가 다르게 바꾸면 창 값으로 판정한다.
    let opened = with(&[on(), approval("never")]);
    let edited = with(&[on(), approval("inherit")]);
    let current = with(&[on(), approval("on_request")]);
    assert!(
        check_save(&opened, &edited, Some(&current), &pages)
            .blocked
            .is_none(),
        "(라)"
    );

    // (마) 창이 A→B 로 고친 키는 다른 경로가 C 로 바꿔도 같은 기준으로 다시 병합하면 창의 B 다.
    let opened = with(&[approval("inherit")]);
    let edited = with(&[approval("never")]);
    for other in ["never", "on_request"] {
        let current = with(&[approval(other)]);
        let check = check_save(&opened, &edited, Some(&current), &pages);
        assert_eq!(
            check
                .settings
                .plugin_setting(PLUGIN, "default_approval_policy"),
            Some(&PluginSettingValue::Text("never".into())),
            "(마) other path at {other}"
        );
    }

    // (사) (가)에서 승인 정책을 열 때 값 그대로 두면(창이 그 키를 쓰지 않으면) 계속 막히고, 창이 그 키를
    // inherit 로 적으면 창 값이 이겨 풀린다. 조건(우회)을 꺼도 풀린다.
    let opened = with(&[]);
    let current = with(&[approval("never")]);
    let still = with(&[on()]);
    let written = with(&[on(), approval("inherit")]);
    assert!(
        check_save(&opened, &written, Some(&current), &pages)
            .blocked
            .is_none()
    );
    assert!(
        check_save(&opened, &still, Some(&current), &pages)
            .blocked
            .is_some()
    );
    let when_off = with(&[off()]);
    assert!(
        check_save(&opened, &when_off, Some(&current), &pages)
            .blocked
            .is_none()
    );

    // 엔진이 없으면 편집본이 후보다.
    let check = check_save(&with(&[]), &with(&[on(), approval("never")]), None, &pages);
    assert_eq!(blocked_items(&check), [item("page", "approval")]);
}

/// 막힌 (가) 뒤 창은 승인 정책을 열 때 값 그대로 두는 동안 창 밖 값 never 로 판정해 그 행에 규칙 줄과 창 밖
/// 줄을 보인다. 창에서 그 키를 고치면(열 때 값과 다름) 겹침이 풀리고 창 밖 줄이 사라진다.
#[test]
fn an_outside_value_overlays_the_window_while_the_window_leaves_it() {
    let pages = plugin_page();
    let opened = with(&[]);
    let mut draft = with(&[on()]);
    let check = check_save(&opened, &draft, Some(&with(&[approval("never")])), &pages);
    let mut state = RelationState::default();
    state.blocked(check.blocked.expect("blocks"), &draft);
    state.judge_window(&draft, &pages);
    assert_eq!(state.items, [item("page", "approval")]);
    assert!(state.outside_shown, "the notice adds the outside sentence");
    assert!(state.notice_outside, "so does the Save's notice");
    let view = state.page(&draft, PLUGIN, &pages[0].page);
    let lines: Vec<_> = view
        .lines("approval")
        .iter()
        .map(|l| (l.text, l.tone))
        .collect();
    use tasty_ui_widgets::RowLineTone::{Danger, Secondary};
    assert_eq!(
        lines,
        [
            (RULE, Danger),
            (t("settings.relation.changed_outside"), Secondary)
        ]
    );
    assert!(
        view.lines("auto_bypass").is_empty(),
        "the condition row gets nothing"
    );

    draft.set_plugin_setting(
        PLUGIN,
        "default_approval_policy",
        PluginSettingValue::Text("on_request".into()),
    );
    state.judge_window(&draft, &pages);
    let view = state.page(&draft, PLUGIN, &pages[0].page);
    let lines: Vec<_> = view.lines("approval").iter().map(|l| l.text).collect();
    assert_eq!(lines, [RULE], "the window's own value: no outside line");
}

/// 막힌 Save 뒤 개수·행·표지·Show 는 병합 후보를 따른다(계획 1.5 (ㄱ)·(ㄷ)). 어긋난 채 열린 A 페이지를 창
/// 밖에서 고치고 창은 B 페이지를 어긋나게 고친 채 Save 하면 B 하나만 막는다. 그 뒤 창은 A 를 세지 않고 표지도
/// 붙이지 않으며 첫 Show 는 B 로 간다. 창의 초안은 그대로다.
#[test]
fn after_a_blocked_save_the_window_follows_the_candidate() {
    const OTHER: &str = "other-plugin";
    let pages = vec![
        codex_of(OTHER, "look", SettingsCategory::Appearance),
        codex("page", SettingsCategory::Plugin),
    ];
    let set = |s: &mut Settings, plugin: &str, (key, value): (&str, PluginSettingValue)| {
        s.set_plugin_setting(plugin, key, value);
    };
    let mut opened = Settings::default();
    set(&mut opened, OTHER, on());
    set(&mut opened, OTHER, approval("never"));
    let mut draft = opened.clone();
    set(&mut draft, PLUGIN, on());
    set(&mut draft, PLUGIN, approval("never"));
    let mut current = opened.clone();
    set(&mut current, OTHER, approval("inherit"));

    let check = check_save(&opened, &draft, Some(&current), &pages);
    assert_eq!(blocked_items(&check), [item("page", "approval")]);
    let mut state = RelationState::default();
    state.judge_window(&draft, &pages);
    assert_eq!(
        state.items.len(),
        2,
        "before Save the window judges its own values"
    );

    state.blocked(check.blocked.expect("B blocks"), &draft);
    state.judge_window(&draft, &pages);
    assert_eq!(
        state.items,
        [item("page", "approval")],
        "A was fixed outside the window"
    );
    assert!(!state.tab_marked(SettingsTab::Appearance, &pages));
    assert!(!state.entry_marked(OTHER, "look"));
    assert!(state.tab_marked(SettingsTab::Plugins, &pages));
    assert!(
        !state.outside_shown,
        "A's outside value breaks no rule: no outside sentence"
    );
    assert!(
        !state.notice_outside,
        "the Save's notice adds no outside sentence either"
    );
    assert!(
        state
            .page(&draft, OTHER, &pages[0].page)
            .lines("approval")
            .is_empty(),
        "no line on A"
    );
    assert_eq!(
        state.next_item(),
        Some(item("page", "approval")),
        "the first Show goes to B"
    );
    assert_eq!(
        draft.plugin_setting(OTHER, "default_approval_policy"),
        Some(&PluginSettingValue::Text("never".into())),
        "the window's draft is left as it was"
    );
}

/// 개수는 창 전체의 어긋난 항목(항목마다 한 번)이고 편집을 따른다. 알림은 막힌 Save 뒤에만 올라오고 0 이
/// 되면 내려가며, 다시 어긋나도 다음 Save 전에는 올라오지 않는다. 표지는 Save 와 관계없이 어긋남을 따른다.
#[test]
fn the_count_follows_edits_and_the_notice_goes_at_zero() {
    let pages = vec![
        codex("look", SettingsCategory::Appearance),
        codex("page", SettingsCategory::Plugin),
    ];
    let mut draft = with(&[
        on(),
        approval("never"),
        (
            "default_sandbox_mode",
            PluginSettingValue::Text("never".into()),
        ),
    ]);
    let mut state = RelationState::default();
    state.judge_window(&draft, &pages);
    assert_eq!(state.items.len(), 4, "two items on each of two pages");
    assert!(!state.notice, "no notice before Save");
    assert!(state.tab_marked(SettingsTab::Appearance, &pages));
    assert!(state.tab_marked(SettingsTab::Plugins, &pages));
    assert!(!state.tab_marked(SettingsTab::General, &pages));
    assert!(state.entry_marked(PLUGIN, "page"));

    let check = check_save(&draft, &draft, Some(&draft), &pages);
    state.blocked(check.blocked.expect("blocks"), &draft);
    assert!(state.notice);
    draft.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(false));
    state.judge_window(&draft, &pages);
    assert!(state.items.is_empty());
    assert!(!state.notice, "the notice goes at 0");
    assert!(!state.tab_marked(SettingsTab::Plugins, &pages));
    draft.set_plugin_setting(PLUGIN, "auto_bypass", PluginSettingValue::Bool(true));
    state.judge_window(&draft, &pages);
    assert_eq!(state.items.len(), 4);
    assert!(!state.notice, "it comes back only with the next Save");
}

/// Show 는 창 순서(Appearance L1 의 페이지, Plugins L1 의 페이지, 그 안은 행 순서)로 다음 항목을 열고 끝에서
/// 처음으로 돌아간다. 연 항목의 행은 그 행을 그리는 패스에 한 번 포커스를 받는다.
#[test]
fn show_walks_the_window_order_and_wraps() {
    let pages = vec![
        codex("page", SettingsCategory::Plugin),
        codex("look", SettingsCategory::Appearance),
    ];
    let draft = with(&[
        on(),
        approval("never"),
        (
            "default_sandbox_mode",
            PluginSettingValue::Text("never".into()),
        ),
    ]);
    let mut state = RelationState::default();
    state.judge_window(&draft, &pages);
    let order: Vec<_> = (0..5)
        .map(|_| state.next_item().expect("an item"))
        .collect();
    assert_eq!(
        order,
        [
            item("look", "approval"),
            item("look", "sandbox"),
            item("page", "approval"),
            item("page", "sandbox"),
            item("look", "approval"),
        ]
    );
    let view = state.page(&draft, PLUGIN, &pages[1].page);
    assert!(!view.take_focus("sandbox", || true));
    assert!(
        view.take_focus("approval", || false),
        "the control was not found yet"
    );
    assert!(view.take_focus("approval", || true), "the request stays");
    assert!(!view.take_focus("approval", || true), "once given");
}

/// Show 는 그 항목의 L1 탭과 L2 페이지를 연다(L2 필터는 비운다).
#[test]
fn show_opens_the_tab_and_page_of_the_item() {
    crate::i18n::init("en");
    let mut st = SettingsUiState::new();
    st.set_settings_pages(vec![
        codex("look", SettingsCategory::Appearance),
        codex("page", SettingsCategory::Plugin),
    ]);
    st.draft = Some(with(&[on(), approval("never")]));
    st.l2_filter = "zzz".into();
    st.judge_relations_for_pass();
    st.show_next_mismatch();
    assert_eq!(st.active_tab, SettingsTab::Appearance);
    assert_eq!(
        st.appearance_sub_tab,
        AppearanceSubTab::Plugin {
            plugin_id: PLUGIN.into(),
            page_id: "look".into()
        }
    );
    assert!(st.l2_filter.is_empty());
    st.show_next_mismatch();
    assert_eq!(st.active_tab, SettingsTab::Plugins);
    assert_eq!(
        st.plugin_sub_tab,
        Some(PluginSubTab::Plugin {
            plugin_id: PLUGIN.into(),
            page_id: "page".into()
        })
    );
}

/// Show 의 포커스 요청은 그 페이지가 보이는 동안 남고, 탭이나 페이지를 바꾸면 비운다.
#[test]
fn leaving_the_page_drops_the_focus_request() {
    crate::i18n::init("en");
    let mut st = SettingsUiState::new();
    st.set_settings_pages(vec![codex("page", SettingsCategory::Plugin)]);
    st.draft = Some(with(&[on(), approval("never")]));
    st.judge_relations_for_pass();
    st.show_next_mismatch();
    st.judge_relations_for_pass();
    assert!(
        st.relation.focus.borrow().is_some(),
        "kept while the page is shown"
    );
    st.active_tab = SettingsTab::General;
    st.judge_relations_for_pass();
    assert!(
        st.relation.focus.borrow().is_none(),
        "another tab drops the request"
    );
}
