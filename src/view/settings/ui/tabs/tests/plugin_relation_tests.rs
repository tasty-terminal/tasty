//! 플러그인 설정 페이지의 관계 규칙 표시(R-T9·R-T10·R-T11·R-T18). 번역표에 없는 키는 `t()` 가 키 문자열을
//! 그대로 돌려주므로 그 문자열이 화면의 라벨·문장이다.

use super::*;
use crate::view::settings::ui::select_probe as probe;
use tasty_plugin_manifest::{
    SelectOptionDecl, SettingsCategory, SettingsConditionDecl, SettingsPageContribute,
    SettingsRuleDecl,
};

const PLUGIN: &str = "probe-plugin";
const RULE: &str = "probe.rule.bypass_needs_inherit";
const BYPASS: &str = "probe.row.bypass";
const APPROVAL: &str = "probe.row.approval";
const SANDBOX: &str = "probe.row.sandbox";
const INHERIT: &str = "probe.option.inherit";
const NEVER: &str = "probe.option.never";

fn select(id: &str, label: &str, key: &str) -> SettingsItemDecl {
    let option = |value: &str, label_key: &str| SelectOptionDecl {
        value: value.into(),
        label_key: label_key.into(),
    };
    SettingsItemDecl::Select {
        id: id.into(),
        label_key: label.into(),
        storage_key: key.into(),
        options: vec![option("inherit", INHERIT), option("never", NEVER)],
        default: "inherit".into(),
    }
}

fn condition(item: &str, equals: toml::Value) -> SettingsConditionDecl {
    SettingsConditionDecl {
        item: item.into(),
        equals: Some(equals),
        one_of: None,
    }
}

/// codex 꼴: 우회 toggle 이 켜지면 두 정책 select 가 `inherit`. 승인 정책은 항목 id 와 저장 키가 다르다.
/// `when_first` 면 toggle 행이 맨 위, 아니면 맨 아래다.
fn codex_page(when_first: bool) -> SettingsPageContribute {
    let bypass = SettingsItemDecl::Toggle {
        id: "auto_bypass".into(),
        label_key: BYPASS.into(),
        storage_key: "auto_bypass".into(),
        default: false,
    };
    let mut items = vec![
        select("approval", APPROVAL, "default_approval_policy"),
        select("sandbox", SANDBOX, "default_sandbox_mode"),
    ];
    if when_first {
        items.insert(0, bypass);
    } else {
        items.push(bypass);
    }
    SettingsPageContribute {
        id: "page".into(),
        title_key: "probe.page".into(),
        category: SettingsCategory::Plugin,
        items,
        rules: vec![SettingsRuleDecl {
            id: "bypass-needs-inherit".into(),
            message_key: RULE.into(),
            when: condition("auto_bypass", toml::Value::Boolean(true)),
            require: vec![
                condition("approval", toml::Value::String("inherit".into())),
                condition("sandbox", toml::Value::String("inherit".into())),
            ],
        }],
    }
}

fn stored(pairs: &[(&str, PluginSettingValue)]) -> Settings {
    let mut settings = Settings::default();
    for (key, value) in pairs {
        settings.set_plugin_setting(PLUGIN, key, value.clone());
    }
    settings
}

fn text(s: &str) -> PluginSettingValue {
    PluginSettingValue::Text(s.into())
}

fn run(
    ctx: &egui::Context,
    settings: &mut Settings,
    page: &SettingsPageContribute,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut fonts = super::super::font_rows::PreviewFonts::default();
    {
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(probe::SCREEN),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_plugin_settings_page(
                            ui,
                            settings,
                            &mut None,
                            &mut fonts,
                            PLUGIN,
                            page,
                            &Default::default(),
                        )
                    })
                });
            },
        );
        output.textures_delta.clear();
        output
    }
}

/// 그려진 `text` 줄의 왼쪽 위(위에서 아래 순).
fn lines_of(out: &egui::FullOutput, text: &str) -> Vec<egui::Rect> {
    let mut rects = probe::text_rects(out, text);
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rects
}

/// 규칙 문장이 그려진 행 라벨들(위에서 아래 순). 문장은 그 행 라벨 아래, 다음 행 라벨 위에 있다.
fn rows_with_rule(out: &egui::FullOutput) -> Vec<&'static str> {
    let mut labels: Vec<(&'static str, f32)> = [BYPASS, APPROVAL, SANDBOX]
        .into_iter()
        .filter_map(|l| probe::text_rects(out, l).first().map(|r| (l, r.top())))
        .collect();
    labels.sort_by(|a, b| a.1.total_cmp(&b.1));
    lines_of(out, RULE)
        .iter()
        .map(|line| {
            labels
                .iter()
                .rev()
                .find(|(_, top)| *top < line.top())
                .map(|(l, _)| *l)
                .expect("a rule line sits under a row")
        })
        .collect()
}

fn repaint_now(out: &egui::FullOutput) -> bool {
    out.viewport_output
        .get(&egui::ViewportId::ROOT)
        .is_some_and(|v| v.repaint_delay == std::time::Duration::ZERO)
}

/// 라벨과 같은 줄에 있는 포커스 가능한 위젯(그 행의 컨트롤)의 가운데.
fn control_of(ctx: &egui::Context, out: &egui::FullOutput, label: &str) -> egui::Pos2 {
    let y = probe::text_rects(out, label)[0].center().y;
    ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        widgets
            .layer_ids()
            .flat_map(|l| widgets.get_layer(l))
            .find(|w| w.sense.is_focusable() && w.interact_rect.y_range().contains(y))
            .map(|w| w.interact_rect.center())
            .unwrap_or_else(|| panic!("no control on the {label} row"))
    })
}

/// `probe::pick` 과 같되, 고를 선택지를 트리거 아래(열린 목록)에서만 찾는다. 위 행의 Select 트리거가 같은
/// 선택지 글을 보이고 있어도 그것을 누르지 않는다.
fn pick_below(
    ctx: &egui::Context,
    draw: &mut dyn FnMut(&mut egui::Ui),
    trigger_text: &str,
    option: &str,
) -> egui::FullOutput {
    probe::frame(ctx, draw);
    let out = probe::frame(ctx, draw);
    let trigger = probe::trigger_around(&out, trigger_text)
        .unwrap_or_else(|| panic!("no Select trigger around {trigger_text:?}"));
    let opened = probe::click(ctx, trigger.center(), draw);
    let row = *probe::text_rects(&opened, option)
        .iter()
        .find(|r| r.center().y > trigger.bottom())
        .unwrap_or_else(|| panic!("option {option:?} not in the open list"));
    probe::click(ctx, row.center(), draw)
}

fn press(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// R-T9: 맞는 조합에서 우회를 켜면 그 패스에는 줄이 없고(판정은 행 루프 앞 한 번) 다음 패스를 요청하며, 정책이
/// 어긋난 다음 패스부터 require 행 아래에 플러그인 문장이 `accent-danger-raised` 로 나온다. 되돌리면 다음 패스에
/// 사라진다. toggle 행이 require 행의 앞인 페이지와 뒤인 페이지 둘 다 같다. 조건 행에는 줄이 없다.
#[test]
fn a_broken_rule_shows_under_its_require_rows_from_the_next_pass() {
    let th = crate::theme::theme();
    for when_first in [true, false] {
        let page = codex_page(when_first);
        let mut settings = stored(&[("default_sandbox_mode", text("never"))]);
        let ctx = tasty_egui_theme::new_context();
        run(&ctx, &mut settings, &page, vec![]);
        let out = run(&ctx, &mut settings, &page, vec![]);
        assert!(
            rows_with_rule(&out).is_empty(),
            "bypass off: the rule holds"
        );

        let switch = control_of(&ctx, &out, BYPASS);
        run(&ctx, &mut settings, &page, press(switch, true));
        let flipped = run(&ctx, &mut settings, &page, press(switch, false));
        assert_eq!(
            settings.plugin_setting(PLUGIN, "auto_bypass"),
            Some(&PluginSettingValue::Bool(true))
        );
        assert!(
            rows_with_rule(&flipped).is_empty(),
            "when_first={when_first}: the pass that flipped the toggle judged the values before it"
        );
        assert!(
            repaint_now(&flipped),
            "when_first={when_first}: the flip asks for the next pass"
        );
        let next = run(&ctx, &mut settings, &page, vec![]);
        assert_eq!(rows_with_rule(&next), [SANDBOX], "when_first={when_first}");
        let sections: Vec<_> = next
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == RULE => {
                    Some(t.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(sections, [th.accent_danger_raised().to_egui()]);

        let mut fonts = super::super::font_rows::PreviewFonts::default();
        pick_below(
            &ctx,
            &mut |ui| {
                draw_plugin_settings_page(
                    ui,
                    &mut settings,
                    &mut None,
                    &mut fonts,
                    PLUGIN,
                    &page,
                    &Default::default(),
                )
            },
            SANDBOX_TRIGGER_NEVER,
            INHERIT,
        );
        let fixed = run(&ctx, &mut settings, &page, vec![]);
        assert!(
            rows_with_rule(&fixed).is_empty(),
            "when_first={when_first}: sandbox back to inherit"
        );

        let switch = control_of(&ctx, &fixed, BYPASS);
        run(&ctx, &mut settings, &page, press(switch, true));
        run(&ctx, &mut settings, &page, press(switch, false));
        settings.set_plugin_setting(PLUGIN, "default_approval_policy", text("never"));
        let off = run(&ctx, &mut settings, &page, vec![]);
        assert!(
            rows_with_rule(&off).is_empty(),
            "bypass off again: approval never is fine"
        );
    }
}

/// 승인 정책 select 의 트리거 글. 위 시험에서 샌드박스를 `never` 로 두었으므로 그 행의 트리거가 이 글이다.
const SANDBOX_TRIGGER_NEVER: &str = NEVER;

/// R-T10: 창을 열 때 이미 어긋난 저장값은 첫 그리기부터 줄이 있다. 한 규칙의 require 두 항목이 모두
/// 어긋나면 두 행 아래에 하나씩 있다.
#[test]
fn values_saved_broken_show_their_lines_on_the_first_pass() {
    for when_first in [true, false] {
        let page = codex_page(when_first);
        let mut settings = stored(&[
            ("auto_bypass", PluginSettingValue::Bool(true)),
            ("default_approval_policy", text("never")),
            ("default_sandbox_mode", text("never")),
        ]);
        let out = run(
            &tasty_egui_theme::new_context(),
            &mut settings,
            &page,
            vec![],
        );
        assert_eq!(rows_with_rule(&out), [APPROVAL, SANDBOX]);
    }
}

/// R-T11: 규칙을 선언하지 않은 페이지는 같은 값에서도 줄이 없고, 그리기만으로 값이 생기지 않는다.
#[test]
fn a_page_without_rules_draws_no_rule_lines() {
    let mut page = codex_page(true);
    page.rules.clear();
    let mut settings = stored(&[
        ("auto_bypass", PluginSettingValue::Bool(true)),
        ("default_approval_policy", text("never")),
    ]);
    let before = settings.clone();
    let out = run(
        &tasty_egui_theme::new_context(),
        &mut settings,
        &page,
        vec![],
    );
    assert!(lines_of(&out, RULE).is_empty());
    assert_eq!(settings.plugin_settings, before.plugin_settings);
}

/// R-T18 의 사례 하나: 저장값, 행이 보이는 선택지 글, 줄이 나오는 행.
type Case<'a> = (Vec<(&'a str, PluginSettingValue)>, &'a str, &'a [&'a str]);

/// R-T18: 행이 보이는 값과 관계 표시는 판정의 유효 값 읽기를 따른다. 키 없음·형 불일치는 `default`,
/// select 선택지 밖 문자열은 그대로(그래서 `inherit` 이 아니라 어긋남).
#[test]
fn rows_show_and_judge_the_same_effective_values() {
    let page = codex_page(true);
    let unknown = format!("ask {}", t("settings.choice_missing_suffix"));
    let cases: [Case<'_>; 3] = [
        // 승인 정책 키 없음 → default inherit 로 보이고 맞음.
        (
            vec![("auto_bypass", PluginSettingValue::Bool(true))],
            INHERIT,
            &[],
        ),
        // 형이 다른 저장값 → default inherit.
        (
            vec![
                ("auto_bypass", PluginSettingValue::Bool(true)),
                ("default_approval_policy", PluginSettingValue::Bool(true)),
            ],
            INHERIT,
            &[],
        ),
        // 선택지 밖 문자열 → 그대로 보이고 어긋남.
        (
            vec![
                ("auto_bypass", PluginSettingValue::Bool(true)),
                ("default_approval_policy", text("ask")),
            ],
            &unknown,
            &[APPROVAL],
        ),
    ];
    for (pairs, shown, broken) in cases {
        let mut settings = stored(&pairs);
        let out = run(
            &tasty_egui_theme::new_context(),
            &mut settings,
            &page,
            vec![],
        );
        assert!(
            probe::trigger_around(&out, shown).is_some(),
            "{pairs:?}: the approval trigger shows {shown}"
        );
        assert_eq!(rows_with_rule(&out), broken, "{pairs:?}");
    }
    // 우회 toggle 이 형 불일치면 default 꺼짐으로 보이고 규칙이 걸리지 않는다.
    let mut settings = stored(&[
        ("auto_bypass", text("yes")),
        ("default_approval_policy", text("never")),
    ]);
    let out = run(
        &tasty_egui_theme::new_context(),
        &mut settings,
        &page,
        vec![],
    );
    assert!(rows_with_rule(&out).is_empty());
}
