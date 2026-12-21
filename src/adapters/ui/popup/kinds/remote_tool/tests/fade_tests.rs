use super::*;

/// 헤드리스로 목록 스크롤 영역을 한 프레임 그리고, 칠해진 Mesh 개수를 센다.
/// 가장자리 페이드는 이 파일에서 Mesh 를 쓰는 유일한 지점이라 개수가 곧 페이드 수다.
fn painted_fades(view_h: LogicalPx, rows: usize) -> usize {
    let ctx = tasty_egui_theme::new_context();
    let th = theme::theme();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, view_h.value()),
        )),
        ..Default::default()
    };
    let mut full = ctx.run_pass(input, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                scroll_list_with_fade(ui, &th, |ui| {
                    for i in 0..rows {
                        ui.label(format!("row {i}"));
                    }
                });
            })
        });
    });
    full.textures_delta.clear();
    let mut n = 0;
    for shape in full.shapes.iter() {
        count_mesh(&shape.shape, &mut n);
    }
    n
}

fn count_mesh(shape: &egui::epaint::Shape, n: &mut usize) {
    match shape {
        egui::epaint::Shape::Mesh(_) => *n += 1,
        egui::epaint::Shape::Vec(v) => {
            for s in v {
                count_mesh(s, n);
            }
        }
        _ => {}
    }
}

#[test]
fn fade_edges_none_when_content_fits() {
    assert_eq!(
        fade_edges(LogicalPx(0.0), LogicalPx(100.0), LogicalPx(200.0)),
        (false, false)
    );
}

#[test]
fn fade_edges_bottom_only_at_top_of_overflowing_list() {
    assert_eq!(
        fade_edges(LogicalPx(0.0), LogicalPx(900.0), LogicalPx(200.0)),
        (false, true)
    );
}

#[test]
fn fade_edges_both_when_scrolled_to_middle() {
    assert_eq!(
        fade_edges(LogicalPx(350.0), LogicalPx(900.0), LogicalPx(200.0)),
        (true, true)
    );
}

#[test]
fn fade_edges_top_only_at_bottom_of_list() {
    assert_eq!(
        fade_edges(LogicalPx(700.0), LogicalPx(900.0), LogicalPx(200.0)),
        (true, false)
    );
}

#[test]
fn fade_edges_keeps_both_just_inside_the_epsilon_band() {
    assert_eq!(
        fade_edges(LogicalPx(698.5), LogicalPx(900.0), LogicalPx(200.0)),
        (true, true)
    );
    assert_eq!(
        fade_edges(LogicalPx(1.5), LogicalPx(900.0), LogicalPx(200.0)),
        (true, true)
    );
}

#[test]
fn fade_height_is_capped_at_half_the_viewport() {
    assert_eq!(
        fade_height(LogicalPx(24.0), LogicalPx(400.0)),
        LogicalPx(24.0)
    );
    assert_eq!(
        fade_height(LogicalPx(24.0), LogicalPx(40.0)),
        LogicalPx(20.0)
    );
    assert_eq!(fade_height(LogicalPx(24.0), LogicalPx(0.0)), LogicalPx(0.0));
}

#[test]
fn fade_edges_tolerates_subpixel_overshoot() {
    assert_eq!(
        fade_edges(LogicalPx(699.6), LogicalPx(900.0), LogicalPx(200.0)),
        (true, false)
    );
}

#[test]
fn short_list_paints_no_fade() {
    assert_eq!(painted_fades(LogicalPx(400.0), 2), 0);
}

#[test]
fn overflowing_list_paints_bottom_fade() {
    assert_eq!(painted_fades(LogicalPx(120.0), 40), 1);
}
