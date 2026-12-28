//! 위젯 등록부, 선언 길이와 실제 내용의 일치, 목록 조립의 입력 경로와 넘침을 검사한다.

use super::super::view::{
    DragSnapshot, SidebarFullAction, SidebarFullProps, WorkspaceEntryView, draw_full_sidebar_view,
};
use super::*;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{NotificationSummary, NotificationTone};

mod splits;

/// 제품의 세 UI 배율.
const ZOOMS: [f32; 3] = [0.85, 1.0, 1.2];
const WIDTH: f32 = 180.0;

fn theme(zoom: f32) -> Theme {
    let mut theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
    theme.reduced_motion = true;
    theme
}

fn context(theme: &Theme) -> egui::Context {
    let ctx = tasty_egui_theme::new_context();
    tasty_egui_theme::apply_theme_to_egui(theme, &ctx);
    ctx
}

fn workspace(name: &str, is_active: bool) -> WorkspaceEntryView {
    WorkspaceEntryView {
        id: crate::test_id(name),
        closing: false,
        loading_since: None,
        name: name.to_string(),
        subtitle: String::new(),
        description: String::new(),
        busy_count: 0,
        completion_count: 0,
        needs_input_count: 0,
        attached: false,
        is_mirror: false,
        row_state: None,
        move_source: false,
        attach_refusal: None,
        is_active,
    }
}

fn workspaces(count: usize) -> Vec<WorkspaceEntryView> {
    (0..count)
        .map(|i| workspace(&format!("ws-{i}"), i == 0))
        .collect()
}

/// 미확인 알림이 없는 요약.
const NO_UNREAD: NotificationSummary<'static> = NotificationSummary {
    counts: [0, 0, 0],
    label: "Notifications",
    tooltip: "Notifications",
    level_labels: ["Errors", "Warnings", "Info"],
    latest: None,
    open: false,
    hover: false,
};

fn summary(preview: bool) -> NotificationSummary<'static> {
    NotificationSummary {
        counts: if preview { [1, 0, 2] } else { [0, 0, 0] },
        label: "Notifications",
        tooltip: "Notifications",
        level_labels: ["Errors", "Warnings", "Info"],
        latest: preview.then_some((NotificationTone::Info, "Build finished", "now")),
        open: false,
        hover: false,
    }
}

fn props<'a>(
    theme: &'a Theme,
    kb: &'a tasty_settings::KeybindingSettings,
    workspaces: &'a [WorkspaceEntryView],
    notifications: &'a NotificationSummary<'a>,
    drag: Option<DragSnapshot>,
) -> SidebarFullProps<'a> {
    SidebarFullProps {
        scope: crate::SidebarScope::MAIN,
        work_area: crate::view::WorkAreaSide::Right,
        widgets: &crate::DEFAULT_STACK,
        theme,
        kb,
        workspaces,
        categories: None,
        drag,
        notifications,
        tools_label: "Tools",
        collapse_label: "Collapse",
        plugins_label: "Plugins",
        accounts_label: "Accounts",
        settings_label: "Settings",
        new_workspace_label: "New Workspace",
        workspaces_heading: "WORKSPACES",
        occupied_hover: "Held by another client",
        mirror_hover: "Mirror of a remote workspace",
        mirror_pill_label: "REMOTE",
        plugin_alert: 0,
        tools_open: false,
        workspace_switch_held: false,
        category_switch_held: false,
    }
}

/// 사이드바 한 프레임의 결과.
struct Drawn {
    actions: Vec<SidebarFullAction>,
    resize_priority_hovered: bool,
    output: egui::FullOutput,
}

impl Drawn {
    /// 그려진 글자의 왼쪽 위 좌표.
    fn text_pos(&self, wanted: &str) -> egui::Pos2 {
        fn walk(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == wanted => Some(text.pos),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, wanted)),
                _ => None,
            }
        }
        self.output
            .shapes
            .iter()
            .find_map(|clipped| walk(&clipped.shape, wanted))
            .unwrap_or_else(|| panic!("text {wanted:?} was not painted"))
    }

    fn paints(&self, wanted: &str) -> bool {
        fn walk(shape: &egui::Shape, wanted: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text() == wanted,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| walk(s, wanted)),
                _ => false,
            }
        }
        self.output
            .shapes
            .iter()
            .any(|clipped| walk(&clipped.shape, wanted))
    }
}

/// 창 전체를 사이드바로 쓰는 한 프레임을 그린다.
fn frame(
    ctx: &egui::Context,
    props: &SidebarFullProps<'_>,
    height: f32,
    events: Vec<egui::Event>,
) -> Drawn {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(WIDTH, height),
        )),
        events,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let mut resize_priority_hovered = false;
    let mut output = ctx.run_pass(input, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    let result = draw_full_sidebar_view(ui, props, tasty_bay_layout::BaySide::Left);
                    actions = result.actions;
                    resize_priority_hovered = result.resize_priority_hovered;
                })
        });
    });
    output.textures_delta.clear();
    Drawn {
        actions,
        resize_priority_hovered,
        output,
    }
}

fn moved(pos: egui::Pos2) -> Vec<egui::Event> {
    vec![egui::Event::PointerMoved(pos)]
}

fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> Vec<egui::Event> {
    vec![egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }]
}

/// `pos`를 `which` 버튼으로 한 번 누른다. 버튼을 놓은 프레임의 결과를 돌려준다.
fn click(
    ctx: &egui::Context,
    props: &SidebarFullProps<'_>,
    height: f32,
    pos: egui::Pos2,
    which: egui::PointerButton,
) -> Drawn {
    drop(frame(ctx, props, height, moved(pos)));
    drop(frame(ctx, props, height, moved(pos)));
    drop(frame(ctx, props, height, button(pos, which, true)));
    frame(ctx, props, height, button(pos, which, false))
}

fn wheel(ctx: &egui::Context, props: &SidebarFullProps<'_>, height: f32, pos: egui::Pos2, dy: f32) {
    drop(frame(ctx, props, height, moved(pos)));
    drop(frame(
        ctx,
        props,
        height,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }],
    ));
    // 스크롤 보간이 끝날 때까지 그린다.
    for _ in 0..40 {
        drop(frame(ctx, props, height, Vec::new()));
    }
}

// ── 등록부 ──

#[test]
fn builtin_widget_ids_are_namespaced_and_distinct() {
    let ids: Vec<&str> = DEFAULT_STACK.iter().map(|kind| kind.id()).collect();

    assert_eq!(
        ids,
        [
            "tasty.header",
            "tasty.workspaces",
            "tasty.notifications",
            "tasty.toolbar"
        ]
    );
    for (i, id) in ids.iter().enumerate() {
        assert!(id.starts_with("tasty."), "{id}");
        assert!(!ids[..i].contains(id), "{id} is registered twice");
    }
}

#[test]
fn only_the_workspace_list_is_limited_to_the_left_and_right_sides() {
    use tasty_bay_layout::BaySide::{Bottom, Left, Right, Top};

    for kind in DEFAULT_STACK {
        assert!(kind.allows(Left) && kind.allows(Right), "{kind:?}");
        let horizontal = kind != BayWidget::Workspaces;
        assert_eq!(kind.allows(Top), horizontal, "{kind:?} on top");
        assert_eq!(kind.allows(Bottom), horizontal, "{kind:?} on bottom");
    }
}

#[test]
fn the_default_toolbar_lists_tools_plugins_accounts_settings_from_the_top() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(1);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    drop(frame(&ctx, &props, 600.0, Vec::new()));
    let drawn = frame(&ctx, &props, 600.0, Vec::new());

    let ys = ["Tools", "Plugins", "Accounts", "Settings"].map(|label| drawn.text_pos(label).y);
    assert!(ys.is_sorted_by(|a, b| a < b), "{ys:?}");
}

// ── 선언 길이와 실제 내용 ──

/// 위젯을 선언한 길이의 자리에 그리고 (선언 길이, 내용이 실제로 쓴 길이)를 돌려준다.
fn declared_and_used(
    ctx: &egui::Context,
    kind: BayWidget,
    props: &SidebarFullProps<'_>,
) -> (f32, f32) {
    let mut measured = (f32::NAN, f32::NAN);
    for _ in 0..2 {
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        let StackLength::Fixed(declared) =
                            kind.length(ui, props, &SidebarWidgetSpec::of(kind))
                        else {
                            panic!("{kind:?} has no fixed length");
                        };
                        let slot = egui::Rect::from_min_size(
                            ui.max_rect().min,
                            egui::vec2(WIDTH, declared.value()),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt(kind.id())
                                .max_rect(slot)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        let mut sink = crate::view::DrawSink::default();
                        kind.draw(
                            &mut child,
                            props,
                            &SidebarWidgetSpec::of(kind),
                            WidgetPlace::LONE,
                            &mut sink,
                        );
                        measured = (declared.value(), child.min_rect().height());
                    })
            });
        })
        .textures_delta
        .clear();
    }
    measured
}

#[test]
fn fixed_widgets_fill_exactly_the_length_they_declare() {
    // egui는 길이를 1/32pt 단위로 맞춘다. 그 절반 안에서 같으면 자리와 내용이 같은 격자에 놓인다.
    const TOLERANCE: f32 = 1.0 / 64.0;
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(2);
    let preview = summary(true);

    for zoom in ZOOMS {
        let theme = theme(zoom);
        let ctx = context(&theme);
        let props = props(&theme, &kb, &list, &preview, None);
        for kind in [
            BayWidget::Header,
            BayWidget::Notifications,
            BayWidget::Toolbar,
        ] {
            let (declared, used) = declared_and_used(&ctx, kind, &props);
            assert!(
                (declared - used).abs() < TOLERANCE,
                "{kind:?} at zoom {zoom}: declared {declared}, used {used}"
            );
        }
    }
}

/// 위젯 길이는 상태에 따라 바뀌지 않는다. 미리보기 줄이 없는 요약은 같은 자리의 위에 서고 자리를 넘지 않는다.
#[test]
fn the_notification_widget_keeps_one_length_whatever_it_shows() {
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(1);
    let plain = summary(false);
    let preview = summary(true);

    for zoom in ZOOMS {
        let theme = theme(zoom);
        let ctx = context(&theme);
        let (with_preview, used_by_preview) = declared_and_used(
            &ctx,
            BayWidget::Notifications,
            &props(&theme, &kb, &list, &preview, None),
        );
        let (without, used_by_plain) = declared_and_used(
            &ctx,
            BayWidget::Notifications,
            &props(&theme, &kb, &list, &plain, None),
        );
        assert_eq!(with_preview, without, "zoom {zoom}");
        assert!(
            0.0 < used_by_plain && used_by_plain < used_by_preview,
            "zoom {zoom}: plain {used_by_plain}, preview {used_by_preview}"
        );
    }
}

// ── 입력 경로 ──

#[test]
fn clicks_reach_the_widgets_and_carry_the_clicked_rect() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(2);
    let plain = summary(false);
    let props = props(&theme, &kb, &list, &plain, None);
    const HEIGHT: f32 = 600.0;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let still = frame(&ctx, &props, HEIGHT, Vec::new());
    let inside = |label: &str| still.text_pos(label) + egui::vec2(2.0, 2.0);
    let primary = egui::PointerButton::Primary;

    // 로고·사이 여백·글자는 모두 같은 버튼이다.
    let text = still.text_pos("tasty");
    let gap = theme.spacing_sm.value();
    for dx in [
        -gap - theme.sidebar_logo_size.value() / 2.0,
        -gap / 2.0,
        gap,
    ] {
        let at = text + egui::vec2(dx, theme.sidebar_wordmark_font_size.value() / 2.0);
        let drawn = click(&ctx, &props, HEIGHT, at, primary);
        assert!(
            matches!(drawn.actions.as_slice(), [SidebarFullAction::About]),
            "{at:?} {:?}",
            drawn.actions
        );
    }

    let pos = inside("Tools");
    let drawn = click(&ctx, &props, HEIGHT, pos, primary);
    let [SidebarFullAction::ToolsClicked(rect, _)] = drawn.actions.as_slice() else {
        panic!("tools click gave {:?}", drawn.actions);
    };
    assert!(rect.contains(pos), "{rect:?} does not hold {pos:?}");
    assert_eq!(rect.width(), WIDTH);

    let drawn = click(&ctx, &props, HEIGHT, inside("Plugins"), primary);
    assert!(matches!(
        drawn.actions.as_slice(),
        [SidebarFullAction::Plugins]
    ));

    let drawn = click(&ctx, &props, HEIGHT, inside("Accounts"), primary);
    assert!(matches!(
        drawn.actions.as_slice(),
        [SidebarFullAction::Accounts]
    ));

    let drawn = click(&ctx, &props, HEIGHT, inside("Settings"), primary);
    assert!(matches!(
        drawn.actions.as_slice(),
        [SidebarFullAction::Settings]
    ));

    let pos = inside("Notifications");
    let drawn = click(&ctx, &props, HEIGHT, pos, primary);
    let [SidebarFullAction::NotificationsClicked(rect)] = drawn.actions.as_slice() else {
        panic!("summary click gave {:?}", drawn.actions);
    };
    assert!(rect.contains(pos), "{rect:?} does not hold {pos:?}");

    let drawn = click(&ctx, &props, HEIGHT, inside("ws-1"), primary);
    assert!(
        drawn
            .actions
            .iter()
            .any(|action| matches!(action, SidebarFullAction::WorkspaceClicked(1))),
        "{:?}",
        drawn.actions
    );

    // 목록 아래 빈 배경의 우클릭.
    let empty = egui::pos2(WIDTH / 2.0, 300.0);
    let drawn = click(&ctx, &props, HEIGHT, empty, egui::PointerButton::Secondary);
    assert!(
        matches!(
            drawn.actions.as_slice(),
            [SidebarFullAction::BackgroundContextMenu { .. }]
        ),
        "{:?}",
        drawn.actions
    );
}

#[test]
fn buttons_take_resize_priority_and_the_empty_background_does_not() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(1);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    const HEIGHT: f32 = 600.0;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let still = frame(&ctx, &props, HEIGHT, Vec::new());

    let hover = |pos: egui::Pos2| {
        drop(frame(&ctx, &props, HEIGHT, moved(pos)));
        frame(&ctx, &props, HEIGHT, moved(pos)).resize_priority_hovered
    };
    assert!(hover(still.text_pos("Tools") + egui::vec2(2.0, 2.0)));
    assert!(hover(still.text_pos("ws-0") + egui::vec2(2.0, 2.0)));
    assert!(!hover(egui::pos2(WIDTH / 2.0, 300.0)));
}

#[test]
fn the_wheel_scrolls_the_workspace_list_and_leaves_the_toolbar_in_place() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(60);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    const HEIGHT: f32 = 500.0;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let before = frame(&ctx, &props, HEIGHT, Vec::new());

    wheel(&ctx, &props, HEIGHT, egui::pos2(WIDTH / 2.0, 200.0), -150.0);
    let after = frame(&ctx, &props, HEIGHT, Vec::new());

    assert!(after.text_pos(MOVED_ROW).y < before.text_pos(MOVED_ROW).y - 100.0);
    assert_eq!(after.text_pos("Tools").y, before.text_pos("Tools").y);
    assert_eq!(after.text_pos("Settings").y, before.text_pos("Settings").y);
}

// ── 넘침 ──

/// 스크롤 전후 모두 목록 뷰포트 안에 남는 행. 뷰포트 밖의 행은 그려지지 않는다.
const MOVED_ROW: &str = "ws-8";

/// 고정 위젯의 길이를 모두 더한 값보다 낮은 창.
const SHORT: f32 = 90.0;

#[test]
fn a_bay_shorter_than_its_fixed_widgets_scrolls_to_the_last_one() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(3);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    drop(frame(&ctx, &props, SHORT, Vec::new()));
    let before = frame(&ctx, &props, SHORT, Vec::new());
    // 설정 버튼은 창 아래로 밀려 있고 목록은 자리를 받지 못한다.
    assert!(before.text_pos("Settings").y > SHORT);
    assert!(!before.paints("ws-0"));

    wheel(&ctx, &props, SHORT, egui::pos2(WIDTH / 2.0, 40.0), -400.0);
    let after = frame(&ctx, &props, SHORT, Vec::new());
    let settings = after.text_pos("Settings");
    assert!(settings.y < SHORT, "settings label at {settings:?}");

    let drawn = click(
        &ctx,
        &props,
        SHORT,
        settings + egui::vec2(2.0, 2.0),
        egui::PointerButton::Primary,
    );
    assert!(
        matches!(drawn.actions.as_slice(), [SidebarFullAction::Settings]),
        "{:?}",
        drawn.actions
    );
}

/// 넘쳐 스크롤하는 사이드바의 스크롤 트랙(창 가장자리 쪽 세로 스크롤바) 위 포인터는 가로 바 트랙처럼 위젯 우선권을
/// 남겨 창이 리사이즈 누름을 양보한다. 넘치지 않는 사이드바의 같은 자리는 빈 바탕이라 남기지 않는다.
#[test]
fn the_scroll_track_of_an_overflowing_sidebar_takes_resize_priority() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(3);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    let hover = |height: f32, pos: egui::Pos2| {
        drop(frame(&ctx, &props, height, moved(pos)));
        frame(&ctx, &props, height, moved(pos)).resize_priority_hovered
    };
    // 스크롤바는 사이드바 오른쪽 끝에 선다. 그 안쪽 1px의 세로 가운데.
    let track = |height: f32| egui::pos2(WIDTH - 1.0, height / 2.0);
    drop(frame(&ctx, &props, SHORT, Vec::new()));
    assert!(hover(SHORT, track(SHORT)));
    const TALL: f32 = 600.0;
    drop(frame(&ctx, &props, TALL, Vec::new()));
    assert!(!hover(TALL, egui::pos2(WIDTH - 1.0, 300.0)));
}

#[test]
fn the_list_keeps_its_scroll_position_across_an_overflow() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(60);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    const HEIGHT: f32 = 500.0;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let top = frame(&ctx, &props, HEIGHT, Vec::new())
        .text_pos(MOVED_ROW)
        .y;
    wheel(&ctx, &props, HEIGHT, egui::pos2(WIDTH / 2.0, 200.0), -150.0);
    let scrolled = frame(&ctx, &props, HEIGHT, Vec::new())
        .text_pos(MOVED_ROW)
        .y;
    assert!(scrolled < top - 100.0);

    for _ in 0..3 {
        drop(frame(&ctx, &props, SHORT, Vec::new()));
    }
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let back = frame(&ctx, &props, HEIGHT, Vec::new())
        .text_pos(MOVED_ROW)
        .y;

    assert_eq!(back, scrolled);
}

#[test]
fn a_drag_released_while_the_list_has_no_room_still_ends() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(3);
    let drag = DragSnapshot {
        ws_idx: 1,
        current_y: 40.0,
    };
    let props = props(&theme, &kb, &list, &NO_UNREAD, Some(drag));
    drop(frame(&ctx, &props, SHORT, Vec::new()));
    let drawn = frame(&ctx, &props, SHORT, Vec::new());

    assert!(
        matches!(
            drawn.actions.as_slice(),
            [SidebarFullAction::DragReleased {
                drop_target: None,
                target_category: None
            }]
        ),
        "{:?}",
        drawn.actions
    );
}

/// 접기 버튼은 그린 패스에 자기 사각형을 `SidebarAnchor::Collapse`로 남긴다. 다시 여는 탭이 이 높이에 선다.
/// 앵커는 그린 패스 안에서만 읽힌다. 그 자리를 누르면 접기 동작이 나온다. 그리지 않은 패스에는 앵커가 없다.
#[test]
fn the_collapse_button_leaves_its_anchor_where_it_is_painted() {
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(2);
    for zoom in ZOOMS {
        let theme = theme(zoom);
        let ctx = context(&theme);
        let props = props(&theme, &kb, &list, &NO_UNREAD, None);
        let mut anchor = None;
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(WIDTH, 600.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            drop(draw_full_sidebar_view(
                                ui,
                                &props,
                                tasty_bay_layout::BaySide::Left,
                            ))
                        })
                });
                anchor = crate::SidebarAnchor::Collapse.rect(ctx);
            },
        )
        .textures_delta
        .clear();
        let rect = anchor.expect("the collapse button was painted");
        assert!(rect.right() <= WIDTH && rect.top() >= 0.0, "{rect:?}");

        let drawn = click(
            &ctx,
            &props,
            600.0,
            rect.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            drawn
                .actions
                .iter()
                .any(|a| matches!(a, SidebarFullAction::Collapse)),
            "zoom {zoom}: {:?}",
            drawn.actions
        );

        let mut unpainted = Some(egui::Rect::NOTHING);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            unpainted = crate::SidebarAnchor::Collapse.rect(ctx);
        })
        .textures_delta
        .clear();
        assert_eq!(unpainted, None);
    }
}

/// 숨긴 사이드바는 아무것도 그리지 않는 패스로 대신한다(앱은 숨긴 동안 패널을 등록하지 않는다).
fn hidden_passes(ctx: &egui::Context) {
    for _ in 0..3 {
        ctx.run_pass(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
    }
}

/// 숨기고 다시 열어도 목록 스크롤 위치는 그대로다.
#[test]
fn hiding_and_reopening_keeps_the_list_scroll() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(60);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    const HEIGHT: f32 = 500.0;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    wheel(&ctx, &props, HEIGHT, egui::pos2(WIDTH / 2.0, 200.0), -150.0);
    let scrolled = frame(&ctx, &props, HEIGHT, Vec::new())
        .text_pos(MOVED_ROW)
        .y;

    hidden_passes(&ctx);
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let reopened = frame(&ctx, &props, HEIGHT, Vec::new());
    assert_eq!(reopened.text_pos(MOVED_ROW).y, scrolled);
}

/// 숨긴 동안 활성 워크스페이스가 바뀌면 다시 열 때 그 행이 보이게 스크롤한다(마지막으로 그린 활성과 다르므로).
#[test]
fn switching_while_hidden_scrolls_to_the_active_row_on_reopen() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    const HEIGHT: f32 = 500.0;
    let first = workspaces(60);
    let props_first = props(&theme, &kb, &first, &NO_UNREAD, None);
    drop(frame(&ctx, &props_first, HEIGHT, Vec::new()));
    assert!(!frame(&ctx, &props_first, HEIGHT, Vec::new()).paints("ws-50"));

    hidden_passes(&ctx);
    let switched: Vec<_> = (0..60)
        .map(|i| workspace(&format!("ws-{i}"), i == 50))
        .collect();
    let props_switched = props(&theme, &kb, &switched, &NO_UNREAD, None);
    for _ in 0..40 {
        drop(frame(&ctx, &props_switched, HEIGHT, Vec::new()));
    }
    let row = frame(&ctx, &props_switched, HEIGHT, Vec::new()).text_pos("ws-50");
    assert!(row.y > 0.0 && row.y < HEIGHT, "ws-50 at {row:?}");
}

// ── 작업 영역 쪽 방향 ──

/// 접기 글리프는 사이드바가 접히는 창 변을 가리킨다. 오른쪽 변의 사이드바(작업 영역이 왼쪽)는 `chevronsRight`다.
#[test]
fn the_collapse_glyph_points_at_the_work_area() {
    use crate::view::WorkAreaSide;
    assert_eq!(
        WorkAreaSide::Left.collapse_glyph().uri,
        tasty_icons::CHEVRONS_RIGHT.uri
    );
    assert_eq!(
        WorkAreaSide::Right.collapse_glyph().uri,
        tasty_icons::CHEVRONS_LEFT.uri
    );
    assert_eq!(
        WorkAreaSide::Left.tooltip_placement(),
        tasty_ui_widgets::TooltipPlacement::Left
    );
    assert_eq!(
        WorkAreaSide::Right.tooltip_placement(),
        tasty_ui_widgets::TooltipPlacement::Right
    );
}

/// 네 변 모두 작업 영역 쪽을 하나씩 명시적으로 정한다. 상단바는 아래(툴팁 아래, 접기 `chevronUp`), 하단바는 위(툴팁 위,
/// 접기 `chevronDown`)다.
#[test]
fn every_edge_faces_its_own_work_area_side() {
    use crate::view::WorkAreaSide;
    use tasty_bay_layout::BaySide;
    use tasty_ui_widgets::TooltipPlacement;
    let cases = [
        (
            BaySide::Left,
            WorkAreaSide::Right,
            TooltipPlacement::Right,
            tasty_icons::CHEVRONS_LEFT,
        ),
        (
            BaySide::Right,
            WorkAreaSide::Left,
            TooltipPlacement::Left,
            tasty_icons::CHEVRONS_RIGHT,
        ),
        (
            BaySide::Top,
            WorkAreaSide::Below,
            TooltipPlacement::Bottom,
            tasty_icons::CHEVRON_UP,
        ),
        (
            BaySide::Bottom,
            WorkAreaSide::Above,
            TooltipPlacement::Top,
            tasty_icons::CHEVRON_DOWN,
        ),
    ];
    for (side, work_area, placement, glyph) in cases {
        assert_eq!(WorkAreaSide::facing(side), work_area, "{side:?}");
        assert_eq!(work_area.tooltip_placement(), placement, "{side:?}");
        assert_eq!(work_area.collapse_glyph().uri, glyph.uri, "{side:?}");
    }
}

/// 같은 폭이면 작업 영역 방향과 관계없이 위젯의 순서와 사각형이 같다. 오른쪽 변의 사이드바는 x만 다르다.
#[test]
fn both_directions_lay_out_the_same_widgets() {
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(3);
    let theme = theme(1.0);
    let anchors = |work_area, side, x: f32| {
        let ctx = context(&theme);
        let props = SidebarFullProps {
            work_area,
            widgets: &crate::DEFAULT_STACK,
            ..props(&theme, &kb, &list, &NO_UNREAD, None)
        };
        let mut rects = Vec::new();
        for _ in 0..2 {
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let slot = egui::Rect::from_min_size(
                                    egui::pos2(x, 0.0),
                                    egui::vec2(WIDTH, 600.0),
                                );
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                                drop(draw_full_sidebar_view(&mut child, &props, side));
                            })
                    });
                    rects = [
                        crate::SidebarAnchor::Collapse,
                        crate::SidebarAnchor::Workspaces,
                        crate::SidebarAnchor::Tools,
                        crate::SidebarAnchor::Plugins,
                        crate::SidebarAnchor::Settings,
                    ]
                    .map(|a| a.rect(ctx).expect("painted"))
                    .to_vec();
                },
            )
            .textures_delta
            .clear();
        }
        rects
    };
    let left = anchors(
        crate::view::WorkAreaSide::Right,
        tasty_bay_layout::BaySide::Left,
        0.0,
    );
    let right = anchors(
        crate::view::WorkAreaSide::Left,
        tasty_bay_layout::BaySide::Right,
        800.0 - WIDTH,
    );
    for (l, r) in left.iter().zip(&right) {
        assert_eq!(*r, l.translate(egui::vec2(800.0 - WIDTH, 0.0)));
    }
}

/// 접기 버튼과 알림 요약의 툴팁은 작업 영역 쪽에 뜨고 보인 툴팁 사각형이 결과에 실린다. 작업 영역이 왼쪽(오른쪽 변의
/// 사이드바)이면 항목 왼쪽, 오른쪽(왼쪽 변의 사이드바)이면 항목 오른쪽이다.
#[test]
fn tooltips_open_on_the_items_side_toward_the_work_area() {
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(2);
    let theme = theme(1.0);
    let summary = summary(false);
    let delay = theme.tooltip_delay().to_secs_f64();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let hover = |work_area: crate::view::WorkAreaSide,
                 target: &dyn Fn(&egui::Context) -> egui::Rect| {
        let (side, x) = match work_area {
            crate::view::WorkAreaSide::Left => (tasty_bay_layout::BaySide::Right, 800.0 - WIDTH),
            crate::view::WorkAreaSide::Right => (tasty_bay_layout::BaySide::Left, 0.0),
            other => unreachable!("a sidebar faces left or right, not {other:?}"),
        };
        let slot = egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(WIDTH, 600.0));
        let ctx = context(&theme);
        let props = SidebarFullProps {
            work_area,
            widgets: &crate::DEFAULT_STACK,
            ..props(&theme, &kb, &list, &summary, None)
        };
        let mut tips = Vec::new();
        let mut at: Option<egui::Rect> = None;
        let mut seen = None;
        for step in 0..8 {
            let events = at
                .map(|p| vec![egui::Event::PointerMoved(p.center())])
                .unwrap_or_default();
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(f64::from(step) * delay),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                                tips = draw_full_sidebar_view(&mut child, &props, side).tooltips;
                            })
                    });
                    // 앵커는 그린 패스 안에서만 읽힌다.
                    seen = Some(target(ctx));
                },
            )
            .textures_delta
            .clear();
            at = at.or(seen);
        }
        (tips, seen.expect("painted"))
    };
    let collapse =
        |ctx: &egui::Context| crate::SidebarAnchor::Collapse.rect(ctx).expect("collapse");
    let (tips, button) = hover(crate::view::WorkAreaSide::Left, &collapse);
    assert_eq!(tips.len(), 1, "{tips:?}");
    assert!(tips[0].right() <= button.left(), "{tips:?} {button:?}");
    let (tips, button) = hover(crate::view::WorkAreaSide::Right, &collapse);
    assert_eq!(tips.len(), 1, "{tips:?}");
    assert!(tips[0].left() >= button.right(), "{tips:?} {button:?}");

    // 알림 요약은 워크스페이스 위젯과 도구 모음 사이의 블록이다.
    let summary_rect = |ctx: &egui::Context| {
        let list = crate::SidebarAnchor::Workspaces
            .rect(ctx)
            .expect("workspaces");
        let tools = crate::SidebarAnchor::Tools.rect(ctx).expect("tools");
        let y = (list.bottom() + tools.top()) / 2.0;
        egui::Rect::from_min_max(
            egui::pos2(tools.left(), y - 2.0),
            egui::pos2(tools.right(), y + 2.0),
        )
    };
    let (tips, near) = hover(crate::view::WorkAreaSide::Left, &summary_rect);
    assert_eq!(tips.len(), 1, "{tips:?}");
    assert!(tips[0].right() <= near.left(), "{tips:?} {near:?}");
    let (tips, near) = hover(crate::view::WorkAreaSide::Right, &summary_rect);
    assert_eq!(tips.len(), 1, "{tips:?}");
    assert!(tips[0].left() >= near.right(), "{tips:?} {near:?}");
}

/// 행 안 작은 표시(숫자 칸)의 툴팁은 두 변 모두 표시 위 `space-xs`에 오른쪽 변을 표시에 맞춰 뜨고, 그 위에서는 행
/// 툴팁이 겹쳐 뜨지 않는다(툴팁이 하나다). 행 툴팁은 일반 행과 로딩 중인 행(로딩 줄 포함) 모두 작업 영역 쪽에 뜬다.
/// 보인 툴팁 사각형은 결과에 실린다.
#[test]
fn a_mark_tooltip_stands_above_its_mark_and_every_row_tooltip_faces_the_work_area() {
    use crate::view::WorkAreaSide;
    let kb = tasty_settings::KeybindingSettings::default();
    let theme = theme(1.0);
    let delay = theme.tooltip_delay().to_secs_f64();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
    let card = crate::SidebarScope::MAIN.card_id(1);
    let hover = |list: &[WorkspaceEntryView], work_area: WorkAreaSide, zone: egui::Id| {
        let (side, x) = match work_area {
            WorkAreaSide::Left => (tasty_bay_layout::BaySide::Right, 1000.0 - WIDTH),
            WorkAreaSide::Right => (tasty_bay_layout::BaySide::Left, 300.0),
            other => unreachable!("a sidebar faces left or right, not {other:?}"),
        };
        let slot = egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(WIDTH, 600.0));
        let ctx = context(&theme);
        let props = SidebarFullProps {
            work_area,
            widgets: &crate::DEFAULT_STACK,
            ..props(&theme, &kb, list, &NO_UNREAD, None)
        };
        let mut tips = Vec::new();
        let mut at: Option<egui::Rect> = None;
        for step in 0..8 {
            let events = at
                .map(|r| vec![egui::Event::PointerMoved(r.center())])
                .unwrap_or_default();
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(f64::from(step) * delay),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                                tips = draw_full_sidebar_view(&mut child, &props, side).tooltips;
                            })
                    });
                },
            )
            .textures_delta
            .clear();
            at = at.or_else(|| ctx.read_response(zone).map(|r| r.rect));
        }
        (tips, at.expect("the zone is registered"))
    };
    for work_area in [WorkAreaSide::Left, WorkAreaSide::Right] {
        let busy = [WorkspaceEntryView {
            busy_count: 3,
            id: 1,
            ..workspace("busy", false)
        }];
        let refused = [WorkspaceEntryView {
            attach_refusal: Some("host refused".into()),
            id: 1,
            ..workspace("refused", false)
        }];
        let (tips, mark) = hover(&refused, work_area, card.with("refusal"));
        assert_eq!(tips.len(), 1, "{work_area:?} {tips:?}");
        assert!(
            (tips[0].right() - mark.right()).abs() < 0.5,
            "{tips:?} {mark:?}"
        );
        assert!(
            (tips[0].bottom() - (mark.top() - theme.spacing_xs.value())).abs() < 0.5,
            "{tips:?} {mark:?}"
        );
        let (tips, mark) = hover(&busy, work_area, card.with("running_count"));
        assert_eq!(tips.len(), 1, "{work_area:?} {tips:?}");
        assert!(
            (tips[0].right() - mark.right()).abs() < 0.5,
            "{work_area:?} {tips:?} {mark:?}"
        );
        assert!(
            (tips[0].bottom() - (mark.top() - theme.spacing_xs.value())).abs() < 0.5,
            "{work_area:?} {tips:?} {mark:?}"
        );

        let loading = [WorkspaceEntryView {
            loading_since: Some(tasty_utils::test_wait::ago(std::time::Duration::from_secs(
                1,
            ))),
            id: 1,
            ..workspace("farm", false)
        }];
        let plain = [WorkspaceEntryView {
            id: 1,
            ..workspace("plain", false)
        }];
        for rows in [&plain[..], &loading[..]] {
            let (tips, row) = hover(rows, work_area, card);
            assert_eq!(tips.len(), 1, "{work_area:?} {} {tips:?}", rows[0].name);
            match work_area {
                WorkAreaSide::Left => assert!(tips[0].right() <= row.left(), "{tips:?} {row:?}"),
                WorkAreaSide::Right => assert!(tips[0].left() >= row.right(), "{tips:?} {row:?}"),
                other => unreachable!("a sidebar faces left or right, not {other:?}"),
            }
        }
    }
}

// ── 위젯 길이와 도구 모음 항목을 받은 목록 ──

/// `draw_with`로 그린 한 프레임의 결과와, 같은 패스에서 읽은 목록·접기·설정 항목의 자리.
struct DrawnWith {
    result: crate::SidebarFullDrawResult,
    workspaces: Option<egui::Rect>,
    collapse: Option<egui::Rect>,
    settings: Option<egui::Rect>,
}

/// `draw_with`로 한 프레임을 그린다. 자리 기록은 그 패스에만 유효하므로 패스 안에서 읽는다.
fn frame_with(
    ctx: &egui::Context,
    props: &SidebarFullProps<'_>,
    height: f32,
    lengths: &[Option<f32>],
    toolbar: Option<&[crate::ToolbarItemSpec<'_>]>,
    events: Vec<egui::Event>,
) -> DrawnWith {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(WIDTH, height),
        )),
        events,
        ..Default::default()
    };
    let mut drawn = None;
    ctx.run_pass(input, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    let result =
                        props.draw_with(ui, tasty_bay_layout::BaySide::Left, lengths, toolbar);
                    let at = |anchor: crate::SidebarAnchor| anchor.rect_in(ctx, props.scope);
                    drawn = Some(DrawnWith {
                        result,
                        workspaces: at(crate::SidebarAnchor::Workspaces),
                        collapse: at(crate::SidebarAnchor::Collapse),
                        settings: at(crate::SidebarAnchor::Settings),
                    });
                })
        });
    })
    .textures_delta
    .clear();
    drawn.expect("drawn")
}

/// 길이를 받은 위젯은 그 길이를 차지한다. 워크스페이스 목록에 바보다 긴 길이를 주면 채우기 대신 그 길이가 되어
/// 사이드바가 스크롤하고, 같은 높이에서 길이를 주지 않으면 스크롤하지 않는다.
#[test]
fn a_given_length_is_taken_and_a_longer_stack_scrolls() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(3);
    let props = props(&theme, &kb, &list, &NO_UNREAD, None);
    let height = 300.0;
    let lengths = [None, Some(400.0), None, None];
    drop(frame_with(&ctx, &props, height, &lengths, None, Vec::new()));
    let long = frame_with(&ctx, &props, height, &lengths, None, Vec::new());
    assert!(long.result.scrolls);
    let plain = frame_with(&ctx, &props, height, &[], None, Vec::new());
    assert!(!plain.result.scrolls);

    let short = [None, Some(60.0), None, None];
    drop(frame_with(&ctx, &props, height, &short, None, Vec::new()));
    let drawn = frame_with(&ctx, &props, height, &short, None, Vec::new());
    assert!(!drawn.result.scrolls);
    let slot = drawn.workspaces.expect("the list was drawn");
    assert!((slot.height() - 60.0).abs() <= 1.0, "{slot:?}");
}

fn item(
    action: crate::ItemAction,
    label: &'static str,
    icon_only: bool,
) -> crate::ToolbarItemSpec<'static> {
    crate::ToolbarItemSpec {
        action,
        icon: tasty_icons::SETTINGS,
        label,
        dropdown: false,
        count: 0,
        icon_only,
        look: None,
        unknown: false,
    }
}

/// 받은 항목 목록을 그린다. 아이콘만 있는 항목은 행 끝에서 `space-xs` 들인 sm IconButton이고, 누르면 Collapse
/// 동작이다. 고정 상태(`look`)를 준 행 항목은 포인터 없이도 그 바탕을 깐다.
#[test]
fn given_items_draw_an_icon_item_at_the_row_end_and_a_forced_look() {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(0);
    let mut props = props(&theme, &kb, &list, &NO_UNREAD, None);
    props.widgets = &[BayWidget::Toolbar];
    let items = [
        crate::ToolbarItemSpec {
            look: Some(crate::ItemLook::Hover),
            ..item(crate::ItemAction::Settings, "Settings", false)
        },
        item(crate::ItemAction::Collapse, "Collapse", true),
    ];
    let height = 200.0;
    drop(frame_with(
        &ctx,
        &props,
        height,
        &[],
        Some(&items),
        Vec::new(),
    ));
    let drawn = frame_with(&ctx, &props, height, &[], Some(&items), Vec::new());
    let collapse = drawn.collapse.expect("the icon item was drawn");
    assert!(
        (collapse.right() - (WIDTH - theme.spacing_xs.value())).abs() <= 0.5,
        "{collapse:?}"
    );
    let size = tasty_ui_widgets::ControlSize::Sm.height(&theme);
    assert!((collapse.width() - size).abs() <= 0.5, "{collapse:?}");

    let at = collapse.center();
    for events in [
        moved(at),
        moved(at),
        button(at, egui::PointerButton::Primary, true),
    ] {
        drop(frame_with(&ctx, &props, height, &[], Some(&items), events));
    }
    let released = frame_with(
        &ctx,
        &props,
        height,
        &[],
        Some(&items),
        button(at, egui::PointerButton::Primary, false),
    );
    assert!(
        matches!(
            released.result.actions.as_slice(),
            [SidebarFullAction::Collapse]
        ),
        "{:?}",
        released.result.actions
    );

    let settings = released.settings.expect("the row item was drawn");
    let mut output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, height),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        drop(props.draw_with(
                            ui,
                            tasty_bay_layout::BaySide::Left,
                            &[],
                            Some(&items),
                        ));
                    })
            });
        },
    );
    output.textures_delta.clear();
    let hover = theme.hover_overlay.to_egui_premultiplied();
    let washed = output.shapes.iter().any(|clipped| {
        fn walk(shape: &egui::Shape, rect: egui::Rect, fill: egui::Color32) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == fill && r.rect == rect,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| walk(s, rect, fill)),
                _ => false,
            }
        }
        walk(&clipped.shape, settings, hover)
    });
    assert!(washed, "the forced hover wash was not laid on {settings:?}");
}

// ── 누른 사이 앞 항목이 닫힌 클릭 ──

/// `before`에서 `widget`을 누르고, `after`를 그린 뒤 뗀다. 뗀 패스의 동작을 돌려준다.
fn click_across(
    before: &SidebarFullProps<'_>,
    after: &SidebarFullProps<'_>,
    widget: egui::Id,
    pressed: egui::PointerButton,
) -> Vec<SidebarFullAction> {
    const HEIGHT: f32 = 600.0;
    let ctx = context(before.theme);
    drop(frame(&ctx, before, HEIGHT, Vec::new()));
    let at = ctx.read_response(widget).expect("the widget").rect.center();
    drop(frame(&ctx, before, HEIGHT, moved(at)));
    drop(frame(&ctx, before, HEIGHT, button(at, pressed, true)));
    drop(frame(&ctx, after, HEIGHT, Vec::new()));
    frame(&ctx, after, HEIGHT, button(at, pressed, false)).actions
}

#[test]
fn a_card_click_stays_on_its_workspace_when_an_earlier_one_closes_while_pressed() {
    let theme = theme(1.0);
    let kb = tasty_settings::KeybindingSettings::default();
    let all = workspaces(3);
    let pressed = crate::SidebarScope::MAIN.card_id(all[1].id);
    let click = |after: &[WorkspaceEntryView], button| {
        click_across(
            &props(&theme, &kb, &all, &NO_UNREAD, None),
            &props(&theme, &kb, after, &NO_UNREAD, None),
            pressed,
            button,
        )
    };
    let closed = [all[0].clone(), all[2].clone()];
    let left = click(&all[1..], egui::PointerButton::Primary);
    assert!(
        matches!(left.as_slice(), [SidebarFullAction::WorkspaceClicked(0)]),
        "{left:?}"
    );
    let left = click(&closed, egui::PointerButton::Primary);
    assert!(left.is_empty(), "{left:?}");
    let right = click(&all[1..], egui::PointerButton::Secondary);
    assert!(
        matches!(
            right.as_slice(),
            [SidebarFullAction::WorkspaceContextMenu { ws_idx: 0, .. }]
        ),
        "{right:?}"
    );
    let right = click(&closed, egui::PointerButton::Secondary);
    assert!(right.is_empty(), "{right:?}");
}

#[test]
fn a_category_click_stays_on_its_category_when_an_earlier_one_goes_while_pressed() {
    let theme = theme(1.0);
    let kb = tasty_settings::KeybindingSettings::default();
    let all: Vec<_> = (1..=3)
        .map(|id| crate::CategorySectionView {
            id,
            label: format!("category {id}"),
            collapsed: false,
            entries: Vec::new(),
        })
        .collect();
    let with = |categories| SidebarFullProps {
        categories: Some(categories),
        ..props(&theme, &kb, &[], &NO_UNREAD, None)
    };
    let pressed = crate::SidebarScope::MAIN.category_header_id(2);
    let click = |after, button| click_across(&with(&all), &with(after), pressed, button);
    let closed = [all[0].clone(), all[2].clone()];
    let left = click(&all[1..], egui::PointerButton::Primary);
    assert!(
        matches!(
            left.as_slice(),
            [SidebarFullAction::CategoryHeaderToggle(2)]
        ),
        "{left:?}"
    );
    let left = click(&closed, egui::PointerButton::Primary);
    assert!(left.is_empty(), "{left:?}");
    let right = click(&all[1..], egui::PointerButton::Secondary);
    assert!(
        matches!(
            right.as_slice(),
            [SidebarFullAction::CategoryHeaderContextMenu { cat_id: 2, .. }]
        ),
        "{right:?}"
    );
    let right = click(&closed, egui::PointerButton::Secondary);
    assert!(right.is_empty(), "{right:?}");
}
