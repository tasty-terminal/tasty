//! 실제 프레임에서 보기 캐시는 저장소에 맞춰 갱신하고 편집 캐시는 보존하는지 확인한다(docs/features/layout-presets/index.md).

use super::demo_cache::{DemoCache, demo_cache_id, preset_key};
use super::*;
use tasty_presets::{PresetPane, PresetSurface, PresetTab, WorkspacePreset};

fn terminal_tab() -> PresetTab {
    PresetTab {
        explicit_name: None,
        layout: PresetSurfaceLayout::Leaf {
            surface: PresetSurface {
                id: None,
                kind: "terminal".into(),
                cwd: None,
                startup_command: None,
                params: serde_json::Value::Null,
            },
        },
    }
}

/// 탭 `tabs` 개짜리 pane 하나로 된 workspace preset.
fn ws(name: &str, tabs: usize) -> WorkspacePreset {
    WorkspacePreset {
        name: name.into(),
        subtitle: String::new(),
        description: String::new(),
        layout: PresetPaneNode::Leaf {
            pane: PresetPane {
                tabs: (0..tabs).map(|_| terminal_tab()).collect(),
                active_tab: 0,
            },
        },
    }
}

/// `draw_preview` 를 한 프레임 그린다.
fn frame(
    ctx: &egui::Context,
    store: &mut PresetDrafts,
    editing: bool,
    selected_node: &mut Option<usize>,
) {
    let theme = tasty_themes::mocha_fallback();
    let catalog = KindCatalog::default();
    let kb = KeybindingSettings::default();
    let mut toasts = ToastManager::new();
    let mut surface_cfg = None;
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let rect = ui.max_rect();
                draw_preview(
                    ui,
                    store,
                    &theme,
                    PresetKind::Workspace,
                    "dev",
                    rect,
                    editing,
                    selected_node,
                    &mut surface_cfg,
                    &mut toasts,
                    &catalog,
                    &kb,
                );
            })
        });
    })
    .textures_delta
    .clear();
}

/// 캐시된 미리보기의 탭 수.
fn cached_tabs(ctx: &egui::Context) -> usize {
    let cache: DemoCache = ctx
        .data(|d| d.get_temp(demo_cache_id(&dev_key())))
        .expect("미리보기 캐시");
    count_ws_tabs(&cache.layout.rebuild_pane_node().expect("workspace layout"))
}

fn dev_key() -> String {
    preset_key(PresetKind::Workspace, "dev")
}

fn seeded() -> (tempfile::TempDir, PresetDrafts) {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut store = PresetDrafts::default();
    store.queue_workspace(ws("dev", 1)).expect("seed");
    (tmp, store)
}

/// 보기 모드: 에이전트가 같은 이름으로 저장하면 다음 프레임의 미리보기가 새 판을 보인다.
#[test]
fn view_mode_shows_an_agent_save_on_the_next_frame() {
    let (_tmp, mut store) = seeded();
    let ctx = tasty_egui_theme::new_context();
    let mut selected = None;
    frame(&ctx, &mut store, false, &mut selected);
    assert_eq!(cached_tabs(&ctx), 1);

    store
        .queue_workspace_overwrite(ws("dev", 2))
        .expect("agent save");
    frame(&ctx, &mut store, false, &mut selected);
    assert_eq!(
        cached_tabs(&ctx),
        2,
        "보기 모드에는 저장소의 최신 내용이 표시되어야 한다"
    );

    let cache: DemoCache = ctx
        .data(|d| d.get_temp(demo_cache_id(&dev_key())))
        .expect("cache");
    assert_eq!(
        cache.base,
        LayoutBase::current(&store, PresetKind::Workspace, "dev")
    );
}

/// 편집 모드: 에이전트가 저장해도 캐시(사용자가 고치고 있는 트리)와 선택은 그대로다 —
/// 대조는 docs/features/layout-presets/index.md 대로 저장 직전에만 한다.
#[test]
fn edit_mode_keeps_its_cache_through_an_agent_save() {
    let (_tmp, mut store) = seeded();
    let ctx = tasty_egui_theme::new_context();
    let mut selected = Some(0);
    frame(&ctx, &mut store, true, &mut selected);
    assert_eq!(cached_tabs(&ctx), 1);

    store
        .queue_workspace_overwrite(ws("dev", 2))
        .expect("agent save");
    frame(&ctx, &mut store, true, &mut selected);
    assert_eq!(
        cached_tabs(&ctx),
        1,
        "편집 모드의 캐시를 갈아 끼우면 안 된다"
    );
    assert_eq!(selected, Some(0), "편집 모드의 선택을 풀면 안 된다");
}

/// 보기 모드라도 저장소의 레이아웃이 그대로면 캐시를 다시 짓지 않는다 — 미리보기에서
/// 사용자가 바꾼 상태(누른 탭 등, 저장되지 않는 것)가 매 프레임 지워지지 않게.
#[test]
fn view_mode_keeps_its_cache_while_the_store_is_unchanged() {
    let (_tmp, mut store) = seeded();
    let ctx = tasty_egui_theme::new_context();
    let mut selected = None;
    frame(&ctx, &mut store, false, &mut selected);

    // 저장소 기준값은 유지하고 미리보기 상태만 바꾼다.
    let mut cache: DemoCache = ctx
        .data(|d| d.get_temp(demo_cache_id(&dev_key())))
        .expect("cache");
    cache.layout = DemoLayout::from_workspace(&ws("dev", 3), &KindCatalog::default());
    ctx.data_mut(|d| d.insert_temp(demo_cache_id(&dev_key()), cache));

    frame(&ctx, &mut store, false, &mut selected);
    assert_eq!(
        cached_tabs(&ctx),
        3,
        "저장소가 그대로인데 캐시를 다시 지었다"
    );
}

/// 보기에서 편집으로 전환하는 프레임은 최신 저장소 값으로 시작한다. 이후 편집 중에는 갱신하지 않는다.
#[test]
fn edit_mode_entered_on_the_first_frame_after_an_agent_save_starts_from_the_new_version() {
    let (_tmp, mut store) = seeded();
    let ctx = tasty_egui_theme::new_context();
    let mut selected = None;
    frame(&ctx, &mut store, false, &mut selected);
    assert_eq!(cached_tabs(&ctx), 1);

    store
        .queue_workspace_overwrite(ws("dev", 2))
        .expect("agent save");
    frame(&ctx, &mut store, true, &mut selected);
    assert_eq!(
        cached_tabs(&ctx),
        2,
        "Edit를 누른 프레임이 저장소의 이전 내용으로 편집을 시작했다"
    );
    let cache: DemoCache = ctx
        .data(|d| d.get_temp(demo_cache_id(&dev_key())))
        .expect("cache");
    assert_eq!(
        cache.base,
        LayoutBase::current(&store, PresetKind::Workspace, "dev"),
        "편집 기준이 최신 저장 내용과 일치해야 한다"
    );

    store
        .queue_workspace_overwrite(ws("dev", 3))
        .expect("agent save");
    frame(&ctx, &mut store, true, &mut selected);
    assert_eq!(
        cached_tabs(&ctx),
        2,
        "편집 도중의 캐시를 갈아 끼우면 안 된다"
    );
}
