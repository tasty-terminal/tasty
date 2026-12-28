use super::*;
use crate::{BarCorner, BarSettings, Settings};

fn parse(contents: &str) -> Settings {
    Settings::parse_with_migration(contents).expect("parses")
}

fn kinds(list: &[BarWidget]) -> Vec<(WidgetKind, Option<i32>)> {
    list.iter().map(|w| (w.kind, w.n)).collect()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// 빈 파일의 해석은 정본 `DEFAULT_BARS`·`DEFAULT_TOOLBARS`다: 왼쪽 사이드바만, 로고 40·워크스페이스 채우기·알림 60·
/// 도구 모음 1(120), 도구 모음 1은 Tools·Plugins·Accounts·Settings, 다음 번호 2.
#[test]
fn an_empty_file_resolves_to_the_default_layout() {
    let settings = parse("");
    assert!(settings.bars.left.on && !settings.bars.right.on);
    assert!(!settings.bars.top.on && !settings.bars.bottom.on);
    let resolved = settings.bars.resolve();
    assert_eq!(
        resolved.left,
        vec![
            BarWidget {
                kind: WidgetKind::Logo,
                length: WidgetLength::Px(40),
                n: None
            },
            BarWidget {
                kind: WidgetKind::Workspaces,
                length: WidgetLength::Fill,
                n: None
            },
            BarWidget {
                kind: WidgetKind::Notifications,
                length: WidgetLength::Px(60),
                n: None
            },
            BarWidget {
                kind: WidgetKind::Toolbar,
                length: WidgetLength::Px(120),
                n: Some(1)
            },
        ]
    );
    assert!(resolved.top.is_empty() && resolved.right.is_empty() && resolved.bottom.is_empty());
    assert_eq!(
        resolved.items(1),
        ids(&["tools", "plugins", "accounts", "settings"])
    );
    assert_eq!(resolved.next_toolbar, 2);
    let mut normalized = settings.clone();
    assert!(!normalized.normalize().changed);
}

/// 길이: 정수는 1 이상이고 8192 위는 8192다. `"fill"`은 사이드바의 워크스페이스만 유효하고, 그 밖(없음, 0, 음수,
/// 엉뚱한 문자열, 상·하의 `"fill"`, 로고의 `"fill"`)은 그 축의 시작 길이다.
#[test]
fn a_length_resolves_by_its_kind_and_axis() {
    let settings = parse(
        "[bars.left]\nwidgets = [{ kind = \"logo\", length = \"fill\" }, { kind = \"workspaces\", length = \"x\" }, { kind = \"notifications\", length = 0 }, { kind = \"toolbar\", n = 1, length = 9000 }]\n\
         [bars.right]\nwidgets = []\n\
         [bars.top]\nwidgets = [{ kind = \"notifications\", length = \"fill\" }]\n\
         [bars.bottom]\nwidgets = [{ kind = \"toolbar\", length = -1 }]\n",
    );
    let r = settings.bars.resolve();
    let lengths: Vec<WidgetLength> = r.left.iter().map(|w| w.length).collect();
    assert_eq!(
        lengths,
        vec![
            WidgetLength::Px(40),
            WidgetLength::Fill,
            WidgetLength::Px(60),
            WidgetLength::Px(8192)
        ]
    );
    // 위의 알림은 왼쪽 알림이 앞서 빠진다. 아래 도구 모음은 가로 시작 길이 376.
    assert!(r.top.is_empty());
    assert_eq!(r.bottom[0].length, WidgetLength::Px(376));

    let r = parse(
        "[bars.left]\nwidgets = [{ kind = \"workspaces\", length = 140 }]\n\
         [bars.top]\nwidgets = [{ kind = \"logo\" }, { kind = \"notifications\", length = 1 }]\n",
    )
    .bars
    .resolve();
    assert_eq!(r.left[0].length, WidgetLength::Px(140));
    assert_eq!(
        r.top.iter().map(|w| w.length).collect::<Vec<_>>(),
        vec![WidgetLength::Px(100), WidgetLength::Px(1)]
    );
}

/// 타입이 틀린 값(`length = true`, `n = "1"`, `on = 1`)만 파싱 오류다. 엉뚱한 문자열 길이와 범위 밖 정수는 읽힌다.
#[test]
fn only_a_value_of_the_wrong_type_is_a_parse_error() {
    for bad in [
        "[bars.top]\nwidgets = [{ kind = \"logo\", length = true }]\n",
        "[bars.top]\nwidgets = [{ kind = \"toolbar\", n = \"1\" }]\n",
        "[bars.top]\non = 1\n",
        "[bars.right]\non = \"yes\"\n",
        "[bars.toolbars]\n\"1\" = \"tools\"\n",
    ] {
        assert!(toml::from_str::<Settings>(bad).is_err(), "{bad:?}");
    }
    for good in [
        "[bars.top]\nwidgets = [{ kind = \"logo\", length = \"x\" }]\n",
        "[bars.top]\nwidgets = [{ kind = \"logo\", length = -1 }]\n",
        "[bars.left]\nwidgets = [{ kind = \"toolbar\", n = -4, length = 92 }]\n",
        "[bars]\nnext_toolbar = -1\n",
    ] {
        assert!(toml::from_str::<Settings>(good).is_ok(), "{good:?}");
    }
}

/// 모르는 종류(플러그인 포함)는 버리고 워크스페이스는 사이드바에만 남는다. 한 번만 놓는 위젯은 왼쪽 → 위 → 오른쪽
/// → 아래, 목록 앞의 첫 것만 남고 켜짐과 무관하다(꺼진 왼쪽의 로고가 켜진 위의 로고보다 앞선다).
#[test]
fn a_once_widget_keeps_its_first_place_in_edge_order_on_or_off() {
    let settings = parse(
        "[bars.left]\non = false\nwidgets = [{ kind = \"logo\" }, { kind = \"plugin\" }]\n\
         [bars.top]\non = true\nwidgets = [{ kind = \"workspaces\" }, { kind = \"logo\" }, { kind = \"notifications\" }, { kind = \"clock\" }]\n\
         [bars.right]\non = true\nwidgets = [{ kind = \"notifications\" }, { kind = \"workspaces\" }, { kind = \"workspaces\" }]\n\
         [bars.bottom]\non = true\nwidgets = [{ kind = \"logo\" }, { kind = \"notifications\" }]\n",
    );
    let r = settings.bars.resolve();
    assert_eq!(kinds(&r.left), vec![(WidgetKind::Logo, None)]);
    assert_eq!(kinds(&r.top), vec![(WidgetKind::Notifications, None)]);
    assert_eq!(kinds(&r.right), vec![(WidgetKind::Workspaces, None)]);
    assert!(r.bottom.is_empty());
    assert!(r.placed(WidgetKind::Logo) && r.placed(WidgetKind::Workspaces));
    assert!(!r.placed(WidgetKind::Toolbar));
}

/// 같은 번호의 도구 모음은 변 순서로 첫 것만 남는다. 번호가 없는 앞 도구 모음은 뒤에 놓인 유효한 번호를 가로채지
/// 않고, 놓인 번호의 최댓값 + 1(과 저장된 `next_toolbar` 중 큰 값)부터 새 번호와 빈 목록을 받는다.
#[test]
fn toolbar_numbers_settle_before_new_ones_are_given() {
    let settings = parse(
        "[bars]\nnext_toolbar = 3\n\
         [bars.left]\nwidgets = [{ kind = \"toolbar\" }, { kind = \"toolbar\", n = 3 }]\n\
         [bars.top]\nwidgets = [{ kind = \"toolbar\", n = 0 }, { kind = \"toolbar\", n = 3 }]\n\
         [bars.right]\nwidgets = [{ kind = \"toolbar\", n = 1 }]\n\
         [bars.toolbars]\n\"1\" = [\"settings\"]\n\"3\" = [\"tools\"]\n\"4\" = [\"plugins\"]\n",
    );
    let r = settings.bars.resolve();
    assert_eq!(
        kinds(&r.left),
        vec![
            (WidgetKind::Toolbar, Some(4)),
            (WidgetKind::Toolbar, Some(3))
        ]
    );
    assert_eq!(kinds(&r.top), vec![(WidgetKind::Toolbar, Some(5))]);
    assert_eq!(kinds(&r.right), vec![(WidgetKind::Toolbar, Some(1))]);
    assert_eq!(r.next_toolbar, 6);
    // 새 번호 4는 파일의 고아 키 "4"를 이어받지 않는다(빈 목록).
    assert_eq!(r.items(4), Vec::<String>::new());
    assert_eq!(r.items(3), ids(&["tools"]));
    assert_eq!(r.items(1), ids(&["settings"]));
    assert_eq!(r.toolbars.keys().copied().collect::<Vec<_>>(), vec![1, 3]);
}

/// 유효한 번호가 없으면 `next_toolbar`는 하한 1로 오른다. 저장된 값이 놓인 최댓값 + 1보다 크면 그 값을 지킨다(지운
/// 번호를 다시 쓰지 않음).
#[test]
fn next_toolbar_is_at_least_one_and_past_every_placed_number() {
    let r = parse("[bars]\nnext_toolbar = -1\n[bars.left]\nwidgets = []\n")
        .bars
        .resolve();
    assert_eq!(r.next_toolbar, 1);
    let r = parse("[bars]\nnext_toolbar = -1\n[bars.left]\nwidgets = [{ kind = \"toolbar\" }]\n")
        .bars
        .resolve();
    assert_eq!(kinds(&r.left), vec![(WidgetKind::Toolbar, Some(1))]);
    assert_eq!(r.next_toolbar, 2);
    let r = parse("[bars]\nnext_toolbar = 9\n").bars.resolve();
    assert_eq!(r.next_toolbar, 9);
    assert_eq!(kinds(&r.left)[3], (WidgetKind::Toolbar, Some(1)));
}

/// 번호의 상한: `i32::MAX`가 마지막 유효 번호이고 `next_toolbar`의 소진 값은 `i32::MAX + 1`이다. 소진되면 번호 없는
/// 도구 모음만 버리고, 유효한 번호를 가진 도구 모음은 남는다. 범위 밖 번호는 번호 없음이다.
#[test]
fn toolbar_numbers_stop_at_the_last_valid_number() {
    let max = i64::from(i32::MAX);
    let r = parse(&format!(
        "[bars]\nnext_toolbar = {big}\n[bars.left]\nwidgets = [{{ kind = \"toolbar\" }}, {{ kind = \"toolbar\", n = {max} }}, {{ kind = \"toolbar\", n = {over} }}]\n",
        big = max + 100,
        over = max + 1,
    ))
    .bars
    .resolve();
    assert_eq!(kinds(&r.left), vec![(WidgetKind::Toolbar, Some(i32::MAX))]);
    assert_eq!(r.next_toolbar, max + 1);

    let r = parse(&format!(
        "[bars]\nnext_toolbar = {max}\n[bars.left]\nwidgets = [{{ kind = \"toolbar\" }}, {{ kind = \"toolbar\" }}]\n"
    ))
    .bars
    .resolve();
    assert_eq!(kinds(&r.left), vec![(WidgetKind::Toolbar, Some(i32::MAX))]);
    assert_eq!(r.next_toolbar, max + 1);
}

/// `[bars.toolbars]`: 정규 10진 표기의 놓인 번호만 남는다. `"01"`·`"+1"`·`" 1"`·숫자 아닌 키·범위 밖·고아 번호는 버린다.
/// 놓인 번호의 키가 없으면 빈 목록으로 읽고 표에 더하지 않는다. 목록 안 중복 id는 첫 것만, 모르는 id(`/` 든 것,
/// 모르는 앱 id)는 자리째 남는다.
#[test]
fn toolbar_items_keep_placed_canonical_keys_and_unknown_ids() {
    let settings = parse(
        "[bars.left]\nwidgets = [{ kind = \"toolbar\", n = 1 }, { kind = \"toolbar\", n = 7 }, { kind = \"toolbar\", n = 2 }]\n\
         [bars.toolbars]\n\"01\" = [\"tools\"]\n\"+1\" = [\"tools\"]\n\" 1\" = [\"tools\"]\nx = [\"tools\"]\n\"0\" = [\"tools\"]\n\"9\" = [\"tools\"]\n\"99999999999\" = [\"tools\"]\n\
         \"1\" = [\"git-helper/git\", \"tools\", \"zoom\", \"tools\", \"git-helper/git\", \"collapse\"]\n\"2\" = []\n",
    );
    let r = settings.bars.resolve();
    assert_eq!(r.toolbars.keys().copied().collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(
        r.items(1),
        ids(&["git-helper/git", "tools", "zoom", "collapse"])
    );
    assert_eq!(r.items(7), Vec::<String>::new());

    let mut normalized = settings.clone();
    assert!(normalized.normalize().changed);
    assert_eq!(
        normalized.bars.toolbars.keys().cloned().collect::<Vec<_>>(),
        ids(&["1", "2"])
    );
    assert_eq!(normalized.bars.resolve(), r);
}

/// 6단계 형식의 파일(상·하 도구 모음에 `n` 없음, `[bars.left] widgets` 없음)은 변환 없이 같은 규칙을 지난다: 왼쪽
/// 기본 목록이 앞서 상단 로고는 빠지고, 상단 도구 모음은 새 번호의 빈 목록이며 `next_toolbar`가 오른다.
#[test]
fn a_step_six_file_resolves_without_conversion() {
    let mut settings = parse(
        "[bars.top]\non = true\nwidgets = [{ kind = \"logo\", length = 100 }, { kind = \"toolbar\", length = 272 }]\n\
         [bars.bottom]\non = true\nwidgets = [{ kind = \"notifications\", length = 232 }]\n",
    );
    let r = settings.bars.resolve();
    assert_eq!(r.left, BarsSettings::default().resolve().left);
    assert_eq!(kinds(&r.top), vec![(WidgetKind::Toolbar, Some(2))]);
    assert!(r.bottom.is_empty());
    assert_eq!(r.items(2), Vec::<String>::new());
    assert_eq!(
        r.items(1),
        ids(&["tools", "plugins", "accounts", "settings"])
    );
    assert_eq!(r.next_toolbar, 3);
    assert!(settings.normalize().changed);
    assert_eq!(
        settings.bars.left.widgets,
        BarSettings::left_default().widgets
    );
    assert_eq!(
        settings.bars.top.widgets,
        vec![BarWidgetSettings::toolbar(2, WidgetLength::Px(272))]
    );
    assert_eq!(settings.bars.next_toolbar, 3);
}

/// 정규화는 해석 결과를 디스크 꼴로 쓰고(길이·번호를 채움) 모르는 모서리 값을 기본 변으로 고친다. 두 번째는 바꾸지
/// 않고, 정규화 전 값의 해석과 정규화 뒤 값의 해석이 같다(디스크 정규화와 라이브 해석이 같은 결과).
#[test]
fn normalize_writes_the_resolved_bars_and_is_stable() {
    let mut settings = parse(
        "[bars]\nnext_toolbar = 0\n\
         [bars.left]\nwidgets = [{ kind = \"logo\", length = -3 }, { kind = \"workspaces\", length = \"fill\" }, { kind = \"toolbar\" }]\n\
         [bars.top]\non = true\nwidgets = [{ kind = \"workspaces\" }, { kind = \"toolbar\", length = 200, n = 1 }]\n\
         [bars.toolbars]\n\"1\" = [\"tools\", \"tools\"]\n\"5\" = [\"plugins\"]\n\
         [bars.corners]\ntop_left = \"top\"\ntop_right = \"left\"\nbottom_left = \"bottom\"\nbottom_right = \"x\"\n",
    );
    let live = settings.bars.resolve();
    let report = settings.normalize();
    assert!(report.changed);
    assert_eq!(settings.bars.resolve(), live);
    assert_eq!(
        settings.bars.left.widgets,
        vec![
            BarWidgetSettings::new(WidgetKind::Logo, WidgetLength::Px(40)),
            BarWidgetSettings::new(WidgetKind::Workspaces, WidgetLength::Fill),
            BarWidgetSettings::toolbar(2, WidgetLength::Px(120)),
        ]
    );
    assert_eq!(
        settings.bars.top.widgets,
        vec![BarWidgetSettings::toolbar(1, WidgetLength::Px(200))]
    );
    assert_eq!(
        settings.bars.toolbars,
        std::collections::BTreeMap::from([("1".to_string(), ids(&["tools"]))])
    );
    assert_eq!(settings.bars.next_toolbar, 3);
    assert_eq!(
        settings.bars.corners.held_by_bands(),
        [true, false, true, false]
    );
    assert_eq!(settings.bars.corners.top_right, "right");
    assert_eq!(settings.bars.corners.bottom_right, "right");
    assert!(!settings.normalize().changed);
}

/// 정규화는 유효한 길이를 정수 그대로 둔다(상한 안의 값).
#[test]
fn normalize_keeps_a_valid_length_exactly() {
    let mut settings = parse(
        "[bars.top]\nwidgets = [{ kind = \"toolbar\", n = 2, length = 8191 }, { kind = \"logo\", length = 1 }]\n\
         [bars.left]\nwidgets = []\n[bars]\nnext_toolbar = 3\n[bars.toolbars]\n",
    );
    assert!(!settings.normalize().changed, "{:?}", settings.bars);
    assert_eq!(
        settings.bars.top.widgets,
        vec![
            BarWidgetSettings::toolbar(2, WidgetLength::Px(8191)),
            BarWidgetSettings::new(WidgetKind::Logo, WidgetLength::Px(1)),
        ]
    );
}

/// 네 변과 도구 모음이 저장 왕복을 지난다.
#[test]
fn bars_survive_a_save_roundtrip() {
    let mut settings = Settings::default();
    settings.bars.top.on = true;
    settings.bars.top.widgets = vec![BarWidgetSettings::toolbar(2, WidgetLength::Px(272))];
    settings.bars.bottom.widgets = vec![BarWidgetSettings {
        kind: "notifications".into(),
        length: Some(LengthSetting::Word("x".into())),
        n: None,
    }];
    settings
        .bars
        .toolbars
        .insert("2".into(), ids(&["collapse"]));
    settings.bars.corners.top_left = "top".into();
    let saved = toml::to_string_pretty(&settings).unwrap();
    let back = parse(&saved);
    assert_eq!(back.bars, settings.bars);
}

/// 설정 문서(Appearance › Bars 절)의 예: 로고와 도구 모음 1이 상단바에 그대로 서고 사이드바에는 워크스페이스와 알림만
/// 남으며, 상단바가 위 두 모서리를 갖는다.
#[test]
fn the_settings_doc_example_shows_what_it_says() {
    let settings = parse(
        r#"
[bars.left]
widgets = [
  { kind = "workspaces", length = "fill" },
  { kind = "notifications", length = 60 },
]

[bars.top]
on = true
widgets = [
  { kind = "logo", length = 100 },
  { kind = "toolbar", length = 320, n = 1 },
]

[bars.toolbars]
"1" = ["tools", "plugins", "settings"]

[bars.corners]
top_left = "top"
top_right = "top"
"#,
    );
    let bars = &settings.bars;
    let resolved = bars.resolve();
    assert!(bars.left.on && bars.top.on);
    assert_eq!(
        kinds(&resolved.left),
        vec![
            (WidgetKind::Workspaces, None),
            (WidgetKind::Notifications, None)
        ]
    );
    assert_eq!(
        kinds(&resolved.top),
        vec![(WidgetKind::Logo, None), (WidgetKind::Toolbar, Some(1))]
    );
    assert_eq!(resolved.top[1].length, WidgetLength::Px(320));
    assert_eq!(resolved.items(1), ids(&["tools", "plugins", "settings"]));
    assert_eq!(bars.corner_owner(BarCorner::TopLeft), BarEdge::Top);
    assert_eq!(bars.corner_owner(BarCorner::TopRight), BarEdge::Top);
}
