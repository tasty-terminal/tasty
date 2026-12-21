//! 플러그인 숫자 칸에 포커스를 둔 채(Enter·blur 없이) Save 를 누를 때 설정 창이 돌려주는 설정.
//! 누름·뗌은 별도 창 사건 입구 하네스로 넣고, 패스는 제품과 같은 순서 함수로 설정 창 전체를 그린다.
//! 편집 버퍼의 글자는 숫자 칸의 확정(`tabs::number`)을 거치지 않고는 저장되지 않는다.
use super::*;
use crate::settings::PluginSettingValue;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::window_input::tests::Harness;
use tasty_plugin_manifest::{SettingsItemDecl, SettingsPageContribute};

const PLUGIN: &str = "probe-plugin";
const KEY: &str = "amount";
const STORED: f64 = 137.0;
const MAX: f64 = 500.0;
/// 하네스가 주는 화면.
const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(800.0, 600.0),
};

/// 저장값 `STORED`, 선언 상한 `MAX` 인 숫자 항목 하나짜리 플러그인 페이지를 연 설정 창.
struct Window {
    h: Harness,
    settings: Settings,
    st: SettingsUiState,
    tap: Option<String>,
    formats: FileFormatRegistry,
    handlers: FileHandlerRegistry,
}

fn number(value: f64) -> Option<PluginSettingValue> {
    Some(PluginSettingValue::Number(value))
}

impl Window {
    fn open() -> Self {
        crate::i18n::init("en");
        let mut settings = Settings::default();
        settings.set_plugin_setting(PLUGIN, KEY, PluginSettingValue::Number(STORED));
        let mut st = SettingsUiState::new();
        st.font_families = Some(Vec::new());
        st.set_settings_pages(vec![SettingsPageEntry {
            plugin_id: PLUGIN.into(),
            page: SettingsPageContribute {
                id: "page".into(),
                title_key: "probe.plugin_save.title".into(),
                category: SettingsCategory::Plugin,
                items: vec![SettingsItemDecl::Number {
                    id: "amount".into(),
                    label_key: "probe.plugin_save.row".into(),
                    storage_key: KEY.into(),
                    default: STORED.into(),
                    min: None,
                    max: Some(MAX.into()),
                    suffix_key: None,
                    integer: false,
                }],
                rules: vec![],
            },
        }]);
        st.select_plugin_tab();
        Self {
            h: Harness::new(),
            settings,
            st,
            tap: None,
            formats: FileFormatRegistry::new(std::sync::Arc::new(
                tasty_file_format::FileFormatRegistry::new(),
            )),
            handlers: FileHandlerRegistry::new(std::sync::Arc::new(
                tasty_file_handler::FileHandlerRegistry::new(),
            )),
        }
    }

    /// 패스 하나. 그 패스의 출력과 설정 창이 돌려준 결과(Save 면 `Some(true)`).
    fn pass(&mut self) -> (egui::FullOutput, Option<bool>) {
        let Self {
            h,
            settings,
            st,
            tap,
            formats,
            handlers,
        } = self;
        let mut action = None;
        let mut out = h.run_pass(st, |ctx, pass| {
            action = draw_settings_panel(
                ctx,
                SettingsPanelCtx {
                    settings: &mut *settings,
                    ui_state: &mut *pass.state,
                    captured_double_tap: &mut *tap,
                    file_format: &*formats,
                    file_handler: &*handlers,
                },
            );
        });
        out.textures_delta.clear();
        (out, action)
    }

    /// 남은 입력 몫을 모두 그리고 빈 패스 하나를 더 그린다. 그동안 Save·Cancel 은 없다.
    fn settle(&mut self) -> egui::FullOutput {
        loop {
            let more = self.h.has_input();
            let (out, action) = self.pass();
            assert_eq!(action, None, "the panel was not saved or cancelled");
            if !more {
                return out;
            }
        }
    }

    /// 남은 입력 몫을 Save 가 나올 때까지 그린다. Save 가 나온 패스가 몇 번째였는지 돌려준다.
    fn passes_until_saved(&mut self) -> usize {
        let mut passes = 0;
        while self.h.has_input() {
            passes += 1;
            let (_, action) = self.pass();
            if action == Some(true) {
                return passes;
            }
            assert_eq!(action, None, "the panel was not cancelled");
        }
        panic!("Save was not reported in {passes} pass(es)");
    }

    /// Save 가 돌려준 설정의 그 항목 값.
    fn returned(&self) -> Option<PluginSettingValue> {
        self.settings.plugin_setting(PLUGIN, KEY).cloned()
    }

    /// 편집 중인 초안의 그 항목 값.
    fn draft(&self) -> Option<PluginSettingValue> {
        self.st
            .draft
            .as_ref()
            .and_then(|d| d.plugin_setting(PLUGIN, KEY).cloned())
    }
}

fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    visible_text_rects(out, SCREEN)
}

fn center_of(out: &egui::FullOutput, wanted: &str) -> egui::Pos2 {
    let all = texts(out);
    all.iter()
        .find(|(text, _)| text == wanted)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("{wanted:?} is not drawn: {all:?}"))
}

/// 숫자 칸을 눌러 포커스를 주고 상한을 넘는 글자를 넣은 설정 창과 Save 버튼 자리. 확정은 하지 않았다.
fn typed_past_the_max() -> (Window, egui::Pos2) {
    let mut w = Window::open();
    drop(w.settle());
    let out = w.settle();
    let field = center_of(&out, "137");
    w.h.press(&mut w.st, field);
    drop(w.settle());
    w.h.release(field);
    drop(w.settle());
    w.h.key(&mut w.st, egui::Key::Num9, Some("9999"));
    let out = w.settle();
    assert!(
        w.h.ctx.memory(|m| m.focused()).is_some(),
        "the number field keeps the focus"
    );
    let buffer = texts(&out)
        .into_iter()
        .map(|(text, _)| text)
        .find(|text| text.contains("9999"))
        .expect("the field shows the typed digits");
    let typed: f64 = buffer.parse().expect("the buffer is a number");
    assert!(typed > MAX, "{buffer}");
    assert_eq!(w.draft(), number(STORED), "nothing is committed yet");
    let save = center_of(&out, t("button.save"));
    (w, save)
}

/// Save 의 누름과 뗌이 다른 패스에 오면, 누른 패스에서 칸이 포커스를 잃어 선언 상한으로 확정하고 뗀 패스의
/// Save 가 그 초안을 돌려준다.
#[test]
fn save_pressed_and_released_in_separate_passes_returns_the_declared_edge() {
    let (mut w, save) = typed_past_the_max();
    w.h.press(&mut w.st, save);
    drop(w.settle());
    assert_eq!(w.draft(), number(MAX), "the press commits the field");
    w.h.release(save);
    w.passes_until_saved();
    assert_eq!(w.returned(), number(MAX));
}

/// Save 의 누름과 뗌이 같은 패스에 오면, 본문보다 먼저 그리는 푸터가 그때의 초안을 돌려준다. 그 패스에 친
/// 글자는 실리지 않고, 판정을 거치지 않은 글자도 실리지 않는다.
#[test]
fn save_pressed_and_released_in_one_pass_returns_the_draft_before_the_typed_text() {
    let (mut w, save) = typed_past_the_max();
    w.h.click(&mut w.st, save);
    assert_eq!(
        w.passes_until_saved(),
        1,
        "the press and the release are drawn in one pass"
    );
    assert_eq!(w.returned(), number(STORED));
}
