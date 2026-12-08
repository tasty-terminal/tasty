//! 앱 상태 없이 사이드바를 그려 사용자 동작을 반환한다. 호출부가 상태를 읽고 결과를 반영한다.

pub(super) mod card_status;

use super::widgets;
use crate::adapters::ui::attach_loading as loading;
use crate::adapters::ui::{brand, icons};
use crate::theme::Theme;
use tasty_ui_widgets::LoadingPlacement;
use tasty_ui_widgets::tokens::STRUCT_GAP_2;
use tasty_ui_widgets::vspace;

/// 사이드바의 워크스페이스 행 입력.
#[derive(Debug, Clone)]
pub struct WorkspaceEntryView {
    pub loading_since: Option<std::time::Instant>,
    pub name: String,
    pub subtitle: String,
    pub description: String,
    pub busy_count: usize,
    /// 이 워크스페이스에서 `Completion` kind 로 attention 중인 surface 개수. full 은
    /// 우측(기존 자리) 파란 숫자 배지, collapsed 는 dot 으로 표현(`> 0` 조건, 단
    /// `needs_input_count` 가 dot 색 우선순위에서 이긴다).
    pub completion_count: usize,
    /// 이 워크스페이스에서 `NeedsInput` kind 로 attention 중인 surface 개수. full 은
    /// 좌측(Completion 배지가 있으면 그 왼쪽, 없으면 단독으로 우측) 노란 숫자 배지.
    /// `Completion` 보다 우선순위가 높다 — collapsed dot 은 이 값이 0 초과면 항상
    /// 노랑을 택한다.
    pub needs_input_count: usize,
    /// 다른 클라이언트가 점유 중인지. 점 또는 아바타 둘레의 링으로 표시한다.
    pub attached: bool,
    /// 이 워크스페이스가 원격을 attach 한 client mirror 인지 (하늘색 인디케이터, 항상 켜짐).
    pub is_mirror: bool,
    pub is_active: bool,
    /// 이동 대기 대상이 이 워크스페이스 안에 있고 화면에 보이지 않는지. move 글리프로 표시한다.
    pub move_source: bool,
    /// 저장된 원격 행을 연결하지 못했으면 행 끝 경고 표지의 툴팁(무엇인지, 프로필 → 원격 workspace, 이유).
    pub attach_refusal: Option<String>,
    /// 저장된 원격 행이면 그 연결 상태. REMOTE 줄의 Tag·상태어와 레일 칩을 정한다.
    pub row_state: Option<tasty_ui_widgets::RemoteRowState>,
}

/// 카테고리별 행과 전역 인덱스. 클릭·드래그 동작이 같은 워크스페이스를 가리키도록 전역 인덱스를 유지한다.
#[derive(Debug, Clone)]
pub struct CategorySectionView {
    pub id: crate::model::WorkspaceCategoryId,
    /// 표시 라벨 — normal(예약) 은 "워크스페이스" heading, 그 외 카테고리 이름.
    pub label: String,
    pub collapsed: bool,
    /// (전역 인덱스, 행 뷰) 목록.
    pub entries: Vec<(usize, WorkspaceEntryView)>,
}

/// Full sidebar 의 view 입력. labels 는 사전 번역.
pub struct SidebarFullProps<'a> {
    pub theme: &'a Theme,
    /// 워크스페이스 slot 키캡 문자를 읽을 키바인딩 설정 (switch-number overlay).
    pub kb: &'a crate::settings::KeybindingSettings,
    pub workspaces: &'a [WorkspaceEntryView],
    /// `Some` 이면 카테고리 섹션으로 그룹 렌더(토글 on), `None` 이면 기존 평면 렌더.
    pub categories: Option<&'a [CategorySectionView]>,
    pub drag: Option<DragSnapshot>,
    pub notifications: Option<&'a tasty_ui_widgets::NotificationSummary<'a>>,
    pub tools_label: &'a str,
    pub collapse_label: &'a str,
    pub plugins_label: &'a str,
    pub settings_label: &'a str,
    pub new_workspace_label: &'a str,
    pub workspaces_heading: &'a str,
    pub occupied_hover: &'a str,
    /// mirror(원격 워크스페이스 로컬 mirror) pill 의 hover tooltip.
    pub mirror_hover: &'a str,
    /// mirror pill 라벨 텍스트(예: "Remote") — 표시 시 `.to_uppercase()` 적용.
    pub mirror_pill_label: &'a str,
    /// "확인 필요" plugin 개수. >0 이면 Plugins 버튼에 danger 배지를 그린다.
    pub plugin_alert: usize,
    /// 워크스페이스 전환 modifier가 눌렸는지. 상태 점 대신 설정된 슬롯 키캡을 표시한다.
    pub workspace_switch_held: bool,
    /// 카테고리 전환 modifier가 눌렸는지. 헤더에 해당 슬롯 키캡을 표시한다.
    pub category_switch_held: bool,
}

/// 진행 중인 workspace drag-and-drop 의 스냅샷. 호출처가 매 프레임 view 에 전달.
#[derive(Debug, Clone, Copy)]
pub struct DragSnapshot {
    pub ws_idx: usize,
    pub current_y: f32,
}

/// Collapsed sidebar 의 view 입력.
pub struct SidebarCollapsedProps<'a> {
    pub theme: &'a Theme,
    /// 워크스페이스 slot 키캡 문자를 읽을 키바인딩 설정 (switch-number overlay).
    pub kb: &'a crate::settings::KeybindingSettings,
    pub workspaces: &'a [WorkspaceEntryView],
    /// `Some` 이면 카테고리 그룹으로 렌더(토글 on) — `---` 버튼 + 소속 아바타.
    /// `None` 이면 기존 평면 아바타 나열.
    pub categories: Option<&'a [CategorySectionView]>,
    pub notifications: Option<&'a tasty_ui_widgets::NotificationSummary<'a>>,
    pub tools_hover: &'a str,
    /// "확인 필요" plugin 개수. >0 이면 Plugins 레일 버튼에 danger 배지.
    pub plugin_alert: usize,
    /// 워크스페이스 전환 modifier가 눌렸는지. 문자 아이콘 대신 슬롯 키캡을 표시한다.
    pub workspace_switch_held: bool,
    /// 카테고리 전환 modifier가 눌렸는지. 카테고리 버튼 자리에 설정된 슬롯 키캡을 표시한다.
    pub category_switch_held: bool,
}

/// Full sidebar view 가 보고하는 사용자 의도. wrapper 가 state mutation 으로 변환.
#[derive(Debug, Clone)]
pub enum SidebarFullAction {
    Collapse,
    Plugins,
    Settings,
    ToolsClicked(egui::Rect),
    NotificationsClicked(egui::Rect),
    WorkspaceClicked(usize),
    WorkspaceContextMenu {
        ws_idx: usize,
        x: f32,
        y: f32,
    },
    DragStart {
        ws_idx: usize,
        y: f32,
    },
    DragUpdate {
        y: f32,
    },
    /// 마우스 떼짐 — drop_target은 이동 후 전역 인덱스이며 자기 앞뒤 슬롯은 None.
    /// `target_category` 는 그룹 모드에서 드롭 위치가 속한 카테고리 id(평면 모드는 None).
    /// 소속이 다르면 카테고리 이동, 같으면 순서 변경.
    DragReleased {
        drop_target: Option<usize>,
        target_category: Option<crate::model::WorkspaceCategoryId>,
    },
    NewWorkspace,
    /// "New workspace" 버튼 우클릭 — 프리셋으로 새 워크스페이스 생성 진입점.
    NewWorkspaceContextMenu {
        x: f32,
        y: f32,
    },
    /// 카테고리 헤더 클릭 — 접힘/펼침 토글.
    CategoryHeaderToggle(crate::model::WorkspaceCategoryId),
    /// 카테고리 헤더 우클릭 — 카테고리 컨텍스트 메뉴(이름변경/삭제/새 카테고리).
    CategoryHeaderContextMenu {
        cat_id: crate::model::WorkspaceCategoryId,
        x: f32,
        y: f32,
    },
    /// 사이드바 빈 배경 우클릭 — 새 카테고리 · 원격 워크스페이스 추가.
    BackgroundContextMenu {
        x: f32,
        y: f32,
    },
}

/// Collapsed sidebar view 가 보고하는 사용자 의도.
#[derive(Debug, Clone)]
pub enum SidebarCollapsedAction {
    Expand,
    Plugins,
    Settings,
    ToolsClicked(egui::Rect),
    NotificationsClicked(egui::Rect),
    WorkspaceClicked(usize),
    NewWorkspace,
    /// "+" 아이콘 우클릭 — 프리셋으로 새 워크스페이스 생성 진입점.
    NewWorkspaceContextMenu {
        x: f32,
        y: f32,
    },
    /// 레일 `---` 카테고리 버튼 클릭 — 우측 앵커드 팝업 열기. `anchor` 는 버튼 rect.
    RailCategoryClicked {
        cat_id: crate::model::WorkspaceCategoryId,
        anchor: egui::Rect,
    },
}

/// [`draw_full_sidebar_view`] 의 반환값 — 사용자 액션 + 가장자리 리사이즈 우선권 판정.
pub struct SidebarFullDrawResult {
    pub actions: Vec<SidebarFullAction>,
    /// 실제 버튼·행 위에서는 창 가장자리 리사이즈보다 위젯 조작을 우선한다.
    /// 빈 배경의 우클릭 영역은 제외해 리사이즈가 가능하게 한다.
    pub resize_priority_hovered: bool,
}

/// [`draw_collapsed_sidebar_view`] 의 반환값 — [`SidebarFullDrawResult`] 와 동형.
pub struct SidebarCollapsedDrawResult {
    pub actions: Vec<SidebarCollapsedAction>,
    /// [`SidebarFullDrawResult::resize_priority_hovered`] 참고 — collapsed 레일의
    /// 펼치기 버튼/Tools/Plugins/Settings/카테고리 `---` 버튼/워크스페이스 아바타 위인지.
    pub resize_priority_hovered: bool,
}

// 배율이 필요한 치수는 Theme에서 읽는다.
pub(super) fn btn_height(th: &Theme) -> f32 {
    th.item_height_tab.value()
}
fn collapsed_icon_size(th: &Theme) -> egui::Vec2 {
    egui::vec2(
        th.sidebar_collapsed_slot_width.value(),
        th.sidebar_collapsed_icon_height.value(),
    )
}

/// Plugins 버튼의 "확인 필요" danger 배지 (개수 표기 pill). `inline_right=true`
/// (확장 사이드바)는 버튼 우측 가장자리 세로 중앙에, false(축소 레일)는 아이콘
/// 우상단 모서리에 그린다.
pub(super) fn paint_alert_badge(
    ui: &egui::Ui,
    th: &Theme,
    btn_rect: egui::Rect,
    count: usize,
    inline_right: bool,
) {
    let h = 15.0;
    let galley = ui.painter().layout_no_wrap(
        count.to_string(),
        egui::FontId::proportional(th.badge_font_size().value()),
        egui::Color32::from(th.text_on_accent()),
    );
    let pad = 4.0;
    let w = (galley.size().x + pad * 2.0).max(h);
    let center = if inline_right {
        egui::pos2(btn_rect.right() - w / 2.0 - 10.0, btn_rect.center().y)
    } else {
        egui::pos2(
            btn_rect.right() - w / 2.0 - 1.0,
            btn_rect.top() + h / 2.0 + 1.0,
        )
    };
    let badge_rect = egui::Rect::from_center_size(center, egui::vec2(w, h));
    ui.painter()
        .rect_filled(badge_rect, h / 2.0, egui::Color32::from(th.accent_danger()));
    let gp = egui::pos2(
        badge_rect.center().x - galley.size().x / 2.0,
        badge_rect.center().y - galley.size().y / 2.0,
    );
    ui.painter()
        .galley(gp, galley, egui::Color32::from(th.text_on_accent()));
}
fn collapsed_ws_size(th: &Theme) -> egui::Vec2 {
    egui::vec2(
        th.sidebar_collapsed_slot_width.value(),
        th.sidebar_collapsed_workspace_height.value(),
    )
}

/// Pure view: full sidebar 내부 (SidePanel 안쪽 ui) 를 그리고 action 리스트
/// 를 반환. 호출처는 SidePanel 을 직접 연다.
pub fn draw_full_sidebar_view(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
) -> SidebarFullDrawResult {
    let mut actions: Vec<SidebarFullAction> = Vec::new();
    let mut resize_priority_hovered = false;

    egui::TopBottomPanel::top("workspace_sidebar_header")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            widgets::header::draw(ui, props, &mut actions, &mut resize_priority_hovered);
        });

    egui::TopBottomPanel::bottom("workspace_sidebar_bottom")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            widgets::notifications::draw(ui, props, &mut actions, &mut resize_priority_hovered);
            widgets::toolbar::draw(ui, props, &mut actions, &mut resize_priority_hovered);
        });

    widgets::workspaces::draw(ui, props, &mut actions, &mut resize_priority_hovered);

    SidebarFullDrawResult {
        actions,
        resize_priority_hovered,
    }
}

/// Pure view: collapsed sidebar 내부.
pub fn draw_collapsed_sidebar_view(
    ui: &mut egui::Ui,
    props: &SidebarCollapsedProps<'_>,
) -> SidebarCollapsedDrawResult {
    let mut actions: Vec<SidebarCollapsedAction> = Vec::new();
    let mut resize_priority_hovered = false;
    let th = props.theme;

    egui::TopBottomPanel::top("workspace_sidebar_collapsed_header")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            vspace(ui, th.spacing_sm);
            ui.vertical_centered(|ui| {
                let logo_size = th.sidebar_logo_collapsed_size.value();
                let logo_vec = egui::vec2(logo_size, logo_size);
                let (logo_rect, _) = ui.allocate_exact_size(logo_vec, egui::Sense::hover());
                egui::Image::from_bytes(brand::LOGO_URI, brand::LOGO_PNG)
                    .fit_to_exact_size(logo_vec)
                    .paint_at(ui, logo_rect);
                vspace(ui, th.spacing_xs);
                let (rect, resp) =
                    ui.allocate_exact_size(collapsed_icon_size(th), egui::Sense::click());
                resize_priority_hovered |= resp.hovered();
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(rect, 4.0, th.hover_overlay.to_egui_premultiplied());
                }
                let color: egui::Color32 = if resp.hovered() {
                    th.text_secondary().into()
                } else {
                    th.glyph_dim().into()
                };
                let sz = th.icon_glyph_size_md.value();
                icons::CHEVRONS_RIGHT.image(sz, color).paint_at(
                    ui,
                    egui::Rect::from_center_size(rect.center(), egui::vec2(sz, sz)),
                );
                if resp.clicked() {
                    actions.push(SidebarCollapsedAction::Expand);
                }
            });
            vspace(ui, th.spacing_sm);
        });

    egui::TopBottomPanel::bottom("workspace_sidebar_collapsed_bottom")
        .frame(egui::Frame::NONE)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if let Some(summary) = props.notifications {
                    let response = tasty_ui_widgets::notification_summary(ui, th, summary, true);
                    resize_priority_hovered |= response.hovered();
                    if response.clicked() {
                        actions.push(SidebarCollapsedAction::NotificationsClicked(response.rect));
                    }
                    vspace(ui, th.spacing_xs);
                }
                ui.separator();
                vspace(ui, STRUCT_GAP_2);

                let (tools_btn_rect, tools_resp) =
                    ui.allocate_exact_size(collapsed_icon_size(th), egui::Sense::click());
                resize_priority_hovered |= tools_resp.hovered();
                paint_icon_button(ui, th, tools_btn_rect, &tools_resp, icons::TOOLS);
                let tools_resp = tools_resp.on_hover_text(props.tools_hover);
                if tools_resp.clicked() {
                    actions.push(SidebarCollapsedAction::ToolsClicked(tools_btn_rect));
                }
                vspace(ui, STRUCT_GAP_2);

                let (rect, resp) =
                    ui.allocate_exact_size(collapsed_icon_size(th), egui::Sense::click());
                resize_priority_hovered |= resp.hovered();
                paint_icon_button(ui, th, rect, &resp, icons::PLUG);
                if resp.clicked() {
                    actions.push(SidebarCollapsedAction::Plugins);
                }
                if props.plugin_alert > 0 {
                    paint_alert_badge(ui, th, rect, props.plugin_alert, false);
                }
                vspace(ui, STRUCT_GAP_2);

                let (rect, resp) =
                    ui.allocate_exact_size(collapsed_icon_size(th), egui::Sense::click());
                resize_priority_hovered |= resp.hovered();
                paint_icon_button(ui, th, rect, &resp, icons::SETTINGS);
                if resp.clicked() {
                    actions.push(SidebarCollapsedAction::Settings);
                }
                vspace(ui, th.spacing_md);
            });
        });

    ui.vertical_centered(|ui| {
        vspace(ui, th.spacing_xs);
        if let Some(sections) = props.categories {
            // 접힌·빈 카테고리도 버튼을 표시하며 해당 modifier를 누르면 슬롯 키캡으로 바꾼다.
            for (sec_i, section) in sections.iter().enumerate() {
                let cat_keycap = if props.category_switch_held {
                    crate::adapters::ui::switch_overlay::category_digit(props.kb, sec_i).map(|d| {
                        let active = section.entries.iter().any(|(_, ws)| ws.is_active);
                        let fade = crate::adapters::ui::switch_overlay::appear_fade(
                            ui.ctx(),
                            th,
                            ("cat_rail", u64::from(section.id)),
                            props.category_switch_held,
                        );
                        (d, active, fade)
                    })
                } else {
                    None
                };
                if let Some(anchor) =
                    draw_rail_category_button(ui, th, cat_keycap, &mut resize_priority_hovered)
                {
                    actions.push(SidebarCollapsedAction::RailCategoryClicked {
                        cat_id: section.id,
                        anchor,
                    });
                }
                if !section.collapsed {
                    let active_sec = section.entries.iter().any(|(_, ws)| ws.is_active);
                    for (row_i, (global_idx, ws)) in section.entries.iter().enumerate() {
                        let switch_digit = if props.workspace_switch_held && active_sec {
                            crate::adapters::ui::switch_overlay::workspace_digit(props.kb, row_i)
                        } else {
                            None
                        };
                        draw_collapsed_avatar(
                            ui,
                            props,
                            *global_idx,
                            ws,
                            switch_digit,
                            &mut actions,
                            &mut resize_priority_hovered,
                        );
                    }
                }
            }
        } else {
            // 카테고리가 없으면 첫 아바타 위에 카테고리 선과 같은 색·굵기의 구분선을 둔다.
            let (divider, _) = ui.allocate_exact_size(
                tasty_ui_widgets::rail_flat_divider_size(th),
                egui::Sense::hover(),
            );
            tasty_ui_widgets::paint_rail_flat_divider(ui.painter(), th, divider);
            vspace(ui, th.spacing_xs);
            for (i, ws) in props.workspaces.iter().enumerate() {
                let switch_digit = if props.workspace_switch_held {
                    crate::adapters::ui::switch_overlay::workspace_digit(props.kb, i)
                } else {
                    None
                };
                draw_collapsed_avatar(
                    ui,
                    props,
                    i,
                    ws,
                    switch_digit,
                    &mut actions,
                    &mut resize_priority_hovered,
                );
            }
        }

        if props.categories.is_none() {
            vspace(ui, STRUCT_GAP_2);
            let (rect, resp) =
                ui.allocate_exact_size(collapsed_icon_size(th), egui::Sense::click());
            resize_priority_hovered |= resp.hovered();
            paint_icon_button(ui, th, rect, &resp, icons::PLUS);
            if resp.clicked() {
                actions.push(SidebarCollapsedAction::NewWorkspace);
            }
            if resp.secondary_clicked() {
                let pos = resp.interact_pointer_pos().unwrap_or_default();
                actions
                    .push(SidebarCollapsedAction::NewWorkspaceContextMenu { x: pos.x, y: pos.y });
                ui.painter().rect_stroke(
                    rect,
                    4.0,
                    egui::Stroke::new(th.focus_ring_width.value(), th.accent_success_raised()),
                    egui::StrokeKind::Inside,
                );
            }
        }
    });

    SidebarCollapsedDrawResult {
        actions,
        resize_priority_hovered,
    }
}

/// 디자인의 ghost variant block button — 사이드바 좌측 정렬 버튼 공통 (Full
/// New Workspace / Tools / Plugins / Settings). 평소 subtext1 (text-secondary),
/// hover 시 text (text-primary) + overlay_hover 배경, pressed 시 overlay_active.
pub(super) fn draw_ghost_block_button(
    ui: &mut egui::Ui,
    th: &Theme,
    leading_icon: Option<icons::Icon>,
    label: &str,
) -> egui::Response {
    let full_width = ui.available_width();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(full_width, btn_height(th)), egui::Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    if pressed {
        ui.painter()
            .rect_filled(rect, 4.0, th.active_overlay.to_egui_premultiplied());
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, th.hover_overlay.to_egui_premultiplied());
    }
    let color: egui::Color32 = if resp.hovered() || pressed {
        th.text_primary().into()
    } else {
        th.text_secondary().into()
    };
    let mut text_x = rect.min.x + 10.0;
    if let Some(icon) = leading_icon {
        let icon_size = 16.0;
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(text_x, rect.center().y - icon_size / 2.0),
            egui::vec2(icon_size, icon_size),
        );
        icon.image(icon_size, color).paint_at(ui, icon_rect);
        text_x = icon_rect.max.x + 8.0;
    }
    ui.painter().text(
        egui::pos2(text_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(th.sidebar_button_label_font_size.value()),
        color,
    );
    resp
}

/// Collapsed 측 IconButton — hover 배경 + SVG icon 그리기 helper.
fn paint_icon_button(
    ui: &mut egui::Ui,
    th: &Theme,
    rect: egui::Rect,
    resp: &egui::Response,
    icon: icons::Icon,
) {
    // pressed (마우스 누른 채 위) > hover > idle. pressed 가 우선, 배경만 강화.
    let radius = th.corner_radius.value();
    let pressed = resp.is_pointer_button_down_on();
    if pressed {
        ui.painter()
            .rect_filled(rect, radius, th.active_overlay.to_egui_premultiplied());
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, th.hover_overlay.to_egui_premultiplied());
    }
    let color: egui::Color32 = if resp.hovered() || pressed {
        th.text_secondary().into()
    } else {
        // 물러나는 chrome glyph — `glyph-dim`.
        th.glyph_dim().into()
    };
    let icon_size = th.icon_glyph_size_md.value();
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(icon_size, icon_size));
    icon.image(icon_size, color).paint_at(ui, icon_rect);
}

/// 카테고리 레일 버튼. 클릭한 영역을 팝업 위치 계산에 넘긴다.
/// keycap이 있으면 선 대신 슬롯 키캡을 표시한다.
fn draw_rail_category_button(
    ui: &mut egui::Ui,
    th: &Theme,
    keycap: Option<(&str, bool, f32)>,
    resize_priority_hovered: &mut bool,
) -> Option<egui::Rect> {
    let w = th.sidebar_collapsed_slot_width.value();
    let h = th.spacing_lg.value();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    *resize_priority_hovered |= resp.hovered();
    // 시안 RailCategoryBtn은 버튼 바탕에 radius-sm을 쓴다(아바타는 radius).
    let radius = th.corner_radius_sm.value();
    let pressed = resp.is_pointer_button_down_on();
    if pressed {
        ui.painter()
            .rect_filled(rect, radius, th.active_overlay.to_egui_premultiplied());
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, th.hover_overlay.to_egui_premultiplied());
    }
    match keycap {
        Some((digit, active, fade)) => {
            crate::adapters::ui::switch_overlay::paint_keycap(
                ui.painter(),
                th,
                rect.center(),
                digit,
                active,
                fade,
            );
        }
        None => {
            tasty_ui_widgets::paint_rail_category_line(
                ui.painter(),
                th,
                rect.center(),
                pressed || resp.hovered(),
            );
        }
    }
    resp.clicked().then_some(rect)
}

/// Collapsed 레일 워크스페이스 아바타 1개 — 머리글자 사각 + 상태 dot/링 + 클릭 action.
/// 그룹/평면 렌더가 공유한다. `global_idx` 는 반드시 전역 인덱스여야 클릭/switch overlay
/// 가 올바른 워크스페이스를 가리킨다.
fn draw_collapsed_avatar(
    ui: &mut egui::Ui,
    props: &SidebarCollapsedProps<'_>,
    global_idx: usize,
    ws: &WorkspaceEntryView,
    // switch-number overlay 키캡 문자(호출부 판단). None 이면 letter avatar 유지.
    switch_digit: Option<&str>,
    actions: &mut Vec<SidebarCollapsedAction>,
    resize_priority_hovered: &mut bool,
) {
    let th = props.theme;
    // 빈 이름은 생략하고 첫 문자를 대문자로 표시한다.
    let label = ws
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    let (rect, resp) = ui.allocate_exact_size(collapsed_ws_size(th), egui::Sense::click());
    // 선택 아바타는 mantle+press 채움이라 hue 글자는 raised 띠를 읽는다.
    let text_color: egui::Color32 = if ws.is_active {
        th.accent_primary_raised().into()
    } else if resp.hovered() {
        th.text_muted_raised().into()
    } else {
        th.text_muted().into()
    };
    *resize_priority_hovered |= resp.hovered();
    let radius = th.corner_radius.value();
    if ws.is_active {
        ui.painter()
            .rect_filled(rect, radius, th.overlay_active().to_egui_premultiplied());
    }
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, th.hover_overlay.to_egui_premultiplied());
    }
    // 키캡으로 바꿔도 모서리 상태 점은 유지한다.
    let fade = crate::adapters::ui::switch_overlay::appear_fade(
        ui.ctx(),
        th,
        ("ws_collapsed", global_idx),
        props.workspace_switch_held,
    );
    if switch_digit.is_none() && !label.is_empty() {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            &label,
            egui::FontId::monospace(th.font_size_body.value()),
            text_color,
        );
    }
    let loading = loading::paint_sidebar_loading(
        ui,
        th,
        ws.loading_since,
        rect,
        LoadingPlacement::Rail,
        egui::Color32::TRANSPARENT,
    );
    // 전환 키캡은 이니셜 둘레 스피너 위에 그린다.
    if let Some(digit) = switch_digit {
        crate::adapters::ui::switch_overlay::paint_keycap(
            ui.painter(),
            th,
            rect.center(),
            digit,
            ws.is_active,
            fade,
        );
    }
    // 사이드바 로딩은 attach 응답 대기에서만 켜진다.
    let loading_line = loading.then(|| crate::i18n::t("loading.remote_attach"));
    // 상태는 오른쪽 위 점, mirror는 오른쪽 아래 표시, 다른 클라이언트 점유는 둘레 링이다.
    // 왼쪽 아래는 move 칩, 왼쪽 위는 attach 거절 칩이다.
    // 점 하나로 NeedsInput > Completion > running 순서의 상태를 표시한다.
    if let Some(dot) = tasty_ui_widgets::RailDot::resolve(
        ws.needs_input_count > 0,
        ws.completion_count > 0,
        ws.busy_count > 0,
    ) {
        tasty_ui_widgets::paint_rail_dot(ui.painter(), th, rect, dot);
    }
    if ws.attached {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(
                th.status_dot_attached_ring_width().value(),
                th.accent_attached_raised(),
            ),
            egui::StrokeKind::Inside,
        );
    }
    // 이동 대기 칩은 알림 점·mirror 칩과 겹치지 않도록 왼쪽 아래에 둔다.
    if ws.move_source {
        tasty_ui_widgets::paint_move_source_chip(ui, th, rect, th.bg_sidebar().into());
    }
    // 저장 행 거절 칩은 남은 왼쪽 위 모서리에 둔다. 툴팁은 펼친 행 표지와 같다.
    if let Some(tooltip) = &ws.attach_refusal {
        tasty_ui_widgets::paint_attach_refusal_chip(ui, th, rect, th.bg_sidebar().into());
        tasty_ui_widgets::attach_refusal_avatar_tooltip(ui, th, &resp, tooltip, loading_line);
    } else if let Some(line) = loading_line {
        // 디자인 rail 아바타 툴팁은 워크스페이스 이름이다. 로딩 중에는 그 아래 둘째 줄을 더한다.
        if tasty_ui_widgets::tooltip_hover_delay_elapsed(ui.ctx(), th, resp.id, resp.hovered()) {
            tasty_ui_widgets::Tooltip::new(&ws.name)
                .second_line(line)
                .id_source(resp.id)
                .show(ui, th, resp.rect);
        }
    }
    if ws.is_mirror {
        card_status::paint_rail_mirror_chip(ui, th, ws, rect);
    }
    if resp.clicked() {
        actions.push(SidebarCollapsedAction::WorkspaceClicked(global_idx));
    }
}

#[cfg(test)]
mod tests {
    use super::widgets::workspaces::{
        SectionSpan, resolve_drop_section, resolve_workspace_drop,
        should_scroll_to_active_workspace,
    };
    use super::*;

    fn test_theme() -> Theme {
        tasty_themes::mocha_fallback()
    }

    fn mock_ws(name: &str, is_active: bool) -> WorkspaceEntryView {
        WorkspaceEntryView {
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

    fn mock_span(id: u32, end_y: f32, has_visible_rows: bool) -> SectionSpan {
        SectionSpan {
            id,
            end_y,
            header_rect: egui::Rect::from_min_size(
                egui::pos2(0.0, end_y - 26.0),
                egui::vec2(180.0, 26.0),
            ),
            card_range: 0..usize::from(has_visible_rows),
        }
    }

    #[test]
    fn resolve_drop_section_maps_cursor_to_sections() {
        // normal(행 있음, ~100) / Services(빈, ~150) / Archived(접힘, ~200).
        let spans = vec![
            mock_span(0, 100.0, true),
            mock_span(1, 150.0, false),
            mock_span(2, 200.0, false),
        ];
        assert_eq!(resolve_drop_section(&spans, 50.0).map(|s| s.id), Some(0));
        assert_eq!(resolve_drop_section(&spans, 120.0).map(|s| s.id), Some(1));
        assert_eq!(resolve_drop_section(&spans, 160.0).map(|s| s.id), Some(2));
        assert_eq!(resolve_drop_section(&spans, -10.0).map(|s| s.id), Some(0));
        assert_eq!(resolve_drop_section(&spans, 999.0).map(|s| s.id), Some(2));
        // 경계값: 섹션 간 gap 은 end_y 연속으로 다음 섹션에 귀속 (y == 이전 end_y).
        assert_eq!(resolve_drop_section(&spans, 100.0).map(|s| s.id), Some(1));
        assert!(
            !resolve_drop_section(&spans, 50.0)
                .unwrap()
                .card_range
                .is_empty()
        );
        assert!(
            resolve_drop_section(&spans, 120.0)
                .unwrap()
                .card_range
                .is_empty()
        );
    }

    #[test]
    fn resolve_drop_section_empty_spans_yields_none() {
        assert!(resolve_drop_section(&[], 42.0).is_none());
    }

    fn mock_cards(indices: &[usize]) -> Vec<(usize, egui::Rect)> {
        indices
            .iter()
            .enumerate()
            .map(|(row, &index)| {
                (
                    index,
                    egui::Rect::from_min_size(
                        egui::pos2(0.0, row as f32 * 20.0),
                        egui::vec2(180.0, 20.0),
                    ),
                )
            })
            .collect()
    }

    #[test]
    fn workspace_drop_downward_matches_guide_slot() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        let drop = resolve_workspace_drop(&cards, &[], 60.0);
        assert_eq!(drop.slot, Some(3));
        assert_eq!(drop.marker.unwrap().top(), cards[3].1.top() - 1.0);
        assert_eq!(drop.reorder_target(0), Some(2));
    }

    #[test]
    fn workspace_drop_own_adjacent_slots_are_noop() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(0),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 5.0).reorder_target(0),
            None
        );
    }

    #[test]
    fn workspace_drop_upward_first_and_last_controls() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(3),
            Some(1)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 999.0).reorder_target(0),
            Some(3)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], -5.0).reorder_target(2),
            Some(0)
        );
    }

    #[test]
    fn workspace_drop_every_guide_slot_matches_resulting_neighbors() {
        for count in 1..=8 {
            let ids: Vec<_> = (0..count).collect();
            let cards = mock_cards(&ids);
            for y in -5..=(count as i32 * 20 + 5) {
                let drop = resolve_workspace_drop(&cards, &[], y as f32);
                let slot = drop.slot.unwrap();
                let marker_y = if slot < count {
                    cards[slot].1.top() - 1.0
                } else {
                    cards[count - 1].1.bottom() + 1.0
                };
                assert_eq!(drop.marker.unwrap().top(), marker_y);
                for from in 0..count {
                    let mut actual = ids.clone();
                    if let Some(to) = drop.reorder_target(from) {
                        actual.remove(from);
                        actual.insert(to, from);
                    }
                    // Build the expected list by inserting at the guide's original gap,
                    // independently of the remove/insert final-index calculation.
                    let mut expected = Vec::new();
                    for gap in 0..=count {
                        if gap == slot {
                            expected.push(from);
                        }
                        if gap < count && gap != from {
                            expected.push(gap);
                        }
                    }
                    assert_eq!(actual, expected, "count={count} y={y} from={from}");
                }
            }
        }
    }

    #[test]
    fn workspace_drop_category_end_uses_only_its_section_cards() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        let mut normal = mock_span(0, 50.0, true);
        normal.card_range = 0..2;
        let mut other = mock_span(1, 100.0, true);
        other.card_range = 2..4;
        let spans = [normal, other];
        let drop = resolve_workspace_drop(&cards, &spans, 45.0);
        assert_eq!(drop.category, Some(0));
        assert_eq!(drop.slot, Some(2));
        assert_eq!(drop.marker.unwrap().top(), cards[1].1.bottom() + 1.0);
        assert_eq!(drop.reorder_target(0), Some(1));
        assert!(drop.marker.unwrap().bottom() < spans[0].end_y);
    }

    #[test]
    fn workspace_drop_interleaved_global_indices_keep_local_adjacent_slots_noop() {
        let cards = mock_cards(&[0, 2, 4]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(0),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 40.0).reorder_target(2),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 60.0).reorder_target(0),
            Some(4)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 0.0).reorder_target(4),
            Some(0)
        );
    }

    #[test]
    fn workspace_drop_empty_or_collapsed_section_anchors_to_its_header() {
        let cards = mock_cards(&[0, 1]);
        let mut visible = mock_span(0, 50.0, true);
        visible.card_range = 0..2;
        let mut empty = mock_span(1, 85.0, false);
        empty.card_range = 2..2;
        let spans = [visible, empty];
        let drop = resolve_workspace_drop(&cards, &spans, 60.0);
        assert_eq!(drop.category, Some(1));
        assert_eq!(drop.reorder_target(0), None);
        assert_eq!(
            drop.marker.unwrap().top(),
            spans[1].header_rect.bottom() + 1.0
        );
        let flat_empty = resolve_workspace_drop(&[], &[], 0.0);
        assert_eq!(flat_empty.reorder_target(0), None);
        assert!(flat_empty.marker.is_none());
    }

    #[test]
    fn should_scroll_to_active_workspace_skips_first_frame() {
        assert!(!should_scroll_to_active_workspace(None, Some(3)));
        assert!(!should_scroll_to_active_workspace(None, None));
    }

    #[test]
    fn should_scroll_to_active_workspace_skips_when_unchanged() {
        assert!(!should_scroll_to_active_workspace(Some(Some(3)), Some(3)));
        assert!(!should_scroll_to_active_workspace(Some(None), None));
    }

    #[test]
    fn should_scroll_to_active_workspace_triggers_on_change() {
        assert!(should_scroll_to_active_workspace(Some(Some(3)), Some(7)));
        assert!(should_scroll_to_active_workspace(Some(Some(3)), None));
        assert!(should_scroll_to_active_workspace(Some(None), Some(0)));
    }

    fn run_full(workspaces: Vec<WorkspaceEntryView>, switch_held: bool) -> Vec<SidebarFullAction> {
        let ctx = egui::Context::default();
        let mut out: Vec<SidebarFullAction> = Vec::new();
        let theme = test_theme();
        let kb = crate::settings::KeybindingSettings::default();
        drop(ctx.run(egui::RawInput::default(), |ctx| {
            egui::SidePanel::left("test_full").show(ctx, |ui| {
                let props = SidebarFullProps {
                    theme: &theme,
                    kb: &kb,
                    workspaces: &workspaces,
                    categories: None,
                    drag: None,
                    notifications: None,
                    tools_label: "Tools",
                    collapse_label: "Collapse",
                    plugins_label: "Plugins",
                    settings_label: "Settings",
                    new_workspace_label: "New Workspace",
                    workspaces_heading: "WORKSPACES",
                    occupied_hover: "Held by another client",
                    mirror_hover: "Mirror of a remote workspace",
                    mirror_pill_label: "REMOTE",
                    plugin_alert: 0,
                    workspace_switch_held: switch_held,
                    category_switch_held: false,
                };
                out = draw_full_sidebar_view(ui, &props).actions;
            });
        }));
        out
    }

    /// 로딩 중인 워크스페이스 "build-farm"을 둘째 행으로 그린 출력. 모션 감소로 키캡 페이드를 건너뛴다.
    fn loading_sidebar(
        collapsed: bool,
        switch_held: bool,
        active: bool,
    ) -> (egui::FullOutput, Theme) {
        let mut ws = mock_ws("build-farm", active);
        ws.loading_since = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        let workspaces = vec![mock_ws("main", !active), ws];
        let theme = loading_theme();
        let output = loading_sidebar_frame(
            &egui::Context::default(),
            &theme,
            &workspaces,
            collapsed,
            switch_held,
            egui::RawInput::default(),
        );
        (output, theme)
    }

    fn loading_theme() -> Theme {
        let mut theme = test_theme();
        theme.reduced_motion = true;
        theme
    }

    /// 같은 context 로 한 프레임을 그린다. 포인터를 실은 입력을 여러 번 넣어 hover 를 재현한다.
    fn loading_sidebar_frame(
        ctx: &egui::Context,
        theme: &Theme,
        workspaces: &[WorkspaceEntryView],
        collapsed: bool,
        switch_held: bool,
        input: egui::RawInput,
    ) -> egui::FullOutput {
        let kb = crate::settings::KeybindingSettings::default();
        ctx.run(input, |ctx| {
            egui::SidePanel::left("test_loading_keycap").show(ctx, |ui| {
                if collapsed {
                    let props = SidebarCollapsedProps {
                        theme,
                        kb: &kb,
                        workspaces,
                        categories: None,
                        notifications: None,
                        tools_hover: "Tools menu",
                        plugin_alert: 0,
                        workspace_switch_held: switch_held,
                        category_switch_held: false,
                    };
                    let _view = draw_collapsed_sidebar_view(ui, &props);
                } else {
                    let props = SidebarFullProps {
                        theme,
                        kb: &kb,
                        workspaces,
                        categories: None,
                        drag: None,
                        notifications: None,
                        tools_label: "Tools",
                        collapse_label: "Collapse",
                        plugins_label: "Plugins",
                        settings_label: "Settings",
                        new_workspace_label: "New Workspace",
                        workspaces_heading: "WORKSPACES",
                        occupied_hover: "Held by another client",
                        mirror_hover: "Mirror of a remote workspace",
                        mirror_pill_label: "REMOTE",
                        plugin_alert: 0,
                        workspace_switch_held: switch_held,
                        category_switch_held: false,
                    };
                    let _view = draw_full_sidebar_view(ui, &props);
                }
            });
        })
    }

    /// 시안 우선순위: 전환 키캡은 같은 칸의 스피너 위에 그린다(카드 점 칸·레일 아바타).
    #[test]
    fn switch_keycap_paints_above_the_loading_spinner() {
        for collapsed in [false, true] {
            let (output, theme) = loading_sidebar(collapsed, true, false);
            let (spinner, keycap) =
                crate::adapters::ui::attach_loading::paint_order::spinner_and_keycap(
                    &output, &theme,
                );
            let (spinner, keycap) = (spinner.expect("spinner"), keycap.expect("keycap"));
            assert!(
                keycap > spinner,
                "collapsed={collapsed} {keycap} <= {spinner}"
            );
        }
    }

    /// 시안 LNB 받침은 bg-sidebar 위에 현재 행 채움을 겹친 색이다. 활성 카드의 점 칸은 사이드바 배경을
    /// 깐 뒤 같은 칸을 surface-active로 다시 칠한다. 비활성 카드는 투명 채움이라 사이드바 배경만 남는다.
    #[test]
    fn lnb_loading_bed_layers_the_row_fill_over_the_sidebar_background() {
        let slot = test_theme().workspace_dot_slot().value();
        for active in [true, false] {
            let (output, theme) = loading_sidebar(false, false, active);
            let shapes = crate::adapters::ui::attach_loading::paint_order::flatten(&output);
            let beds: Vec<egui::Color32> = shapes
                .iter()
                .filter(|(_, r)| r.is_some_and(|r| (r.width() - slot).abs() < 0.01))
                .map(|(c, _)| *c)
                .collect();
            let sidebar = theme.bg_sidebar().to_egui();
            let row = theme.surface_active().to_egui();
            let at = beds
                .iter()
                .position(|c| *c == sidebar)
                .expect("sidebar bed");
            let next = beds.get(at + 1).copied();
            if active {
                assert_eq!(next, Some(row), "{beds:?}");
            } else {
                assert_eq!(next, Some(egui::Color32::TRANSPARENT), "{beds:?}");
            }
        }
    }

    /// 비활성 로딩 카드를 hover 하는 프레임. 첫 프레임에서 점 칸 받침 위치를 찾고, 그 가운데에 포인터를
    /// 둔 두 프레임을 더 그린다(egui 는 직전 프레임의 위젯 위치로 hover 를 정한다).
    fn hovered_loading_card(attached: bool) -> (egui::Context, egui::FullOutput, Theme) {
        let ctx = egui::Context::default();
        let theme = loading_theme();
        let mut ws = mock_ws("build-farm", false);
        ws.loading_since = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        ws.attached = attached;
        let workspaces = vec![mock_ws("main", true), ws];
        let first = loading_sidebar_frame(
            &ctx,
            &theme,
            &workspaces,
            false,
            false,
            egui::RawInput::default(),
        );
        let slot = theme.workspace_dot_slot().value();
        let sidebar = theme.bg_sidebar().to_egui();
        let bed = crate::adapters::ui::attach_loading::paint_order::flatten(&first)
            .into_iter()
            .find_map(|(c, r)| r.filter(|r| c == sidebar && (r.width() - slot).abs() < 0.01))
            .expect("loading bed");
        let mut output = first;
        for _ in 0..2 {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(bed.center())],
                ..Default::default()
            };
            output = loading_sidebar_frame(&ctx, &theme, &workspaces, false, false, input);
        }
        (ctx, output, theme)
    }

    /// 시안 LNB 받침: hover 한 비활성 카드는 bg-sidebar 위에 overlay-hover 를 겹친 받침 위에 스피너를 그린다.
    /// hover 채움을 스피너 뒤에 카드 전체로 덮으면 스피너 호까지 흐려진다.
    #[test]
    fn hovered_inactive_card_puts_the_hover_fill_under_the_loading_spinner() {
        let (_ctx, output, theme) = hovered_loading_card(false);
        let shapes = crate::adapters::ui::attach_loading::paint_order::flatten(&output);
        let slot = theme.workspace_dot_slot().value();
        let sidebar = theme.bg_sidebar().to_egui();
        let hover = theme.hover_overlay.to_egui_premultiplied();
        let beds: Vec<egui::Color32> = shapes
            .iter()
            .filter(|(_, r)| r.is_some_and(|r| (r.width() - slot).abs() < 0.01))
            .map(|(c, _)| *c)
            .collect();
        let at = beds
            .iter()
            .position(|c| *c == sidebar)
            .expect("sidebar bed");
        assert_eq!(beds.get(at + 1).copied(), Some(hover), "{beds:?}");
        let (spinner, _) =
            crate::adapters::ui::attach_loading::paint_order::spinner_and_keycap(&output, &theme);
        let spinner = spinner.expect("spinner");
        let bed = shapes
            .iter()
            .find_map(|(c, r)| r.filter(|r| *c == sidebar && (r.width() - slot).abs() < 0.01))
            .expect("bed rect");
        // 같은 색의 1px 구분선 등은 제외하고 스피너 칸을 덮는 hover 채움만 본다.
        let over_slot = shapes
            .iter()
            .rposition(|(c, r)| *c == hover && r.is_some_and(|r| r.contains(bed.center())))
            .expect("hover fill");
        assert!(
            over_slot < spinner,
            "hover fill {over_slot} >= spinner {spinner}"
        );
    }

    /// 카드 전체가 클릭 위젯이므로 점유 점 툴팁 영역은 카드 응답 뒤에 등록해야 hover 된다.
    #[test]
    fn the_occupied_dot_tooltip_area_is_hovered_on_a_card() {
        let (ctx, _output, _theme) = hovered_loading_card(true);
        let card = egui::Id::new(("ws_card", 1usize));
        assert!(ctx.read_response(card).is_some_and(|r| r.hovered()));
        assert!(
            ctx.read_response(card.with("occupied_dot"))
                .is_some_and(|r| r.hovered())
        );
    }

    /// 그려진 글자와 왼쪽 x. 숫자와 이름의 위치를 비교한다.
    fn painted_texts(output: &egui::FullOutput) -> Vec<(String, f32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos.x)),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    fn x_of(texts: &[(String, f32)], text: &str) -> f32 {
        texts
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("{text} not painted: {texts:?}"))
            .1
    }

    fn counted_ws(name: &str, busy_count: usize) -> WorkspaceEntryView {
        WorkspaceEntryView {
            busy_count,
            subtitle: format!("{name}-sub"),
            description: format!("{name}-desc"),
            is_mirror: true,
            row_state: None,
            ..mock_ws(name, false)
        }
    }

    fn counted_frame(
        ctx: &egui::Context,
        workspaces: &[WorkspaceEntryView],
        collapsed: bool,
        input: egui::RawInput,
    ) -> egui::FullOutput {
        loading_sidebar_frame(ctx, &test_theme(), workspaces, collapsed, false, input)
    }

    #[test]
    fn a_zero_row_paints_no_numeral_and_a_counted_row_paints_it_before_the_name() {
        let workspaces = [counted_ws("quiet", 0), counted_ws("busy", 3)];
        let ctx = egui::Context::default();
        let output = counted_frame(&ctx, &workspaces, false, egui::RawInput::default());
        let texts = painted_texts(&output);
        for quiet in ["0", "1"] {
            assert!(!texts.iter().any(|(t, _)| t == quiet), "{texts:?}");
        }
        let theme = test_theme();
        let card = ctx
            .read_response(egui::Id::new(("ws_card", 1usize)))
            .expect("card");
        let numeral = x_of(&texts, "3");
        assert_eq!(
            numeral,
            card.rect.min.x
                + theme.workspace_row_padding_x().value()
                + theme.workspace_dot_slot().value()
                + theme.workspace_running_count_gap().value()
        );
        assert!(numeral < x_of(&texts, "busy"));
    }

    #[test]
    fn body_lines_share_the_name_x_and_only_an_overflow_row_moves() {
        let workspaces = [
            counted_ws("zero", 0),
            counted_ws("one", 1),
            counted_ws("nine", 99),
            counted_ws("over", 100),
        ];
        let output = counted_frame(
            &egui::Context::default(),
            &workspaces,
            false,
            egui::RawInput::default(),
        );
        let texts = painted_texts(&output);
        for name in ["zero", "one", "nine", "over"] {
            let x = x_of(&texts, name);
            assert_eq!(x, x_of(&texts, &format!("{name}-sub")), "{name} subtitle");
            assert_eq!(
                x,
                x_of(&texts, &format!("{name}-desc")),
                "{name} description"
            );
        }
        assert_eq!(x_of(&texts, "zero"), x_of(&texts, "one"));
        assert_eq!(x_of(&texts, "zero"), x_of(&texts, "nine"));
        assert!(x_of(&texts, "over") > x_of(&texts, "zero"), "{texts:?}");
        assert_eq!(x_of(&texts, "99+"), x_of(&texts, "99"));
    }

    #[test]
    fn the_collapsed_rail_paints_no_numeral() {
        let workspaces = [counted_ws("busy", 3)];
        let output = counted_frame(
            &egui::Context::default(),
            &workspaces,
            true,
            egui::RawInput::default(),
        );
        let texts = painted_texts(&output);
        assert!(!texts.iter().any(|(t, _)| t == "3"), "{texts:?}");
    }

    /// 숫자 칸 위에 포인터를 두고 눌렀다 뗀다. 칸 위치는 첫 프레임의 글자 위치로 찾는다.
    fn on_the_numeral(
        workspaces: &[WorkspaceEntryView],
        press: bool,
    ) -> (egui::Context, Vec<SidebarFullAction>) {
        let ctx = egui::Context::default();
        let first = counted_frame(&ctx, workspaces, false, egui::RawInput::default());
        let texts = painted_texts(&first);
        let (_, x) = texts
            .iter()
            .find(|(t, _)| t == "3")
            .expect("numeral painted");
        let card = ctx
            .read_response(egui::Id::new(("ws_card", 0usize)))
            .expect("card");
        let at = egui::pos2(*x + 1.0, card.rect.min.y + 6.0);
        let mut events = vec![vec![egui::Event::PointerMoved(at)], vec![]];
        if press {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            events.push(vec![button(true)]);
            events.push(vec![button(false)]);
        }
        let theme = test_theme();
        let kb = crate::settings::KeybindingSettings::default();
        let mut actions = Vec::new();
        for events in events {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            drop(ctx.run(input, |ctx| {
                egui::SidePanel::left("test_loading_keycap").show(ctx, |ui| {
                    let props = counted_props(&theme, &kb, workspaces, None);
                    actions.extend(draw_full_sidebar_view(ui, &props).actions);
                });
            }));
        }
        (ctx, actions)
    }

    fn counted_props<'a>(
        theme: &'a Theme,
        kb: &'a crate::settings::KeybindingSettings,
        workspaces: &'a [WorkspaceEntryView],
        drag: Option<DragSnapshot>,
    ) -> SidebarFullProps<'a> {
        SidebarFullProps {
            theme,
            kb,
            workspaces,
            categories: None,
            drag,
            notifications: None,
            tools_label: "Tools",
            collapse_label: "Collapse",
            plugins_label: "Plugins",
            settings_label: "Settings",
            new_workspace_label: "New Workspace",
            workspaces_heading: "WORKSPACES",
            occupied_hover: "Held by another client",
            mirror_hover: "Mirror of a remote workspace",
            mirror_pill_label: "REMOTE",
            plugin_alert: 0,
            workspace_switch_held: false,
            category_switch_held: false,
        }
    }

    #[test]
    fn the_drag_ghost_paints_the_name_without_the_numeral() {
        let workspaces = [counted_ws("busy", 3)];
        let (theme, kb) = (test_theme(), crate::settings::KeybindingSettings::default());
        let ctx = egui::Context::default();
        let at = egui::pos2(40.0, 120.0);
        let mut output = None;
        let frames = [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for events in frames {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            output = Some(ctx.run(input, |ctx| {
                egui::SidePanel::left("test_drag_ghost").show(ctx, |ui| {
                    let drag = DragSnapshot {
                        ws_idx: 0,
                        current_y: at.y,
                    };
                    let props = counted_props(&theme, &kb, &workspaces, Some(drag));
                    drop(draw_full_sidebar_view(ui, &props));
                });
            }));
        }
        let texts = painted_texts(&output.expect("frame ran"));
        let count = |text: &str| texts.iter().filter(|(t, _)| t == text).count();
        assert_eq!(count("busy"), 2, "card and ghost: {texts:?}");
        assert_eq!(count("3"), 1, "card only: {texts:?}");
    }

    #[test]
    fn the_numeral_ink_follows_the_row_state() {
        let theme = test_theme();
        let workspaces = [
            counted_ws("rest", 3),
            WorkspaceEntryView {
                is_active: true,
                ..counted_ws("selected", 4)
            },
        ];
        let output = counted_frame(
            &egui::Context::default(),
            &workspaces,
            false,
            egui::RawInput::default(),
        );
        assert_eq!(painted_color(&output, "3"), theme.text_muted().to_egui());
        assert_eq!(
            painted_color(&output, "4"),
            theme.text_on_active().to_egui()
        );
    }

    fn painted_color(output: &egui::FullOutput, wanted: &str) -> egui::Color32 {
        fn walk(shape: &egui::Shape, wanted: &str) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == wanted => {
                    Some(text.fallback_color)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, wanted)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|c| walk(&c.shape, wanted))
            .unwrap_or_else(|| panic!("{wanted} not painted"))
    }

    #[test]
    fn the_tooltip_states_the_exact_count_past_the_overflow_notation() {
        let text = card_status::running_count_tooltip(128);
        assert!(text.contains("128"), "{text}");
        assert!(!text.contains("99+"), "{text}");
    }

    #[test]
    fn the_tooltip_zone_covers_the_numeral_and_leaves_the_row_click_alone() {
        let workspaces = [mock_ws_busy("busy", 3)];
        let (ctx, _) = on_the_numeral(&workspaces, false);
        let card = egui::Id::new(("ws_card", 0usize));
        assert!(ctx.read_response(card).is_some_and(|r| r.hovered()));
        assert!(
            ctx.read_response(card.with("running_count"))
                .is_some_and(|r| r.hovered())
        );
        let (_, actions) = on_the_numeral(&workspaces, true);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SidebarFullAction::WorkspaceClicked(0))),
            "click on the numeral must still switch the workspace"
        );
    }

    #[test]
    fn a_zero_row_registers_no_tooltip_zone() {
        let ctx = egui::Context::default();
        let workspaces = [mock_ws_busy("quiet", 0)];
        drop(counted_frame(
            &ctx,
            &workspaces,
            false,
            egui::RawInput::default(),
        ));
        let card = egui::Id::new(("ws_card", 0usize));
        assert!(ctx.read_response(card).is_some());
        assert!(ctx.read_response(card.with("running_count")).is_none());
    }

    fn mock_ws_busy(name: &str, busy_count: usize) -> WorkspaceEntryView {
        WorkspaceEntryView {
            busy_count,
            ..mock_ws(name, false)
        }
    }

    fn run_collapsed(
        workspaces: Vec<WorkspaceEntryView>,
        switch_held: bool,
    ) -> Vec<SidebarCollapsedAction> {
        let ctx = egui::Context::default();
        let mut out: Vec<SidebarCollapsedAction> = Vec::new();
        let theme = test_theme();
        let kb = crate::settings::KeybindingSettings::default();
        drop(ctx.run(egui::RawInput::default(), |ctx| {
            egui::SidePanel::left("test_collapsed").show(ctx, |ui| {
                let props = SidebarCollapsedProps {
                    theme: &theme,
                    kb: &kb,
                    workspaces: &workspaces,
                    categories: None,
                    notifications: None,
                    tools_hover: "Tools menu",
                    plugin_alert: 0,
                    workspace_switch_held: switch_held,
                    category_switch_held: false,
                };
                out = draw_collapsed_sidebar_view(ui, &props).actions;
            });
        }));
        out
    }

    fn run_collapsed_grouped(
        sections: Vec<CategorySectionView>,
        workspaces: Vec<WorkspaceEntryView>,
        switch_held: bool,
    ) -> Vec<SidebarCollapsedAction> {
        let ctx = egui::Context::default();
        let mut out: Vec<SidebarCollapsedAction> = Vec::new();
        let theme = test_theme();
        let kb = crate::settings::KeybindingSettings::default();
        drop(ctx.run(egui::RawInput::default(), |ctx| {
            egui::SidePanel::left("test_collapsed_grouped").show(ctx, |ui| {
                let props = SidebarCollapsedProps {
                    theme: &theme,
                    kb: &kb,
                    workspaces: &workspaces,
                    categories: Some(&sections),
                    notifications: None,
                    tools_hover: "Tools menu",
                    plugin_alert: 0,
                    workspace_switch_held: switch_held,
                    category_switch_held: false,
                };
                out = draw_collapsed_sidebar_view(ui, &props).actions;
            });
        }));
        out
    }

    #[test]
    fn collapsed_view_grouped_renders_rail_without_panic() {
        let workspaces = vec![mock_ws("a", true), mock_ws("b", false), mock_ws("c", false)];
        let sections = vec![
            CategorySectionView {
                id: 0,
                label: "WORKSPACES".into(),
                collapsed: false,
                entries: vec![(0, mock_ws("a", true)), (1, mock_ws("b", false))],
            },
            CategorySectionView {
                id: 1,
                label: "Services".into(),
                collapsed: true,
                entries: vec![(2, mock_ws("c", false))],
            },
            CategorySectionView {
                id: 2,
                label: "Archived".into(),
                collapsed: false,
                entries: vec![],
            },
        ];
        let actions = run_collapsed_grouped(sections, workspaces, false);
        assert!(actions.is_empty(), "expected no actions, got {actions:?}");
    }

    #[test]
    fn full_view_no_input_yields_no_actions() {
        let ws = vec![mock_ws("Default", true)];
        let actions = run_full(ws, false);
        assert!(actions.is_empty(), "expected no actions, got {actions:?}");
    }

    #[test]
    fn full_view_renders_many_without_panic() {
        let ws: Vec<_> = (0..10)
            .map(|i| mock_ws(&format!("ws-{i}"), i == 0))
            .collect();
        let actions = run_full(ws, false);
        assert!(actions.is_empty());
    }

    #[test]
    fn mirror_indicator_renders_full_and_collapsed_without_panic() {
        // mirror·점유·알림이 함께 있는 행도 렌더링한다.
        let mut mirror = mock_ws("infra", false);
        mirror.is_mirror = true;
        let mut mirror_busy = mock_ws("data-pipeline", true);
        mirror_busy.is_mirror = true;
        mirror_busy.busy_count = 2;
        mirror_busy.completion_count = 3;
        mirror_busy.needs_input_count = 1;
        mirror_busy.attached = true;
        let ws = vec![mock_ws("main", false), mirror, mirror_busy];
        assert!(run_full(ws.clone(), false).is_empty());
        assert!(run_collapsed(ws, false).is_empty());
    }

    #[test]
    fn full_view_switch_overlay_held_renders_keycaps_without_panic() {
        // 설정 슬롯을 넘는 워크스페이스까지 포함해 키캡·기본 표시를 함께 확인한다.
        let ws: Vec<_> = (0..11)
            .map(|i| mock_ws(&format!("ws-{i}"), i == 1))
            .collect();
        let actions = run_full(ws, true);
        assert!(actions.is_empty());
    }

    #[test]
    fn collapsed_view_switch_overlay_held_renders_keycaps_without_panic() {
        let ws: Vec<_> = (0..11)
            .map(|i| mock_ws(&format!("ws-{i}"), i == 2))
            .collect();
        let actions = run_collapsed(ws, true);
        assert!(actions.is_empty());
    }

    #[test]
    fn full_view_renders_subtitle_and_description_hierarchy_without_panic() {
        // title + subtitle + description (long, to exercise the 2-line clamp +
        // single-line ellipsis paths) must lay out without panicking.
        let long_desc = "This is a deliberately long workspace description that \
            should wrap onto multiple lines and then be clamped to at most two \
            rows with a trailing ellipsis by the description renderer.";
        let ws = vec![
            WorkspaceEntryView {
                loading_since: None,
                name: "A workspace name long enough to require single-line ellipsis".into(),
                subtitle: "a subtitle label that is also fairly long for ellipsis".into(),
                description: long_desc.into(),
                busy_count: 0,
                completion_count: 150,
                needs_input_count: 0,
                attached: false,
                is_mirror: false,
                row_state: None,
                move_source: false,
                attach_refusal: None,
                is_active: true,
            },
            WorkspaceEntryView {
                loading_since: None,
                name: "title only".into(),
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
                is_active: false,
            },
            WorkspaceEntryView {
                loading_since: None,
                name: "title + description".into(),
                subtitle: String::new(),
                description: "short desc".into(),
                busy_count: 0,
                completion_count: 0,
                needs_input_count: 0,
                attached: false,
                is_mirror: false,
                row_state: None,
                move_source: false,
                attach_refusal: None,
                is_active: false,
            },
        ];
        let actions = run_full(ws, false);
        assert!(actions.is_empty());
    }

    fn run_full_grouped(
        sections: Vec<CategorySectionView>,
        workspaces: Vec<WorkspaceEntryView>,
        switch_held: bool,
    ) -> Vec<SidebarFullAction> {
        let ctx = egui::Context::default();
        let mut out: Vec<SidebarFullAction> = Vec::new();
        let theme = test_theme();
        let kb = crate::settings::KeybindingSettings::default();
        drop(ctx.run(egui::RawInput::default(), |ctx| {
            egui::SidePanel::left("test_full_grouped").show(ctx, |ui| {
                let props = SidebarFullProps {
                    theme: &theme,
                    kb: &kb,
                    workspaces: &workspaces,
                    categories: Some(&sections),
                    drag: None,
                    notifications: None,
                    tools_label: "Tools",
                    collapse_label: "Collapse",
                    plugins_label: "Plugins",
                    settings_label: "Settings",
                    new_workspace_label: "New Workspace",
                    workspaces_heading: "WORKSPACES",
                    occupied_hover: "Held by another client",
                    mirror_hover: "Mirror of a remote workspace",
                    mirror_pill_label: "REMOTE",
                    plugin_alert: 0,
                    workspace_switch_held: switch_held,
                    category_switch_held: false,
                };
                out = draw_full_sidebar_view(ui, &props).actions;
            });
        }));
        out
    }

    #[test]
    fn full_view_grouped_renders_sections_without_panic() {
        let workspaces = vec![mock_ws("a", true), mock_ws("b", false), mock_ws("c", false)];
        let sections = vec![
            CategorySectionView {
                id: 0,
                label: "WORKSPACES".into(),
                collapsed: false,
                entries: vec![(0, mock_ws("a", true)), (1, mock_ws("b", false))],
            },
            CategorySectionView {
                id: 1,
                label: "Services".into(),
                collapsed: true,
                entries: vec![(2, mock_ws("c", false))],
            },
            CategorySectionView {
                id: 2,
                label: "Archived".into(),
                collapsed: false,
                entries: vec![],
            },
        ];
        let actions = run_full_grouped(sections, workspaces, false);
        assert!(actions.is_empty(), "expected no actions, got {actions:?}");
    }

    #[test]
    fn grouped_switch_overlay_local_index_paths_do_not_panic() {
        // 활성 카테고리의 로컬 인덱스로만 키캡을 표시한다.
        let workspaces = vec![
            mock_ws("a", false),
            mock_ws("b", false),
            mock_ws("c", false),
            mock_ws("d", true),
        ];
        let sections = vec![
            CategorySectionView {
                id: 0,
                label: "WORKSPACES".into(),
                collapsed: false,
                entries: vec![(0, mock_ws("a", false)), (1, mock_ws("b", false))],
            },
            CategorySectionView {
                id: 1,
                label: "Services".into(),
                collapsed: false,
                entries: vec![(2, mock_ws("c", false)), (3, mock_ws("d", true))],
            },
        ];
        let full = run_full_grouped(sections.clone(), workspaces.clone(), true);
        assert!(full.is_empty(), "expected no actions, got {full:?}");
        let collapsed = run_collapsed_grouped(sections, workspaces, true);
        assert!(
            collapsed.is_empty(),
            "expected no actions, got {collapsed:?}"
        );
    }

    #[test]
    fn collapsed_view_no_input_yields_no_actions() {
        let ws = vec![mock_ws("Default", true), mock_ws("Other", false)];
        let actions = run_collapsed(ws, false);
        assert!(actions.is_empty());
    }

    #[test]
    fn collapsed_view_renders_busy_and_attached_without_panic() {
        let ws = vec![WorkspaceEntryView {
            loading_since: None,
            name: "active".into(),
            subtitle: String::new(),
            description: String::new(),
            busy_count: 3,
            completion_count: 2,
            needs_input_count: 0,
            attached: true,
            is_mirror: false,
            row_state: None,
            move_source: false,
            attach_refusal: None,
            is_active: true,
        }];
        let actions = run_collapsed(ws, false);
        assert!(actions.is_empty());
    }
}
