use super::*;

pub struct NotificationSummary<'a> {
    pub counts: [usize; 3],
    pub label: &'a str,
    pub tooltip: &'a str,
    pub level_labels: [&'a str; 3],
    pub latest: Option<(NotificationTone, &'a str, &'a str)>,
    pub open: bool,
    /// 포인터와 무관하게 hover 바탕으로 그린다(갤러리 표본의 고정 상태). 본체는 거짓이다.
    pub hover: bool,
}

/// 펼친 사이드바의 알림 요약이 그리는 높이. 미확인 알림과 최신 제목이 있으면 미리보기 한 줄만큼 높다.
/// 배지 수, 폭, 제목 길이, 호버는 높이를 바꾸지 않는다.
fn notification_summary_height(th: &Theme, props: &NotificationSummary<'_>) -> f32 {
    if shows_preview(props) {
        notification_summary_block_height(th)
    } else {
        one_line_height(th)
    }
}

/// 미리보기 줄까지 그린 두 줄 블록의 높이. 사이드바 알림 위젯은 알림 상태와 관계없이 이 길이를 차지하고,
/// 요약은 그 자리의 위에 선다.
pub fn notification_summary_block_height(th: &Theme) -> f32 {
    one_line_height(th) + preview_height(th) + th.spacing_xs.value()
}

fn one_line_height(th: &Theme) -> f32 {
    th.notification_summary_pad().value() * 2.0 + th.notification_summary_row_height().value()
}

fn shows_preview(props: &NotificationSummary<'_>) -> bool {
    props.counts.iter().any(|n| *n > 0) && props.latest.is_some()
}

fn preview_height(th: &Theme) -> f32 {
    th.notification_summary_preview_font_size().value() * th.line_height_ui
}

/// 알림 요약을 그린다. 툴팁은 egui 기본 배치(위젯 아래)다.
pub fn notification_summary(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &NotificationSummary<'_>,
) -> egui::Response {
    paint_summary(ui, th, props, true).on_hover_text(props.tooltip)
}

/// 알림 요약을 그리고 툴팁을 `placement` 쪽(작업 영역 쪽)에 띄운다. 이번 패스에 보인 툴팁 사각형을 함께 돌려준다.
/// 위 끝 선은 그리지 않는다. 사이드바 위젯 사이 선은 사이드바 목록이 긋는다.
pub fn notification_summary_toward(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &NotificationSummary<'_>,
    placement: crate::TooltipPlacement,
) -> (egui::Response, Option<egui::Rect>) {
    let response = paint_summary(ui, th, props, false);
    let tip = crate::hover_tooltip_toward(ui, th, &response, props.tooltip, placement);
    (response, tip)
}

/// `top_rule`이면 위 끝에 1px 선(`separator`)을 긋는다.
fn paint_summary(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &NotificationSummary<'_>,
    top_rule: bool,
) -> egui::Response {
    let any = props.counts.iter().any(|n| *n > 0);
    let badge = badges_size(ui, th, props.counts);
    let pad = th.notification_summary_pad().value();
    let glyph = th.icon_glyph_size_md.value();
    let preview = shows_preview(props);
    let preview_h = preview_height(th);
    let height = notification_summary_height(th, props);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::CLICK);
    let button = rect.shrink(pad);
    if top_rule {
        ui.painter().hline(
            rect.x_range(),
            rect.top(),
            egui::Stroke::new(
                th.border_width.value(),
                th.separator.to_egui_premultiplied(),
            ),
        );
    }
    if props.open || props.hover || response.hovered() {
        let color = if props.open {
            th.notification_summary_bg_open()
        } else {
            th.notification_summary_bg_hover()
        };
        ui.painter().rect_filled(
            button,
            th.corner_radius.value(),
            color.to_egui_premultiplied(),
        );
    }
    // 채움이 켜지면 글자와 글리프는 그 칸을 통과하는 raised 잉크로 바뀐다.
    let lit = props.open || props.hover || response.hovered();
    let label_ink = if lit {
        th.text_secondary_raised()
    } else {
        th.notification_summary_label_fg()
    };
    let meta_ink = if lit {
        th.text_muted_raised()
    } else {
        th.notification_summary_meta_fg()
    };
    let fg = if any {
        label_ink
    } else {
        th.notification_summary_label_fg_empty()
    }
    .to_egui();
    let inner = button.shrink2(egui::vec2(th.notification_summary_pad_x().value(), 0.0));
    let y = inner.top() + th.notification_summary_row_height().value() * 0.5;
    let icon = egui::Rect::from_center_size(
        egui::pos2(inner.left() + glyph * 0.5, y),
        egui::vec2(glyph, glyph),
    );
    tasty_icons::BELL.image(glyph, fg).paint_at(ui, icon);
    let x = icon.right() + th.notification_summary_icon_gap().value();
    let badges = egui::Rect::from_min_size(
        egui::pos2(inner.right() - badge.x, y - badge.y * 0.5),
        badge,
    );
    paint_badges(ui, th, badges, props.counts, props.level_labels);
    let title = text_job(
        ui,
        th,
        props.label,
        th.font_size_body,
        fg,
        LogicalPx((badges.left() - x - th.spacing_xs.value()).max(0.0)),
        1,
    );
    ui.painter()
        .galley(egui::pos2(x, y - title.size().y * 0.5), title, fg);
    if preview && let Some((tone, title, time)) = props.latest {
        let y = inner.top() + th.notification_summary_row_height().value() + preview_h * 0.5;
        let glyph = th.icon_glyph_size_xs.value();
        let icon =
            egui::Rect::from_center_size(egui::pos2(x + glyph * 0.5, y), egui::vec2(glyph, glyph));
        tone.icon().image(glyph, meta_ink.into()).paint_at(ui, icon);
        let clock = ui.painter().layout_no_wrap(
            time.into(),
            egui::FontId::monospace(th.font_size_micro.value()),
            meta_ink.into(),
        );
        let tx = inner.right() - clock.size().x;
        ui.painter().galley(
            egui::pos2(tx, y - clock.size().y * 0.5),
            clock,
            meta_ink.into(),
        );
        let x = icon.right() + th.spacing_xs.value();
        let title = text_job(
            ui,
            th,
            title,
            th.notification_summary_preview_font_size(),
            label_ink.into(),
            LogicalPx((tx - th.spacing_xs.value() - x).max(0.0)),
            1,
        );
        ui.painter().galley(
            egui::pos2(x, y - title.size().y * 0.5),
            title,
            label_ink.into(),
        );
    }
    response
}

/// [`notification_summary_across`]가 말줄임 없이 그리는 폭: 좌우 여백, 벨, 라벨, 배지. 상·하 바에 알림 위젯을 놓을 때
/// 시작 길이를 재는 쪽이 쓴다.
pub fn notification_summary_across_width(
    ui: &egui::Ui,
    th: &Theme,
    label: &str,
    counts: [usize; 3],
) -> f32 {
    let badge = badges_size(ui, th, counts);
    let glyph = th.icon_glyph_size_md.value();
    let pad_x = th.notification_summary_pad_x().value();
    let icon_gap = th.notification_summary_icon_gap().value();
    let label_w = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(th.font_size_body.value()),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x;
    let badges_part = if badge.x > 0.0 {
        icon_gap + badge.x
    } else {
        0.0
    };
    pad_x * 2.0 + glyph + icon_gap + label_w + badges_part
}

/// 상단바·하단바의 알림 위젯이 그리는 가로 요약(정본 `axis="horizontal"`, `edge=false`): 1행만, 내용 폭이고 위쪽
/// 가로선을 긋지 않는다(위젯 사이 선은 바가 긋는다). 바 높이 가운데에 선다. 받은 폭보다 길면 라벨이 먼저 말줄임된다.
///
/// 키보드 포커스를 받지 않는다(포인터만). 툴팁은 `placement` 쪽(작업 영역 쪽)에 띄우고 보인 사각형을 함께 돌려준다.
pub fn notification_summary_across(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &NotificationSummary<'_>,
    placement: crate::TooltipPlacement,
) -> (egui::Response, Option<egui::Rect>) {
    let any = props.counts.iter().any(|n| *n > 0);
    let badge = badges_size(ui, th, props.counts);
    let glyph = th.icon_glyph_size_md.value();
    let pad_x = th.notification_summary_pad_x().value();
    let icon_gap = th.notification_summary_icon_gap().value();
    let row_h = th.notification_summary_row_height().value();
    let natural = notification_summary_across_width(ui, th, props.label, props.counts);
    let width = natural.min(ui.available_width()).max(0.0);
    let area = ui.available_rect_before_wrap();
    let rect = egui::Rect::from_min_size(
        egui::pos2(area.left(), area.center().y - row_h * 0.5),
        egui::vec2(width, row_h),
    );
    let response = ui.allocate_rect(rect, egui::Sense::CLICK);
    let lit = props.open || props.hover || response.hovered();
    if lit {
        let color = if props.open {
            th.notification_summary_bg_open()
        } else {
            th.notification_summary_bg_hover()
        };
        ui.painter().rect_filled(
            rect,
            th.corner_radius.value(),
            color.to_egui_premultiplied(),
        );
    }
    let label_ink = if lit {
        th.text_secondary_raised()
    } else {
        th.notification_summary_label_fg()
    };
    let fg = if any {
        label_ink
    } else {
        th.notification_summary_label_fg_empty()
    }
    .to_egui();
    let y = rect.center().y;
    let icon = egui::Rect::from_center_size(
        egui::pos2(rect.left() + pad_x + glyph * 0.5, y),
        egui::vec2(glyph, glyph),
    );
    tasty_icons::BELL.image(glyph, fg).paint_at(ui, icon);
    let x = icon.right() + icon_gap;
    let badges_right = rect.right() - pad_x;
    // 배지는 벨 뒤(라벨이 0까지 줄어든 자리)보다 앞으로 오지 않는다. 그보다 좁으면 벨·배지 순서와 크기를 지킨 채
    // 위젯 끝에서 잘린다(정본 `NotificationSummary` 가로).
    let badges_left = (badges_right - badge.x).max(x);
    let badges = egui::Rect::from_min_size(egui::pos2(badges_left, y - badge.y * 0.5), badge);
    paint_badges(ui, th, badges, props.counts, props.level_labels);
    let label_room = if badge.x > 0.0 {
        badges.left() - icon_gap - x
    } else {
        badges_right - x
    };
    let title = text_job(
        ui,
        th,
        props.label,
        th.font_size_body,
        fg,
        LogicalPx(label_room.max(0.0)),
        1,
    );
    ui.painter()
        .galley(egui::pos2(x, y - title.size().y * 0.5), title, fg);
    let tip = crate::hover_tooltip_toward(ui, th, &response, props.tooltip, placement);
    (response, tip)
}

#[cfg(test)]
mod across_tests {
    use super::*;

    /// 짧은 가로 요약에서 라벨이 0까지 줄어든 뒤에도 배지는 벨 뒤 자리보다 앞으로 오지 않는다(벨·배지 순서와 크기를
    /// 지키고 넘친 부분은 위젯 끝에서 잘린다).
    #[test]
    fn a_short_summary_across_keeps_the_badges_after_the_bell() {
        let th = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let props = NotificationSummary {
            counts: [2, 1, 14],
            label: "Notifications",
            tooltip: "Notifications",
            level_labels: ["Errors", "Warnings", "Info"],
            latest: None,
            open: false,
            hover: false,
        };
        let bell_end = th.notification_summary_pad_x().value()
            + th.icon_glyph_size_md.value()
            + th.notification_summary_icon_gap().value();
        let ctx = tasty_egui_theme::new_context();
        for width in [12.0_f32, 30.0, 60.0, 90.0] {
            let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            let slot = egui::Rect::from_min_size(
                                egui::pos2(0.0, 0.0),
                                egui::vec2(width, 32.0),
                            );
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
                            child.set_clip_rect(slot);
                            drop(notification_summary_across(
                                &mut child,
                                &th,
                                &props,
                                crate::TooltipPlacement::Bottom,
                            ));
                        })
                });
            });
            output.textures_delta.clear();
            let digits: Vec<f32> = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if ["2", "1", "14"].contains(&text.galley.text()) => {
                        Some(text.pos.x)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(digits.len(), 3, "{width}");
            assert!(
                digits.iter().all(|x| *x >= bell_end),
                "{width}: {digits:?} < {bell_end}"
            );
        }
    }
}
