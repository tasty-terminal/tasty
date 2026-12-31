use super::*;

fn row(id: &'static str, mark: SetupPluginMark) -> SetupPluginRow<'static> {
    SetupPluginRow {
        id,
        name: id,
        id_only: false,
        version: "1.0.0",
        tag: Some("Certified"),
        detail: "detail",
        warning: None,
        mark,
    }
}

/// 두 행을 그리고 `n`번째 행의 표식 자리를 누른 결과.
fn press_mark(rows: &[SetupPluginRow<'_>], n: usize) -> Option<SetupPluginsAction> {
    let theme = tasty_themes::mocha_fallback();
    let ctx = tasty_egui_theme::new_context();
    let mut origin = egui::Pos2::ZERO;
    let mut height = 0.0;
    let mut pass = |events| {
        let mut action = None;
        let raw = egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(560.0, 480.0))),
            ..Default::default()
        };
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    origin = ui.cursor().min;
                    let view = SetupPluginsView {
                        content: SetupPluginsContent::List { all: None, rows },
                        needs_confirm: None,
                        result: None,
                    };
                    let shown = ui.scope(|ui| setup_plugins(ui, &theme, &view));
                    height = shown.response.rect.height();
                    action = shown.inner;
                });
            });
        })
        .textures_delta
        .clear();
        (origin, height, action)
    };
    pass(Vec::new());
    let (origin, height, _) = pass(Vec::new());
    let row_h = height / rows.len() as f32;
    let at = pos2(
        origin.x + theme.icon_glyph_size_md.value() * 0.5,
        origin.y + row_h * n as f32 + theme.setup_gap().value() + 10.0,
    );
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    pass(vec![egui::Event::PointerMoved(at), button(true)]);
    pass(vec![button(false)]).2
}

#[test]
fn a_choice_toggles_and_a_bundled_row_cannot_be_cleared() {
    let rows = [
        row(
            "choice",
            SetupPluginMark::Choice {
                checked: false,
                enabled: true,
            },
        ),
        row("bundled", SetupPluginMark::Fixed),
    ];
    assert_eq!(
        press_mark(&rows, 0),
        Some(SetupPluginsAction::Select("choice".into(), true))
    );
    assert_eq!(press_mark(&rows, 1), None);
}

/// 표식을 그려도 다음 행의 자리가 당겨지지 않는다. 표식이 없는 행과 높이가 같다.
#[test]
fn a_mark_does_not_pull_the_next_row_up() {
    let theme = tasty_themes::mocha_fallback();
    let height = |mark| {
        let mut height = 0.0;
        tasty_egui_theme::new_context()
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let rows = [row("one", mark), row("two", mark)];
                        let view = SetupPluginsView {
                            content: SetupPluginsContent::List {
                                all: None,
                                rows: &rows,
                            },
                            needs_confirm: None,
                            result: None,
                        };
                        let shown = ui.scope(|ui| setup_plugins(ui, &theme, &view));
                        height = shown.response.rect.height();
                    });
                });
            })
            .textures_delta
            .clear();
        height
    };
    let bare = height(SetupPluginMark::None);
    for mark in [
        SetupPluginMark::Fixed,
        SetupPluginMark::Running,
        SetupPluginMark::Done,
        SetupPluginMark::LeftOut,
    ] {
        assert!((height(mark) - bare).abs() < 0.5, "{mark:?}");
    }
}

/// 버전을 모르는 행은 버전 자리와 그 간격을 두지 않는다.
#[test]
fn a_row_without_a_version_draws_only_its_name() {
    let theme = tasty_themes::mocha_fallback();
    let texts = |version| {
        let mut out = tasty_egui_theme::new_context().run_pass(Default::default(), |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let mut row = row("one", SetupPluginMark::Done);
                    (row.version, row.tag, row.detail) = (version, None, "");
                    name_line(ui, &theme, &row, false);
                });
            });
        });
        out.textures_delta.clear();
        let is_text = |it: &&egui::epaint::ClippedShape| matches!(it.shape, egui::Shape::Text(_));
        out.shapes.iter().filter(is_text).count()
    };
    assert_eq!((texts("1.0.0"), texts("")), (2, 1));
}

fn painted_text(content: SetupPluginsContent<'_>) -> Vec<String> {
    let theme = tasty_themes::mocha_fallback();
    let view = SetupPluginsView {
        content,
        needs_confirm: None,
        result: None,
    };
    let ctx = tasty_egui_theme::new_context();
    egui_extras::install_image_loaders(&ctx);
    tasty_icons::install_texture_loader(&ctx);
    let mut out = ctx.run_pass(Default::default(), |ctx| {
        ctx.root_ui(|root| {
            egui::CentralPanel::default().show(root, |ui| {
                setup_plugins(ui, &theme, &view);
            });
        });
    });
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn id_only_rows_show_the_version_and_only_a_failure_as_detail() {
    let texts = |mark| {
        let rows = [SetupPluginRow {
            id_only: true,
            name: "unused",
            warning: Some("warning"),
            ..row("com.tasty.codex", mark)
        }];
        painted_text(SetupPluginsContent::List {
            all: None,
            rows: &rows,
        })
    };
    assert_eq!(
        texts(SetupPluginMark::Running),
        ["com.tasty.codex", "1.0.0"]
    );
    assert_eq!(
        texts(SetupPluginMark::LeftOut),
        ["com.tasty.codex", "1.0.0", "detail"]
    );
}

#[test]
fn the_get_all_note_is_only_shown_with_its_button() {
    let texts = |get_all| {
        painted_text(SetupPluginsContent::Closed {
            intro: "intro",
            show: "show",
            get_all,
        })
    };
    assert_eq!(texts(None), ["intro", "show"]);
    let get_all = SetupGetAll {
        label: "all",
        note: "note",
    };
    assert_eq!(texts(Some(get_all)), ["intro", "note", "show", "all"]);
}
