//! 가운데 정렬 가로 행에 공용 위젯을 28 높이 컨트롤과 나란히 놓으면 위아래가 맞는다.
//!
//! egui의 `ui.horizontal`은 내용 높이를 모른 채 `interact_size.y`(18)로 자리를 먼저 잡는다. 부모가 그 18을 행
//! 가운데에 놓으면 더 높은 내용은 아래로 넘친다. 안에서 가로로 묶는 위젯은 자기 높이로 자리를 잡아야 한다.
use egui::{Pos2, RawInput, Rect, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    KbRecordSlot, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, PathField,
    kb_record_slot_sized, key_recorder,
};

const LABELS: KeyRecorderLabels<'static> = KeyRecorderLabels {
    empty: "None",
    recording: "Press a key...",
    clear: "Clear",
    cancel: "Cancel",
    tooltip: "",
};

/// 조합 칸 하나와 KeyRecorder를 한 줄에 그리고, 테두리가 있는 상자를 왼쪽부터 돌려준다.
fn boxes(zoom: f32, wrapped: bool, state: KeyRecorderState<'_>) -> (f32, Vec<Rect>) {
    let th = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
    let height = th.kb_plugin_record_height();
    let ctx = tasty_egui_theme::new_context();
    let mut rects = Vec::new();
    // 첫 패스는 크기를 재는 패스일 수 있어 두 번째 패스의 자리를 쓴다.
    for _ in 0..2 {
        let row = |ui: &mut egui::Ui| {
            kb_record_slot_sized(
                ui,
                &th,
                KbRecordSlot::Binding("Ctrl+Alt+1"),
                th.kb_record_width(),
                height,
                true,
            );
            key_recorder(
                ui,
                &th,
                &KeyRecorderView {
                    state,
                    height: Some(height),
                    labels: LABELS,
                    interactive: true,
                },
            );
        };
        let mut out = ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 200.0))),
                ..Default::default()
            },
            |c| {
                c.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        if wrapped {
                            ui.horizontal_wrapped(row);
                        } else {
                            ui.horizontal(row);
                        }
                    })
                });
            },
        );
        out.textures_delta.clear();
        rects = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width > 0.0 && (r.rect.height() - height.value()).abs() < 0.1 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
    }
    (height.value(), rects)
}

#[test]
fn a_key_recorder_lines_up_with_the_slot_beside_it() {
    for zoom in [1.0, 1.2, 2.0] {
        for wrapped in [true, false] {
            for state in [
                KeyRecorderState::Empty,
                KeyRecorderState::Recording,
                KeyRecorderState::Set("Escape"),
                KeyRecorderState::Invalid("ctrl+nokey"),
                KeyRecorderState::Disabled("Escape"),
            ] {
                let (_, rects) = boxes(zoom, wrapped, state);
                let case = format!("zoom {zoom}, wrapped {wrapped}, {state:?}: {rects:?}");
                assert!(rects.len() >= 2, "{case}");
                for r in &rects[1..] {
                    assert_eq!(r.top(), rects[0].top(), "{case}");
                    assert_eq!(r.bottom(), rects[0].bottom(), "{case}");
                }
            }
        }
    }
}

/// 같은 높이의 컨트롤 뒤에 놓은 PathField 상자의 위아래가 그 컨트롤과 같다(탐색기 도구 줄의 배치).
#[test]
fn a_path_field_lines_up_with_the_control_beside_it() {
    for zoom in [1.0, 1.2, 2.0] {
        let th = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
        let height = th.input_height().value();
        let ctx = tasty_egui_theme::new_context();
        let (mut buf, mut editing, mut active) = ("/tmp".to_owned(), false, None);
        let mut beside = Rect::NOTHING;
        let mut fields = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_pass(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 200.0))),
                    ..Default::default()
                },
                |c| {
                    c.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            ui.horizontal(|ui| {
                                beside = ui
                                    .allocate_exact_size(vec2(20.0, height), egui::Sense::hover())
                                    .0;
                                PathField::new("path").width(300.0).show(
                                    ui,
                                    &th,
                                    &mut buf,
                                    &mut editing,
                                    &mut active,
                                    &["/tmp"],
                                    "/tmp",
                                );
                            });
                        })
                    });
                },
            );
            out.textures_delta.clear();
            fields = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if (r.rect.height() - height).abs() < 0.1 => Some(r.rect),
                    _ => None,
                })
                .collect();
        }
        assert!(!fields.is_empty(), "zoom {zoom}");
        for r in &fields {
            assert!(
                (r.center().y - beside.center().y).abs() < 0.1,
                "zoom {zoom}: {r:?} beside {beside:?}"
            );
        }
    }
}
