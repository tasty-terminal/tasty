use super::*;
use tasty_ui_widgets::plugins_segment_tab;

pub(super) fn plugin(id: &str) -> PluginEntry {
    PluginEntry {
        id: id.into(),
        name: id.into(),
        version: "1.0.0".into(),
        description: String::new(),
        authors: Vec::new(),
        homepage: String::new(),
        enabled: true,
        running: false,
        health_error: false,
        builtin: false,
        surface_kinds: Vec::new(),
        commands: Vec::new(),
        log_path: String::new(),
        install_dir: String::new(),
    }
}

/// 창 전체를 한 프레임 그린다. `events` 를 넣고, 그린 뒤 Esc 가 아직 남아 있는지 돌려준다.
pub(super) fn run_window(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
    events: Vec<egui::Event>,
) -> bool {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(720.0, 480.0),
        )),
        events,
        ..Default::default()
    };
    let mut esc_left = false;
    // 창 `render`처럼 직전 패스 뒤 포커스 기록으로 키 주인을 정해 패스마다 넣는다.
    let owner = ui_state.folder_chooser.key_owner(
        ctx,
        crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(ctx),
    );
    // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
    crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
        .raw_pass_keys(ctx, owner, &mut raw.events);
    ctx.run_pass(raw, |ctx| {
        draw_plugins_panel(ctx, snapshot, ui_state, actions);
        esc_left = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    })
    .textures_delta
    .clear();
    esc_left
}

fn escape() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn confirming(tab: PluginsTab) -> (PluginsSnapshot, PluginsUiState) {
    let snapshot = PluginsSnapshot {
        plugins: vec![plugin("com.example.first"), plugin("com.example.second")],
        ..Default::default()
    };
    let ui_state = PluginsUiState {
        active_tab: tab,
        selected_id: Some("com.example.first".into()),
        confirm_uninstall_id: Some("com.example.first".into()),
        ..Default::default()
    };
    (snapshot, ui_state)
}

/// Installed 탭에서 Esc 는 제거 확인을 닫고 소비된다. 제거 동작은 나가지 않는다.
#[test]
fn escape_cancels_the_uninstall_confirm() {
    crate::i18n::init("en");
    let (snapshot, mut ui_state) = confirming(PluginsTab::List);
    let ctx = tasty_egui_theme::new_context();
    let mut actions = Vec::new();
    run_window(&ctx, &snapshot, &mut ui_state, &mut actions, Vec::new());
    let left = run_window(&ctx, &snapshot, &mut ui_state, &mut actions, vec![escape()]);
    assert_eq!(ui_state.confirm_uninstall_id, None);
    assert!(!left, "Esc was not consumed");
    assert!(actions.is_empty(), "{actions:?}");
}

/// 확인이 열린 채 다른 탭으로 옮겨도 Esc 는 가려진 확인을 닫는다. Installed 로 돌아와도 확인이
/// 다시 보이지 않는다.
#[test]
fn escape_cancels_a_confirm_hidden_behind_another_tab() {
    crate::i18n::init("en");
    for tab in [PluginsTab::Attention, PluginsTab::Hub, PluginsTab::Add] {
        let (snapshot, mut ui_state) = confirming(tab);
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        let left = run_window(&ctx, &snapshot, &mut ui_state, &mut actions, vec![escape()]);
        assert_eq!(ui_state.confirm_uninstall_id, None, "{tab:?}");
        assert!(!left, "{tab:?}: Esc was not consumed");
    }
}

/// 확인이 없으면 Esc 를 소비하지 않는다. 다른 소비자가 받을 수 있게 남겨 둔다.
#[test]
fn escape_is_left_alone_without_a_confirm() {
    crate::i18n::init("en");
    for tab in [
        PluginsTab::List,
        PluginsTab::Attention,
        PluginsTab::Hub,
        PluginsTab::Add,
    ] {
        let (snapshot, mut ui_state) = confirming(tab);
        ui_state.confirm_uninstall_id = None;
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        let left = run_window(&ctx, &snapshot, &mut ui_state, &mut actions, vec![escape()]);
        assert!(left, "{tab:?}: Esc was consumed without a confirm");
    }
}

#[test]
fn folder_chooser_owns_escape_before_the_uninstall_confirm() {
    crate::i18n::init("en");
    let (snapshot, mut state) = confirming(PluginsTab::List);
    let ctx = tasty_egui_theme::new_context();
    let mut actions = Vec::new();
    assert!(state.folder_chooser.open(
        "plugins.add",
        crate::view::file_chooser::FileChooserMode::Folder,
        ""
    ));
    run_window(&ctx, &snapshot, &mut state, &mut actions, Vec::new());
    let left = run_window(&ctx, &snapshot, &mut state, &mut actions, vec![escape()]);
    assert!(!left);
    assert!(!state.folder_chooser.is_open());
    assert_eq!(
        state.confirm_uninstall_id.as_deref(),
        Some("com.example.first")
    );
    assert!(actions.is_empty());
    run_window(&ctx, &snapshot, &mut state, &mut actions, vec![escape()]);
    assert!(state.confirm_uninstall_id.is_none());
}

/// 창 전체를 한 프레임 그리고 그 출력을 돌려준다. 키 주인은 `run_window`와 같이 넣는다.
pub(super) fn draw_window(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) -> egui::FullOutput {
    draw_window_sized(ctx, snapshot, ui_state, actions, egui::vec2(720.0, 480.0))
}

/// [`draw_window`] 를 `size` 크기 창으로 그린다.
fn draw_window_sized(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
    size: egui::Vec2,
) -> egui::FullOutput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let owner = ui_state.folder_chooser.key_owner(
        ctx,
        crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(ctx),
    );
    // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
    crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
        .raw_pass_keys(ctx, owner, &mut raw.events);
    {
        let mut output = ctx.run_pass(raw, |ctx| {
            draw_plugins_panel(ctx, snapshot, ui_state, actions);
        });
        output.textures_delta.clear();
        output
    }
}

fn next_owner(
    ctx: &egui::Context,
    ui_state: &PluginsUiState,
) -> Option<crate::adapters::ui::popup::PopupInstanceId> {
    ui_state.folder_chooser.key_owner(
        ctx,
        crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(ctx),
    )
}

fn open_chooser(state: &mut PluginsUiState) {
    assert!(state.folder_chooser.open(
        "plugins.add",
        crate::view::file_chooser::FileChooserMode::Folder,
        ""
    ));
}

/// Given 폴더 선택 창이 키 주인인 제거 확인, When Esc, Then 제거 확인은 Esc 를 보지 않는다.
#[test]
fn uninstall_confirm_ignores_escape_while_the_chooser_owns_keys() {
    crate::i18n::init("en");
    let (snapshot, mut state) = confirming(PluginsTab::List);
    let ctx = tasty_egui_theme::new_context();
    let mut actions = Vec::new();
    open_chooser(&mut state);
    run_window(&ctx, &snapshot, &mut state, &mut actions, Vec::new());
    assert!(
        next_owner(&ctx, &state).is_some(),
        "the chooser owns the keys"
    );
    run_window(&ctx, &snapshot, &mut state, &mut actions, vec![escape()]);
    assert_eq!(
        state.confirm_uninstall_id.as_deref(),
        Some("com.example.first")
    );
    assert!(actions.is_empty());
}

/// Given 폴더 선택 창이 열리고 패스 시작 포커스가 창의 필터 입력칸, When Esc, Then 창을 덮은 폴더 선택 창이 키
/// 주인이라 제거 확인은 열린 채다.
#[test]
fn uninstall_confirm_ignores_escape_over_an_outside_focus_under_the_chooser() {
    crate::i18n::init("en");
    let (snapshot, mut state) = confirming(PluginsTab::List);
    let ctx = tasty_egui_theme::new_context();
    let mut actions = Vec::new();
    open_chooser(&mut state);
    let out = draw_window(&ctx, &snapshot, &mut state, &mut actions);
    let filter = crate::adapters::ui::popup::key_input::window_keys::focusable_at_text(
        &ctx,
        &out,
        t("plugins.filter_placeholder"),
        egui::Order::Background,
    );
    ctx.memory_mut(|m| m.request_focus(filter));
    drop(draw_window(&ctx, &snapshot, &mut state, &mut actions));
    assert!(
        next_owner(&ctx, &state).is_some(),
        "the covering chooser owns the keys over the filter focus"
    );
    run_window(&ctx, &snapshot, &mut state, &mut actions, vec![escape()]);
    assert_eq!(
        state.confirm_uninstall_id.as_deref(),
        Some("com.example.first")
    );
    assert!(actions.is_empty());
}

/// 플러그인 창 탭 막대의 탭은 Tab으로 포커스를 받고 탭에서 focus-ring-offset 띄운 border-focus 링을 그린다
/// (정본 window-tab-focus.jsx 플러그인 탭).
#[test]
fn tab_rings_the_plugin_segment_tab_one_offset_off_its_box() {
    let th = theme::Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
    let ctx = tasty_egui_theme::new_context();
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    };
    let frame = |events: Vec<egui::Event>| {
        let mut cells = Vec::new();
        let mut out = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 120.0),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, l) in
                                ["Installed", "Attention", "Add plugin"].iter().enumerate()
                            {
                                let left = ui.cursor().min.x;
                                plugins_segment_tab(ui, &th, l, None, false, i == 0);
                                cells.push(egui::Rect::from_x_y_ranges(
                                    left..=ui.min_rect().right(),
                                    ui.min_rect().y_range(),
                                ));
                            }
                        });
                    })
                });
            },
        );
        out.textures_delta.clear();
        let rings: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width == th.focus_ring_width.value()
                        && r.stroke_kind == egui::StrokeKind::Outside =>
                {
                    Some((r.rect, r.stroke.color))
                }
                _ => None,
            })
            .collect();
        (cells, rings)
    };
    let (_, rest) = frame(vec![]);
    assert!(rest.is_empty(), "{rest:?}");
    frame(vec![tab.clone()]);
    frame(vec![tab]);
    let (cells, rings) = frame(vec![]);
    let gap = th.focus_ring_offset.value();
    assert_eq!(rings.len(), 1, "{rings:?}");
    assert_eq!(rings[0].1, th.border_focus().to_egui());
    assert_eq!(rings[0].0.left(), cells[1].left() - gap);
}

/// 창 전체를 두 번 그려(글리프 텍스처가 자리 잡게) 헤더 밴드 안에 그린 도형을 모은다.
fn painted_header() -> (theme::Theme, Vec<egui::Shape>) {
    let th = theme::theme().clone();
    let ctx = tasty_egui_theme::new_context();
    // 글리프는 SVG 그림이다. 로더가 없으면 칠해지지 않는다.
    egui_extras::install_image_loaders(&ctx);
    let snapshot = PluginsSnapshot {
        plugins: vec![plugin("com.example.first"), plugin("com.example.second")],
        ..Default::default()
    };
    let mut state = PluginsUiState::default();
    let mut actions = Vec::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let out = draw_window(&ctx, &snapshot, &mut state, &mut actions);
        shapes = out.shapes.into_iter().map(|c| c.shape).collect();
    }
    let band = th.plugins_header_height().value();
    shapes.retain(|s| s.visual_bounding_rect().bottom() <= band);
    (th, shapes)
}

/// 헤더 plug 글리프는 정본 `icon-size-md` 크기로 그린다.
#[test]
fn the_header_glyph_is_icon_size_md() {
    let (th, shapes) = painted_header();
    let glyph = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.brush.is_some() => Some(r.rect),
            _ => None,
        })
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("헤더 글리프가 없다");
    let md = th.icon_glyph_size_md.value();
    assert_eq!(
        (glyph.width(), glyph.height()),
        (md, md),
        "헤더 글리프 {glyph:?} 가 icon_glyph_size_md {md} 정사각이 아니다"
    );
}

/// 세그먼트 탭 하나를 그리고 그 글자 도형(왼쪽 위치, 배치 폭)을 문자열로 돌려준다.
fn segment_tab_texts(th: &theme::Theme, count: usize) -> Vec<(String, f32, f32)> {
    let ctx = tasty_egui_theme::new_context();
    let mut texts = Vec::new();
    for _ in 0..2 {
        let mut out = ctx.run_pass(egui::RawInput::default(), |c| {
            c.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    plugins_segment_tab(ui, th, "Installed", Some(count), false, true);
                })
            });
        });
        out.textures_delta.clear();
        texts = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_string(), t.pos.x, t.galley.size().x))
                }
                _ => None,
            })
            .collect();
    }
    texts
}

/// 세그먼트 탭의 개수 글자는 라벨 오른쪽에서 정본 `space-sm` 만큼 떨어져 시작한다.
#[test]
fn a_segment_tab_count_starts_space_sm_after_its_label() {
    for zoom in [0.85, 1.0, 1.2] {
        let th =
            theme::Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
        let texts = segment_tab_texts(&th, 7);
        let find = |needle: &str| {
            texts
                .iter()
                .find(|(t, _, _)| t == needle)
                .unwrap_or_else(|| panic!("{needle:?} 글자 도형이 없다: {texts:?}"))
        };
        let (_, label_x, label_w) = find("Installed");
        let (_, count_x, _) = find("7");
        let gap = count_x - (label_x + label_w);
        assert!(
            (gap - th.spacing_sm.value()).abs() < 0.01,
            "배율 {zoom}: 라벨과 개수 사이 {gap} 가 spacing_sm {} 가 아니다",
            th.spacing_sm.value()
        );
    }
}

/// 확인 필요 탭 하나를 그려 (탭 사각형, danger 채움 사각형, 글자)를 돌려준다.
fn attention_tab(
    th: &theme::Theme,
    count: usize,
    selected: bool,
) -> (egui::Rect, Option<egui::Rect>, Vec<String>) {
    let ctx = tasty_egui_theme::new_context();
    let mut seen = None;
    for _ in 0..2 {
        let mut tab = egui::Rect::NOTHING;
        let mut out = ctx.run_pass(egui::RawInput::default(), |c| {
            c.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let drawn = ui.scope(|ui| {
                        plugins_segment_tab(ui, th, "Attention", Some(count), true, selected)
                    });
                    tab = drawn.response.rect;
                })
            });
        });
        out.textures_delta.clear();
        let danger = egui::Color32::from(th.badge_danger_bg());
        let badge = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == danger => Some(r.rect),
            _ => None,
        });
        let texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        seen = Some((tab, badge, texts));
    }
    seen.expect("그린 패스")
}

/// 확인 필요 탭은 0건이면 배지 없이 라벨만 그리고, 있으면 `badge-size` 높이의 배지를 라벨에서 `space-sm` 띄워
/// 탭 세로 가운데에 놓는다. 탭은 그만큼 넓어지고, 선택 여부는 자리를 바꾸지 않는다.
#[test]
fn the_attention_tab_holds_the_shared_badge_and_hides_it_at_zero() {
    for zoom in [0.85, 1.0, 1.2] {
        let th =
            theme::Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
        let (empty, none, texts) = attention_tab(&th, 0, false);
        assert_eq!(none, None, "0건인데 배지가 있다");
        assert_eq!(texts, ["Attention"], "0건이면 라벨만 있다");
        for count in [7, 12, 120] {
            let mut places = Vec::new();
            for selected in [false, true] {
                let case = format!("배율 {zoom} 개수 {count} 선택 {selected}");
                let (tab, badge, texts) = attention_tab(&th, count, selected);
                let badge = badge.unwrap_or_else(|| panic!("{case}: 배지가 없다"));
                assert_eq!(texts, ["Attention".to_owned(), count.to_string()], "{case}");
                let near = |got: f32, want: f32, what: &str| {
                    assert!((got - want).abs() < 0.05, "{case}: {what} {got} != {want}");
                };
                near(badge.height(), th.badge_size().value(), "배지 높이");
                near(badge.center().y, tab.center().y, "배지 세로 가운데");
                // 배지가 없는 탭의 오른쪽 끝이 라벨 끝 + 안쪽 여백이다.
                let gap = th.spacing_sm.value();
                near(tab.width(), empty.width() + gap + badge.width(), "탭 폭");
                near(tab.right() - badge.right(), 12.0, "배지 오른쪽 여백");
                places.push(badge);
            }
            assert_eq!(places[0], places[1], "선택이 배지 자리를 바꿨다");
        }
    }
}

/// 헤더 구분선은 보더 폭 × 정본 `plugins-header-divider-height` 이고 배율을 따른다.
#[test]
fn the_header_divider_is_plugins_header_divider_height_tall() {
    for zoom in [0.85, 1.0, 1.2] {
        let th =
            theme::Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
        let ctx = tasty_egui_theme::new_context();
        let mut out = ctx.run_pass(egui::RawInput::default(), |c| {
            c.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let header = PluginsHeader {
                        title: "Plugins",
                        tabs: &[],
                        filter: None,
                        close: false,
                    };
                    ui.horizontal(|ui| plugins_header(ui, &th, header));
                })
            });
        });
        out.textures_delta.clear();
        let fill = th.separator.to_egui_premultiplied();
        let divider = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            })
            .expect("헤더 구분선이 없다");
        assert_eq!(
            (divider.width(), divider.height()),
            (
                th.border_width.value(),
                th.plugins_header_divider_height().value()
            ),
            "배율 {zoom}: 헤더 구분선 {divider:?} 가 border_width × plugins_header_divider_height 가 아니다"
        );
    }
}

/// Add 탭 본문 글자는 창 왼쪽 가장자리에서 정본 `space-xl` 만큼 들어가 시작한다.
#[test]
fn the_add_tab_body_starts_space_xl_inside_the_window() {
    let th = theme::theme().clone();
    let ctx = tasty_egui_theme::new_context();
    let snapshot = PluginsSnapshot::default();
    let mut state = PluginsUiState {
        active_tab: PluginsTab::Add,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut texts = Vec::new();
    for _ in 0..2 {
        let out = draw_window(&ctx, &snapshot, &mut state, &mut actions);
        texts = super::text_probe::visible_text_rects(&out, screen);
    }
    let band = th.plugins_header_height().value();
    let (text, left) = texts
        .iter()
        .filter(|(t, r)| r.top() >= band && !t.trim().is_empty())
        .map(|(t, r)| (t.clone(), r.left()))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("Add 탭 본문 글자가 없다");
    assert_eq!(
        left,
        th.spacing_xl.value(),
        "Add 탭 본문의 가장 왼쪽 글자 {text:?} 가 창 왼쪽에서 {left} 떨어져 있다. spacing_xl 이 아니다"
    );
}

/// 창이 좁아 본문 열이 `measure_xl` 보다 좁아지면 경로 줄은 창 오른쪽 가장자리에서도 정본 `space-xl` 만큼 들어가
/// 끝난다. 경로 줄 맨 오른쪽 Verify 버튼 상자의 오른쪽 끝을 잰다.
#[test]
fn the_add_tab_body_ends_space_xl_inside_a_narrow_window() {
    let th = theme::theme().clone();
    let ctx = tasty_egui_theme::new_context();
    let snapshot = PluginsSnapshot::default();
    let mut state = PluginsUiState {
        active_tab: PluginsTab::Add,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let width = 400.0;
    assert!(
        width - 2.0 * th.spacing_xl.value() < th.measure_xl.value(),
        "본문 열이 measure_xl 에 닿지 않을 만큼 좁은 창이어야 한다"
    );
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 480.0));
    let mut out = None;
    for _ in 0..2 {
        out = Some(draw_window_sized(
            &ctx,
            &snapshot,
            &mut state,
            &mut actions,
            screen.size(),
        ));
    }
    let out = out.expect("drawn");
    // 안내 상자 문장에도 같은 이름이 들어가므로 가장 위(경로 줄)의 것을 고른다.
    let verify_label = t("plugins.add_confirm_path");
    let verify = super::text_probe::visible_text_rects(&out, screen)
        .into_iter()
        .filter(|(text, _)| text == verify_label)
        .map(|(_, rect)| rect)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("{verify_label:?} 버튼 글자가 없다"));
    fn rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| rects(s, out)),
            egui::Shape::Rect(r) => out.push(r.rect),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for clipped in &out.shapes {
        rects(&clipped.shape, &mut all);
    }
    let button = all
        .into_iter()
        .filter(|r| r.contains_rect(verify) && r.width() < width / 2.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("Verify 버튼 상자가 없다");
    let inset = width - button.right();
    assert!(
        (inset - th.spacing_xl.value()).abs() < 0.5,
        "Verify 버튼 상자 오른쪽 끝이 창 오른쪽에서 {inset} 떨어져 있다. spacing_xl {} 이 아니다",
        th.spacing_xl.value()
    );
}

/// 선택된 헤더 탭은 surface-raised 채움에 border-strong 테두리다(헤더 mantle 위 raised 탭의 외곽).
#[test]
fn the_selected_segment_tab_is_raised_with_a_border_strong_edge() {
    for th in crate::painted_test_support::themes() {
        assert_ne!(th.border_strong(), th.border_default());
        let p = crate::painted_test_support::paint(|ui| {
            plugins_segment_tab(ui, &th, "Installed", Some(2), false, true);
        });
        let edges = p.stroked_rects();
        assert_eq!(edges.len(), 1, "{edges:?}");
        assert_eq!(edges[0].1, egui::Color32::from(th.surface_raised()), "채움");
        assert_eq!(
            edges[0].2,
            egui::Color32::from(th.border_strong()),
            "테두리"
        );
    }
}

/// 별도 창 사건 입구 하네스로 플러그인 창 전체를 남은 몫이 없을 때까지 그리고 빈 패스 하나를 더 그린다.
fn drain_window(
    h: &mut crate::view::window_input::tests::Harness,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    loop {
        let more = h.has_input();
        h.run_pass(ui_state, |ctx, pass| {
            draw_plugins_panel(ctx, snapshot, pass.state, actions);
        })
        .textures_delta
        .clear();
        if !more {
            return;
        }
    }
}

/// T-TAB-4: Given 플러그인 창을 덮은 폴더 선택 창이 이미 그려졌다, When Tab 을 치면, Then 포커스는 덮인 플러그인 창
/// 위젯(Background)이 아니라 선택 창 안으로 간다.
#[test]
fn tab_under_the_folder_chooser_keeps_the_plugins_window_unfocused() {
    crate::i18n::init("en");
    let (snapshot, mut state) = confirming(PluginsTab::List);
    let mut h = crate::view::window_input::tests::Harness::new();
    let mut actions = Vec::new();
    open_chooser(&mut state);
    drain_window(&mut h, &snapshot, &mut state, &mut actions);
    drain_window(&mut h, &snapshot, &mut state, &mut actions);
    assert!(
        next_owner(&h.ctx, &state).is_some(),
        "the chooser owns the keys"
    );
    h.key(&mut state, egui::Key::Tab, None);
    drain_window(&mut h, &snapshot, &mut state, &mut actions);
    let order = h.ctx.memory(|m| m.focused()).and_then(|id| {
        h.ctx
            .viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.layer_id.order))
    });
    assert_eq!(
        order,
        Some(egui::Order::Foreground),
        "Tab moves into the chooser, not to a covered plugins widget"
    );
}
