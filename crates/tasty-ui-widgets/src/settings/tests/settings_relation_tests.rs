use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::{SaveBlockedNotice, paint_relation_mark, relation_mark_width, save_blocked_notice};
use crate::controls::toggle::switch;
use crate::settings::settings_row::{RowLine, RowLineTone, SettingsRow};

fn latte() -> Theme {
    let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
    let (partial, is_light) = file.to_partial();
    let mut colors = tasty_themes::mocha_fallback_colors();
    colors.apply_partial(&partial);
    Theme::with_colors(colors, is_light.unwrap_or(true))
}

fn raw(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 600.0),
        )),
        ..Default::default()
    }
}

fn run(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    draw: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut draw = draw;
    {
        let mut output = ctx.run_pass(raw(events), |ctx| {
            ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| draw(ui)));
        });
        output.textures_delta.clear();
        output
    }
}

/// 그려진 글자 조각: (글, 색, 왼쪽 위).
fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Color32, egui::Pos2)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some(t),
            _ => None,
        })
        .flat_map(|t| {
            t.galley.job.sections.iter().map(move |s| {
                (
                    t.galley.job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned(),
                    s.format.color,
                    t.pos,
                )
            })
        })
        .collect()
}

const COL: LogicalPx = LogicalPx(160.0);

/// 규칙 줄은 `accent-danger-raised`, 덧붙이는 줄은 `text-secondary` 로 적은 순서대로 위에서 아래로,
/// 컨트롤 열에서 시작한다. 줄이 없으면 [`SettingsRow::show`] 와 같은 높이다.
#[test]
fn row_lines_sit_under_the_control_in_order_with_their_tone() {
    for th in [tasty_themes::mocha_fallback(), latte()] {
        let ctx = tasty_egui_theme::new_context();
        let lines = [
            RowLine {
                text: "first rule",
                tone: RowLineTone::Danger,
            },
            RowLine {
                text: "second rule",
                tone: RowLineTone::Danger,
            },
            RowLine {
                text: "changed outside",
                tone: RowLineTone::Secondary,
            },
        ];
        let mut row_left = 0.0;
        let mut on = true;
        let out = run(&ctx, vec![], |ui| {
            row_left = ui.min_rect().left();
            SettingsRow::new("Watch files").show_with_lines(ui, &th, COL, &lines, |ui| {
                switch(ui, &th, &mut on, None, true);
            });
        });
        let drawn = texts(&out);
        let find = |s: &str| {
            drawn
                .iter()
                .find(|t| t.0 == s)
                .cloned()
                .unwrap_or_else(|| panic!("{s} drawn: {drawn:?}"))
        };
        let (first, second, outside) = (
            find("first rule"),
            find("second rule"),
            find("changed outside"),
        );
        assert_eq!(first.1, th.accent_danger_raised().to_egui());
        assert_eq!(second.1, th.accent_danger_raised().to_egui());
        assert_eq!(outside.1, th.text_secondary().to_egui());
        assert!(
            first.2.y < second.2.y && second.2.y < outside.2.y,
            "{drawn:?}"
        );
        let control_x = row_left + COL.value() + th.settings_label_gap().value();
        for line in [&first, &second, &outside] {
            assert!(
                (line.2.x - control_x).abs() < 0.5,
                "{line:?} starts at the control column {control_x}"
            );
        }

        let height = |with: &[RowLine<'_>]| {
            let ctx = tasty_egui_theme::new_context();
            let mut h = 0.0;
            let mut on = true;
            run(&ctx, vec![], |ui| {
                let r = if with.is_empty() {
                    SettingsRow::new("Watch files").show(ui, &th, COL, |ui| {
                        switch(ui, &th, &mut on, None, true);
                    })
                } else {
                    SettingsRow::new("Watch files").show_with_lines(ui, &th, COL, with, |ui| {
                        switch(ui, &th, &mut on, None, true);
                    })
                };
                h = r.rect.height();
            });
            h
        };
        let bare = height(&[]);
        let mut none = 0.0;
        let mut on = true;
        run(&tasty_egui_theme::new_context(), vec![], |ui| {
            none = SettingsRow::new("Watch files")
                .show_with_lines(ui, &th, COL, &[], |ui| {
                    switch(ui, &th, &mut on, None, true);
                })
                .rect
                .height();
        });
        assert_eq!(none, bare, "no lines, same row as show()");
        assert!(height(&lines) > bare);
    }
}

fn notice<'a>(outside: Option<&'a str>, joiner: &'a str) -> SaveBlockedNotice<'a> {
    SaveBlockedNotice {
        message: "Not saved: 2 settings don't match their rules.",
        outside,
        joiner,
        show: "Show",
    }
}

/// 첫 문장은 `text-primary`, 창 밖 문장은 사이 글자와 함께 `text-secondary` 이고 Show 가 그 뒤에 있다.
/// 창 밖 문장이 없으면 첫 문장만 있다.
#[test]
fn the_notice_reads_the_count_then_the_outside_sentence_then_show() {
    for th in [tasty_themes::mocha_fallback(), latte()] {
        let ctx = tasty_egui_theme::new_context();
        let out = run(&ctx, vec![], |ui| {
            save_blocked_notice(ui, &th, &notice(Some("Changed outside."), " "));
        });
        let drawn = texts(&out);
        let at = |s: &str| {
            drawn
                .iter()
                .position(|t| t.0 == s)
                .unwrap_or_else(|| panic!("{s}: {drawn:?}"))
        };
        let message = &drawn[at("Not saved: 2 settings don't match their rules.")];
        assert_eq!(message.1, th.text_primary().to_egui());
        // 사이 글자는 창 밖 문장과 모양이 같아 egui가 한 구간으로 합친다.
        assert_eq!(
            drawn[at(" Changed outside.")].1,
            th.text_secondary().to_egui()
        );
        assert!(
            drawn[at("Show")].2.x > message.2.x,
            "Show after the text: {drawn:?}"
        );

        let out = run(&tasty_egui_theme::new_context(), vec![], |ui| {
            save_blocked_notice(ui, &th, &notice(None, " "));
        });
        let drawn = texts(&out);
        assert!(
            drawn
                .iter()
                .all(|t| !t.0.contains("Changed outside.") && t.0 != " "),
            "{drawn:?}"
        );
        let out = run(&tasty_egui_theme::new_context(), vec![], |ui| {
            save_blocked_notice(ui, &th, &notice(Some("外部。"), ""));
        });
        let drawn = texts(&out);
        assert!(
            drawn.iter().any(|t| t.0 == "外部。"),
            "ja·zh-Hans join with nothing: {drawn:?}"
        );
    }
}

/// Show 를 누르면 참을 돌려준다. 알림의 다른 자리를 누르면 거짓이다.
#[test]
fn pressing_show_is_reported_once() {
    let th = tasty_themes::mocha_fallback();
    let ctx = tasty_egui_theme::new_context();
    let mut show_pos = egui::Pos2::ZERO;
    let mut text_pos = egui::Pos2::ZERO;
    let out = run(&ctx, vec![], |ui| {
        save_blocked_notice(ui, &th, &notice(None, " "));
    });
    for t in texts(&out) {
        if t.0 == "Show" {
            show_pos = t.2 + egui::vec2(2.0, 2.0);
        } else if t.0.starts_with("Not saved") {
            text_pos = t.2 + egui::vec2(2.0, 2.0);
        }
    }
    let press = |ctx: &egui::Context, pos: egui::Pos2| {
        let mut clicked = Vec::new();
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            run(ctx, events, |ui| {
                clicked.push(save_blocked_notice(ui, &th, &notice(None, " ")));
            });
        }
        clicked
    };
    assert_eq!(press(&ctx, text_pos), [false, false]);
    assert_eq!(press(&ctx, show_pos), [false, true]);
}

/// 표지는 L1 탭 라벨 뒤 `space-xs` 와 `icon-size-xs` 만큼이다. 그리는 자리에 도움말이 걸린다.
#[test]
fn the_mark_takes_the_gap_and_the_icon_and_names_itself_on_hover() {
    let th = tasty_themes::mocha_fallback();
    assert_eq!(
        relation_mark_width(&th),
        th.spacing_xs.value() + th.icon_glyph_size_xs.value()
    );
    let ctx = tasty_egui_theme::new_context();
    let rect = egui::Rect::from_min_size(
        egui::pos2(40.0, 40.0),
        egui::Vec2::splat(th.icon_glyph_size_xs.value()),
    );
    let id = egui::Id::unique("mark");
    let mut hovered = false;
    for _ in 0..2 {
        run(&ctx, vec![egui::Event::PointerMoved(rect.center())], |ui| {
            paint_relation_mark(
                ui,
                &th,
                id,
                rect,
                false,
                "Settings here don't match their rules",
            );
            hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
        });
    }
    assert!(hovered, "the mark's own area answers hover");
}
