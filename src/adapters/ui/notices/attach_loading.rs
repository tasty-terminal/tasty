//! Attach drafts and nonblocking response wait. No timer owns a hidden View.
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::state::attach_pending::waits::{Wait, by_kind};
use std::time::{Duration, Instant};
use tasty_model::{BinaryTree, LogicalPx, PhysicalRect};

pub(crate) fn draw(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    rect: PhysicalRect,
    scale: f32,
    notice_column: NoticeColumnPlace,
) {
    // 팝업 층보다 나중에 그린다. 팝업에 묶인 Enter·Space 를 팝업이 쓰지 않았어도 여기의 버튼을 누르지 않는다.
    let takes_keys = state.surfaces_take_keys();
    crate::adapters::ui::popup::key_input::body_keys::with_body_keys(ctx, takes_keys, || {
        draw_waits(ctx, state, engine, rect, scale, notice_column);
    });
}

fn draw_waits(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    rect: PhysicalRect,
    scale: f32,
    notice_column: NoticeColumnPlace,
) {
    let theme = crate::theme::theme();
    for (loading, area) in state.loading_regions(engine, rect, scale, ctx.viewport_rect()) {
        let layer = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique(("layout_wait", loading.scope, loading.target)),
        );
        let mut ui = egui::Ui::new(
            ctx.clone(),
            layer.id,
            egui::UiBuilder::new().layer_id(layer).max_rect(area),
        );
        ui.set_clip_rect(area);
        ui.painter().rect_filled(
            area,
            0.0,
            if loading.replace {
                theme.bg_panel().to_egui()
            } else {
                theme.scrim().to_egui()
            },
        );
        if loading.conversion_error.is_some() {
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                crate::i18n::t("attach.pending.conversion_error").to_string(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
            continue;
        }
        tasty_ui_widgets::paint_loading_overlay(
            &mut ui,
            &theme,
            area,
            tasty_ui_widgets::LoadingPlacement::Surface,
            theme.bg_panel().to_egui(),
        );
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let mut center = area;
        center.set_width((area.width() * 0.6).min(line * 20.0));
        center.set_height((line * 3.0).min(area.height()));
        center.set_center(area.center());
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(center)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                if let Some(text) = loading.message {
                    ui.label(text);
                }
                if let Some(fraction) = loading.progress {
                    ui.add(egui::ProgressBar::new(fraction));
                }
            },
        );
    }
    let now = Instant::now();
    let delay = Duration::from_secs_f64(theme.loading_overlay_delay().to_secs_f64());
    for (id, mut physical, pane) in state.pending_regions(engine, rect, scale) {
        if pane {
            physical.y += state.tab_bar_height;
            physical.height -= state.tab_bar_height;
        }
        let bounds = super::super::to_egui_rect(physical, scale);
        let Some(entry) = state
            .attach_pending
            .entries
            .iter()
            .find(|entry| entry.id == id)
        else {
            continue;
        };
        if let Some(
            crate::state::attach_pending::Creation::Surface(direction)
            | crate::state::attach_pending::Creation::Pane(direction),
        ) = entry.creation
        {
            let gap = if pane {
                tasty_model::PaneNode::border_width(scale)
            } else {
                tasty_model::SurfaceLayout::border_width(scale)
            }
            .to_logical(scale);
            let divider = match direction {
                tasty_model::SplitDirection::Vertical => egui::Rect::from_min_max(
                    egui::pos2((LogicalPx(bounds.left()) - gap).value(), bounds.top()),
                    egui::pos2(bounds.left(), bounds.bottom()),
                ),
                tasty_model::SplitDirection::Horizontal => egui::Rect::from_min_max(
                    egui::pos2(bounds.left(), (LogicalPx(bounds.top()) - gap).value()),
                    egui::pos2(bounds.right(), bounds.top()),
                ),
            };
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique(("pending_divider", id.0)),
            ))
            .rect_filled(divider, 0.0, theme.separator.to_egui_premultiplied());
        }
        let elapsed = now.duration_since(entry.receipt.admitted);
        let output = egui::Area::new(egui::Id::unique(("attach_draft", id.0)))
            .fixed_pos(bounds.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let (tile, response) = ui.allocate_exact_size(bounds.size(), egui::Sense::click());
                ui.painter().rect_filled(tile, 0.0, theme.bg_panel());
                if entry.failed {
                    let mut error = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(tile)
                            .layout(egui::Layout::top_down(egui::Align::Center)),
                    );
                    error.set_clip_rect(tile);
                    error.add_space((tile.height() * 0.4).max(0.0));
                    error.label(crate::i18n::t("attach.pending.creation_error").to_string());
                    if error
                        .button(crate::i18n::t("attach.pending.dismiss_error").to_string())
                        .clicked()
                    {
                        return (false, true);
                    }
                } else if elapsed >= delay {
                    tasty_ui_widgets::paint_loading_overlay(
                        ui,
                        &theme,
                        tile,
                        tasty_ui_widgets::LoadingPlacement::Surface,
                        theme.bg_panel().to_egui(),
                    );
                } else {
                    ctx.request_repaint_after(delay - elapsed);
                }
                (response.clicked(), false)
            });
        if output.inner.1 {
            state.attach_pending.dismiss_failure(id);
        } else if output.inner.0 {
            state.attach_pending.select(id, &state.navigation);
        }
    }
    let workspace = state.active_workspace(engine).id;
    let mut times = state
        .attach_waits
        .get(&workspace)
        .cloned()
        .unwrap_or_default();
    times.extend(
        state
            .attach_pending
            .entries
            .iter()
            .filter(|entry| {
                entry.workspace == workspace && entry.active() && !entry.receipt.finished()
            })
            .map(|entry| Wait::new(entry.wait_kind, entry.receipt.admitted)),
    );
    let wait_delay = Duration::from_secs_f64(theme.pending_indicator_delay().to_secs_f64());
    // 일반 대기는 가장 오래된 것이 지연을 넘으면 전부 보인다. 원격 복사는 지연 없이 합친다.
    let general = tasty_remote::pending_request::WaitSummary::at(
        times.iter().map(|wait| wait.admitted),
        now,
        wait_delay,
    );
    if let Some(general) = &general {
        ctx.request_repaint_after(general.next_update);
    }
    if !general.as_ref().is_some_and(|general| general.visible) {
        times.clear();
    }
    let copy_only = times.is_empty();
    times.extend(
        state
            .attach_copy_waits
            .get(&workspace)
            .into_iter()
            .flatten()
            .copied(),
    );
    let Some(summary) = tasty_remote::pending_request::WaitSummary::at(
        times.iter().map(|wait| wait.admitted),
        now,
        Duration::ZERO,
    ) else {
        return;
    };
    ctx.request_repaint_after(summary.next_update);
    let bounds = super::super::to_egui_rect(rect, scale);
    let inset = theme.notice_column_inset();
    let width = theme
        .notice_column_width()
        .min((LogicalPx(bounds.width()) - inset * 2.0).max(LogicalPx(0.0)));
    let label = if copy_only {
        crate::i18n::t("attach.pending.copy").to_string()
    } else if summary.count == 1 {
        crate::i18n::t("attach.pending.one").to_string()
    } else {
        crate::i18n::t_fmt("attach.pending.many", &summary.count.to_string())
    };
    let time = elapsed_label(summary.elapsed.as_secs());
    let details = by_kind(&times)
        .into_iter()
        .map(|(kind, since)| {
            format!(
                "{} · {}",
                crate::i18n::t(kind.label_key()),
                elapsed_label(now.saturating_duration_since(since).as_secs())
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let fallback = LogicalPx(bounds.top()) + state.tab_bar_height.to_logical(scale) + inset;
    let top = notice_column.chip_top(fallback, theme.notice_column_gap());
    show_chip(
        ctx,
        &theme,
        egui::pos2(
            (LogicalPx(bounds.right()) - inset - width).value(),
            top.value(),
        ),
        width,
        bounds,
        &tasty_ui_widgets::PendingIndicator {
            label: &label,
            time: &time,
            compact: false,
            details: &details,
            open: false,
        },
    );
}

/// Draws the chip with its left top at `left_top` in the work area `bounds`. Like the design work
/// area (overflow hidden), a chip pushed past the bottom by the notices above it is clipped there,
/// not pulled back up over them.
fn show_chip(
    ctx: &egui::Context,
    theme: &tasty_type_appearance::theme::Theme,
    left_top: egui::Pos2,
    width: LogicalPx,
    bounds: egui::Rect,
    chip: &tasty_ui_widgets::PendingIndicator<'_>,
) {
    // Does not hide native child windows or register a keyboard/pointer target.
    egui::Area::new(egui::Id::unique("attach_response_wait"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .fixed_pos(left_top)
        .constrain_to(bounds)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_width(width.value());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                chip.show(ui, theme);
            });
        });
}

/// Where the window's notice column is this frame, as the popup manager placed it.
#[derive(Clone, Copy, Default)]
pub(crate) struct NoticeColumnPlace {
    /// Top of the column: under the tab strip, a window-scope banner and an open search bar.
    pub(crate) top: Option<LogicalPx>,
    /// What the restore / halt notices stacked in the column take.
    pub(crate) occupied: Option<egui::Rect>,
}

impl NoticeColumnPlace {
    /// The chip goes at the column top, under any notice already in it. `fallback` is the top
    /// under the tab strip, for a frame where the column was not placed.
    fn chip_top(self, fallback: LogicalPx, gap: LogicalPx) -> LogicalPx {
        let top = self.top.unwrap_or(fallback);
        self.occupied
            .map_or(top, |occupied| top.max(LogicalPx(occupied.bottom()) + gap))
    }
}

fn elapsed_label(seconds: u64) -> String {
    let part = |key, n: u64| crate::i18n::t_fmt(key, &n.to_string());
    let padded = |key, n: u64| crate::i18n::t_fmt(key, &format!("{n:02}"));
    if seconds < 60 {
        part("attach.pending.seconds", seconds)
    } else if seconds < 3600 {
        format!(
            "{} {}",
            part("attach.pending.minutes", seconds / 60),
            padded("attach.pending.seconds", seconds % 60)
        )
    } else {
        format!(
            "{} {}",
            part("attach.pending.hours", seconds / 3600),
            padded("attach.pending.minutes", seconds % 3600 / 60)
        )
    }
}

#[cfg(test)]
mod chip_top_tests {
    use super::NoticeColumnPlace;
    use tasty_model::LogicalPx;

    const GAP: LogicalPx = LogicalPx(8.0);
    const UNDER_TABS: LogicalPx = LogicalPx(44.0);

    /// Given a window banner or an open search bar pushed the notice column down and no notice is in
    /// it, When the chip is placed, Then it starts at the column top, not under the tab strip.
    #[test]
    fn the_chip_starts_at_the_column_top_below_banners_and_the_search_bar() {
        let place = NoticeColumnPlace {
            top: Some(LogicalPx(96.0)),
            occupied: None,
        };
        assert_eq!(place.chip_top(UNDER_TABS, GAP), LogicalPx(96.0));
    }

    /// Given a restore notice is stacked in the column, When the chip is placed, Then it sits a gap
    /// under the notice.
    #[test]
    fn the_chip_goes_under_the_notices_in_the_column() {
        let place = NoticeColumnPlace {
            top: Some(LogicalPx(96.0)),
            occupied: Some(egui::Rect::from_min_max(
                egui::pos2(600.0, 96.0),
                egui::pos2(960.0, 200.0),
            )),
        };
        assert_eq!(place.chip_top(UNDER_TABS, GAP), LogicalPx(208.0));
    }

    /// Given the column was not placed this frame, When the chip is placed, Then it goes under the tabs.
    #[test]
    fn without_a_column_the_chip_goes_under_the_tab_strip() {
        assert_eq!(
            NoticeColumnPlace::default().chip_top(UNDER_TABS, GAP),
            UNDER_TABS
        );
    }
}

#[cfg(test)]
mod chip_area_tests {
    use tasty_model::LogicalPx;

    const BOUNDS: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(800.0, 300.0),
    };
    const LEFT_TOP: egui::Pos2 = egui::pos2(432.0, 290.0);

    /// Draws the chip at `LEFT_TOP` in `BOUNDS` for a few frames on a screen `screen_height` tall.
    fn drawn(screen_height: f32) -> (egui::Rect, Vec<egui::epaint::ClippedShape>) {
        let theme = crate::theme::theme();
        let ctx = tasty_egui_theme::new_context();
        let mut shapes = Vec::new();
        for step in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, screen_height),
                )),
                time: Some(f64::from(step) * 0.1),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                super::show_chip(
                    ctx,
                    &theme,
                    LEFT_TOP,
                    LogicalPx(360.0),
                    BOUNDS,
                    &tasty_ui_widgets::PendingIndicator {
                        label: "Copying to clipboard",
                        time: "2s",
                        compact: false,
                        details: "Copying to clipboard · 2s",
                        open: false,
                    },
                );
            });
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        let area = ctx
            .memory(|m| m.area_rect(egui::Id::unique("attach_response_wait")))
            .expect("the chip was drawn");
        (area, shapes)
    }

    /// Given notices pushed the chip past the bottom of a work area that ends at the screen
    /// bottom, When the chip is drawn, Then it stays where the column put it (under the notices)
    /// instead of being pulled back up over them.
    #[test]
    fn a_chip_at_the_screen_bottom_is_not_pulled_up_over_the_notices() {
        let (area, _) = drawn(BOUNDS.bottom());
        assert_eq!(area.top(), LEFT_TOP.y, "the chip is pulled up: {area:?}");
        assert!(
            area.bottom() > BOUNDS.bottom(),
            "the chip runs past the bottom"
        );
    }

    /// Given the chip runs past the work area bottom with screen left below it, When it is drawn,
    /// Then every shape is clipped at the work area, as the design work area hides overflow.
    #[test]
    fn a_chip_past_the_work_area_bottom_is_clipped_at_the_work_area() {
        let (area, shapes) = drawn(BOUNDS.bottom() + 100.0);
        assert_eq!(area.top(), LEFT_TOP.y, "the chip is pulled up: {area:?}");
        let drawn: Vec<_> = shapes
            .iter()
            .filter(|c| !matches!(c.shape, egui::Shape::Noop))
            .collect();
        assert!(!drawn.is_empty(), "the chip paints");
        for c in drawn {
            assert!(
                BOUNDS.contains_rect(c.clip_rect),
                "chip shape clipped to {:?}, past the work area",
                c.clip_rect
            );
        }
    }
}
