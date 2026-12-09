use super::*;
use crate::Settings;

fn parse(contents: &str) -> Settings {
    Settings::parse_with_migration(contents).expect("parses")
}

fn kinds(list: &[BandWidget]) -> Vec<BandWidgetKind> {
    list.iter().map(|w| w.kind).collect()
}

/// 빈 파일, `[bars.top]`만, `on`만 있는 파일은 새 하위 표를 기본값으로 읽는다.
#[test]
fn missing_band_keys_take_their_defaults() {
    for contents in ["", "[bars]\n", "[bars.top]\n", "[bars.bottom]\non = true\n"] {
        let settings = parse(contents);
        assert_eq!(settings.bars.top.widgets, vec![], "{contents:?}");
        assert_eq!(settings.bars.bottom.widgets, vec![], "{contents:?}");
        assert_eq!(
            settings.bars.corners,
            CornerSettings::default(),
            "{contents:?}"
        );
        assert_eq!(settings.bars.corners.held_by_bands(), [false; 4]);
    }
    assert!(!parse("").bars.top.on);
    assert!(parse("[bars.bottom]\non = true\n").bars.bottom.on);
}

/// 길이가 없거나 1 미만(0·음수)이면 종류의 가로 시작 길이다. 1 이상은 그대로다.
#[test]
fn a_widget_without_a_valid_length_starts_at_its_kind_length() {
    let settings = parse(
        "[bars.top]\non = true\nwidgets = [{ kind = \"logo\" }, { kind = \"notifications\", length = 0 }, { kind = \"toolbar\", length = -1 }]\n\
         [bars.bottom]\nwidgets = [{ kind = \"toolbar\", length = 150 }]\n",
    );
    let (top, bottom) = settings.bars.band_widgets();
    assert_eq!(
        top,
        vec![
            BandWidget {
                kind: BandWidgetKind::Logo,
                length: LogicalPx(100.0)
            },
            BandWidget {
                kind: BandWidgetKind::Notifications,
                length: LogicalPx(232.0)
            },
            BandWidget {
                kind: BandWidgetKind::Toolbar,
                length: LogicalPx(272.0)
            },
        ]
    );
    assert_eq!(bottom[0].length, LogicalPx(150.0));
}

/// 타입이 틀린 길이·켬은 파싱 오류다(파일 전체 기본값 경로). 음수 길이는 파싱을 지난다.
#[test]
fn a_length_of_the_wrong_type_is_a_parse_error_and_a_negative_one_is_not() {
    assert!(
        toml::from_str::<Settings>("[bars.top]\nwidgets = [{ kind = \"logo\", length = \"x\" }]\n")
            .is_err()
    );
    assert!(toml::from_str::<Settings>("[bars.top]\non = 1\n").is_err());
    assert!(
        toml::from_str::<Settings>("[bars.top]\nwidgets = [{ kind = \"logo\", length = -1 }]\n")
            .is_ok()
    );
}

/// 모르는 종류와 워크스페이스는 버리고, 로고·알림은 상단 → 하단, 앞에서부터 첫 것만 남는다. 꺼진 상단바의 로고가
/// 하단바 로고보다 앞서고, 남은 로고는 사이드바 목록에서 빠진다(놓인 것으로 친다).
#[test]
fn a_once_widget_keeps_its_first_place_top_before_bottom_on_or_off() {
    let settings = parse(
        "[bars.top]\non = false\nwidgets = [{ kind = \"workspaces\" }, { kind = \"logo\" }, { kind = \"clock\" }, { kind = \"toolbar\" }, { kind = \"logo\" }]\n\
         [bars.bottom]\non = true\nwidgets = [{ kind = \"logo\" }, { kind = \"notifications\" }, { kind = \"toolbar\" }, { kind = \"notifications\" }]\n",
    );
    let (top, bottom) = settings.bars.band_widgets();
    assert_eq!(
        kinds(&top),
        vec![BandWidgetKind::Logo, BandWidgetKind::Toolbar]
    );
    assert_eq!(
        kinds(&bottom),
        vec![BandWidgetKind::Notifications, BandWidgetKind::Toolbar]
    );
    assert!(settings.bars.placed_on_a_band(BandWidgetKind::Logo));
    assert!(
        settings
            .bars
            .placed_on_a_band(BandWidgetKind::Notifications)
    );
    assert!(!parse("").bars.placed_on_a_band(BandWidgetKind::Logo));
}

/// 정규화는 해석 결과를 디스크 꼴로 쓰고(길이를 채움), 모르는 모서리 값을 기본 변으로 고친다. 두 번째는 바꾸지 않고,
/// 정규화 전 값의 해석과 정규화 뒤 값의 해석이 같다.
#[test]
fn normalize_writes_the_resolved_bands_and_fixes_corners() {
    let mut settings = parse(
        "[bars.top]\non = true\nwidgets = [{ kind = \"logo\", length = -3 }, { kind = \"workspaces\" }, { kind = \"toolbar\", length = 200 }]\n\
         [bars.bottom]\nwidgets = [{ kind = \"logo\" }]\n\
         [bars.corners]\ntop_left = \"top\"\ntop_right = \"left\"\nbottom_left = \"bottom\"\nbottom_right = \"x\"\n",
    );
    let live = settings.bars.band_widgets();
    let report = settings.normalize();
    assert!(report.changed);
    assert_eq!(settings.bars.band_widgets(), live);
    assert_eq!(
        settings.bars.top.widgets,
        vec![
            BandWidgetSettings {
                kind: "logo".into(),
                length: Some(100)
            },
            BandWidgetSettings {
                kind: "toolbar".into(),
                length: Some(200)
            },
        ]
    );
    assert_eq!(settings.bars.bottom.widgets, vec![]);
    assert_eq!(
        settings.bars.corners.held_by_bands(),
        [true, false, true, false]
    );
    assert_eq!(settings.bars.corners.top_right, "right");
    assert_eq!(settings.bars.corners.bottom_right, "right");
    assert!(!settings.normalize().changed);
}

/// 정규화는 유효한 길이를 정수 그대로 둔다. f32로 옮기면 반올림되는 큰 값(2^24 + 1)도 바꾸지 않는다.
#[test]
fn normalize_keeps_a_valid_length_exactly() {
    let mut settings = parse(
        "[bars.top]\nwidgets = [{ kind = \"toolbar\", length = 16777217 }, { kind = \"logo\", length = 1 }]\n",
    );
    assert!(!settings.normalize().changed);
    assert_eq!(
        settings.bars.top.widgets,
        vec![
            BandWidgetSettings {
                kind: "toolbar".into(),
                length: Some(16_777_217)
            },
            BandWidgetSettings {
                kind: "logo".into(),
                length: Some(1)
            },
        ]
    );
}

/// 상·하 바와 모서리가 저장 왕복을 지난다.
#[test]
fn bands_survive_a_save_roundtrip() {
    let mut settings = Settings::default();
    settings.bars.top.on = true;
    settings.bars.top.widgets = vec![BandWidgetSettings {
        kind: "toolbar".into(),
        length: Some(272),
    }];
    settings.bars.bottom.widgets = vec![BandWidgetSettings {
        kind: "notifications".into(),
        length: None,
    }];
    settings.bars.corners.top_left = "top".into();
    let saved = toml::to_string_pretty(&settings).unwrap();
    let back = parse(&saved);
    assert_eq!(back.bars, settings.bars);
}
