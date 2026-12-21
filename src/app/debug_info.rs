//! MainViewState·CoreState·GpuState에서 디버그 조회용 JSON을 만든다.

use serde_json::{Value, json};

use crate::gpu::GpuState;
use crate::state::MainViewState;

pub fn collect(
    state: &MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    gpu: Option<&GpuState>,
    ime_active: bool,
) -> Value {
    let mut info = serde_json::Map::new();

    info.insert("workspace_count".into(), json!(engine.workspaces().len()));
    info.insert(
        "active_workspace".into(),
        json!(state.active_workspace_index(engine)),
    );

    if let Some(gpu) = gpu {
        info.insert("scale_factor".into(), json!(gpu.scale_factor()));
        info.insert("cell_width".into(), json!(gpu.cell_width()));
        info.insert("cell_height".into(), json!(gpu.cell_height()));
        info.insert(
            "terminal_font_updates".into(),
            json!(gpu.terminal_font_updates()),
        );
        let size = gpu.size();
        info.insert("viewport_width".into(), json!(size.width));
        info.insert("viewport_height".into(), json!(size.height));
    }

    let appearance = &engine.settings.appearance;
    let term_eff = appearance.effective_terminal_font();
    let md_eff = appearance.effective_font_for_kind("markdown");
    info.insert(
        "default_font_size".into(),
        json!(appearance.default_font.font_size),
    );
    info.insert(
        "default_font_family".into(),
        json!(&appearance.default_font.font_family),
    );
    info.insert("terminal_font_size".into(), json!(term_eff.font_size));
    info.insert("terminal_font_family".into(), json!(term_eff.font_family));
    info.insert("markdown_font_size".into(), json!(md_eff.font_size));
    info.insert("markdown_font_family".into(), json!(md_eff.font_family));

    info.insert("ime_active".into(), json!(ime_active));
    if let Some(gpu) = gpu {
        info.insert("egui_ime_allowed".into(), json!(gpu.egui_ime_allowed()));
    }

    // egui의 실제 배율은 GPU scale_factor와 다를 수 있다.
    if let Some(gpu) = gpu {
        info.insert(
            "egui_pixels_per_point".into(),
            json!(gpu.egui_pixels_per_point()),
        );
        info.insert("egui_zoom_factor".into(), json!(gpu.egui_zoom_factor()));
        let (cfg_w, cfg_h) = gpu.surface_config_size();
        info.insert("surface_config_width".into(), json!(cfg_w));
        info.insert("surface_config_height".into(), json!(cfg_h));
    }

    info.insert("tab_bar_height".into(), json!(state.tab_bar_height));
    // 왼쪽·오른쪽 사이드바가 차지하는 논리 폭. 꺼졌거나 접혔으면 0이다.
    for (key, side) in [
        ("left_sidebar_width", tasty_bay_layout::BaySide::Left),
        ("right_sidebar_width", tasty_bay_layout::BaySide::Right),
    ] {
        info.insert(
            key.into(),
            json!(crate::adapters::ui::chrome::bay::sidebar_width(
                &state.bay_layout,
                side
            )),
        );
    }

    // 상단바·하단바가 차지하는 논리 높이. 꺼졌거나 접혔으면 0이다.
    info.insert(
        "top_bar_height".into(),
        json!(
            state
                .bay_layout
                .shown_thickness(tasty_bay_layout::BaySide::Top)
        ),
    );
    info.insert(
        "bottom_bar_height".into(),
        json!(
            state
                .bay_layout
                .shown_thickness(tasty_bay_layout::BaySide::Bottom)
        ),
    );

    Value::Object(info)
}

#[cfg(test)]
mod tests {
    /// GPU 없이도 왼쪽·오른쪽 사이드바 폭을 따로 낸다. 꺼졌거나 접힌 사이드바는 0이다. 한 사이드바를 전제한 옛 키
    /// (`sidebar_width`·`sidebar_side`)는 없다.
    #[test]
    fn debug_info_reports_each_sidebar_width() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let engine = engine.read();
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["left_sidebar_width"], 212.0);
        assert_eq!(info["right_sidebar_width"], 0.0);
        assert!(info.get("sidebar_width").is_none() && info.get("sidebar_side").is_none());

        let mut bars = crate::adapters::ui::chrome::bars::sidebar_on("right");
        bars.right.width = "wide".to_string();
        state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars));
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["left_sidebar_width"], 0.0);
        assert_eq!(info["right_sidebar_width"], 256.0);

        // 두 사이드바는 따로 읽히고, 오른쪽만 접으면 오른쪽만 0이다.
        bars.left.on = true;
        bars.left.width = "narrow".to_string();
        state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars));
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["left_sidebar_width"], 176.0);
        assert_eq!(info["right_sidebar_width"], 256.0);
        state.sidebar_visible[1] = false;
        state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars));
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["left_sidebar_width"], 176.0);
        assert_eq!(info["right_sidebar_width"], 0.0);
    }

    /// 상·하 바 높이는 켜고 보일 때 밴드 높이, 접거나 끄면 0이다.
    #[test]
    fn debug_info_reports_the_top_and_bottom_bar_heights() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let engine = engine.read();
        let mut settings = crate::settings::Settings::default();
        state.settle_bay_layout(&settings);
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["top_bar_height"], 0.0);
        assert_eq!(info["bottom_bar_height"], 0.0);

        settings.bars.top.on = true;
        settings.bars.bottom.on = true;
        let band = f64::from(crate::adapters::ui::chrome::bay::band_thickness(&settings).value());
        state.settle_bay_layout(&settings);
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["top_bar_height"], band);
        assert_eq!(info["bottom_bar_height"], band);

        state.top_bar_visible = false;
        state.settle_bay_layout(&settings);
        let info = super::collect(&state, &engine, None, false);
        assert_eq!(info["top_bar_height"], 0.0);
        assert_eq!(info["bottom_bar_height"], band);
    }
}
