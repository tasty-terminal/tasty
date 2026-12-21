//! 명령을 검색해 위·아래 키로 선택하고 Enter로 실행한다.
//! 선택한 명령은 pending_run에 넣고 팝업을 닫으며 실제 실행은 MainView에서 처리한다.
//! 표시 함수는 갤러리에서도 앱 상태 없이 사용할 수 있다.

use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::popup::PopupChoice;
use crate::i18n::t;
use crate::state::MainViewState;
use crate::state::command_palette::{self, PaletteCommand};
use crate::theme;
use crate::theme::Theme;
use tasty_settings::KeybindingSettings;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{MenuItemVariant, margin_all, menu_item_kbd};

/// footer 힌트 사이 가로 간격. 디자인 전사값 14 로 4px 그리드 밖이다
/// (`spacing_md`=12 와 2px 차).
const PALETTE_HINT_GAP_X: LogicalPx = LogicalPx(14.0);

// 파일 상수에는 Theme의 배율이 자동 적용되지 않으므로 zoomed()를 거쳐 사용한다.

/// footer 한 줄 높이에 더해지는 상하 패딩 + 보더 몫(디자인 padding 8 12 + borderTop).
const PALETTE_FOOTER_CHROME: LogicalPx = LogicalPx(20.0);

pub const COMMAND_PALETTE_POPUP_ID: &str = "command_palette";

/// 파일 상수에 현재 UI 배율을 적용한다.
fn zoomed(theme: &Theme, px: LogicalPx) -> f32 {
    crate::adapters::ui::zoomed_px(theme, px).value()
}

/// Theme의 공용 control-height를 사용하는 명령 행 높이.
fn palette_row_height(theme: &Theme) -> f32 {
    theme.item_height_interactive.value()
}

/// 카드 크기 계산과 렌더링에서 공유하는 푸터 높이.
fn palette_footer_height(theme: &Theme) -> f32 {
    theme.font_size_caption.value() + zoomed(theme, PALETTE_FOOTER_CHROME)
}

/// 목록 구역이 차지하는 높이 — 표시 항목 수로 정해지고 `palette-list-max-height`에서 멈춘다.
/// 상한과 행 높이가 함께 배율을 따르므로 보이는 행 수는 배율과 관계없이 같다.
///
/// 항목 0 건은 목록 대신 "결과 없음" 한 줄이 그려지므로 행 하나 높이로 둔다.
fn palette_list_height(theme: &Theme, item_count: usize) -> f32 {
    let row = palette_row_height(theme);
    if item_count == 0 {
        return row;
    }
    (item_count as f32 * row).min(theme.palette_list_max_height().value())
}

/// 목록을 뺀 나머지가 늘 차지하는 높이 — 검색 구역(사방 space-md) + 목록의 위아래
/// 여백(space-sm) + footer. 목록과 footer 사이에 따로 두는 간격은 없다.
fn palette_chrome_height(theme: &Theme) -> f32 {
    let search_h = 2.0 * theme.spacing_md.value() + theme.input_height().value();
    search_h + 2.0 * theme.spacing_sm.value() + palette_footer_height(theme)
}

/// 콘텐츠 맞춤 카드 높이.
fn palette_height(theme: &Theme, item_count: usize) -> f32 {
    palette_chrome_height(theme) + palette_list_height(theme, item_count)
}

/// View 입력 — 한 명령 행의 시각/의미 데이터.
#[derive(Debug, Clone)]
pub struct CommandItemView {
    /// 사용자에게 보이는 라벨 (i18n 해결 + 끝 `:` 제거).
    pub label: String,
    /// 우측에 표시할 단축키 — 키캡 토큰 단위(`["Ctrl","Shift","N"]`). 빈 vec 이면
    /// 표시하지 않는다. `+` 구분자 모호성 회피를 위해 단일 문자열이 아닌 토큰 벡터.
    pub shortcut_keys: Vec<String>,
    /// 행 좌측 leading 아이콘. 6개 디자인 명시 명령은 전용 아이콘, 나머지 동적
    /// 명령은 `COMMAND` fallback 글리프. None 이면 빈 슬롯 (라벨 정렬은 유지).
    pub icon: Option<icons::Icon>,
    /// 지금 실행할 수 있는지. false 면 클릭과 Enter 로 실행하지 않는다. 비활성 잉크로 그린다.
    pub enabled: bool,
}

/// 명령 팔레트 입력. 검색 버퍼는 호출부에서 빌려 쓴다.
pub struct CommandPaletteProps<'a> {
    /// TextEdit 의 placeholder.
    pub placeholder: String,
    /// 매칭 결과 0 건일 때 표시할 메시지.
    pub no_results_text: String,
    /// 필터된 명령 목록. 순서는 wrapper 의 score 정렬 결과.
    pub items: Vec<CommandItemView>,
    /// 현재 선택 인덱스 — items 가 비어 있으면 무시.
    pub selected_index: Option<usize>,
    /// 쿼리 입력 버퍼. View 가 `TextEdit` 으로 직접 mutate.
    pub query_buffer: &'a mut String,
    /// 푸터 힌트 — 네비게이션 동작 라벨 (`↑↓ {navigate}`).
    pub hint_navigate: String,
    /// 푸터 힌트 — 실행 동작 라벨 (`↵ {run}`).
    pub hint_run: String,
    /// 푸터 힌트 — 닫기 동작 라벨 (`esc {close}`).
    pub hint_close: String,
}

/// View 의 출력 — 사용자 의도. wrapper 가 state mutation 으로 변환.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandPaletteAction {
    None,
    /// 사용자가 한 항목을 Enter 또는 마우스 클릭으로 실행. items 의 인덱스.
    Execute {
        index: usize,
    },
    /// TextEdit 의 내용이 변경됨. wrapper 는 다음 결과에서 실행 가능한 첫 행을 고른다.
    QueryChanged,
    /// 키보드 ↑/↓ 로 선택 인덱스 변경. items 범위 내에서만 발생.
    SelectionChanged(usize),
}

/// 키 입력과 검색 변경을 화면 동작으로 반환한다. 목록·확정 키는 팝업 키 통로 `keys` 로 읽는다.
pub(crate) fn draw_command_palette_view(
    ui: &mut egui::Ui,
    theme: &Theme,
    props: &mut CommandPaletteProps<'_>,
    keys: &mut crate::adapters::ui::popup::key_input::keys::PopupKeys,
) -> CommandPaletteAction {
    use crate::adapters::ui::popup::key_input::keys::BasicKey;
    let (up, down, enter) = (
        keys.consume(BasicKey::Up),
        keys.consume(BasicKey::Down),
        keys.consume_fresh(BasicKey::Confirm),
    );

    let mut action = CommandPaletteAction::None;

    // 디자인(command_palette.jsx:51 `active = n===0 && q!==""`): 쿼리가 비면 어떤
    // 행도 강조하지 않는다. 한 글자라도 입력하면 첫 매칭 행이 강조된다.
    let query_empty = props.query_buffer.is_empty();

    let mut selected = props
        .selected_index
        .or_else(|| props.items.iter().position(|item| item.enabled))
        .filter(|&i| props.items.get(i).is_some_and(|item| item.enabled));
    if let Some(i) = selected {
        let next = if down {
            (i + 1..props.items.len()).find(|&n| props.items[n].enabled)
        } else if up {
            (0..i).rev().find(|&n| props.items[n].enabled)
        } else {
            None
        };
        if let Some(n) = next {
            selected = Some(n);
            action = CommandPaletteAction::SelectionChanged(n);
        }
    }
    let mut reason = None;
    let field_id = ui.make_persistent_id("command_palette_query");
    // 공통 content_margin 없이 검색·목록·푸터에 각각 여백을 준다.
    let full = ui.max_rect();
    let sep = egui::Stroke::new(theme.border_width.value(), theme.border_strong());
    ui.spacing_mut().item_spacing.y = 0.0;

    let mut query_changed = false;
    let search_ir = egui::Frame::NONE
        .inner_margin(margin_all(theme.spacing_md))
        .show(ui, |ui| {
            // 첫 그리기 몫에 이미 글자가 있으면 TextEdit이 그 입력을 읽기 전에 포커스를 준다.
            if keys.receives() {
                ui.memory_mut(|memory| memory.request_focus(field_id));
            }
            let resp = tasty_ui_widgets::Input::new()
                .id(field_id)
                .ground(tasty_ui_widgets::Ground::Raised)
                .placeholder(&props.placeholder)
                .icon(&|ui, rect, color| {
                    icons::SEARCH.image(rect.height(), color).paint_at(ui, rect);
                })
                .show(ui, theme, props.query_buffer);
            if resp.changed() {
                query_changed = true;
            }
        });
    if query_changed {
        action = CommandPaletteAction::QueryChanged;
    }
    ui.painter()
        .hline(full.x_range(), search_ir.response.rect.bottom(), sep);

    // 카드 높이 계산과 같은 푸터 높이를 예약한다.
    let footer_h = palette_footer_height(theme);
    let footer_top = full.bottom() - footer_h;

    // 목록 여백은 사방 space-sm이다.
    egui::Frame::NONE
        .inner_margin(margin_all(theme.spacing_sm))
        .show(ui, |ui| {
            if props.items.is_empty() {
                ui.label(
                    egui::RichText::new(&props.no_results_text)
                        .color(theme.text_muted_raised().to_egui())
                        .italics(),
                );
                return;
            }
            let row_height = palette_row_height(theme);
            let list_h =
                (footer_top - ui.cursor().top() - theme.spacing_sm.value()).max(row_height);
            let mut area = egui::ScrollArea::vertical()
                .max_height(list_h)
                .auto_shrink([false, false])
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL);
            if query_changed {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show_viewport(ui, |ui, viewport| {
                let visible = viewport.translate(ui.max_rect().min.to_vec2());
                for (i, item) in props.items.iter().enumerate() {
                    let paint = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
                        if let Some(icon) = item.icon {
                            icon.image(rect.height(), c).paint_at(ui, rect);
                        }
                    };
                    let caps: Vec<_> = item.shortcut_keys.iter().map(String::as_str).collect();
                    let active = selected.is_some_and(|n| row_highlighted(query_empty, i, n));
                    let resp = menu_item_kbd(
                        ui,
                        theme,
                        Some(&paint),
                        &item.label,
                        &caps,
                        MenuItemVariant::Normal,
                        active,
                        item.enabled,
                    );
                    if !item.enabled {
                        if resp.contains_pointer()
                            && ui.input(|i| {
                                i.pointer.hover_pos().is_some_and(|p| resp.rect.contains(p))
                            })
                        {
                            reason = Some((resp.id, resp.rect, item.label.as_str()));
                            if keys.receives() {
                                ui.memory_mut(|m| m.request_focus(field_id));
                            }
                        }
                        continue;
                    }
                    if query_changed {
                        continue;
                    }
                    if resp.clicked() {
                        action = CommandPaletteAction::Execute { index: i };
                    }
                    if selected != Some(i) {
                        continue;
                    }
                    let shown = visible.intersect(resp.rect).is_positive();
                    if enter && shown {
                        action = CommandPaletteAction::Execute { index: i };
                    } else if (enter || down || up || props.selected_index.is_none())
                        && !visible.contains_rect(resp.rect)
                    {
                        resp.scroll_to_me(None);
                    }
                }
            });
        });
    palette_reason(ui, theme, full, reason, query_changed);
    let cur = ui.cursor().top();
    if cur < footer_top {
        ui.add_space(footer_top - cur);
    }
    ui.painter().hline(full.x_range(), footer_top, sep);
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: theme.spacing_md.value() as i8,
            right: theme.spacing_md.value() as i8,
            top: theme.spacing_sm.value() as i8,
            bottom: theme.spacing_sm.value() as i8,
        })
        .show(ui, |ui| {
            let hint_color = theme.text_muted_raised().to_egui();
            let hint_font = tasty_ui_widgets::label_font(theme.font_size_caption.value());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = PALETTE_HINT_GAP_X.value();
                for hint in [
                    format!("↑↓ {}", props.hint_navigate),
                    format!("↵ {}", props.hint_run),
                    format!("esc {}", props.hint_close),
                ] {
                    ui.label(
                        egui::RichText::new(hint)
                            .font(hint_font.clone())
                            .color(hint_color),
                    );
                }
            });
        });

    action
}

/// 행 강조 여부 — 쿼리가 비어있지 않고(`!query_empty`) 선택 인덱스와 일치할 때만.
/// 디자인 `command_palette.jsx:51 active = n===0 && q!==""` 의 일반화(선택 인덱스 n).
fn row_highlighted(query_empty: bool, row: usize, selected: usize) -> bool {
    !query_empty && row == selected
}

fn palette_reason(
    ui: &egui::Ui,
    theme: &Theme,
    card: egui::Rect,
    hover: Option<(egui::Id, egui::Rect, &str)>,
    edited: bool,
) {
    use tasty_ui_widgets::{Tooltip, TooltipPlacement, tooltip_hover_delay_elapsed};
    let ctx = ui.ctx();
    let timer = ui.scope_id().with("unavailable");
    let room = ctx.viewport_rect();
    let slot = hover.map(|(id, row, label)| {
        id.with((
            row.min.x.to_bits(),
            row.min.y.to_bits(),
            label,
            room.width().to_bits(),
            room.height().to_bits(),
        ))
    });
    let changed = ctx.data_mut(|d| {
        let old = d.get_temp::<Option<egui::Id>>(timer).flatten();
        d.insert_temp(timer, slot);
        old != slot
    });
    if edited || changed || ctx.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO) {
        tooltip_hover_delay_elapsed(ctx, theme, timer, false);
    }
    let Some((id, row, _)) = hover else {
        return;
    };
    if edited || !tooltip_hover_delay_elapsed(ctx, theme, timer, true) {
        return;
    }
    let tip = Tooltip::new(t("command_palette.unavailable_no_surface")).id_source(id);
    let size = tip.bubble_size(ctx, theme);
    let gap = theme.spacing_xs.value();
    let side = egui::Rect::from_x_y_ranges(card.x_range(), row.y_range());
    if card.right() + gap + size.x <= room.right() {
        tip.placement(TooltipPlacement::Right).show(ui, theme, side);
    } else if card.left() - gap - size.x >= room.left() {
        tip.placement(TooltipPlacement::Left).show(ui, theme, side);
    } else if row.bottom() + gap + size.y <= room.bottom() {
        tip.placement(TooltipPlacement::Bottom).show(ui, theme, row);
    } else {
        tip.placement(TooltipPlacement::Top).show(ui, theme, row);
    }
}

/// 화면 항목과 실행할 명령을 같은 순서로 반환한다.
fn items_from_state(
    commands: &[PaletteCommand],
    labels: &[String],
    query: &str,
    keys_for: impl Fn(&PaletteCommand) -> Vec<String>,
) -> (Vec<CommandItemView>, Vec<PaletteCommand>) {
    let matches = command_palette::search(query, commands, labels);
    let mut items = Vec::with_capacity(matches.len());
    let mut ids = Vec::with_capacity(matches.len());
    for (_score, cmd) in matches {
        // 검색 결과는 commands 원소의 참조이므로 같은 원소의 라벨을 찾는다.
        let raw_label = commands
            .iter()
            .position(|c| std::ptr::eq(c, cmd))
            .and_then(|i| labels.get(i))
            .cloned()
            .unwrap_or_default();
        items.push(CommandItemView {
            label: raw_label,
            shortcut_keys: keys_for(cmd),
            icon: icon_for(cmd),
            enabled: true,
        });
        ids.push(cmd.clone());
    }
    (items, ids)
}

/// 인스턴스의 검색어. 아직 처음 그리기 전이면 빈 검색어다.
pub(in super::super) fn query_of(payload: &crate::adapters::ui::popup::PopupPayload) -> &str {
    match payload {
        crate::adapters::ui::popup::PopupPayload::CommandPalette(input) => &input.query,
        _ => "",
    }
}

fn visible_commands(state: &MainViewState) -> Vec<PaletteCommand> {
    let mut commands = command_palette::all_commands(&state.palette_plugin_commands);
    commands.retain(|cmd| match cmd {
        PaletteCommand::Host { id, .. } => {
            crate::state::display::action_available_in(state.display_window, id)
        }
        PaletteCommand::Plugin { .. } => true,
    });
    commands
}

/// 현재 검색 결과 수에 맞춰 카드 높이를 계산한다. 사용자 리사이즈 전까지 매 프레임 적용된다.
/// 표시 항목 전체를 만들지는 않고 검색 결과 수로 높이를 정한다. 폭에는 UI 배율을 적용한다.
pub fn command_palette_sizer(
    state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let commands = visible_commands(state);
    let labels: Vec<String> = commands.iter().map(label_for).collect();
    let matched = command_palette::search(query_of(payload), &commands, &labels).len();
    let th = theme::theme();
    egui::vec2(th.palette_width().value(), palette_height(&th, matched))
}

/// 지금 검색어에 맞는 팔레트 행과 그 명령. 행마다 지금 실행할 수 있는지(`enabled`)를 공용 판정으로 정한다.
pub(in super::super) fn palette_rows(
    state: &MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    query: &str,
) -> (Vec<CommandItemView>, Vec<PaletteCommand>) {
    let commands = visible_commands(state);
    let labels: Vec<String> = commands.iter().map(label_for).collect();
    let (items, matched_commands) = items_from_state(&commands, &labels, query, |cmd| {
        // 여기서는 PluginManager의 사용자 단축키 설정을 읽을 수 없어 플러그인 키캡을 생략한다.
        let PaletteCommand::Host { id, .. } = cmd else {
            return Vec::new();
        };
        // + 키가 구분자와 섞이지 않도록 표시 문자열을 split하지 않고 토큰으로 받는다.
        engine
            .settings
            .keybindings
            .get_bindings(id)
            .and_then(|b| b.first())
            .map(|s| KeybindingSettings::format_display_parts(s, &engine.settings.general))
            .unwrap_or_default()
    });

    let mut items = items;
    for (item, cmd) in items.iter_mut().zip(&matched_commands) {
        item.enabled = palette_command_enabled(state, engine, cmd);
    }
    (items, matched_commands)
}

/// 열기 훅. 팔레트를 연 것을 튜토리얼 연습 진행에 알린다.
pub fn on_open_command_palette_popup(state: &mut MainViewState) {
    state
        .tutorial
        .observe(tasty_tutorial::PracticeEvent::OpenPalette);
}

/// 앱 상태를 화면 입력으로 바꾸고 반환된 동작을 처리한다.
pub(in super::super) fn draw_command_palette_popup(
    ui: &mut egui::Ui,
    (items, matched_commands): (Vec<CommandItemView>, Vec<PaletteCommand>),
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupChoice<PaletteCommand> {
    use crate::adapters::ui::popup::PopupPayload;
    if !matches!(cx.payload, PopupPayload::CommandPalette(_)) {
        *cx.payload = PopupPayload::CommandPalette(Default::default());
    }
    let PopupPayload::CommandPalette(input) = cx.payload else {
        return PopupChoice::Close;
    };

    let previous = input
        .selected
        .filter(|&i| items.get(i).is_some_and(|item| item.enabled));
    input.selected = previous.or_else(|| items.iter().position(|item| item.enabled));
    let mut props = CommandPaletteProps {
        placeholder: t("command_palette.placeholder").to_string(),
        no_results_text: t("command_palette.no_results").to_string(),
        items,
        selected_index: previous,
        query_buffer: &mut input.query,
        hint_navigate: t("command_palette.hint_navigate").to_string(),
        hint_run: t("command_palette.hint_run").to_string(),
        hint_close: t("command_palette.hint_close").to_string(),
    };

    let view_action = draw_command_palette_view(ui, &theme::theme(), &mut props, &mut cx.keys);

    match view_action {
        CommandPaletteAction::None => PopupChoice::Stay,
        CommandPaletteAction::QueryChanged => {
            input.selected = None;
            PopupChoice::Stay
        }
        CommandPaletteAction::SelectionChanged(idx) => {
            input.selected = Some(idx);
            PopupChoice::Stay
        }
        CommandPaletteAction::Execute { index } => matched_commands
            .into_iter()
            .nth(index)
            .map_or(PopupChoice::Close, PopupChoice::Submit),
    }
}

/// 실행 예약 전에 사용자가 명령을 고른 시점의 대상을 결속한다.
pub(in super::super) fn submit_command(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cmd: PaletteCommand,
) {
    let target = state.command_target(engine);
    if !crate::adapters::ui::menus::tools_menu::defer_palette_command(state, engine, &cmd, &target)
    {
        state.command_palette.pending_run = Some((cmd, target));
    }
}

#[cfg(test)]
pub(in super::super) fn draw_for_test(
    ui: &mut egui::Ui,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cx: &mut super::super::PopupCx<'_>,
) -> super::super::PopupAction {
    draw_command_palette_popup(ui, palette_rows(state, engine, query_of(cx.payload)), cx)
        .finish(|cmd| submit_command(state, engine, cmd))
}

/// 팔레트 명령을 지금 실행할 수 있는지. 플러그인 명령의 동작이 대상 surface 없이 열 수 없는
/// 팝업이면 false 다. 도구 메뉴와 같은 판정을 쓴다.
fn palette_command_enabled(
    state: &MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cmd: &PaletteCommand,
) -> bool {
    let PaletteCommand::Plugin {
        plugin_id,
        command_id,
        ..
    } = cmd
    else {
        return true;
    };
    state
        .palette_plugin_commands
        .iter()
        .find(|e| e.plugin_id == *plugin_id && e.command_id == *command_id)
        .and_then(|e| e.action.as_ref())
        .is_none_or(|action| {
            !crate::adapters::ui::menus::tools_menu::tool_action_blocked(state, engine, action)
        })
}

/// leading 아이콘. 디자인(`command_palette.jsx`)이 명시한 6개 호스트 명령은 전용
/// 아이콘, 나머지(동적 호스트 명령 + plugin 명령)는 모두 `COMMAND` fallback 글리프.
fn icon_for(cmd: &PaletteCommand) -> Option<icons::Icon> {
    let PaletteCommand::Host { id, .. } = cmd else {
        return Some(icons::COMMAND);
    };
    Some(match *id {
        "new_workspace" => icons::PLUS,
        "new_tab" => icons::TERM,
        "toggle_settings" => icons::SETTINGS,
        "split_pane_vertical" => icons::SPLIT,
        _ => icons::COMMAND,
    })
}

/// 플러그인을 포함한 공용 번역에서 라벨을 읽고 끝의 반각·전각 콜론을 제거한다. 키가 없으면 원문을 쓴다.
fn label_for(cmd: &PaletteCommand) -> String {
    let raw = match cmd {
        PaletteCommand::Host { label_key, .. } => t(label_key).to_string(),
        PaletteCommand::Plugin { title_i18n_key, .. } => {
            crate::adapters::ui::label_or_raw_key(title_i18n_key)
        }
    };
    crate::i18n::command_label(&raw)
}

#[cfg(test)]
mod props_tests {
    use super::*;

    fn host(id: &'static str, label_key: &'static str) -> PaletteCommand {
        PaletteCommand::Host { id, label_key }
    }

    fn plugin_cmd(plugin_id: &str, command_id: &str) -> PaletteCommand {
        PaletteCommand::Plugin {
            plugin_id: plugin_id.to_string(),
            command_id: command_id.to_string(),
            title_i18n_key: format!("{plugin_id}.{command_id}.title"),
        }
    }

    fn host_id(cmd: &PaletteCommand) -> &str {
        match cmd {
            PaletteCommand::Host { id, .. } => id,
            PaletteCommand::Plugin { .. } => panic!("expected Host"),
        }
    }

    /// 바 명령(좌·우 사이드바, 상·하 바)이 팔레트에 있고 이름은 키 설정 라벨에서 끝 콜론을 뺀 것이다. 옛
    /// `toggle_sidebar`는 없다.
    #[test]
    fn the_bar_toggle_commands_are_in_the_palette() {
        let all = crate::state::command_palette::all_commands(&[]);
        assert!(
            !all.iter()
                .any(|c| matches!(c, PaletteCommand::Host { id, .. } if *id == "toggle_sidebar"))
        );
        for (id, name) in [
            ("toggle_left_sidebar", "Toggle left sidebar"),
            ("toggle_right_sidebar", "Toggle right sidebar"),
            ("toggle_top_bar", "Toggle top bar"),
            ("toggle_bottom_bar", "Toggle bottom bar"),
        ] {
            let cmd = all
                .iter()
                .find(|c| matches!(c, PaletteCommand::Host { id: found, .. } if *found == id))
                .unwrap_or_else(|| panic!("{id} is in the palette"));
            assert_eq!(label_for(cmd), name);
        }
    }

    #[test]
    fn items_from_state_empty_query_returns_all_in_order() {
        let cmds = vec![host("a", "k.a"), host("b", "k.b")];
        let labels = vec!["Alpha".to_string(), "Beta".to_string()];
        let (items, ids) = items_from_state(&cmds, &labels, "", |cmd| match host_id(cmd) {
            "a" => vec!["Ctrl".to_string(), "A".to_string()],
            _ => Vec::new(),
        });
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "Alpha");
        assert_eq!(items[0].shortcut_keys, vec!["Ctrl", "A"]);
        assert_eq!(items[1].label, "Beta");
        assert!(items[1].shortcut_keys.is_empty());
        assert_eq!(ids, vec![host("a", "k.a"), host("b", "k.b")]);
    }

    #[test]
    fn items_from_state_filters_by_query() {
        let cmds = vec![host("new_workspace", "k.new"), host("close_tab", "k.close")];
        let labels = vec!["New workspace".to_string(), "Close tab".to_string()];
        let (items, ids) = items_from_state(&cmds, &labels, "close", |_| Vec::new());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Close tab");
        assert_eq!(ids, vec![host("close_tab", "k.close")]);
    }

    #[test]
    fn chinese_bar_labels_drop_the_fullwidth_colon() {
        if !crate::i18n::in_chinese_test_process() {
            return;
        }
        let all = crate::state::command_palette::all_commands(&[]);
        for (id, expected) in [
            ("toggle_left_sidebar", "显示/隐藏左侧边栏"),
            ("toggle_top_bar", "显示/隐藏顶部栏"),
            ("toggle_workflow_list", "打开/关闭工作流列表"),
        ] {
            let cmd = all
                .iter()
                .find(|cmd| matches!(cmd, PaletteCommand::Host { id: found, .. } if *found == id))
                .unwrap();
            assert_eq!(label_for(cmd), expected);
        }
    }

    #[test]
    fn items_from_state_includes_plugin_commands() {
        let cmds = vec![host("a", "k.a"), plugin_cmd("com.example.x", "x.open")];
        let labels = vec!["Alpha".to_string(), "Open X".to_string()];
        let (items, ids) = items_from_state(&cmds, &labels, "open", |_| Vec::new());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Open X");
        assert_eq!(ids, vec![plugin_cmd("com.example.x", "x.open")]);
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use tasty_themes::mocha_fallback;

    /// 이번 패스 키 주인인 팔레트의 키 통로(선언 `keyboard` 는 Text).
    fn owner_keys(ctx: &egui::Context) -> crate::adapters::ui::popup::key_input::keys::PopupKeys {
        crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
            ctx,
            true,
            crate::adapters::ui::popup::PopupKeyboard::Text,
            &crate::adapters::ui::input::edit_key::EditBindings::default(),
        )
    }

    fn make_items(count: usize) -> Vec<CommandItemView> {
        (0..count)
            .map(|i| CommandItemView {
                label: format!("Item {i}"),
                shortcut_keys: Vec::new(),
                icon: None,
                enabled: true,
            })
            .collect()
    }

    /// 1 frame egui Context 안에서 view 함수를 호출하고 결과 action 을 받는다.
    fn run_view(
        items: Vec<CommandItemView>,
        selected_index: usize,
        pressed_key: Option<egui::Key>,
    ) -> CommandPaletteAction {
        let ctx = tasty_egui_theme::new_context();
        let events = pressed_key
            .map(|key| {
                crate::adapters::ui::popup::key_input::window_input_test_support::held_press(
                    &ctx, key, None,
                )
            })
            .into_iter()
            .collect();
        run_view_on(&ctx, items, selected_index, events)
    }

    /// `ctx` 로 `events` 한 프레임을 그린다.
    fn run_view_on(
        ctx: &egui::Context,
        items: Vec<CommandItemView>,
        selected_index: usize,
        events: Vec<egui::Event>,
    ) -> CommandPaletteAction {
        let mut action = CommandPaletteAction::None;
        let mut buf = String::new();
        let theme = mocha_fallback();
        let raw_input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(540.0, 320.0),
            )),
            ..Default::default()
        };

        let mut items_opt = Some(items);
        ctx.run_pass(raw_input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let mut props = CommandPaletteProps {
                        placeholder: "Search…".to_string(),
                        no_results_text: "No matches".to_string(),
                        items: items_opt.take().unwrap_or_default(),
                        selected_index: Some(selected_index),
                        query_buffer: &mut buf,
                        hint_navigate: "navigate".to_string(),
                        hint_run: "run".to_string(),
                        hint_close: "close".to_string(),
                    };
                    action =
                        draw_command_palette_view(ui, &theme, &mut props, &mut owner_keys(ctx));
                })
            });
        })
        .textures_delta
        .clear();
        action
    }

    /// 한 프레임을 그려 텍스트 중심과 푸터 위 구분선의 y좌표를 반환한다.
    fn painted(items: Vec<CommandItemView>, card_h: f32) -> (Vec<(String, f32)>, f32) {
        fn walk(shape: &egui::epaint::Shape, texts: &mut Vec<(String, f32)>, last_line: &mut f32) {
            match shape {
                egui::epaint::Shape::Text(t) => texts.push((
                    t.galley.text().to_owned(),
                    t.pos.y + t.galley.rect.height() * 0.5,
                )),
                egui::epaint::Shape::LineSegment { points, .. } => {
                    *last_line = last_line.max(points[0].y)
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| walk(s, texts, last_line)),
                _ => {}
            }
        }

        let ctx = tasty_egui_theme::new_context();
        let theme = mocha_fallback();
        let mut buf = String::new();
        let mut items_opt = Some(items);
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(theme.palette_width().value(), card_h),
                    );
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    let mut props = CommandPaletteProps {
                        placeholder: "Search…".to_string(),
                        no_results_text: "No matches".to_string(),
                        items: items_opt.take().unwrap_or_default(),
                        selected_index: Some(0),
                        query_buffer: &mut buf,
                        hint_navigate: "navigate".to_string(),
                        hint_run: "run".to_string(),
                        hint_close: "close".to_string(),
                    };
                    draw_command_palette_view(&mut child, &theme, &mut props, &mut owner_keys(ctx));
                })
            });
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        let mut last_line = f32::MIN;
        for cs in &out.shapes {
            walk(&cs.shape, &mut texts, &mut last_line);
        }
        (texts, last_line)
    }

    fn label_y(texts: &[(String, f32)], label: &str) -> f32 {
        texts
            .iter()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| panic!("{label} was not painted; painted = {texts:?}"))
            .1
    }

    #[test]
    fn sized_height_puts_the_footer_right_under_the_last_row() {
        let th = mocha_fallback();
        let (texts, footer_line) = painted(make_items(1), palette_height(&th, 1));
        let gap = footer_line - label_y(&texts, "Item 0");
        assert!(
            gap < palette_row_height(&th),
            "footer should sit within a row of the last item, gap = {gap}"
        );
    }

    #[test]
    fn the_old_fixed_height_left_the_gap_this_sizing_removes() {
        // 높이를 크게 고정한 대조군에서는 목록 아래 여백이 남아야 한다.
        let (texts, footer_line) = painted(make_items(1), 412.0);
        let gap = footer_line - label_y(&texts, "Item 0");
        assert!(
            gap > 200.0,
            "fixed height should leave a big gap, got {gap}"
        );
    }

    #[test]
    fn every_item_is_painted_above_the_footer_at_the_sized_height() {
        let th = mocha_fallback();
        let n = 5;
        let (texts, footer_line) = painted(make_items(n), palette_height(&th, n));
        for i in 0..n {
            let y = label_y(&texts, &format!("Item {i}"));
            assert!(
                y < footer_line,
                "Item {i} at {y} is not above {footer_line}"
            );
        }
    }

    #[test]
    fn height_grows_with_the_item_count_and_stops_at_the_list_cap() {
        let th = mocha_fallback();
        let row = palette_row_height(&th);
        assert_eq!(palette_height(&th, 2) - palette_height(&th, 1), row);
        assert_eq!(palette_height(&th, 12), palette_height(&th, 1000));
        assert!(palette_height(&th, 11) < palette_height(&th, 12));
    }

    /// 목록 상한과 행 높이가 함께 배율을 따라 어느 배율에서도 11 행까지 보이고 12 행부터 스크롤한다.
    #[test]
    fn the_list_cap_shows_eleven_rows_at_every_ui_scale() {
        for zoom in [0.85_f32, 1.0, 1.2] {
            let th = Theme::with_colors_and_zoom(mocha_fallback().to_colors(), false, zoom);
            assert!(
                palette_height(&th, 11) < palette_height(&th, 12),
                "zoom {zoom}: 11 rows should still grow the card"
            );
            assert_eq!(
                palette_height(&th, 12),
                palette_height(&th, 1000),
                "zoom {zoom}: the cap should stop the card at 12 rows"
            );
        }
    }

    /// 카드 폭은 palette-width 토큰이며 UI 배율을 곱한다. 디자인이 적은 배율별 폭과 같다.
    #[test]
    fn card_width_follows_the_palette_width_token_at_every_ui_scale() {
        for (zoom, width) in [(0.85_f32, 459.0), (1.0, 540.0), (1.2, 648.0)] {
            let th = Theme::with_colors_and_zoom(mocha_fallback().to_colors(), false, zoom);
            assert_eq!(th.palette_width().value(), width, "zoom {zoom}");
        }
    }

    /// 행 라벨의 시작 x는 목록 여백 + MenuItem 토큰(padding-x · icon-size-md · space-sm)이고
    /// 배율과 함께 커진다.
    #[test]
    fn row_label_starts_after_the_menu_item_tokens_at_every_ui_scale() {
        fn walk(shape: &egui::epaint::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos.x)),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        for zoom in [0.85_f32, 1.0, 1.2] {
            let th = Theme::with_colors_and_zoom(mocha_fallback().to_colors(), false, zoom);
            let ctx = tasty_egui_theme::new_context();
            let mut buf = String::new();
            let mut items = Some(make_items(1));
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(0.0, 0.0),
                            egui::vec2(th.palette_width().value(), palette_height(&th, 1)),
                        );
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        let mut props = CommandPaletteProps {
                            placeholder: "Search…".to_string(),
                            no_results_text: "No matches".to_string(),
                            items: items.take().unwrap_or_default(),
                            selected_index: Some(0),
                            query_buffer: &mut buf,
                            hint_navigate: "navigate".to_string(),
                            hint_run: "run".to_string(),
                            hint_close: "close".to_string(),
                        };
                        draw_command_palette_view(
                            &mut child,
                            &th,
                            &mut props,
                            &mut owner_keys(ctx),
                        );
                    })
                });
            });
            out.textures_delta.clear();
            let mut texts = Vec::new();
            for clipped in &out.shapes {
                walk(&clipped.shape, &mut texts);
            }
            let x = texts
                .iter()
                .find(|(t, _)| t == "Item 0")
                .map(|(_, x)| *x)
                .expect("row label painted");
            let want = th.spacing_sm.value()
                + th.menu_item_padding_x().value()
                + th.icon_glyph_size_md.value()
                + th.spacing_sm.value();
            assert!(
                (x - want).abs() < 0.5,
                "zoom {zoom}: label x {x}, want {want}"
            );
        }
    }

    /// 검색 구역은 사방 space-md, 목록은 위아래 space-sm이고 목록과 footer 사이 간격은 따로 없다.
    #[test]
    fn chrome_is_search_space_md_list_space_sm_and_the_footer() {
        let th = mocha_fallback();
        let want = 2.0 * th.spacing_md.value()
            + th.input_height().value()
            + 2.0 * th.spacing_sm.value()
            + palette_footer_height(&th);
        assert_eq!(palette_chrome_height(&th), want);
    }

    #[test]
    fn no_results_reserves_one_row_not_a_full_list() {
        let th = mocha_fallback();
        assert_eq!(palette_height(&th, 0), palette_height(&th, 1));
        let (texts, footer_line) = painted(Vec::new(), palette_height(&th, 0));
        let y = label_y(&texts, "No matches");
        assert!(
            y < footer_line,
            "empty-state line at {y} is under {footer_line}"
        );
    }

    #[test]
    fn the_view_does_not_read_escape() {
        let action = run_view(make_items(3), 0, Some(egui::Key::Escape));
        assert_eq!(action, CommandPaletteAction::None);
    }

    /// 둘째 줄을 고른 세 줄 팔레트에 `held` 를 붙인 `key` 한 프레임.
    fn run_held(
        key: egui::Key,
        held: Option<crate::adapters::ui::popup::key_input::window_input_test_support::Held>,
    ) -> CommandPaletteAction {
        let ctx = tasty_egui_theme::new_context();
        let press = crate::adapters::ui::popup::key_input::window_input_test_support::held_press(
            &ctx, key, held,
        );
        run_view_on(&ctx, make_items(3), 1, vec![press])
    }

    /// T-9a-p1: Given 둘째 줄을 고른 팔레트, When 수식키 없는 Enter 를 누르면, Then 그 줄을 실행한다.
    #[test]
    fn enter_runs_the_item() {
        assert_eq!(
            run_held(egui::Key::Enter, None),
            CommandPaletteAction::Execute { index: 1 }
        );
    }

    /// T-9a-p2: Given 둘째 줄을 고른 팔레트, When Ctrl+Enter 를 누르면, Then 실행하지 않는다.
    #[test]
    fn ctrl_enter_does_not_run_the_item() {
        use crate::adapters::ui::popup::key_input::window_input_test_support::Held;
        assert_eq!(
            run_held(egui::Key::Enter, Some(Held::Ctrl)),
            CommandPaletteAction::None
        );
    }

    /// T-9a: Given 둘째 줄을 고른 팔레트, When 수식키 없는 ↑·↓ 를 누르면, Then 선택을 옮긴다.
    #[test]
    fn bare_arrows_move_the_palette_selection() {
        assert_eq!(
            run_held(egui::Key::ArrowUp, None),
            CommandPaletteAction::SelectionChanged(0)
        );
        assert_eq!(
            run_held(egui::Key::ArrowDown, None),
            CommandPaletteAction::SelectionChanged(2)
        );
    }

    /// T-9a: Given 둘째 줄을 고른 팔레트, When Shift·Ctrl·Alt·Cmd(비-macOS Super)+Enter·↑·↓ 를 누르면, Then 아무
    /// 동작도 없다.
    #[test]
    fn modified_enter_and_arrows_are_ignored_by_the_palette() {
        for held in crate::adapters::ui::popup::key_input::window_input_test_support::Held::ALL {
            for key in [egui::Key::Enter, egui::Key::ArrowUp, egui::Key::ArrowDown] {
                assert_eq!(
                    run_held(key, Some(held)),
                    CommandPaletteAction::None,
                    "{held:?} {key:?}"
                );
            }
        }
    }

    #[test]
    fn the_query_accepts_text_on_the_first_keyboard_owned_frame() {
        assert_eq!(
            run_view_on(
                &tasty_egui_theme::new_context(),
                make_items(1),
                0,
                vec![egui::Event::Text("x".to_owned())],
            ),
            CommandPaletteAction::QueryChanged
        );
    }

    #[test]
    fn enter_key_executes_selected_item() {
        let action = run_view(make_items(3), 1, Some(egui::Key::Enter));
        assert_eq!(action, CommandPaletteAction::Execute { index: 1 });
    }

    #[test]
    fn arrows_skip_disabled_rows_and_stop_at_the_last_available_command() {
        use CommandPaletteAction::{None as Idle, SelectionChanged};
        use egui::Key::{ArrowDown, ArrowUp, Enter};
        assert_eq!(
            run_view(with_disabled(3, 1), 0, Some(ArrowDown)),
            SelectionChanged(2)
        );
        assert_eq!(
            run_view(with_disabled(3, 1), 2, Some(ArrowUp)),
            SelectionChanged(0)
        );
        assert_eq!(run_view(with_disabled(3, 2), 1, Some(ArrowDown)), Idle);
        assert_eq!(run_view(with_disabled(1, 0), 0, Some(Enter)), Idle);
    }

    #[test]
    fn enter_reveals_a_hidden_row_before_a_new_press_can_execute_it() {
        use crate::adapters::ui::popup::key_input::window_input_test_support::held_press;
        let ctx = tasty_egui_theme::new_context();
        ctx.set_global_style({
            let mut style = (*ctx.global_style()).clone();
            style.animation_time = 0.0;
            style
        });
        let draw = |events| run_view_on(&ctx, make_items(40), 39, events);
        let enter = || held_press(&ctx, egui::Key::Enter, None);
        draw(vec![]);
        assert_eq!(draw(vec![enter()]), CommandPaletteAction::None);
        assert_eq!(draw(vec![enter()]), CommandPaletteAction::None);
        let mut release = enter();
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        draw(vec![release]);
        for _ in 0..30 {
            draw(vec![]);
        }
        assert_eq!(
            draw(vec![enter()]),
            CommandPaletteAction::Execute { index: 39 }
        );
    }

    fn with_disabled(count: usize, disabled: usize) -> Vec<CommandItemView> {
        let mut items = make_items(count);
        items[disabled].enabled = false;
        items
    }

    /// 행 라벨 위를 눌렀다 떼는 프레임을 차례로 그리고, 그동안 나온 실행 동작을 모은다.
    fn click_row(items: Vec<CommandItemView>, label: &str) -> Vec<CommandPaletteAction> {
        let ctx = tasty_egui_theme::new_context();
        let theme = mocha_fallback();
        let mut buf = String::new();
        let disabled = items
            .iter()
            .any(|item| item.label == label && !item.enabled);
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += theme.tooltip_delay().to_secs_f64() + 0.1;
            let raw = egui::RawInput {
                events,
                time: Some(time),
                ..Default::default()
            };
            let mut action = CommandPaletteAction::None;
            let mut out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut props = CommandPaletteProps {
                            placeholder: "Search…".to_string(),
                            no_results_text: "No matches".to_string(),
                            items: items.clone(),
                            selected_index: Some(0),
                            query_buffer: &mut buf,
                            hint_navigate: "navigate".to_string(),
                            hint_run: "run".to_string(),
                            hint_close: "close".to_string(),
                        };
                        action =
                            draw_command_palette_view(ui, &theme, &mut props, &mut owner_keys(ctx));
                    })
                });
            });
            out.textures_delta.clear();
            (action, out)
        };
        let (_, out) = frame(Vec::new());
        let pos = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} was not painted"));
        if disabled {
            let has_reason = |out: &egui::FullOutput| {
                out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(text) if text.galley.text()==t("command_palette.unavailable_no_surface")))
            };
            assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(text) if text.galley.text()==label && text.fallback_color==theme.state_disabled_fg().to_egui())));
            assert!(!has_reason(&frame(vec![egui::Event::PointerMoved(pos)]).1));
            frame(vec![]);
            assert!(has_reason(&frame(vec![]).1));
            assert!(!has_reason(&frame(vec![egui::Event::PointerGone]).1));
        }
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        [
            vec![egui::Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ]
        .into_iter()
        .map(|events| frame(events).0)
        .filter(|a| matches!(a, CommandPaletteAction::Execute { .. }))
        .collect()
    }

    /// 실행할 수 없는 행은 Enter 로 실행하지 않는다.
    #[test]
    fn enter_on_a_disabled_row_does_not_execute() {
        let action = run_view(with_disabled(3, 1), 1, Some(egui::Key::Enter));
        assert_eq!(action, CommandPaletteAction::None);
        let action = run_view(with_disabled(3, 1), 2, Some(egui::Key::Enter));
        assert_eq!(action, CommandPaletteAction::Execute { index: 2 });
    }

    /// 실행할 수 없는 행은 눌러도 실행하지 않는다. 같은 방법으로 누른 다른 행은 실행한다.
    #[test]
    fn a_click_on_a_disabled_row_does_not_execute() {
        assert_eq!(
            click_row(make_items(3), "Item 1"),
            vec![CommandPaletteAction::Execute { index: 1 }],
            "the click helper must reach an enabled row"
        );
        assert_eq!(click_row(with_disabled(3, 1), "Item 1"), Vec::new());
    }

    #[test]
    fn enter_with_empty_items_does_not_execute() {
        let action = run_view(vec![], 0, Some(egui::Key::Enter));
        assert_eq!(action, CommandPaletteAction::None);
    }

    #[test]
    fn arrow_down_moves_selection() {
        let action = run_view(make_items(3), 0, Some(egui::Key::ArrowDown));
        assert_eq!(action, CommandPaletteAction::SelectionChanged(1));
    }

    #[test]
    fn arrow_up_at_top_does_not_change_selection() {
        let action = run_view(make_items(3), 0, Some(egui::Key::ArrowUp));
        assert_eq!(action, CommandPaletteAction::None);
    }

    #[test]
    fn arrow_down_at_bottom_is_clamped() {
        let action = run_view(make_items(3), 2, Some(egui::Key::ArrowDown));
        assert_eq!(action, CommandPaletteAction::None);
    }

    #[test]
    fn no_input_returns_none() {
        let action = run_view(make_items(3), 0, None);
        assert_eq!(action, CommandPaletteAction::None);
    }

    #[test]
    fn empty_query_never_highlights() {
        assert!(!row_highlighted(true, 0, 0));
        assert!(!row_highlighted(true, 2, 2));
    }

    #[test]
    fn non_empty_query_highlights_selected_row_only() {
        assert!(row_highlighted(false, 0, 0));
        assert!(row_highlighted(false, 3, 3));
        assert!(!row_highlighted(false, 1, 0));
    }
}

#[cfg(test)]
mod sizer_wiring_tests {
    use super::*;
    use crate::adapters::ui::draw_popups;
    use crate::state::tests::test_state;
    use tasty_model::{PhysicalPx, PhysicalRect};

    fn run_one_frame(
        state: &mut MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) {
        let ctx = tasty_egui_theme::new_context();
        let term = PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(1920.0),
            height: PhysicalPx(1080.0),
        };
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            draw_popups(ctx, state, engine, &[], term, 1.0);
        })
        .textures_delta
        .clear();
    }

    fn card_height_after_a_frame(query: &str) -> f32 {
        let (mut state, mut engine_session) = test_state();
        let engine = engine_session.borrow_mut();
        state.popups.open_request(
            &crate::intent::OpenRequest::new(
                COMMAND_PALETTE_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Window,
            )
            .at(egui::pos2(100.0, 100.0))
            .focused()
            .with_payload(crate::adapters::ui::popup::PopupPayload::CommandPalette(
                crate::state::command_palette::PaletteInput {
                    query: query.to_string(),
                    selected: Some(0),
                },
            )),
            true,
        );
        run_one_frame(&mut state, &engine.read());
        state
            .popups
            .get_mut(COMMAND_PALETTE_POPUP_ID)
            .expect("palette registered")
            .size
            .y
    }

    /// Given 열린 팔레트에서 명령을 Enter 로 고르면, Then 팔레트는 닫히고 검색어는 사라지며 고른 명령만
    /// 닫힌 뒤 App 이 꺼낼 출력함에 남는다.
    #[test]
    fn a_command_chosen_before_close_runs_after_the_palette_closes() {
        let (mut state, mut engine_session) = test_state();
        let engine = engine_session.borrow_mut();
        state.popups.open_request(
            &crate::intent::OpenRequest::new(
                COMMAND_PALETTE_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Window,
            )
            .at(egui::pos2(100.0, 100.0))
            .focused()
            .with_payload(crate::adapters::ui::popup::PopupPayload::CommandPalette(
                Default::default(),
            )),
            true,
        );
        let ctx = tasty_egui_theme::new_context();
        let term = PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(1920.0),
            height: PhysicalPx(1080.0),
        };
        let enter = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        ctx.run_pass(enter, |ctx| {
            draw_popups(ctx, &mut state, &engine.read(), &[], term, 1.0);
        })
        .textures_delta
        .clear();
        assert!(!state.popups.is_open(COMMAND_PALETTE_POPUP_ID));
        assert!(
            state
                .popups
                .instances_of(COMMAND_PALETTE_POPUP_ID)
                .next()
                .is_none()
        );
        assert!(state.command_palette.pending_run.is_some());
    }

    /// 실제 프레임 처리 후 sizer 결과가 팝업 크기에 적용됐는지 확인한다.
    #[test]
    fn a_frame_sizes_the_card_from_the_match_count() {
        let th = theme::theme();
        // 어떤 명령과도 안 맞는 쿼리 → 목록 대신 "결과 없음" 한 줄.
        let empty = card_height_after_a_frame("zzzz-no-such-command-zzzz");
        assert_eq!(empty, palette_height(&th, 0));
        // 빈 쿼리 → 전 명령이 매칭돼 목록이 상한에 닿는다.
        let full = card_height_after_a_frame("");
        assert_eq!(full, palette_height(&th, 1000));
        assert!(
            full > empty,
            "full list should be taller than the empty state"
        );
    }
}

#[cfg(test)]
pub(crate) mod enabled_tests {
    use super::*;

    const SURFACE_POPUP: &str = "com.example.viewer/confirm";

    #[test]
    fn an_empty_session_keeps_surface_commands_visible_but_inert() {
        let (mut state, _session) = palette_with_popup_command();
        state
            .tool_registry
            .set_surface_popups([SURFACE_POPUP.to_string()].into_iter().collect());
        let (_, mut empty) = crate::state::tests::test_state_from_model(Default::default());
        let engine = empty.borrow_mut();
        let read = engine.read();
        assert!(state.command_surface_target(&read).is_none());
        let (items, _) = palette_rows(&state, &read, "viewer.confirm.only");
        assert_eq!(items.len(), 1);
        assert!(!items[0].enabled);
        press_enter_on_confirm(&mut state, &read);
        assert!(state.command_palette.pending_run.is_none());
    }

    /// 생성 대기 초안이 대상일 때도 surface 팝업을 여는 plugin 명령은 실행할 수 있는 행이다.
    #[test]
    fn a_surface_popup_command_is_enabled_while_a_draft_is_pending() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        state
            .tool_registry
            .set_surface_popups([SURFACE_POPUP.to_string()].into_iter().collect());
        state
            .palette_plugin_commands
            .push(crate::plugin::command_registry::PluginCommandEntry {
                plugin_id: "com.example.viewer".into(),
                command_id: "confirm".into(),
                title_i18n_key: "viewer.confirm".into(),
                manifest_default: None,
                binding_mode: Default::default(),
                scope: Default::default(),
                action: Some(crate::plugin::manifest::ToolAction::OpenPopup {
                    popup_id: SURFACE_POPUP.into(),
                }),
            });
        let engine = session.borrow_mut();
        let read = engine.read();
        let enabled_of = |state: &MainViewState| {
            let (items, commands) = palette_rows(state, &read, "");
            let plugin = commands
                .iter()
                .position(|c| matches!(c, PaletteCommand::Plugin { command_id, .. } if command_id == "confirm"))
                .expect("the plugin command is listed");
            let host = commands
                .iter()
                .position(|c| matches!(c, PaletteCommand::Host { .. }))
                .expect("a host command is listed");
            (items[plugin].enabled, items[host].enabled)
        };
        assert_eq!(enabled_of(&state), (true, true));
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        assert_eq!(enabled_of(&state), (true, true));
    }

    /// 시험용: 팝업을 여는 plugin 명령 `confirm` 하나를 팔레트에 등록한 장면.
    pub(crate) fn palette_with_popup_command() -> (
        MainViewState,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        let (mut state, session) = crate::state::tests::test_mirror_state();
        state
            .palette_plugin_commands
            .push(crate::plugin::command_registry::PluginCommandEntry {
                plugin_id: "com.example.viewer".into(),
                command_id: "confirm".into(),
                title_i18n_key: "viewer.confirm.only".into(),
                manifest_default: None,
                binding_mode: Default::default(),
                scope: Default::default(),
                action: Some(crate::plugin::manifest::ToolAction::OpenPopup {
                    popup_id: SURFACE_POPUP.into(),
                }),
            });
        (state, session)
    }

    /// 시험용: 그 명령을 찾아 Enter 로 고르는 한 프레임.
    pub(crate) fn press_enter_on_confirm(
        state: &mut MainViewState,
        read: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) {
        press_enter_with_query(state, read, "viewer.confirm.only");
    }

    /// 시험용: `query` 로 거른 첫 행을 Enter 로 고르는 한 프레임.
    pub(crate) fn press_enter_with_query(
        state: &mut MainViewState,
        read: &crate::runtime::engine::engine_read::EngineRead<'_>,
        query: &str,
    ) {
        let mut payload = crate::adapters::ui::popup::PopupPayload::CommandPalette(
            crate::state::command_palette::PaletteInput {
                query: query.into(),
                selected: Some(0),
            },
        );
        let ctx = tasty_egui_theme::new_context();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    draw_for_test(
                        ui,
                        state,
                        read,
                        &mut crate::adapters::ui::popup::PopupCx {
                            id: COMMAND_PALETTE_POPUP_ID,
                            instance: crate::adapters::ui::popup::PopupInstanceId::NONE,
                            focused: true,
                            keys: crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
                                ctx,
                                true,
                                crate::adapters::ui::popup::PopupKeyboard::Text,
                                &crate::adapters::ui::input::edit_key::EditBindings::default(),
                            ),
                            payload: &mut payload,
                        },
                    );
                })
            });
        })
        .textures_delta
        .clear();
    }

    /// 대상 surface 가 있으면 고른 시점의 그 surface 를 명령과 함께 App 큐로 넘긴다.
    #[test]
    fn executing_a_plugin_command_on_a_surface_queues_it_with_that_target() {
        let (mut state, mut session) = palette_with_popup_command();
        let engine = session.borrow_mut();
        let read = engine.read();
        let anchor = state.focused_surface_id(&read).unwrap();
        press_enter_on_confirm(&mut state, &read);
        let (cmd, command_target) = state.command_palette.pending_run.take().expect("executed");
        let target = command_target.surface;
        assert!(
            matches!(cmd, PaletteCommand::Plugin { command_id, .. } if command_id == "confirm")
        );
        assert_eq!(
            target,
            Some(crate::state::attach_pending::deferred::CommandSurfaceTarget::Surface(anchor))
        );
    }

    /// 초안을 대상으로 고른 명령은 Enter 때 초안에 걸린다. App 큐를 처리하기 전에 생성이 정산돼도
    /// 생성된 surface 에서 한 번 실행되고 command.invoked 도 한 번 나간다.
    #[test]
    fn a_draft_command_settled_before_the_app_queue_runs_once_on_the_created_surface() {
        let (mut state, mut session) = palette_with_popup_command();
        let engine = session.borrow_mut();
        let read = engine.read();
        let anchor = state.focused_surface_id(&read).unwrap();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        let pending = state.attach_pending.entries[0].id;
        press_enter_on_confirm(&mut state, &read);
        assert!(state.command_palette.pending_run.is_none());
        assert_eq!(state.attach_pending.deferred.waiting_for(pending), 1);
        crate::state::attach_pending::deferred::settle_first_created(&mut state, &read, anchor);
        let notices = crate::adapters::ui::menus::tools_menu::run_deferred_tools(&mut state, &read);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].command_id, "confirm");
        let targets: Vec<_> = state
            .pending_popup_opens
            .iter()
            .map(|o| o.target_surface)
            .collect();
        assert_eq!(targets, vec![Some(anchor)]);
    }

    /// 같은 자리에서 요청이 실패하면 걸린 명령은 버려지고 남지 않는다.
    #[test]
    fn a_draft_command_is_dropped_when_the_request_fails_before_the_app_queue() {
        let (mut state, mut session) = palette_with_popup_command();
        let engine = session.borrow_mut();
        let read = engine.read();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        let pending = state.attach_pending.entries[0].id;
        press_enter_on_confirm(&mut state, &read);
        assert_eq!(state.attach_pending.deferred.waiting_for(pending), 1);
        let epoch = state.attach_pending.entries[0].epoch.clone().unwrap();
        state.attach_pending.entries[0].receipt.bind(0);
        state.attach_pending.result(&epoch, 0, None, false);
        state.attach_pending.retain(&read);
        assert_eq!(state.attach_pending.deferred.waiting_for(pending), 0);
        assert!(
            crate::adapters::ui::menus::tools_menu::run_deferred_tools(&mut state, &read)
                .is_empty()
        );
        assert!(state.pending_popup_opens.is_empty());
    }
}
