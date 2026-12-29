//! Bars 섹션 전체(정본 `BarsPane`): 그림 머리, 그림, 안내, 선, 고른 변 이름, Use this bar, Width(사이드바만), Widgets
//! 머리, 안내(꺼짐·빈 바), 행, Add widget.

use tasty_settings::{BarCorner, BarEdge, PlaceRefusal, WidgetKind, add_refusal, move_refusal};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, SettingsRow, settings_label_column};

use super::menu::{self, MenuEntry, MenuOutcome, MenuPanelProps};
use super::picture::{PictureAction, PictureProps, draw_picture};
use super::row::{RowOutput, RowProps, draw_row};
use super::{
    BarsAction, BarsCopy, BarsPaneState, BarsView, FocusTarget, OpenMenu, RowWidget, edge_name,
    toolbar_name,
};

/// 갤러리가 한 상태를 고정으로 그릴 때 주는 값. 기본값이면 본체처럼 입력을 따른다.
#[derive(Debug, Clone, Default)]
pub struct BarsFrame<'a> {
    /// 처음 고른 변(정본 `edge`).
    pub edge: Option<BarEdge>,
    /// Add widget 메뉴를 열어 둔다.
    pub add_open: bool,
    /// 그 위치 행의 Move to 메뉴를 열어 둔다.
    pub move_open: Option<usize>,
    /// 이유 툴팁을 열어 둘 메뉴 항목의 열쇠.
    pub tip: Option<&'a str>,
    /// 툴팁을 열어 둘 모서리.
    pub corner_tip: Option<BarCorner>,
    /// 그 위치 행의 길이 입력에 친 글자.
    pub typed: Option<(usize, &'a str)>,
    /// 포커스 모양을 고정할 컨트롤.
    pub focus: Option<FrameFocus>,
    /// 포인터가 올라간 모양을 고정할 변.
    pub hover_edge: Option<BarEdge>,
}

/// 포커스 모양을 고정할 컨트롤(갤러리 keyboard View).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFocus {
    Edge(BarEdge),
    Corner(BarCorner),
    /// 그 위치 행의 Move to 버튼.
    MoveTo(usize),
}

/// 섹션의 입력.
pub struct BarsPaneProps<'a> {
    pub view: &'a BarsView,
    pub copy: BarsCopy<'a>,
    /// 문구 언어(머리글 `font-label`).
    pub lang: &'a str,
    /// Add widget이 함께 보이는 플러그인 위젯 id(갤러리 표본, 정본 `PLUGIN_WIDGETS`). 본체는 비운다.
    pub plugin_widgets: &'a [&'a str],
    pub frame: BarsFrame<'a>,
}

fn reason_text(copy: BarsCopy<'_>, reason: PlaceRefusal) -> String {
    copy(match reason {
        PlaceRefusal::BarOff => "settings.bars.reason_bar_off",
        PlaceRefusal::SidebarsOnly => "settings.bars.reason_sidebars_only",
        PlaceRefusal::Placed => "settings.bars.reason_placed",
    })
}

/// Add widget 항목: 로고, 워크스페이스, 알림, 플러그인 표본, "Toolbar {next}".
pub(super) fn add_entries(
    props: &BarsPaneProps<'_>,
    edge: BarEdge,
) -> Vec<(MenuEntry, Option<WidgetKind>)> {
    let copy = props.copy;
    let mut entries = Vec::new();
    for kind in [
        WidgetKind::Logo,
        WidgetKind::Workspaces,
        WidgetKind::Notifications,
    ] {
        let widget = RowWidget::App { kind, n: None };
        let reason = add_refusal(Some(kind), edge, props.view.placed(&widget));
        entries.push((
            MenuEntry {
                key: kind.name().to_string(),
                label: widget.name(copy),
                icon: None,
                dot: false,
                reason: reason.map(|r| reason_text(copy, r)),
            },
            Some(kind),
        ));
    }
    for id in props.plugin_widgets {
        let widget = RowWidget::Plugin { id: id.to_string() };
        let reason = add_refusal(None, edge, props.view.placed(&widget));
        entries.push((
            MenuEntry {
                key: id.to_string(),
                label: id.to_string(),
                icon: None,
                dot: true,
                reason: reason.map(|r| reason_text(copy, r)),
            },
            None,
        ));
    }
    // 도구 모음 번호가 남았을 때만 새 도구 모음을 내놓는다. 소진 값(상한 + 1)이면 고를 수 있는 항목으로 두지 않는다.
    if props.view.next_toolbar <= tasty_settings::TOOLBAR_NUMBER_MAX {
        entries.push((
            MenuEntry {
                key: "toolbar".to_string(),
                label: toolbar_name(copy, props.view.next_toolbar),
                icon: None,
                dot: false,
                reason: None,
            },
            Some(WidgetKind::Toolbar),
        ));
    }
    entries
}

/// Move to 항목: 고른 변을 뺀 세 변, 이유는 대상 바 꺼짐이 먼저(정본 `reasonFor`).
pub(super) fn move_entries(
    props: &BarsPaneProps<'_>,
    edge: BarEdge,
    widget: &RowWidget,
) -> Vec<(MenuEntry, BarEdge)> {
    BarEdge::ORDER
        .into_iter()
        .filter(|e| *e != edge)
        .map(|to| {
            let reason = move_refusal(widget.kind(), props.view.edge(to).on, to);
            (
                MenuEntry {
                    key: to.name().to_string(),
                    label: edge_name(props.copy, to),
                    icon: None,
                    dot: false,
                    reason: reason.map(|r| reason_text(props.copy, r)),
                },
                to,
            )
        })
        .collect()
}

/// `font-label` micro 대문자 머리글(정본 `Mono`).
fn mono_heading(ui: &mut egui::Ui, th: &Theme, lang: &str, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(th.font_size_micro.value())
            .family(tasty_ui_widgets::label_font_family_for(lang))
            .extra_letter_spacing(th.letter_spacing_caps(th.font_size_micro).value())
            .color(th.text_muted()),
    );
}

/// 섹션을 그리고 사용자 조작을 돌려준다. 고른 변·메뉴·편집 글자는 `state`에 남긴다. 갤러리 프레임(`props.frame`)이
/// 상태를 고정하면 `state`를 읽지도 쓰지도 않는다.
pub fn draw_bars_pane(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &BarsPaneProps<'_>,
    state: &mut BarsPaneState,
) -> Vec<BarsAction> {
    let frame = &props.frame;
    let pinned = frame.add_open || frame.move_open.is_some() || frame.typed.is_some();
    let edge = frame.edge.unwrap_or_else(|| state.chosen());
    let bar = props.view.edge(edge);
    let copy = props.copy;
    let mut actions = Vec::new();

    // 열린 메뉴와 그 항목. 고정 프레임은 프레임의 메뉴를 연다.
    let open = open_menu(frame, bar, state, pinned);
    let move_row = match &open {
        Some(OpenMenu::MoveTo(id)) => bar.widgets.iter().position(|w| &w.widget.identity() == id),
        _ => None,
    };
    let add = add_entries(props, edge);
    let moves = move_row
        .map(|i| move_entries(props, edge, &bar.widgets[i].widget))
        .unwrap_or_default();
    let entries: Vec<MenuEntry> = match &open {
        Some(OpenMenu::AddWidget) => add.iter().map(|(e, _)| e.clone()).collect(),
        Some(OpenMenu::MoveTo(_)) => moves.iter().map(|(e, _)| e.clone()).collect(),
        None => Vec::new(),
    };
    // 메뉴가 열린 동안 키는 메뉴가 받는다(버튼보다 먼저 읽어 Enter·Space가 버튼을 다시 누르지 않게).
    let mut active = if pinned {
        menu::first_enabled(&entries)
    } else {
        state.menu.as_ref().and_then(|(_, a)| *a)
    };
    let mut outcome = None;
    if !pinned {
        outcome = menu_keys_first(
            ui,
            bar,
            open.as_ref(),
            move_row,
            &entries,
            state,
            &mut active,
        );
    }

    ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();
    draw_picture_section(ui, th, props, edge, state, &mut actions);
    draw_edge_controls(ui, th, props, edge, state, &mut actions);
    mono_heading(ui, th, props.lang, &copy("settings.bars.widgets"));
    if !bar.on {
        tasty_ui_widgets::settings_row_caption(ui, th, &copy("settings.bars.bar_off"));
    } else if bar.widgets.is_empty() {
        tasty_ui_widgets::settings_row_caption(ui, th, &copy("settings.bars.no_widgets"));
    }
    let move_anchor = draw_rows(ui, th, props, edge, move_row, pinned, state, &mut actions);
    let add_button = draw_add_button(ui, th, props, bar.on, pinned, state);
    // 메뉴 패널. 버튼을 그린 뒤라 자리를 안다.
    let anchor = match &open {
        Some(OpenMenu::AddWidget) => Some((add_button.rect, false)),
        Some(OpenMenu::MoveTo(_)) => move_anchor.map(|r| (r, true)),
        None => None,
    };
    // 키로 닫힘이 정해진 패스에는 그리지 않는다. 그리면 닫힐 패널 틀이 Tab의 포커스를 받는다.
    if let Some(anchor) = anchor.filter(|_| !entries.is_empty() && outcome.is_none()) {
        let open_panel = OpenPanel {
            anchor,
            entries: &entries,
            tip: frame.tip,
            pinned,
        };
        draw_open_panel(ui, th, &open_panel, &mut active, &mut outcome);
    }
    if pinned {
        return actions;
    }
    let menus = Menus {
        open: open.as_ref(),
        add: &add,
        moves: &moves,
        move_row,
        rows: bar.widgets.len(),
    };
    apply_outcome(outcome, &menus, active, state, &mut actions);
    drop_gone_editing(ui, bar, state, &actions);
    actions
}

/// 구분선, 고른 변의 이름, "Use this bar" Switch, 사이드바면 Width Select.
fn draw_edge_controls(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &BarsPaneProps<'_>,
    edge: BarEdge,
    state: &mut BarsPaneState,
    actions: &mut Vec<BarsAction>,
) {
    let bar = props.view.edge(edge);
    let copy = props.copy;
    let (sep, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), th.border_width.value()),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(sep, 0.0, th.separator.to_egui_premultiplied());
    ui.label(
        egui::RichText::new(edge_name(copy, edge))
            .size(th.font_size_body.value())
            .strong()
            .color(th.text_primary()),
    );
    let use_label = copy("settings.bars.use_bar");
    let width_label = copy("settings.bars.width");
    let use_row = SettingsRow::new(&use_label);
    let width_row = SettingsRow::new(&width_label);
    let col = if edge.down() {
        settings_label_column(ui, th, [&use_row, &width_row])
    } else {
        settings_label_column(ui, th, [&use_row])
    };
    let mut on = bar.on;
    use_row.show(ui, th, col, |ui| {
        tasty_ui_widgets::switch(ui, th, &mut on, None, true);
    });
    if on != bar.on {
        actions.push(BarsAction::SetOn(on));
        if !on {
            state.drop_editing();
            close_lists(ui);
        }
    }
    if edge.down() {
        const STEPS: [&str; 3] = ["narrow", "medium", "wide"];
        // 키를 글자 그대로 적어 i18n 사용처 검사가 읽게 한다(STEPS와 같은 순서).
        let labels: Vec<String> = [
            "settings.bars.width_narrow",
            "settings.bars.width_medium",
            "settings.bars.width_wide",
        ]
        .into_iter()
        .map(copy)
        .collect();
        let options: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut chosen = STEPS.iter().position(|s| *s == bar.width).unwrap_or(1);
        let before = chosen;
        width_row.show(ui, th, col, |ui| {
            tasty_ui_widgets::select(
                ui,
                th,
                &format!("bars-width-{}", edge.name()),
                &mut chosen,
                &options,
                th.field_width_md.value(),
                bar.on,
            );
        });
        if chosen != before {
            actions.push(BarsAction::SetWidth(STEPS[chosen]));
        }
    }
}

/// 위젯 행들. 열린 Move to 메뉴의 행이면 그 버튼 자리를 돌려준다.
#[allow(clippy::too_many_arguments)] // 이유: 섹션이 이미 정한 고른 변·열린 행·고정 여부를 다시 구하지 않고 넘긴다
fn draw_rows(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &BarsPaneProps<'_>,
    edge: BarEdge,
    move_row: Option<usize>,
    pinned: bool,
    state: &mut BarsPaneState,
    actions: &mut Vec<BarsAction>,
) -> Option<egui::Rect> {
    let frame = &props.frame;
    let bar = props.view.edge(edge);
    let copy = props.copy;
    if bar.widgets.is_empty() {
        return None;
    }
    let mut move_anchor = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, w) in bar.widgets.iter().enumerate() {
            let identity = w.widget.identity();
            let typed = match frame.typed {
                Some((row, text)) if row == i => Some(text),
                _ if pinned => None,
                _ => state
                    .typed
                    .as_ref()
                    .filter(|(id, _)| *id == identity)
                    .map(|(_, t)| t.as_str()),
            };
            let row = RowProps {
                index: i,
                count: bar.widgets.len(),
                edge,
                view: w,
                copy,
                disabled: !bar.on,
                typed,
                typed_pinned: frame.typed.is_some_and(|(row, _)| row == i),
                pin_move_focus: frame.focus == Some(FrameFocus::MoveTo(i)),
                focus_move: !pinned && state.focus == Some(FocusTarget::MoveTo(i)),
                move_open: move_row == Some(i),
            };
            let out = draw_row(ui, th, &row);
            if move_row == Some(i) {
                move_anchor = Some(out.move_rect);
            }
            if !pinned {
                note_row(state, identity.clone(), move_row == Some(i), &out);
                let open_now =
                    matches!(&state.menu, Some((OpenMenu::MoveTo(id), _)) if *id == identity);
                menu::hold_button_focus(ui, out.move_id, open_now, out.move_pressed && open_now);
            }
            actions.extend(out.action);
        }
    });
    move_anchor
}

/// 행 하나의 입력을 창 상태에 쓴다: 길이 입력의 편집 글자, Move to 버튼(누르면 그 행의 메뉴를 열거나 닫음).
fn note_row(state: &mut BarsPaneState, identity: String, move_open: bool, out: &RowOutput) {
    match &out.typed {
        Some(Some(text)) => state.typed = Some((identity.clone(), text.clone())),
        Some(None) if state.typed.as_ref().is_some_and(|(id, _)| *id == identity) => {
            state.typed = None;
        }
        Some(None) | None => {}
    }
    if out.move_pressed {
        state.menu = (!move_open).then_some((OpenMenu::MoveTo(identity), None));
    }
}

/// 열린 메뉴와 그 항목(메뉴 결과를 쓸 때 필요한 것).
struct Menus<'m> {
    open: Option<&'m OpenMenu>,
    add: &'m [(MenuEntry, Option<WidgetKind>)],
    moves: &'m [(MenuEntry, BarEdge)],
    move_row: Option<usize>,
    rows: usize,
}

/// 메뉴 결과(고름·닫힘)를 조작과 창 상태에 쓴다.
fn apply_outcome(
    outcome: Option<MenuOutcome>,
    menus: &Menus<'_>,
    active: Option<usize>,
    state: &mut BarsPaneState,
    actions: &mut Vec<BarsAction>,
) {
    match outcome {
        Some(MenuOutcome::Pick(i)) => {
            apply_pick(i, menus, state, actions);
            state.menu = None;
        }
        Some(MenuOutcome::Close { refocus }) => {
            if refocus {
                state.focus = match (menus.open, menus.move_row) {
                    (Some(OpenMenu::MoveTo(_)), Some(row)) => Some(FocusTarget::MoveTo(row)),
                    _ => Some(FocusTarget::AddWidget),
                };
            }
            state.menu = None;
        }
        None => {
            if let Some((m, _)) = &state.menu {
                state.menu = Some((m.clone(), active));
            }
        }
    }
}

/// 변을 바꾸거나 바를 끄거나 행을 옮기고 지우면 열린 Select 목록(egui 팝업)을 닫는다. 그 목록의 트리거가 사라지거나
/// 다른 변의 값을 보이게 되므로 열린 채 남기지 않는다.
fn close_lists(ui: &egui::Ui) {
    egui::Popup::close_all(ui.ctx());
}

/// 옮기거나 지운 위젯의 편집 상태는 버린다(다른 위젯으로 넘어가지 않음).
fn drop_gone_editing(
    ui: &egui::Ui,
    bar: &super::EdgeView,
    state: &mut BarsPaneState,
    actions: &[BarsAction],
) {
    for action in actions {
        if let BarsAction::MoveTo { row, .. } | BarsAction::Remove { row } = action {
            close_lists(ui);
            let gone = bar.widgets.get(*row).map(|w| w.widget.identity());
            if state.typed.as_ref().map(|(id, _)| id) == gone.as_ref() {
                state.typed = None;
            }
            if let Some(OpenMenu::MoveTo(id)) = state.menu.as_ref().map(|(m, _)| m)
                && Some(id) == gone.as_ref()
            {
                state.menu = None;
            }
        }
    }
}

/// 이번 프레임에 열린 메뉴. 고정 프레임은 프레임의 메뉴를, 아니면 창 상태의 메뉴를 연다.
fn open_menu(
    frame: &BarsFrame<'_>,
    bar: &super::EdgeView,
    state: &BarsPaneState,
    pinned: bool,
) -> Option<OpenMenu> {
    if pinned {
        if frame.add_open {
            Some(OpenMenu::AddWidget)
        } else {
            frame
                .move_open
                .and_then(|i| bar.widgets.get(i))
                .map(|w| OpenMenu::MoveTo(w.widget.identity()))
        }
    } else {
        state.menu.as_ref().map(|(m, _)| m.clone())
    }
}

/// 그림 머리글, 공통 안내 줄과 그림. 변을 고르면 창 상태에, 모서리를 주면 조작에 쓴다.
fn draw_picture_section(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &BarsPaneProps<'_>,
    edge: BarEdge,
    state: &mut BarsPaneState,
    actions: &mut Vec<BarsAction>,
) {
    let frame = &props.frame;
    let copy = props.copy;
    mono_heading(ui, th, props.lang, &copy("settings.bars.picture"));
    tasty_ui_widgets::settings_info_note(ui, th, &copy("settings.bars.hint"));
    let picture = PictureProps {
        view: props.view,
        chosen: edge,
        copy,
        corner_tip: frame.corner_tip,
        pinned_edge: match frame.focus {
            Some(FrameFocus::Edge(e)) => Some(e),
            _ => None,
        },
        pinned_corner: match frame.focus {
            Some(FrameFocus::Corner(c)) => Some(c),
            _ => None,
        },
        hover_edge: frame.hover_edge,
    };
    match draw_picture(ui, th, &picture) {
        Some(PictureAction::Choose(e)) if e != edge => {
            state.edge = Some(e);
            state.drop_editing();
            close_lists(ui);
        }
        Some(PictureAction::GiveCorner(c, to)) => actions.push(BarsAction::GiveCorner(c, to)),
        _ => {}
    }
}

/// Add widget 메뉴 버튼. 누르면 메뉴를 열거나 닫는다. 이번 프레임의 포커스 요청은 여기서 쓰고 지운다.
fn draw_add_button(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &BarsPaneProps<'_>,
    on: bool,
    pinned: bool,
    state: &mut BarsPaneState,
) -> egui::Response {
    let plus = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        tasty_icons::PLUS.image(r.width(), c).paint_at(ui, r);
    };
    let chevron = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        tasty_icons::CHEVRON_DOWN
            .image(r.width(), c)
            .paint_at(ui, r);
    };
    let add_label = (props.copy)("settings.bars.add_widget");
    let add_button = Button::new(&add_label)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .enabled(on)
        .leading_icon(&plus)
        .trailing_icon(&chevron)
        .request_focus(!pinned && state.focus == Some(FocusTarget::AddWidget) && on)
        .show(ui, th);
    if !pinned {
        let clicked = add_button.clicked();
        if clicked {
            state.menu = match state.menu {
                Some((OpenMenu::AddWidget, _)) => None,
                _ => Some((OpenMenu::AddWidget, None)),
            };
        }
        let open = matches!(state.menu, Some((OpenMenu::AddWidget, _)));
        menu::hold_button_focus(ui, add_button.id, open, clicked && open);
    }
    if !pinned {
        state.focus = None;
    }
    add_button
}

/// 열린 메뉴 패널 하나(자리, 항목, 고정 프레임의 툴팁, 고정 여부).
struct OpenPanel<'e> {
    anchor: (egui::Rect, bool),
    entries: &'e [MenuEntry],
    tip: Option<&'e str>,
    pinned: bool,
}

/// 메뉴 패널을 그리고, 고정이 아니면 hover 항목을 활성으로, 누른 항목·바깥 누름을 결과로 쓴다.
fn draw_open_panel(
    ui: &mut egui::Ui,
    th: &Theme,
    open: &OpenPanel<'_>,
    active: &mut Option<usize>,
    outcome: &mut Option<MenuOutcome>,
) {
    let (rect, align_end) = open.anchor;
    let pinned = open.pinned;
    // A fixed gallery menu would be clamped into view even after its anchor scrolls away.
    if pinned && !ui.is_rect_visible(rect) {
        return;
    }
    let entries = open.entries;
    let panel = MenuPanelProps {
        id: ui.scope_id().with("bars-menu"),
        anchor: rect,
        align_end,
        entries,
        active: *active,
        tip: open.tip,
        inert: pinned,
    };
    let (picked, entered, panel_rect) = menu::draw_menu_panel(ui, th, &panel);
    if !pinned {
        if entered.is_some() {
            *active = entered;
        }
        if let Some(i) = picked {
            *outcome = Some(MenuOutcome::Pick(i));
        }
        if outcome.is_none() && menu::pressed_outside(ui, panel_rect, rect) {
            *outcome = Some(MenuOutcome::Close { refocus: false });
        }
    }
}

/// 고정이 아닌 프레임의 앞머리: 이 바에 없는 위젯의 편집 글자를 버리고, 열린 메뉴가 키를 먼저 읽는다. 열린 Move to의
/// 행이 사라졌거나 Add widget의 바가 꺼졌으면 메뉴를 닫는다.
fn menu_keys_first(
    ui: &mut egui::Ui,
    bar: &super::EdgeView,
    open: Option<&OpenMenu>,
    move_row: Option<usize>,
    entries: &[MenuEntry],
    state: &mut BarsPaneState,
    active: &mut Option<usize>,
) -> Option<MenuOutcome> {
    if state
        .typed
        .as_ref()
        .is_some_and(|(id, _)| !bar.widgets.iter().any(|w| &w.widget.identity() == id))
    {
        state.typed = None;
    }
    let stale_move = matches!(open, Some(OpenMenu::MoveTo(_))) && move_row.is_none();
    match open {
        None => None,
        Some(_) if stale_move || (open == Some(&OpenMenu::AddWidget) && !bar.on) => {
            Some(MenuOutcome::Close { refocus: false })
        }
        Some(_) => menu::menu_keys(ui, entries, active),
    }
}

/// 메뉴에서 고른 항목: Add widget은 더하고, Move to는 옮긴 뒤 같은 자리의 버튼으로 포커스를 넘긴다.
fn apply_pick(
    i: usize,
    menus: &Menus<'_>,
    state: &mut BarsPaneState,
    actions: &mut Vec<BarsAction>,
) {
    match menus.open {
        Some(OpenMenu::AddWidget) => {
            if let Some((_, kind)) = menus.add.get(i) {
                actions.push(BarsAction::Add(*kind));
            }
            state.focus = Some(FocusTarget::AddWidget);
        }
        Some(OpenMenu::MoveTo(_)) => {
            if let (Some((_, to)), Some(row)) = (menus.moves.get(i), menus.move_row) {
                actions.push(BarsAction::MoveTo { row, to: *to });
                // 행이 다른 변으로 가 버튼이 사라진다: 같은 자리에 오게 된 행의 Move to, 없으면 Add widget.
                state.focus = Some(if row + 1 < menus.rows {
                    FocusTarget::MoveTo(row)
                } else {
                    FocusTarget::AddWidget
                });
            }
        }
        None => {}
    }
}
