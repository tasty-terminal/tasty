//! 줄을 바꾸는 배치에서 남은 폭이 모자라면 KeyRecorder가 슬롯과 버튼째 다음 줄로 간다(정본 서브 이벤트 줄의
//! `flex-wrap`). 오른쪽으로 넘치지 않는다.
use egui::{Pos2, RawInput, Rect, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    KbRecordSlot, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, SubEventKey,
    SubEventRowView, kb_record_slot_sized, key_recorder, sub_event_row,
};

const ZOOMS: [f32; 3] = [1.0, 1.2, 2.0];

const LABELS: KeyRecorderLabels<'static> = KeyRecorderLabels {
    empty: "None",
    recording: "Press a key...",
    clear: "Clear",
    cancel: "Cancel",
    tooltip: "",
};

const STATES: [KeyRecorderState<'static>; 5] = [
    KeyRecorderState::Empty,
    KeyRecorderState::Recording,
    KeyRecorderState::Set("Escape"),
    KeyRecorderState::Invalid("ctrl+nokey"),
    KeyRecorderState::Disabled("Escape"),
];

/// 그린 결과. `frame`은 내용이 차지한 자리(버튼 자리 포함)이고, `boxes`는 테두리가 있는 컨트롤 상자를 그린
/// 순서대로 담는다.
#[derive(Debug)]
struct Drawn {
    frame: Rect,
    boxes: Vec<Rect>,
}

fn theme(zoom: f32) -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom)
}

/// 폭 `width`인 틀에 `add`를 그린다. 설정 행은 지난 프레임의 폭으로 쌓을지 정하므로 여러 번 그린 뒤의 자리를 쓴다.
fn draw(th: &Theme, width: LogicalPx, mut add: impl FnMut(&mut egui::Ui)) -> Drawn {
    let height = th.kb_plugin_record_height().value();
    let ctx = tasty_egui_theme::new_context();
    let mut drawn = Drawn {
        frame: Rect::NOTHING,
        boxes: Vec::new(),
    };
    for _ in 0..4 {
        let mut frame = Rect::NOTHING;
        let mut out = ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2000.0, 600.0))),
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        frame = ui
                            .allocate_ui(vec2(width.value(), 0.0), |ui| {
                                ui.set_width(width.value());
                                add(ui);
                            })
                            .response
                            .rect;
                    })
                });
            },
        );
        out.textures_delta.clear();
        let boxes = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width > 0.0 && (r.rect.height() - height).abs() < 0.1 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        drawn = Drawn { frame, boxes };
    }
    drawn
}

/// 조합 칸 하나와 KeyRecorder를 줄을 바꾸는 배치에 그린다.
fn slot_and_recorder(th: &Theme, width: LogicalPx, state: KeyRecorderState<'_>) -> Drawn {
    let height = th.kb_plugin_record_height();
    draw(th, width, |ui| {
        ui.horizontal_wrapped(|ui| {
            kb_record_slot_sized(
                ui,
                th,
                KbRecordSlot::Binding("Ctrl+Alt+1"),
                th.kb_record_width(),
                height,
                true,
            );
            key_recorder(
                ui,
                th,
                &KeyRecorderView {
                    state,
                    height: Some(height),
                    labels: LABELS,
                    interactive: true,
                },
            );
        });
    })
}

/// 서브 이벤트 한 줄. 상자는 조합 칸, 더하기, Select, 보낼 키 칸 순서다.
fn sub_event(th: &Theme, width: LogicalPx, state: KeyRecorderState<'_>) -> Drawn {
    draw(th, width, |ui| {
        sub_event_row(
            ui,
            th,
            &SubEventRowView {
                id_salt: "row",
                title: "Sub event 1:",
                combo: &[
                    (KbRecordSlot::Binding("Ctrl+Alt+1"), true),
                    (KbRecordSlot::Add, true),
                ],
                actions: &["Send a key", "Next tab", "Previous tab"],
                action: 0,
                action_enabled: true,
                key: Some(SubEventKey {
                    state,
                    labels: LABELS,
                    interactive: true,
                }),
                error: None,
            },
        );
    })
}

fn assert_inside(drawn: &Drawn, width: LogicalPx, case: &str) {
    assert!(
        drawn.frame.width() <= width.value() + 0.5,
        "{case}: {drawn:?}"
    );
    for r in &drawn.boxes {
        assert!(
            r.right() <= drawn.frame.left() + width.value() + 0.5,
            "{case}: {drawn:?}"
        );
    }
}

#[test]
fn a_key_recorder_without_room_moves_to_the_next_line_whole() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        // 슬롯 둘은 들어가지만 버튼 자리가 없는 폭이다. 버튼까지 재야 줄이 바뀐다.
        let width = th.kb_record_width() * 2.0 + th.spacing_xl;
        for state in STATES {
            let drawn = slot_and_recorder(&th, width, state);
            let case = format!("zoom {zoom}, {state:?}");
            assert!(drawn.boxes.len() >= 2, "{case}: {drawn:?}");
            let (first, recorder) = (drawn.boxes[0], drawn.boxes[1]);
            assert!(recorder.top() >= first.bottom(), "{case}: {drawn:?}");
            assert_eq!(recorder.left(), first.left(), "{case}: {drawn:?}");
            assert_inside(&drawn, width, &case);
        }
    }
}

#[test]
fn a_key_recorder_with_room_stays_on_the_line() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let width = th.kb_record_width() * 3.0;
        for state in STATES {
            let drawn = slot_and_recorder(&th, width, state);
            let case = format!("zoom {zoom}, {state:?}");
            assert!(drawn.boxes.len() >= 2, "{case}: {drawn:?}");
            let (first, recorder) = (drawn.boxes[0], drawn.boxes[1]);
            assert_eq!(recorder.top(), first.top(), "{case}: {drawn:?}");
            assert_eq!(recorder.bottom(), first.bottom(), "{case}: {drawn:?}");
            assert!(recorder.left() > first.right(), "{case}: {drawn:?}");
            assert_inside(&drawn, width, &case);
        }
    }
}

#[test]
fn at_the_settings_width_only_the_key_field_wraps_and_the_title_stays_beside() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let width = th.settings_content_max_width();
        for state in STATES {
            let drawn = sub_event(&th, width, state);
            let case = format!("zoom {zoom}, {state:?}");
            assert!(drawn.boxes.len() >= 4, "{case}: {drawn:?}");
            let (combo, add, action, recorder) = (
                drawn.boxes[0],
                drawn.boxes[1],
                drawn.boxes[2],
                drawn.boxes[3],
            );
            let beside =
                drawn.frame.left() + (th.kb_plugin_title_width() + th.settings_label_gap()).value();
            assert!((combo.left() - beside).abs() < 0.5, "{case}: {drawn:?}");
            assert_eq!(add.top(), combo.top(), "{case}: {drawn:?}");
            assert_eq!(action.top(), combo.top(), "{case}: {drawn:?}");
            assert!(
                (recorder.top() - action.bottom() - th.spacing_xs.value()).abs() < 0.5,
                "{case}: {drawn:?}"
            );
            assert_eq!(recorder.left(), combo.left(), "{case}: {drawn:?}");
            assert_inside(&drawn, width, &case);
        }
    }
}

#[test]
fn a_wide_sub_event_row_is_one_line() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let width = LogicalPx(720.0) * zoom;
        for state in STATES {
            let drawn = sub_event(&th, width, state);
            let case = format!("zoom {zoom}, {state:?}");
            assert!(drawn.boxes.len() >= 4, "{case}: {drawn:?}");
            for r in &drawn.boxes[1..] {
                assert_eq!(r.top(), drawn.boxes[0].top(), "{case}: {drawn:?}");
            }
            assert_inside(&drawn, width, &case);
        }
    }
}

#[test]
fn a_narrow_sub_event_row_does_not_overflow() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let width = LogicalPx(460.0) * zoom;
        for state in STATES {
            let drawn = sub_event(&th, width, state);
            let case = format!("zoom {zoom}, {state:?}");
            assert!(drawn.boxes.len() >= 4, "{case}: {drawn:?}");
            assert_inside(&drawn, width, &case);
        }
    }
}
