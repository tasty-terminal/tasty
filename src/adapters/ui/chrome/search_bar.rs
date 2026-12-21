use egui::emath::GuiRounding as _;

use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::popup::{PopupAction, PopupScope};
use crate::i18n::t;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::theme::Theme;
use tasty_terminal::search::{SearchError, SearchOptions};
use tasty_type_geometry::length::LogicalPx;

/// 매치 카운터(`3/17`) 폰트. DTCG primitive `font-size-12` 는 있으나 semantic role 이
/// 없어 `Theme` 필드가 없다 — docs/design/systems/theme.md 대로 **이름에 primitive 임을 남긴다**.
const COUNTER_FONT_PRIMITIVE_12: LogicalPx = LogicalPx(12.0);

pub(crate) const SEARCH_BAR_POPUP_ID: &str = "search_bar";

/// Baseline search bar width; the sizer applies host zoom once.
const SEARCH_BAR_WIDTH: LogicalPx = LogicalPx(360.0);

/// The manager paints the border outside this rectangle. Its content keeps the
/// canonical Input height; two padding bands plus the outside border form the shell.
pub fn search_bar_default_size() -> egui::Vec2 {
    let theme = crate::theme::theme();
    let padding = LogicalPx(theme.popup_content_margin().value().round_ui());
    let height = theme.input_height() + padding.scaled(2.0);
    egui::vec2(
        crate::adapters::ui::zoomed_px(&theme, SEARCH_BAR_WIDTH).value(),
        height.value(),
    )
}

/// Recompute from current Theme tokens on every frame, including UI zoom changes.
pub fn search_bar_sizer(
    _state: &MainViewState,
    _engine: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    search_bar_default_size()
}

/// PopupDef::on_close entry point — 어떤 경로로 닫히든(대상 surface 소멸 포함) 검색 결과를 비운다.
/// 남겨 두면 다른 surface에서 다시 열 때 이전 surface의 좌표가 강조된다.
pub fn on_close_search_bar(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    _closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    state.search.clear();
}

/// 포커스된 surface에 검색창을 연다. 그 surface에 이미 열려 있으면 입력 포커스만 준다.
/// 다른 surface에 열려 있으면(다른 탭이라 숨은 경우 포함) 그 검색을 비우고 창을 현재 surface로
/// 옮긴다. 검색창은 창 안에 하나라 다시 열기 요청이 범위와 인스턴스의 검색 대상을 함께 옮긴다.
/// 다시 열기는 닫기 훅을 부르지 않으므로 여기서 비운 뒤 채운 검색이 지워지지 않는다.
pub(crate) fn open_or_focus_for(
    state: &mut MainViewState,
    focused_surface: Option<u32>,
    source: &'static str,
) {
    use crate::intent::UiIntent;
    let Some(sid) = focused_surface else {
        return;
    };
    let scope = PopupScope::Surface(sid);
    if state.popups.open_scope(SEARCH_BAR_POPUP_ID) == Some(&scope) {
        state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
        return;
    }
    if state.popups.is_open(SEARCH_BAR_POPUP_ID) {
        state.search.clear();
    }
    state.search.surface_id = sid;
    state.dispatch_intent(
        UiIntent::ReopenPopup(
            crate::intent::OpenRequest::new(SEARCH_BAR_POPUP_ID, scope)
                .at_top()
                .focused()
                .with_payload(crate::adapters::ui::popup::PopupPayload::Search { surface_id: sid }),
        )
        .from_user_shortcut(source),
    );
}

/// 검색창에 저장된 대상을 우선하고, 대상 없이 연 검색창만 현재 터미널을 찾는다.
pub(crate) fn search_target(
    payload: &crate::adapters::ui::popup::PopupPayload,
    state: &MainViewState,
    engine: &EngineRead<'_>,
) -> u32 {
    match payload {
        crate::adapters::ui::popup::PopupPayload::Search { surface_id } => *surface_id,
        _ => focused_terminal_surface_id(state, engine),
    }
}

pub(crate) fn draw_search_bar(
    ui: &mut egui::Ui,
    target: u32,
    search: &mut crate::search_state::SearchState,
    viewports: &mut crate::state::terminal_view::TerminalViewports,
    engine: &EngineRead<'_>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    let theme = crate::theme::theme();
    let want_focus = cx.keys.receives();

    // Layout stays inside the body. Allow the Input's outside ring into the shell padding.
    ui.set_clip_rect(
        ui.clip_rect()
            .expand(theme.popup_content_margin().value().round_ui()),
    );

    let mut action = PopupAction::None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();

        // 고정 카운터·버튼·간격을 빼고 남은 폭을 입력 칸에 준다.
        let spacing = ui.spacing().item_spacing.x;
        let btn_size = theme.item_height_tab.value();
        let divider_width = theme.border_width.value();
        let reserved = 40.0 + 6.0 * btn_size + 8.0 * spacing + divider_width;
        let input_width = (ui.available_width() - reserved).max(60.0);

        // find 단축키는 입력칸보다 먼저 소비한다. 입력칸이 먼저 받으면 alt·option 조합의 글자가
        // 검색어에 들어간다.
        let query_id = ui.make_persistent_id("search_bar_query");
        // 검색 띠의 노드 키맵(find)은 키 통로로 읽는다. 매처는 단축키 매처 그대로다. 수신 판정은 창 키 경로가 했으므로
        // (`search_bar::keymap`) 본문은 이번 몫이 이 띠에 결속됐을 때만 읽는다. 입력칸이 아직 egui 포커스를
        // 얻기 전(연 뒤 첫 그리기)이어도 결속된 몫의 find 는 읽고, 결속되지 않은 몫(띠를 연 키의 몫)의 find 는 넘긴다.
        let find_pressed = cx.keys.routed_by_window()
            && cx
                .keys
                .consume_keymap_binding(&engine.settings.keybindings.find);
        let control_focus = sync_field_focus(ui, query_id, want_focus);
        let control_focus = if want_focus {
            wrap_tab(ui, query_id, control_focus, cx)
        } else {
            None
        };
        let field_keys = want_focus
            && control_focus.is_none()
            && !cx
                .keys
                .pressed(crate::adapters::ui::popup::key_input::keys::BasicKey::Tab);
        let response = tasty_ui_widgets::Input::new()
            .ground(tasty_ui_widgets::Ground::Raised)
            .id(query_id)
            .placeholder(t("search.placeholder"))
            .width(input_width)
            .invalid(!search.query.is_empty() && search.last_error.is_some())
            .focus_look(field_keys)
            .show(ui, &theme, &mut search.query);
        // 그리는 중 egui가 놓은 필드 포커스(Enter로 끝낸 입력, 다른 자리 누름, 아직 상호작용하지 않는 첫 패스)는 막대가
        // 키를 가진 동안 되찾는다.
        if field_keys && !response.has_focus() && ui.memory(|m| m.focused().is_none()) {
            response.request_focus();
        }

        // 실제 필드 포커스가 있을 때만 검색 키를 처리한다. Esc 는 읽지 않는다. 중앙 단계가 선언대로 닫고 닫기 훅이
        // 검색 상태를 비운다.
        if response.has_focus() {
            // find 단축키 → 검색창은 그대로 두고 포커스만 터미널로 되돌린다.
            if find_pressed {
                response.surrender_focus();
                action = PopupAction::ReleaseFocus;
            } else {
                if response.changed() {
                    search.surface_id = target;
                    run_search(search, engine);
                }

                // 방향은 그 누름 사건의 수식키로 정한다. 한 패스에 한 번만 움직이고 Shift+Enter가 이긴다.
                use crate::adapters::ui::popup::key_input::keys::BasicKey;
                if cx
                    .keys
                    .consume_key(egui::Modifiers::SHIFT, egui::Key::Enter)
                {
                    search.prev_match();
                    scroll_to_current_match(search, viewports, engine);
                } else if cx.keys.consume(BasicKey::Confirm) {
                    search.next_match();
                    scroll_to_current_match(search, viewports, engine);
                }

                if cx.keys.consume(BasicKey::Up) {
                    search.prev_match();
                    scroll_to_current_match(search, viewports, engine);
                }
                if cx.keys.consume(BasicKey::Down) {
                    search.next_match();
                    scroll_to_current_match(search, viewports, engine);
                }
            }
        }

        // 검색어가 있는데 결과가 없거나 정규식 오류이면 카운터를 오류색으로 표시한다.
        let has_query = !search.query.is_empty();
        let (counter_text, counter_color) = if search.matches.is_empty() {
            let color = if has_query {
                theme.accent_danger_raised()
            } else {
                theme.text_muted()
            };
            ("0/0".to_string(), color)
        } else {
            let text = t("search.match_count")
                .replace("{current}", &(search.current_index + 1).to_string())
                .replace("{total}", &search.matches.len().to_string());
            (text, theme.text_muted())
        };
        draw_counter(ui, &counter_text, counter_color.into());

        let keys = cx.keys.button_activation();
        let nav_enabled = !search.matches.is_empty();
        if nav_button(
            ui,
            &keys,
            &theme,
            icons::CHEVRON_UP,
            nav_enabled,
            true,
            t("search.prev_match_tooltip"),
        ) {
            search.prev_match();
            scroll_to_current_match(search, viewports, engine);
        }
        if nav_button(
            ui,
            &keys,
            &theme,
            icons::CHEVRON_DOWN,
            nav_enabled,
            true,
            t("search.next_match_tooltip"),
        ) {
            search.next_match();
            scroll_to_current_match(search, viewports, engine);
        }

        if toggle_button(
            ui,
            &keys,
            &theme,
            "Aa",
            !search.case_insensitive,
            t("search.case_tooltip"),
        ) {
            search.case_insensitive = !search.case_insensitive;
            run_search(search, engine);
        }
        if toggle_button(
            ui,
            &keys,
            &theme,
            ".*",
            search.regex,
            t("search.regex_tooltip"),
        ) {
            search.regex = !search.regex;
            run_search(search, engine);
        }
        if toggle_button(
            ui,
            &keys,
            &theme,
            "ab",
            search.whole_word,
            t("search.whole_word_tooltip"),
        ) {
            search.whole_word = !search.whole_word;
            run_search(search, engine);
        }

        draw_divider(ui, &theme);
        if nav_button(
            ui,
            &keys,
            &theme,
            icons::CLOSE,
            true,
            false,
            t("search.close_tooltip"),
        ) {
            search.clear();
            action = PopupAction::Close;
        }

        // Tab으로 간 버튼이 키를 가진 동안 들어온 find도 포커스를 터미널로 되돌린다. 필드와 같이 이번 패스의 링은
        // 그린 뒤 놓는다.
        if let Some(id) = control_focus.filter(|id| {
            find_pressed && matches!(action, PopupAction::None) && ui.memory(|m| m.has_focus(*id))
        }) {
            ui.memory_mut(|m| m.surrender_focus(id));
            action = PopupAction::ReleaseFocus;
        }
    });

    action
}

/// egui가 필드를 그리기 전에 닫기 → 필드 순서를 등록해, 양 끝에서 바깥 위젯으로 넘어가지 않게 한다.
/// 역방향 이동은 egui가 다음 패스에 적용하므로 이번 패스에도 같은 버튼에 포커스를 준다.
fn wrap_tab(
    ui: &egui::Ui,
    query: egui::Id,
    control: Option<egui::Id>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> Option<egui::Id> {
    use crate::adapters::ui::popup::key_input::keys::BasicKey;
    if !cx.keys.pressed(BasicKey::Tab) && !cx.keys.pressed(BasicKey::BackTab) {
        return control;
    }
    let layer = ui.layer_id();
    let last = ui.ctx().viewport(|v| {
        v.prev_pass
            .widgets
            .get_layer(layer)
            .filter(|w| w.enabled && w.sense.is_focusable() && w.id != query)
            .map(|w| w.id)
            .last()
    })?;
    if control == Some(last) && cx.keys.consume(BasicKey::Tab) {
        ui.memory_mut(|m| {
            m.interested_in_focus(last, layer);
            m.interested_in_focus(query, layer);
        });
        return None;
    }
    if control.is_none() && cx.keys.consume(BasicKey::BackTab) {
        ui.memory_mut(|m| {
            m.interested_in_focus(last, layer);
            m.interested_in_focus(query, layer);
            m.request_focus(last);
        });
        return Some(last);
    }
    control
}

/// 필드를 그리기 전에 egui 포커스를 막대의 키 소유(`want_focus`)에 맞춘다. 그린 뒤에 맞추면 키를 받은 패스에는 캐럿과
/// 키 처리가 늦고 놓은 패스에는 남는다.
///
/// 막대가 키를 가진 동안 Tab으로 이 막대의 다른 위젯(버튼)에 간 포커스는 그대로 두고 그 위젯 id를 돌려준다. 그 버튼이
/// 링을 그리고 필드는 포커스를 되찾지 않는다. 다만 이번 패스에 그 버튼 밖을 누르면 egui가 그 버튼을 그릴 때 포커스를
/// 놓으므로, 필드가 그리기 전에 받는다. 막대가 키를 놓으면 필드와 그 버튼의 포커스를 함께 놓는다. 이번 패스에 클릭으로
/// 얻는 필드 포커스는 그리는 중에 생기므로 남는다(팝업 포커스가 다음 패스에 따라온다).
fn sync_field_focus(ui: &egui::Ui, query_id: egui::Id, want_focus: bool) -> Option<egui::Id> {
    let ctx = ui.ctx();
    let focused = ui.memory(|m| m.focused());
    // 레이어만 읽는다. `read_response`는 응답을 다시 만들며 누름 패스에 그 위젯의 포커스를 놓는다.
    let in_bar = focused.filter(|id| {
        *id != query_id
            && ctx.viewport(|v| {
                v.this_pass
                    .widgets
                    .get(*id)
                    .or_else(|| v.prev_pass.widgets.get(*id))
                    .map(|w| w.layer_id)
            }) == Some(ui.layer_id())
    });
    if want_focus {
        let control = in_bar.filter(|id| !pressed_elsewhere(ctx, *id));
        if control.is_none() && focused != Some(query_id) {
            ui.memory_mut(|m| m.request_focus(query_id));
        }
        control
    } else {
        for id in std::iter::once(query_id).chain(in_bar) {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        None
    }
}

/// 이번 패스에 `id` 위젯이 hover하지 않은 자리에서 포인터를 눌렀는지. egui는 그런 패스에 그 위젯을 그리면서 포커스를
/// 놓는다(`Context::get_response`). 누름 입력은 egui 판정과 같다. hover는 패스 시작의 `interact_widgets.hovered`만 본다.
/// 다른 포인터 버튼을 누르고 있는 동안 egui가 hover를 끄는 갈래와 위젯이 꺼진 갈래는 보지 않는다.
fn pressed_elsewhere(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.input(|i| i.pointer.any_pressed())
        && !ctx.viewport(|v| v.interact_widgets.hovered.contains(&id))
}

pub(crate) fn keymap(
    key: crate::adapters::ui::input::key_route::RouteKey,
    kb: Option<&crate::settings::KeybindingSettings>,
) -> bool {
    key.key.is_some_and(|egui_key| {
        kb.is_some_and(|kb| find_keymap_receives(&kb.find, egui_key, key.modifiers, key.super_held))
    })
}

/// 키 누름 하나가 검색 띠 노드 키맵(find 바인딩)에 맞는지. 본문 읽기(`PopupKeys::consume_keymap_binding`)의
/// 매처(`consume_binding_egui`)가 지울 사건을 고르는 판정과 같다. 검색 띠가 포커스 노드인지는 부르는 쪽이 본다.
pub(crate) fn find_keymap_receives(
    find: &[String],
    key: egui::Key,
    modifiers: egui::Modifiers,
    super_held: bool,
) -> bool {
    tasty_key_match::binding_matches_egui(find, key, modifiers, super_held)
}

/// 카운터가 바뀌어도 옆 버튼을 밀지 않도록 고정 폭에 가운데 정렬한다.
fn draw_counter(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(40.0, ui.available_height()),
        egui::Sense::hover(),
    );
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(COUNTER_FONT_PRIMITIVE_12.value()),
        color,
    );
    let pos = rect.center() - galley.size() * 0.5;
    ui.painter().galley(pos, galley, color);
}

/// 토글과 닫기 버튼 사이 구분선.
fn draw_divider(ui: &mut egui::Ui, theme: &Theme) {
    let height = theme.search_bar_divider_height().value();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(theme.border_width.value(), height),
        egui::Sense::hover(),
    );
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(theme.border_width.value(), theme.border_strong().to_egui()),
    );
}

/// IconButton sm 규격의 정사각 슬롯을 할당하고 hover/active 배경 오버레이를
/// 그린다. `active` 면 토글-on 배경, `enabled=false` 면 상호작용 비활성(배경 없음).
/// 키보드 포커스를 가진 활성 버튼은 공용 IconButton과 같은 컨트롤 링을 두른다. 버튼은 클릭으로 egui 포커스를 요청하지
/// 않으므로 링은 Tab 이동에서만 생긴다. rect 와 response 를 돌려준다.
fn icon_button_frame(
    ui: &mut egui::Ui,
    theme: &Theme,
    enabled: bool,
    active: bool,
) -> (egui::Rect, egui::Response) {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let btn_size = theme.item_height_tab.value();
    let radius = theme.corner_radius.value();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(btn_size, btn_size), sense);
    if active || (enabled && resp.is_pointer_button_down_on()) {
        ui.painter()
            .rect_filled(rect, radius, theme.overlay_active().to_egui_premultiplied());
    } else if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, theme.overlay_hover().to_egui_premultiplied());
    }
    if !enabled && resp.has_focus() {
        // 포커스를 가진 채 꺼진 버튼(매치가 사라진 이전·다음)은 포커스를 놓는다. 다음 패스에 필드가 받는다.
        resp.surrender_focus();
    } else if enabled && resp.has_focus() {
        tasty_ui_widgets::paint_control_ring(
            ui.painter(),
            theme,
            rect,
            radius,
            tasty_ui_widgets::control_ring_gap(theme),
            tasty_ui_widgets::control_ring_color(theme, tasty_ui_widgets::Ground::Raised),
        );
    }
    (rect, resp)
}

/// chevron SVG 를 담은 IconButton sm — prev/next 네비게이션. `enabled=false` 면
/// disabled ink로 그리고 클릭을 받지 않는다. Returns true when clicked.
fn nav_button(
    ui: &mut egui::Ui,
    keys: &tasty_ui_widgets::ButtonActivation,
    theme: &Theme,
    icon: icons::Icon,
    enabled: bool,
    stepper: bool,
    tooltip: impl Into<egui::WidgetText>,
) -> bool {
    let (rect, mut resp) = icon_button_frame(ui, theme, enabled, false);
    keys.apply(ui, &mut resp, stepper);
    // disabled 아이콘 버튼은 공용 IconButton과 같이 opacity 없이 disabled ink를 쓴다.
    let color: egui::Color32 = if !enabled {
        theme.state_disabled_fg().into()
    } else if resp.hovered() {
        theme.text_primary().into()
    } else {
        theme.text_secondary().into()
    };
    let glyph = theme.icon_glyph_size_sm.value();
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph));
    icon.image(glyph, color).paint_at(ui, icon_rect);
    if enabled {
        resp.clone().on_hover_text(tooltip);
        resp.clicked()
    } else {
        false
    }
}

/// mono 라벨을 담은 IconButton sm 토글 — active 면 active_overlay 배경 + 라벨 색
/// text_primary, 비활성이면 배경 없음 + text_muted. Returns true when clicked.
fn toggle_button(
    ui: &mut egui::Ui,
    keys: &tasty_ui_widgets::ButtonActivation,
    theme: &Theme,
    label: &str,
    active: bool,
    tooltip: impl Into<egui::WidgetText>,
) -> bool {
    let (rect, mut resp) = icon_button_frame(ui, theme, true, active);
    keys.apply(ui, &mut resp, false);
    let color: egui::Color32 = if active {
        theme.text_primary().into()
    } else {
        theme.text_muted().into()
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::monospace(theme.font_size_caption.value()),
        color,
    );
    let pos = rect.center() - galley.size() * 0.5;
    ui.painter().galley(pos, galley, color);
    resp.clone().on_hover_text(tooltip);
    resp.clicked()
}

/// 검색 상태 필드를 빌려 검색을 실행한다.
fn run_search(search: &mut crate::search_state::SearchState, engine: &EngineRead<'_>) {
    let surface_id = search.surface_id;
    let query = search.query.clone();
    let options = SearchOptions {
        case_insensitive: search.case_insensitive,
        regex: search.regex,
        whole_word: search.whole_word,
    };
    let result = engine.find_terminal_by_id(surface_id).map(|terminal| {
        terminal.with_content(|view| {
            search.epoch = view.cut().epoch;
            view.search(&query, &options)
        })
    });
    match result {
        Some(Ok(matches)) => {
            search.matches = matches;
            search.last_error = None;
        }
        Some(Err(SearchError::InvalidRegex(msg))) => {
            search.matches.clear();
            search.last_error = Some(msg);
        }
        None => {}
    }
    if search.matches.is_empty() {
        search.current_index = 0;
    } else if search.current_index >= search.matches.len() {
        search.current_index = search.matches.len() - 1;
    }
}

fn focused_terminal_surface_id(
    state: &MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> u32 {
    let ws = state.active_workspace(engine);
    let pane_id = state.navigation.pane_id(ws).unwrap_or(0);
    ws.pane_layout()
        .find_pane(pane_id)
        .and_then(|pane| pane.tabs.get(state.navigation.tab_index(pane)))
        .and_then(|tab| state.navigation.surface_id(tab))
        .unwrap_or(0)
}

fn scroll_to_current_match(
    search: &crate::search_state::SearchState,
    viewports: &mut crate::state::terminal_view::TerminalViewports,
    engine: &EngineRead<'_>,
) {
    viewports.update(&engine.as_ref(), search.surface_id, |viewport, cut| {
        if let Some(offset) = search.scroll_to_current(cut) {
            viewport.set_scroll_offset(cut, offset);
        }
    });
}

#[cfg(test)]
#[path = "tests/search_bar_tests.rs"]
mod tests;
