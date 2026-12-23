//! 워크스페이스 위젯: 목록, 카테고리 섹션, 드래그 표시, 새 워크스페이스 버튼, 빈 배경.

use super::super::view::card_status::{self, CardPaint};
use super::super::view::{
    SidebarFullAction, SidebarFullProps, WorkspaceEntryView, draw_ghost_block_button,
};
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::tokens::{STRUCT_GAP_1, STRUCT_GAP_3};
use tasty_ui_widgets::{RowParent, RowState, vspace};

/// 드래그 중 표시되는 ghost workspace 이름. DTCG primitive `font-size-12` 는 있으나
/// semantic role 이 없어 `Theme` 필드가 없다 — docs/design/systems/theme.md 대로 **이름에 primitive 임을 남긴다**.
const GHOST_WS_NAME_PRIMITIVE_12: LogicalPx = LogicalPx(12.0);

/// egui `ScrollArea`의 `min_scrolled_height` 기본값.
const DEFAULT_MIN_SCROLLED_HEIGHT: LogicalPx = LogicalPx(64.0);

fn card_inner_margin_x(th: &Theme) -> i8 {
    th.spacing_sm.value() as i8
}
fn card_inner_margin_y(th: &Theme) -> i8 {
    th.spacing_xs.value() as i8
}

/// 연속된 카테고리별 드롭 영역. 앞 섹션의 end_y부터 시작하므로 헤더 위 간격도 포함된다.
pub(crate) struct SectionSpan {
    pub(crate) id: tasty_utils::id::WorkspaceCategoryId,
    /// 섹션이 끝나는 y (다음 섹션 시작 = 이 값).
    pub(crate) end_y: f32,
    /// 카테고리 헤더 rect — 행 rect 가 없는(빈/접힌) 섹션의 marker x·폭·y anchor.
    pub(crate) header_rect: egui::Rect,
    /// 이 섹션에 실제로 그린 카드의 범위. 빈/접힌 섹션은 빈 범위다.
    pub(crate) card_range: std::ops::Range<usize>,
}

/// 드롭 결과와 표시선을 같은 규칙으로 정한다. 위·아래 바깥은 첫·마지막 섹션에 속한다.
/// 평면 모드는 spans 가 비어 None.
pub(crate) fn resolve_drop_section(spans: &[SectionSpan], y: f32) -> Option<&SectionSpan> {
    spans.iter().find(|s| y < s.end_y).or_else(|| spans.last())
}

/// 가이드와 드롭이 공유하는, 이동 전 카드 사이의 전역 삽입 슬롯.
pub(crate) struct WorkspaceDrop {
    pub(crate) slot: Option<usize>,
    pub(crate) preceding: Option<usize>,
    pub(crate) following: Option<usize>,
    pub(crate) category: Option<tasty_utils::id::WorkspaceCategoryId>,
    pub(crate) marker: Option<egui::Rect>,
}

impl WorkspaceDrop {
    pub(crate) fn reorder_target(&self, from: usize) -> Option<usize> {
        let slot = self.slot?;
        if self.preceding == Some(from) || self.following == Some(from) {
            return None;
        }
        // remove(from)이 아래쪽 슬롯을 한 칸 당긴다. 자기 앞뒤 슬롯은 같은 결과다.
        let target = slot - usize::from(from < slot);
        (target != from).then_some(target)
    }
}

pub(crate) fn resolve_workspace_drop(
    card_rects: &[(usize, egui::Rect)],
    spans: &[SectionSpan],
    y: f32,
) -> WorkspaceDrop {
    let section = resolve_drop_section(spans, y);
    let cards = section.map_or(card_rects, |s| &card_rects[s.card_range.clone()]);
    let local_slot = cards
        .iter()
        .position(|(_, rect)| y < rect.center().y)
        .unwrap_or(cards.len());
    let next = cards.get(local_slot);
    let slot = next
        .map(|(index, _)| *index)
        .or_else(|| cards.last().map(|(index, _)| index + 1));
    let marker = if let Some((_, rect)) = next.or_else(|| cards.last()) {
        let marker_y = if next.is_some() {
            rect.min.y - 1.0
        } else {
            rect.max.y + 1.0
        };
        Some(egui::Rect::from_min_size(
            egui::pos2(rect.min.x, marker_y),
            egui::vec2(rect.width(), 2.0),
        ))
    } else {
        section.map(|s| {
            egui::Rect::from_min_size(
                egui::pos2(s.header_rect.min.x, s.header_rect.max.y + 1.0),
                egui::vec2(s.header_rect.width(), 2.0),
            )
        })
    };
    WorkspaceDrop {
        slot,
        preceding: local_slot.checked_sub(1).map(|i| cards[i].0),
        following: next.map(|(index, _)| *index),
        category: section.map(|s| s.id),
        marker,
    }
}

/// 최초 프레임은 제외하고 활성 인덱스가 바뀔 때만 자동 스크롤해 사용자 스크롤을 유지한다.
pub(crate) fn should_scroll_to_active_workspace(
    prev: Option<Option<usize>>,
    current: Option<usize>,
) -> bool {
    matches!(prev, Some(prev) if prev != current)
}

#[allow(clippy::cognitive_complexity)] // complexity-exempt: egui 즉시모드 draw — ScrollArea show 클로저 내부 위젯 나열이 구조적(clippy 가 클로저를 과대계상)
pub(crate) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
    tooltips: &mut Vec<egui::Rect>,
) {
    let th = props.theme;
    let slot_height = ui.max_rect().height();
    if slot_height <= 0.0 {
        // 자리가 없으면 목록을 그리지 않는다. 진행 중인 드래그는 버튼을 놓을 때 여기서 끝낸다.
        // Bay가 넘치는 동안에는 목록이 그려지지 않으므로 egui가 목록의 스크롤 위치를 그대로 갖고
        // 있고, 넘침이 풀리면 같은 자리에서 다시 보인다.
        if props.drag.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            actions.push(SidebarFullAction::DragReleased {
                drop_target: None,
                target_category: None,
            });
        }
        return;
    }

    // 전체 워크스페이스의 활성 인덱스를 기록해 실제로 바뀐 프레임에만 스크롤한다.
    let active_idx = props.workspaces.iter().position(|w| w.is_active);
    let active_scroll_track_id = props
        .scope
        .id()
        .with("sidebar_workspace_active_scroll_track");
    let prev_active_idx: Option<Option<usize>> = ui.data(|d| d.get_temp(active_scroll_track_id));
    let should_scroll_to_active = should_scroll_to_active_workspace(prev_active_idx, active_idx);
    ui.data_mut(|d| d.insert_temp(active_scroll_track_id, active_idx));

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        // egui는 자리가 좁아도 이 높이만큼 뷰포트를 잡는다. 받은 자리보다 크지 않게 한다.
        .min_scrolled_height(DEFAULT_MIN_SCROLLED_HEIGHT.value().min(slot_height))
        .show(ui, |ui| {
            // 행 배경·구분선 사이가 벌어지지 않도록 행 간격은 없애고 섹션 간격만 별도로 준다.
            ui.spacing_mut().item_spacing.y = 0.0;
            vspace(ui, th.spacing_sm);
            let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
            let mut section_spans: Vec<SectionSpan> = Vec::new();

            if let Some(sections) = props.categories {
                for (sec_i, section) in sections.iter().enumerate() {
                    let first_card = card_rects.len();
                    // 헤더 앞의 간격도 이 섹션 드롭 영역에 포함한다.
                    if sec_i > 0 {
                        ui.add_space(th.spacing_md.value());
                    }
                    let header = draw_category_header(
                        ui,
                        th,
                        &section.label,
                        section.collapsed,
                        section.entries.len(),
                        props.scope.category_header_id(section.id),
                    );
                    *resize_priority_hovered |= header.hovered;
                    // 카테고리 키캡은 오른쪽에 표시하고 접힘 상태 chevron은 유지한다.
                    if props.category_switch_held
                        && let Some(digit) = crate::keycap::category_digit(props.kb, sec_i)
                    {
                        let active_sec = section.entries.iter().any(|(_, ws)| ws.is_active);
                        let fade = tasty_ui_widgets::num_keycap_fade(
                            ui.ctx(),
                            th,
                            ("cat_header", u64::from(section.id)),
                            props.category_switch_held,
                        );
                        let pad = th.spacing_sm.value();
                        let half = crate::keycap::keycap_size(th) / 2.0;
                        let center =
                            egui::pos2(header.rect.max.x - pad - half, header.rect.center().y);
                        tasty_ui_widgets::paint_num_keycap(
                            ui.painter(),
                            th,
                            center,
                            digit,
                            active_sec,
                            fade,
                        );
                    }
                    if header.toggled {
                        actions.push(SidebarFullAction::CategoryHeaderToggle(section.id));
                    }
                    if let Some(pos) = header.context {
                        actions.push(SidebarFullAction::CategoryHeaderContextMenu {
                            cat_id: section.id,
                            x: pos.x,
                            y: pos.y,
                        });
                    }
                    if !section.collapsed && !section.entries.is_empty() {
                        // 헤더가 아래쪽 경계선을 그리므로 첫 행에 중복 선을 두지 않는다.
                        // 활성 카테고리에서만 로컬 인덱스로 키캡을 표시해 실제 전환 순서와 맞춘다.
                        let active_sec = section.entries.iter().any(|(_, ws)| ws.is_active);
                        for (row_i, (global_idx, ws)) in section.entries.iter().enumerate() {
                            if row_i > 0 {
                                draw_list_separator(ui, th, 32.0);
                            }
                            let switch_digit = if props.workspace_switch_held && active_sec {
                                crate::keycap::workspace_digit(props.kb, row_i)
                            } else {
                                None
                            };
                            draw_ws_row(
                                ui,
                                props,
                                *global_idx,
                                ws,
                                switch_digit,
                                should_scroll_to_active,
                                actions,
                                &mut card_rects,
                                resize_priority_hovered,
                                tooltips,
                            );
                        }
                    }
                    section_spans.push(SectionSpan {
                        id: section.id,
                        end_y: ui.cursor().min.y,
                        header_rect: header.rect,
                        card_range: first_card..card_rects.len(),
                    });
                }
            } else {
                draw_section_heading(ui, th, props.workspaces_heading);
                vspace(ui, th.spacing_xs);

                if props.workspaces.iter().any(|ws| !ws.closing) {
                    draw_list_separator(ui, th, 0.0);
                }

                for (i, ws) in props
                    .workspaces
                    .iter()
                    .enumerate()
                    .filter(|(_, ws)| !ws.closing)
                {
                    if !card_rects.is_empty() {
                        draw_list_separator(ui, th, 32.0);
                    }
                    let switch_digit = if props.workspace_switch_held {
                        crate::keycap::workspace_digit(props.kb, i)
                    } else {
                        None
                    };
                    draw_ws_row(
                        ui,
                        props,
                        i,
                        ws,
                        switch_digit,
                        should_scroll_to_active,
                        actions,
                        &mut card_rects,
                        resize_priority_hovered,
                        tooltips,
                    );
                }

                if props.workspaces.iter().any(|ws| !ws.closing) {
                    draw_list_separator(ui, th, 0.0);
                }
            }

            if let Some(drag) = props.drag {
                let drop = resolve_workspace_drop(&card_rects, &section_spans, drag.current_y);
                let released = !ui.input(|i| i.pointer.primary_down());
                if released {
                    actions.push(SidebarFullAction::DragReleased {
                        drop_target: drop.reorder_target(drag.ws_idx),
                        target_category: drop.category,
                    });
                } else {
                    if let Some(line) = drop.marker {
                        ui.painter().rect_filled(line, 0.0, th.accent_primary());
                    }

                    if let Some(ws) = props.workspaces.get(drag.ws_idx).filter(|ws| !ws.closing)
                        && let Some((_, first_rect)) = card_rects.first()
                    {
                        let ghost_rect = egui::Rect::from_min_size(
                            egui::pos2(
                                first_rect.min.x,
                                drag.current_y - first_rect.height() / 2.0,
                            ),
                            first_rect.size(),
                        );
                        // 드래그 중 따라다니는 고스트는 반투명이다. 대응 토큰 없음.
                        const DRAG_GHOST_ALPHA: u8 = 180;
                        let ghost_bg = th.surface_raised().with_alpha(DRAG_GHOST_ALPHA).to_egui();
                        let ghost_fg = th.text_primary().with_alpha(DRAG_GHOST_ALPHA).to_egui();
                        ui.painter().rect_filled(ghost_rect, 4.0, ghost_bg);
                        ui.painter().text(
                            ghost_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            &ws.name,
                            egui::FontId::proportional(GHOST_WS_NAME_PRIMITIVE_12.value()),
                            ghost_fg,
                        );
                    }
                }
            }

            vspace(ui, th.spacing_xs);
            // 카테고리를 사용하면 추가 버튼 대신 카테고리 메뉴에서 워크스페이스를 만든다.
            if props.categories.is_none() {
                let new_ws_resp =
                    draw_ghost_block_button(ui, th, Some(icons::PLUS), props.new_workspace_label);
                *resize_priority_hovered |= new_ws_resp.hovered();
                if new_ws_resp.clicked() {
                    actions.push(SidebarFullAction::NewWorkspace);
                }
                if new_ws_resp.secondary_clicked() {
                    let pos = new_ws_resp.interact_pointer_pos().unwrap_or_default();
                    actions.push(SidebarFullAction::NewWorkspaceContextMenu { x: pos.x, y: pos.y });
                    ui.painter().rect_stroke(
                        new_ws_resp.rect,
                        4.0,
                        egui::Stroke::new(th.focus_ring_width.value(), th.accent_success_raised()),
                        egui::StrokeKind::Inside,
                    );
                }
                vspace(ui, th.spacing_xs);
            }

            // 목록 아래 빈 배경은 새 카테고리·원격 추가 메뉴를 제공한다.
            // 실제 콘텐츠가 아니므로 리사이즈 우선권을 가로채지 않는다.
            let remaining = ui.available_size_before_wrap();
            if remaining.y > 1.0 {
                let (_bg_rect, bg_resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), remaining.y),
                    egui::Sense::click(),
                );
                if bg_resp.secondary_clicked() {
                    let pos = bg_resp.interact_pointer_pos().unwrap_or_default();
                    actions.push(SidebarFullAction::BackgroundContextMenu { x: pos.x, y: pos.y });
                }
            }
        });
}

/// ui_kit 섹션 헤딩 — font-label 대문자, muted, 좌측 패딩. 자간은 `sidebar_section_heading_tracking`(caps-wide 0.07em).
fn draw_section_heading(ui: &mut egui::Ui, th: &Theme, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: tasty_ui_widgets::label_font(th.sidebar_section_heading_font_size.value()),
            extra_letter_spacing: th
                .sidebar_section_heading_tracking(th.sidebar_section_heading_font_size)
                .value(),
            color: th.text_muted().into(),
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(job);
    let pos = egui::pos2(rect.min.x + 10.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, th.text_muted().into());
}

/// 카테고리 헤더 상호작용 결과 — 좌클릭(접힘 토글) / 우클릭(컨텍스트 메뉴 좌표).
/// `rect` 는 헤더가 차지한 영역 — 빈/접힌 섹션의 드롭 marker anchor(`SectionSpan`).
struct HeaderInteraction {
    toggled: bool,
    context: Option<egui::Pos2>,
    rect: egui::Rect,
    /// 리사이즈 우선권용 hover — `resize_priority_hovered` 참고.
    hovered: bool,
}

/// 카테고리 이름·접힘 상태·개수. 클릭은 접기·펼치기, 우클릭은 메뉴를 연다.
/// 현재는 추가 버튼이 없어 개수를 항상 표시한다.
fn draw_category_header(
    ui: &mut egui::Ui,
    th: &Theme,
    label: &str,
    collapsed: bool,
    count: usize,
    id: egui::Id,
) -> HeaderInteraction {
    let pad_top = th.sidebar_category_header_pad_y().value();
    let pad_bottom = th.sidebar_category_header_pad_y().value();
    let pad_left = th.sidebar_category_header_pad_x().value();
    let pad_right = th.sidebar_category_header_pad_x().value();
    let gap = th.spacing_xs.value();
    let label_h = 18.0; // draw_section_heading 헤딩 행 높이와 동일.
    let total_h = pad_top + label_h + pad_bottom;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), total_h),
        egui::Sense::hover(),
    );
    let resp = ui.interact(rect, id, egui::Sense::click());
    let border_w = th.border_width.value();
    ui.painter()
        .rect_filled(rect, 0.0, th.sidebar_category_header_bg().to_egui());
    let border = th.sidebar_category_header_border().to_egui_premultiplied();
    ui.painter().hline(
        rect.x_range(),
        rect.min.y,
        egui::Stroke::new(border_w, border),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.max.y,
        egui::Stroke::new(border_w, border),
    );
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, th.hover_overlay.to_egui_premultiplied());
    }
    let row_center_y = rect.min.y + pad_top + label_h / 2.0;
    let chevron_size = 12.0;
    let chevron_rect = egui::Rect::from_center_size(
        egui::pos2(rect.min.x + pad_left + chevron_size / 2.0, row_center_y),
        egui::vec2(chevron_size, chevron_size),
    );
    let icon = if collapsed {
        icons::CHEVRON_RIGHT
    } else {
        icons::CHEVRON_DOWN
    };
    let fg = th.sidebar_category_header_fg();
    icon.image(chevron_size, fg.into())
        .paint_at(ui, chevron_rect);
    let text_x = chevron_rect.max.x + gap;
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &label.to_uppercase(),
        0.0,
        egui::TextFormat {
            font_id: tasty_ui_widgets::label_font(th.sidebar_section_heading_font_size.value()),
            extra_letter_spacing: th
                .sidebar_section_heading_tracking(th.sidebar_section_heading_font_size)
                .value(),
            color: fg.into(),
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(job);
    let pos = egui::pos2(text_x, row_center_y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, fg.into());
    let mut count_job = egui::text::LayoutJob::default();
    count_job.append(
        &count.to_string(),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::monospace(th.sidebar_category_header_count_font_size().value()),
            color: th.sidebar_category_header_count_fg().into(),
            ..Default::default()
        },
    );
    let count_galley = ui.painter().layout_job(count_job);
    let count_pos = egui::pos2(
        rect.max.x - pad_right - count_galley.size().x,
        row_center_y - count_galley.size().y / 2.0,
    );
    ui.painter().galley(
        count_pos,
        count_galley,
        th.sidebar_category_header_count_fg().into(),
    );
    let context = resp
        .secondary_clicked()
        .then(|| resp.interact_pointer_pos().unwrap_or_default());
    HeaderInteraction {
        toggled: resp.clicked(),
        context,
        rect,
        hovered: resp.hovered(),
    }
}

/// 워크스페이스 행과 드래그 영역을 그린다. 액션 대상은 전역 인덱스다.
#[allow(clippy::too_many_arguments)] // reason: 표시 입력은 이미 props 로 묶었고 남은 넷은 호출부가 루프 밖에서 따로 쓰는 &mut 출력이다
fn draw_ws_row(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    global_idx: usize,
    ws: &WorkspaceEntryView,
    // 호출부가 활성 카테고리의 로컬 슬롯 키를 결정한다. 없으면 상태 점을 유지한다.
    switch_digit: Option<&str>,
    should_scroll_to_active: bool,
    actions: &mut Vec<SidebarFullAction>,
    card_rects: &mut Vec<(usize, egui::Rect)>,
    resize_priority_hovered: &mut bool,
    tooltips: &mut Vec<egui::Rect>,
) {
    let th = props.theme;
    let fade = tasty_ui_widgets::num_keycap_fade(
        ui.ctx(),
        th,
        (props.scope, "ws_full", ws.id),
        props.workspace_switch_held,
    );
    // 행 채움은 내용보다 먼저 칠해야 하므로 카드 응답의 hover를 그리기 전에 읽는다. 카드를 처음 그리는
    // 프레임에는 응답이 없어 hover 가 아니다.
    let card_id = props.scope.card_id(ws.id);
    let hovered = ui.ctx().read_response(card_id).is_some_and(|r| r.hovered());
    let card = draw_workspace_card(
        ui,
        th,
        ws,
        hovered,
        props.mirror_pill_label,
        switch_digit,
        fade,
    );
    let card_rect = card.rect;
    if ws.is_active && should_scroll_to_active {
        // align=None → 이미 뷰포트 안이면 스크롤 무변화, 밖이면 최소 이동으로만 보정.
        ui.scroll_to_rect(card_rect, None);
    }
    let card_response = ui.interact(card_rect, card_id, egui::Sense::click_and_drag());
    *resize_priority_hovered |= card_response.hovered();
    tooltips.extend(card_status::show_card_tooltips(
        ui,
        th,
        ws,
        &card,
        &card_response,
        props.occupied_hover,
        props.mirror_hover,
        props.work_area.tooltip_placement(),
    ));

    if card_response.clicked() {
        actions.push(SidebarFullAction::WorkspaceClicked(global_idx));
    }

    if card_response.secondary_clicked() {
        let pos = card_response.interact_pointer_pos().unwrap_or_default();
        actions.push(SidebarFullAction::WorkspaceContextMenu {
            ws_idx: global_idx,
            x: pos.x,
            y: pos.y,
        });
        ui.painter().rect_stroke(
            card_rect,
            4.0,
            egui::Stroke::new(th.focus_ring_width.value(), th.accent_success_raised()),
            egui::StrokeKind::Inside,
        );
    }

    if card_response.drag_started_by(egui::PointerButton::Primary) {
        let y = card_response
            .interact_pointer_pos()
            .map(|p| p.y)
            .unwrap_or(0.0);
        actions.push(SidebarFullAction::DragStart {
            ws_idx: global_idx,
            y,
        });
    }

    if card_response.dragged_by(egui::PointerButton::Primary)
        && let Some(drag) = props.drag
        && drag.ws_idx == global_idx
        && let Some(pos) = card_response.interact_pointer_pos()
    {
        actions.push(SidebarFullAction::DragUpdate { y: pos.y });
    }

    card_rects.push((global_idx, card_rect));
}

/// 워크스페이스 목록의 1px 수평 구분선 (디자인 `separator` 토큰).
/// 블록 상하 보더는 `left_inset=0`, 행 사이 구분선은 `left_inset=32`(디자인
/// `margin-left:32px`). `separator` 는 premultiplied 반투명 바이트로 저장돼 있어
/// `to_egui_premultiplied()` 로 변환한다.
fn draw_list_separator(ui: &mut egui::Ui, th: &Theme, left_inset: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), th.border_width.value()),
        egui::Sense::hover(),
    );
    let line = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + left_inset, rect.min.y),
        egui::vec2(
            (rect.width() - left_inset).max(0.0),
            th.border_width.value(),
        ),
    );
    ui.painter()
        .rect_filled(line, 0.0, th.separator.to_egui_premultiplied());
}

/// 워크스페이스 행의 move 글리프. 이름 뒤, 배지 묶음 앞에 놓인다.
fn paint_move_source_row_glyph(ui: &mut egui::Ui, th: &Theme) {
    let size = tasty_ui_widgets::move_source_glyph_size(th);
    let (slot, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    tasty_ui_widgets::paint_move_source_glyph(ui, th, slot);
}

/// Full 사이드바의 workspace card 1 장 — Frame::show 로 직접 그리고 점유한 rect 반환.
#[allow(clippy::too_many_arguments)] // reason: props 뭉치 대신 말단 표시값만 받아 카드 그리기를 사이드바 상태에서 떼어 둔다 — 묶으면 그 분리가 사라진다
fn draw_workspace_card(
    ui: &mut egui::Ui,
    th: &Theme,
    ws: &WorkspaceEntryView,
    // 카드 응답의 hover. 비활성 카드의 행 채움(받침)을 정한다.
    hovered: bool,
    mirror_pill_label: &str,
    // Some(digit) 면 status dot 자리에 숫자 키캡(switch-number overlay)을 그린다.
    switch_digit: Option<&str>,
    // switch-number overlay 등장 페이드 계수(0..=1, motion-ui-fast 90ms).
    switch_fade: f32,
) -> CardPaint {
    // hover 채움은 받침에 들어가고 점·스피너·키캡·글자는 그 위에 그린다.
    let pressed = hovered && ui.input(|i| i.pointer.primary_down());
    let state = RowState::of(true, ws.is_active, hovered, pressed);
    let bg = state.fill(th);

    // 행 배경은 모서리와 바깥 여백 없이 사이드바 폭을 채운다.
    // 제목·REMOTE 줄·부제·설명은 모두 점 슬롯, 숫자 칸과 간격 뒤에서 시작한다.
    let body_indent = tasty_ui_widgets::workspace_row_body_offset(ui, th, ws.busy_count);
    let frame = egui::Frame::new().fill(bg).inner_margin(egui::Margin {
        left: th.workspace_row_padding_x().value() as i8,
        right: card_inner_margin_x(th),
        top: card_inner_margin_y(th),
        bottom: card_inner_margin_y(th),
    });

    let mut dot_slot = card_status::DotSlot::default();
    let mut remote_line = None;
    let mut refusal = None;
    let response = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            dot_slot = card_status::paint_dot_slot(ui, th, ws, state, switch_digit, switch_fade);
            let name_color = state.label(th, RowParent::Mantle, th.text_secondary());

            // 배지 폭을 먼저 확보하고 남은 폭에 이름을 줄여 표시한다.
            // 오른쪽부터 그리므로 Completion 뒤에 NeedsInput을 넣어 왼쪽에 배치한다.
            // 이름 뒤 순서는 move 글리프 · 거절 표지 · 배지 묶음이고 배지가 가장 오른쪽이다.
            // 끝 칸 항목 사이는 행 간격(space-sm)이다.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let item_gap = (th.spacing_sm.value() - ui.spacing().item_spacing.x).max(0.0);
                let mut placed = tasty_ui_widgets::workspace_attention_badges(
                    ui,
                    th,
                    ws.needs_input_count,
                    ws.completion_count,
                );
                if ws.attach_refusal.is_some() {
                    if placed {
                        ui.add_space(item_gap);
                    }
                    refusal = Some(tasty_ui_widgets::paint_attach_refusal_mark(ui, th).rect);
                    placed = true;
                }
                if ws.move_source {
                    if placed {
                        ui.add_space(item_gap);
                    }
                    paint_move_source_row_glyph(ui, th);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&ws.name)
                                .size(th.font_size_body.value())
                                .color(name_color),
                        )
                        .truncate(),
                    );
                });
            });
        });

        // mirror 표시는 부제 유무와 무관하게 이름 아래 별도 줄에 둔다.
        if ws.is_mirror {
            vspace(ui, STRUCT_GAP_1);
            let resp = ui.horizontal(|ui| {
                ui.add_space(body_indent);
                card_status::remote_line(ui, th, ws, state, mirror_pill_label);
            });
            remote_line = Some(resp.response.rect);
        }

        if !ws.subtitle.is_empty() {
            vspace(ui, STRUCT_GAP_1);
            ui.horizontal(|ui| {
                ui.add_space(body_indent);
                // 부제는 이름과 정렬하고 일반 UI 글꼴을 사용한다.
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&ws.subtitle)
                            .size(th.sidebar_button_label_font_size.value())
                            .color(state.meta(th, RowParent::Mantle)),
                    )
                    .truncate(),
                );
            });
        }

        if !ws.description.is_empty() {
            vspace(ui, STRUCT_GAP_3);
            ui.horizontal(|ui| {
                ui.add_space(body_indent);
                // 설명은 이름과 정렬하고 최대 두 줄로 줄인다.
                let size = th.font_size_caption.value();
                let mut job = egui::text::LayoutJob {
                    wrap: egui::text::TextWrapping {
                        max_width: ui.available_width(),
                        max_rows: 2,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                job.append(
                    &ws.description,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(size),
                        color: if ws.is_active {
                            th.text_on_active()
                        } else {
                            th.text_placeholder()
                        }
                        .into(),
                        line_height: Some(size * th.line_height_ui),
                        ..Default::default()
                    },
                );
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                ui.label(galley);
            });
        }
    });

    let card_rect = response.response.rect;

    // 활성 표시선은 행 안쪽에 그려 상태 점과 겹치지 않게 한다.
    if ws.is_active {
        let bar = egui::Rect::from_min_size(
            card_rect.min,
            egui::vec2(
                th.workspace_row_active_bar_width().value(),
                card_rect.height(),
            ),
        );
        ui.painter().rect_filled(bar, 0.0, th.accent_primary());
    }

    CardPaint {
        rect: card_rect,
        loading: dot_slot.loading,
        occupied_dot: dot_slot.occupied_dot,
        running_count: dot_slot.running_count,
        remote_line,
        refusal,
    }
}
