//! 승인·포트·원격 표본 창이 정본처럼 크기 토큰으로 그려지는지 잰다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// `draw`를 넓은 열에서 한 번 그리고 채움이 `fill`이고 테두리가 `edge`인 사각형 크기를 모은다.
fn frame_sizes(
    draw: fn(&mut egui::Ui, &Theme),
    fill: egui::Color32,
    edge: egui::Color32,
) -> Vec<egui::Vec2> {
    let theme = tasty_themes::mocha_fallback();
    let ctx = tasty_egui_theme::new_context();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(2400.0, 8000.0),
        )),
        ..Default::default()
    };
    let col_w = 2000.0;
    // 패널은 앞 프레임에서 잰 높이로 자리를 잡으므로 몇 프레임 그려 배치가 멈춘 뒤를 잰다.
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run_pass(input.clone(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.set_max_width(col_w);
                    ui.data_mut(|d| {
                        d.insert_temp(crate::catalog::spec::body_column_width_id(), col_w)
                    });
                    draw(ui, &theme);
                })
            });
        });
        out.textures_delta.clear();
    }
    let mut sizes = Vec::new();
    let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Vec(v) => stack.extend(v),
            egui::Shape::Rect(r) if r.fill == fill && r.stroke.color == edge => {
                sizes.push(r.rect.size())
            }
            _ => {}
        }
    }
    sizes
}

/// 프레임 사각형은 테두리를 포함한 바깥 크기다. 정본은 border-box라 창 토큰이 곧 바깥 크기다.
fn outer(w: LogicalPx, h: Option<LogicalPx>) -> (f32, Option<f32>) {
    (w.value(), h.map(LogicalPx::value))
}

fn assert_has_frame(sizes: &[egui::Vec2], (w, h): (f32, Option<f32>), what: &str) {
    assert!(
        sizes.iter().any(|s| s.x == w && h.is_none_or(|h| s.y == h)),
        "{what}: {w}×{h:?} 프레임이 없다: {sizes:?}"
    );
}

/// 승인 표본 폭은 정본 ApprovalFrame처럼 approval-width다.
#[test]
fn the_approval_sample_is_approval_width_wide() {
    let th = tasty_themes::mocha_fallback();
    let sizes = frame_sizes(
        super::popups::approval::draw,
        th.bg_panel().to_egui(),
        th.border_frame().to_egui(),
    );
    assert_has_frame(&sizes, outer(th.approval_width(), None), "approval");
}

/// 포트 표본 창은 정본 PortsFrame처럼 ports-window-width × ports-window-height다.
#[test]
fn the_ports_sample_window_is_the_ports_window_size() {
    let th = tasty_themes::mocha_fallback();
    let sizes = frame_sizes(
        super::popups::port_scanner::draw,
        th.bg_panel().to_egui(),
        th.border_strong().to_egui(),
    );
    let want = outer(th.ports_window_width(), Some(th.ports_window_height()));
    assert_has_frame(&sizes, want, "ports");
    let favorites = frame_sizes(
        super::popups::ports_window::favorites,
        th.bg_panel().to_egui(),
        th.border_strong().to_egui(),
    );
    assert_has_frame(&favorites, want, "ports-favorites");
    assert_has_frame(
        &favorites,
        outer(
            th.narrow_window_specimen_width(),
            Some(th.ports_window_height()),
        ),
        "ports-narrow-favorites",
    );
}

/// 원격 표본 창은 정본 RemoteAttachFrame처럼 remote-picker-width × remote-picker-height다.
#[test]
fn the_remote_attach_sample_window_is_the_remote_picker_size() {
    let th = tasty_themes::mocha_fallback();
    let sizes = frame_sizes(
        super::remote_views::remote_attach::draw,
        th.bg_panel().to_egui(),
        th.border_strong().to_egui(),
    );
    let want = outer(th.remote_picker_width(), Some(th.remote_picker_height()));
    assert_has_frame(&sizes, want, "remote attach");
}

/// 이름 붙인 표본 그리기 함수.
type Sample = (&'static str, fn(&mut egui::Ui, &Theme));

/// 원격 연결 표본 셋(Remote profiles·Attach·Passkeys)은 정본 RemoteFrame처럼 바깥 크기가
/// remote-window-width × remote-window-height다.
#[test]
fn the_remote_sample_windows_are_the_remote_window_size() {
    let th = tasty_themes::mocha_fallback();
    let want = outer(th.remote_window_width(), Some(th.remote_window_height()));
    let samples: [Sample; 3] = [
        ("remote profiles", super::remote_views::remote::draw),
        (
            "remote attach tab",
            super::remote_views::remote::draw_attach,
        ),
        (
            "remote passkeys tab",
            super::remote_views::remote::draw_passkeys,
        ),
    ];
    for (what, draw) in samples {
        let sizes = frame_sizes(draw, th.bg_panel().to_egui(), th.border_strong().to_egui());
        assert_has_frame(&sizes, want, what);
    }
}
