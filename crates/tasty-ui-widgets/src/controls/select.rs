//! 단일 선택 드롭다운. 트리거는 Theme로 그리고 열린 항목 목록은 egui 팝업 안의 공용 옵션 행이다.

use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::Ground;

/// 드롭다운. `selected` 는 `options` 인덱스. 선택이 바뀌면 `true`.
pub fn select(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    selected: &mut usize,
    options: &[&str],
    width: f32,
    enabled: bool,
) -> bool {
    select_rect(ui, theme, id_salt, selected, options, width, enabled).0
}

/// [`select`]를 `ground` 바탕 위에 그린다. surface-raised 카드 위에서는 `Ground::Raised`로
/// 상자·쉬는 테두리·disabled 상자가 select-raised 토큰이다.
// reason: `select` 인자에 바탕 하나를 더한 것이다 — 묶으면 두 드롭다운의 호출 모양이 갈린다.
#[allow(clippy::too_many_arguments)]
pub fn select_on(
    ui: &mut egui::Ui,
    theme: &Theme,
    ground: Ground,
    id_salt: &str,
    selected: &mut usize,
    options: &[&str],
    width: f32,
    enabled: bool,
) -> bool {
    let (picked, _) = select_impl(
        ui,
        theme,
        ground,
        id_salt,
        Some(*selected),
        options,
        options,
        None,
        width,
        enabled,
    );
    match picked {
        Some(i) => {
            *selected = i;
            true
        }
        None => false,
    }
}

/// [`select`] 와 같고 트리거가 차지한 rect 도 돌려준다. 행 안 컨트롤의 높이·위치를 맞추는 view 가 쓴다.
pub(crate) fn select_rect(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    selected: &mut usize,
    options: &[&str],
    width: f32,
    enabled: bool,
) -> (bool, egui::Rect) {
    let (picked, rect) = select_impl(
        ui,
        theme,
        Ground::Panel,
        id_salt,
        Some(*selected),
        options,
        options,
        None,
        width,
        enabled,
    );
    match picked {
        Some(i) => {
            *selected = i;
            (true, rect)
        }
        None => (false, rect),
    }
}

/// 미선택 상태에서는 트리거만 placeholder 색과 문구를 사용한다. placeholder 는 목록의 행이 아니다 —
/// 열린 목록은 실제 옵션만 담고 아무것도 체크하지 않는다. 값을 지울 수 있어야 하면 호출하는 쪽이
/// "None" 같은 실제 옵션을 둔다. 실제 선택이 바뀌면 true를 반환한다.
// reason: `select` 와 같은 인자 모양에 placeholder 하나를 더한 것이다 — 묶으면 두 드롭다운의
// 호출 모양이 갈린다.
#[allow(clippy::too_many_arguments)]
pub fn select_or_placeholder(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    selected: &mut Option<usize>,
    options: &[&str],
    placeholder: &str,
    width: f32,
    enabled: bool,
) -> bool {
    select_or_placeholder_on(
        ui,
        theme,
        Ground::Panel,
        id_salt,
        selected,
        options,
        placeholder,
        width,
        enabled,
    )
}

/// [`select_or_placeholder`]를 `ground` 바탕 위에 그린다.
// reason: `select_or_placeholder` 인자에 바탕 하나를 더한 것이다.
#[allow(clippy::too_many_arguments)]
pub fn select_or_placeholder_on(
    ui: &mut egui::Ui,
    theme: &Theme,
    ground: Ground,
    id_salt: &str,
    selected: &mut Option<usize>,
    options: &[&str],
    placeholder: &str,
    width: f32,
    enabled: bool,
) -> bool {
    match select_impl(
        ui,
        theme,
        ground,
        id_salt,
        *selected,
        options,
        options,
        Some(placeholder),
        width,
        enabled,
    )
    .0
    {
        Some(i) => {
            *selected = Some(i);
            true
        }
        None => false,
    }
}

/// 두 공개 드롭다운이 공유하는 구현. 새로 선택한 인덱스(있으면)와 트리거 rect 를 반환한다.
///
/// 열린 목록의 키보드: ↑·↓가 활성 행을 옮기고 그 행을 목록 안에 보이게 스크롤한다. Enter·Space는 활성 행을
/// 고르고 닫으며, Esc는 닫고 트리거에 포커스를 남긴다. Tab은 목록을 닫고 egui의 포커스 이동에 맡긴다 — 목록
/// 틀과 스크롤 막대는 Tab 순서에 들지 않는다. 목록 안(옵션 사이 틈·스크롤 트랙·손잡이)을 누르면 목록이 남고,
/// 바깥을 누르거나 옵션을 누르면 닫힌다. 포인터로 열거나 목록 안을 눌러도 포커스는 트리거에 남는다.
// reason: 공개 함수 둘의 인자를 그대로 받는 내부 원문이다.
#[allow(clippy::too_many_arguments)]
fn select_impl(
    ui: &mut egui::Ui,
    theme: &Theme,
    ground: Ground,
    id_salt: &str,
    selected: Option<usize>,
    options: &[&str],
    ids: &[&str],
    placeholder: Option<&str>,
    width: f32,
    enabled: bool,
) -> (Option<usize>, egui::Rect) {
    let popup_id = ui.make_persistent_id(("tasty_select", id_salt));
    // 위젯이나 감싼 Ui가 비활성이면 열려 있던 자기 목록을 닫는다. egui 팝업은 기억된 열림 상태만 보고 독립
    // 영역으로 그려지므로 닫지 않으면 비활성인 동안에도 옵션을 고를 수 있다. 다른 위젯의 팝업은 건드리지 않는다.
    // 처음 나타난 영역이 크기만 재는 패스의 Ui는 보이지 않게 비활성이므로 그 패스는 비활성으로 보지 않는다.
    let live = enabled && (ui.is_enabled() || ui.is_sizing_pass());
    if !live && egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::close_all(ui.ctx());
    }
    let mut list = ListState::load(ui, popup_id, live, ids);
    // 이번 프레임의 트리거보다 먼저 키를 읽는다. Enter·Space가 트리거의 클릭으로 바뀌어 목록을 닫지 않게 한다.
    let mut picked = list.take_keys(ui, options.len(), selected);
    let (rect, resp) = alloc_trigger(ui, theme, width, enabled);
    if live && resp.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
        list.open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        list.active = selected
            .filter(|i| *i < options.len())
            .or((!options.is_empty()).then_some(0));
        list.scroll_to_active = true;
        // 포인터로 열어도 트리거가 포커스를 가져 ↑·↓와 Tab이 이 자리에서 이어진다.
        list.refocus |= list.open;
    }
    // 목록 안(옵션 사이 틈·스크롤 트랙·손잡이)을 누르면 egui가 트리거 포커스를 놓는다. 되찾아 Tab이 폼의 첫 위젯이
    // 아니라 트리거 옆 컨트롤로 가게 한다.
    if list.open && crate::controls::multi_select::pressed_inside_popup(ui, popup_id) {
        list.refocus = true;
    }
    if list.refocus {
        resp.request_focus();
    }
    if resp.has_focus() {
        // 열린 목록의 ↑·↓와 Esc가 egui 포커스 이동·해제로 새지 않게 한다.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    vertical_arrows: list.open,
                    escape: list.open,
                    ..Default::default()
                },
            )
        });
    }
    // 목록이 열렸거나 키보드 포커스가 있으면 포커스 테두리와 밀착 ring을 그린다(정본 Select.jsx `select:focus`).
    // 닫힌 트리거의 포커스는 Tab 이동으로만 생기고, Space·Enter는 egui가 클릭으로 바꿔 목록을 연다.
    let look = if list.open || (enabled && resp.has_focus()) {
        SelectLook::Open
    } else if resp.hovered() {
        SelectLook::Hover
    } else {
        SelectLook::Normal
    };
    let label = match (selected, placeholder) {
        (None, Some(p)) => TriggerLabel::Placeholder(p),
        (s, _) => TriggerLabel::Value(s.and_then(|i| options.get(i)).copied().unwrap_or("")),
    };
    paint_trigger(ui, theme, ground, rect, look, enabled, label);

    if list.open {
        let rows = show_list(
            ui, theme, id_salt, popup_id, &resp, options, selected, &mut list, width,
        );
        if let Some(i) = rows.clicked {
            // 옵션을 누르면 같은 값이어도 닫는다.
            egui::Popup::close_all(ui.ctx());
            list.open = false;
            picked = picked.or((selected != Some(i)).then_some(i));
        }
    }
    list.store(ui, popup_id, ids);
    (picked.filter(|i| *i < options.len()), rect)
}

/// 열린 목록의 창 상태: 활성 행과 이번 프레임의 할 일. 활성 행은 egui 임시 메모리에 목록마다 둔다.
struct ListState {
    open: bool,
    active: Option<usize>,
    scroll_to_active: bool,
    refocus: bool,
}

impl ListState {
    fn active_id(popup_id: egui::Id) -> egui::Id {
        popup_id.with("active")
    }

    /// 열린 목록의 활성 행을 되읽는다. 활성 행은 위치와 값 ID로 기억한다. 열린 동안 옵션 목록이 바뀌면 같은 ID를 현재
    /// 목록에서 다시 찾고, 없으면 목록을 닫는다. 같은 위치의 다른 옵션이나 범위 밖 위치를 고르지 않게 한다.
    fn load(ui: &egui::Ui, popup_id: egui::Id, live: bool, options: &[&str]) -> Self {
        let mut open = live && egui::Popup::is_id_open(ui.ctx(), popup_id);
        let mut active = None;
        let mut previous = None;
        if open {
            let stored = ui
                .data(|d| d.get_temp::<Option<(usize, String)>>(Self::active_id(popup_id)))
                .flatten();
            if let Some((at, label)) = stored {
                previous = Some(at);
                active = if options.get(at) == Some(&label.as_str()) {
                    Some(at)
                } else {
                    options.iter().position(|o| *o == label)
                };
                if active.is_none() {
                    // 사라진 행에 보낸 확정 키가 바로 아래 트리거를 다시 열지 않도록 한다.
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Space);
                    });
                    egui::Popup::close_all(ui.ctx());
                    open = false;
                }
            }
        }
        Self {
            open,
            active,
            scroll_to_active: active.is_some_and(|i| Some(i) != previous),
            refocus: false,
        }
    }

    /// 열린 목록의 키를 읽는다. 키로 고른 새 인덱스(현재 선택과 다를 때)를 돌려준다.
    fn take_keys(
        &mut self,
        ui: &mut egui::Ui,
        len: usize,
        selected: Option<usize>,
    ) -> Option<usize> {
        if !self.open || len == 0 {
            return None;
        }
        let none = egui::Modifiers::NONE;
        let (down, up, enter, space, escape, tab) = ui.input_mut(|i| {
            (
                i.consume_key(none, egui::Key::ArrowDown),
                i.consume_key(none, egui::Key::ArrowUp),
                i.consume_key(none, egui::Key::Enter),
                i.consume_key(none, egui::Key::Space),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Tab),
            )
        });
        let at = self.active.filter(|a| *a < len);
        if down {
            self.active = Some(at.map_or(0, |a| (a + 1).min(len - 1)));
            self.scroll_to_active = true;
        }
        if up {
            self.active = Some(at.map_or(0, |a| a.saturating_sub(1)));
            self.scroll_to_active = true;
        }
        let pick = (enter || space).then_some(self.active).flatten();
        if enter || space || escape || tab {
            egui::Popup::close_all(ui.ctx());
            self.open = false;
            // Tab은 egui의 포커스 이동에 맡긴다.
            self.refocus = !tab;
        }
        pick.filter(|i| *i < len && selected != Some(*i))
    }

    fn store(&self, ui: &egui::Ui, popup_id: egui::Id, options: &[&str]) {
        let id = Self::active_id(popup_id);
        if self.open {
            let active = self
                .active
                .and_then(|i| options.get(i).map(|o| (i, (*o).to_owned())));
            ui.data_mut(|d| d.insert_temp(id, active));
        } else {
            ui.data_mut(|d| d.remove::<Option<(usize, String)>>(id));
        }
    }
}

/// 열린 목록을 트리거 아래 팝업에 그린다.
// reason: 트리거 응답·옵션·창 상태를 그대로 넘겨받는 [`select_impl`]의 그리기 조각이다.
#[allow(clippy::too_many_arguments)]
fn show_list(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    popup_id: egui::Id,
    resp: &egui::Response,
    options: &[&str],
    selected: Option<usize>,
    list: &mut ListState,
    width: f32,
) -> ListRows {
    let mut rows = ListRows::default();
    // 목록은 창 아래 끝까지만 서고(팝오버 틀의 안쪽 둘레와 테두리 포함) 넘치면 스크롤한다. 키로 옮긴 활성 행은
    // 보이게 스크롤한다. 자리가 한 행보다 좁아도 한 행은 보인다.
    let frame = (theme.popup_content_margin().value() + theme.border_width.value()) * 2.0;
    let room = (ui.ctx().viewport_rect().bottom() - resp.rect.bottom() - frame)
        .max(theme.menu_item_height().value());
    tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
        tasty_egui_theme::popup_below_widget(
            ui,
            popup_id,
            resp,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("tasty_select_list", id_salt))
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .max_height(room)
                    .show(ui, |ui| {
                        rows = select_rows(ui, theme, options, selected, LogicalPx(width), list)
                    })
            },
        )
    });
    rows
}

#[derive(Default)]
struct ListRows {
    /// 누른 옵션(현재 선택이어도).
    clicked: Option<usize>,
}

/// 열린 목록의 옵션 행들. 활성 행을 칠하고, 포인터가 새 행에 들어가면 그 행이 활성이 된다.
fn select_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    options: &[&str],
    selected: Option<usize>,
    width: LogicalPx,
    list: &mut ListState,
) -> ListRows {
    ui.set_min_width(width.value());
    ui.spacing_mut().item_spacing.y = 0.0;
    let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let mut out = ListRows::default();
    for (i, opt) in options.iter().enumerate() {
        ui.set_min_width(crate::lists::menu_item::menu_option_natural_width(
            ui.ctx(),
            theme,
            false,
            opt,
        ));
        let resp = crate::lists::menu_item::menu_option_row(
            ui,
            theme,
            opt,
            selected == Some(i),
            list.active == Some(i),
            true,
            false,
        );
        if list.scroll_to_active && list.active == Some(i) {
            ui.scroll_to_rect(resp.rect, None);
        }
        if moved && resp.hovered() {
            list.active = Some(i);
        }
        if resp.clicked() {
            out.clicked = Some(i);
        }
    }
    out
}

/// 열린 드롭다운 목록의 몸통. 최소 `width`(트리거 폭)이고 가장 긴 행에 맞춰 넓어진다.
/// 새로 고른 행(현재 선택과 다를 때)의 인덱스를 돌려준다. 갤러리는 이 몸통을 팝오버 틀 안에 고정해 열린
/// 상태를 보인다([`select`]의 팝업은 같은 행에 키보드 활성을 더해 그린다).
pub fn select_list(
    ui: &mut egui::Ui,
    theme: &Theme,
    options: &[&str],
    selected: Option<usize>,
    width: LogicalPx,
) -> Option<usize> {
    ui.set_min_width(width.value());
    // 옵션은 공용 MenuItem 옵션 행이다. 현재 값만 selected(글자 + 체크, 채움 없음)이고
    // 행은 다른 메뉴처럼 붙인다.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut picked = None;
    for (i, opt) in options.iter().enumerate() {
        if crate::menu_option(ui, theme, opt, selected == Some(i)).clicked() && selected != Some(i)
        {
            picked = Some(i);
        }
    }
    picked
}

/// [`select_list`]가 차지하는 폭. 최소 `width`이고 가장 긴 옵션 행을 줄이지 않는 폭까지 넓어진다.
/// 열린 목록을 팝업이 아닌 고정 틀에 그리는 갤러리가 틀의 폭을 팝업과 같게 맞출 때 쓴다.
pub fn select_list_width(
    ctx: &egui::Context,
    theme: &Theme,
    options: &[&str],
    width: LogicalPx,
) -> LogicalPx {
    options
        .iter()
        .map(|opt| {
            LogicalPx(crate::lists::menu_item::menu_option_natural_width(
                ctx, theme, false, opt,
            ))
        })
        .fold(width, LogicalPx::max)
}

/// 트리거의 상호작용 모양. disabled이면 무시한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectLook {
    Normal,
    /// 포인터가 올라간 트리거 — border-strong 테두리.
    Hover,
    /// 목록이 열린 트리거 — select-border-focus 테두리와 같은 색 ring.
    Open,
}

enum TriggerLabel<'a> {
    Value(&'a str),
    Placeholder(&'a str),
}

/// 상호작용 없이 트리거 하나를 정해진 모양으로 그린다. [`select`]와 같은 칠을 쓰므로 갤러리가
/// hover·open처럼 포인터로만 생기는 상태를 고정해 보일 때 쓴다. `value`가 없으면 `placeholder`를 그린다.
// reason: 상태 견본은 실제 트리거의 모든 입력(바탕·값·모양·활성)을 그대로 받는다.
#[allow(clippy::too_many_arguments)]
pub fn select_pinned(
    ui: &mut egui::Ui,
    theme: &Theme,
    ground: Ground,
    value: Option<&str>,
    placeholder: &str,
    width: LogicalPx,
    look: SelectLook,
    enabled: bool,
) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width.value(), theme.select_height().value()),
        egui::Sense::hover(),
    );
    let label = value.map_or(TriggerLabel::Placeholder(placeholder), TriggerLabel::Value);
    paint_trigger(ui, theme, ground, rect, look, enabled, label);
    rect
}

/// 트리거 상자·글자·chevron을 그린다. disabled 글자·글리프는 opacity 없이 disabled ink를 쓴다.
fn paint_trigger(
    ui: &egui::Ui,
    theme: &Theme,
    ground: Ground,
    rect: egui::Rect,
    look: SelectLook,
    enabled: bool,
    label: TriggerLabel<'_>,
) {
    let pad_x = theme.select_padding_x().value();
    let body = theme.select_font_size().value();
    let chevron_room = theme.select_chevron_room().value();
    let border = match (look, ground) {
        (SelectLook::Open, _) => theme.select_border_focus(),
        (SelectLook::Hover, Ground::Raised) => theme.border_control_raised(),
        (SelectLook::Hover, _) => theme.border_control(),
        (SelectLook::Normal, Ground::Raised) => theme.select_raised_border(),
        (SelectLook::Normal, _) => theme.select_border(),
    };
    paint_trigger_box(ui.painter(), theme, ground, rect, border, enabled);
    if enabled && look == SelectLook::Open {
        // 시안 box-shadow 0 0 0 1px처럼 테두리 바로 바깥 한 줄에 붙인다.
        crate::controls::focus_ring::paint_field_ring(
            ui.painter(),
            theme,
            rect,
            theme.select_radius().value(),
            theme.select_border_focus().to_egui(),
        );
    }
    let dim = |c: egui::Color32| {
        if enabled {
            c
        } else {
            theme.state_disabled_fg().to_egui()
        }
    };
    let (text, fg) = match label {
        TriggerLabel::Value(v) => (v, theme.select_fg()),
        TriggerLabel::Placeholder(p) => (p, theme.select_placeholder()),
    };
    // 문구가 테두리와 화살표를 넘지 않도록 줄인다.
    let text_max_width = (rect.right() - chevron_room - (rect.left() + pad_x)).max(0.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        egui::FontId::proportional(body),
        egui::Color32::PLACEHOLDER,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(text_max_width);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let text_pos = egui::pos2(
        rect.left() + pad_x,
        rect.center().y - galley.rect.height() * 0.5,
    );
    ui.painter().galley(text_pos, galley, dim(fg.to_egui()));
    let cx = rect.right() - chevron_room * 0.5;
    let ch = dim(theme.select_chevron_fg().to_egui());
    paint_chevron(ui.painter(), egui::pos2(cx, rect.center().y), ch, false);
}

/// 단일·다중 선택 필드가 같은 높이와 입력 영역 계산을 사용한다.
pub(crate) fn alloc_trigger(
    ui: &mut egui::Ui,
    theme: &Theme,
    width: f32,
    enabled: bool,
) -> (egui::Rect, egui::Response) {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    ui.allocate_exact_size(egui::vec2(width, theme.select_height().value()), sense)
}

/// 단일·다중 선택 필드가 공유하는 배경·반경·선 굵기. 상태별 테두리색은 호출자가 정한다.
pub(crate) fn paint_trigger_box(
    painter: &egui::Painter,
    theme: &Theme,
    ground: Ground,
    rect: egui::Rect,
    border: HexColor,
    enabled: bool,
) {
    // disabled 트리거는 상태별 테두리 대신 disabled 상자 role을 쓴다.
    let (fill, edge) = match (enabled, ground) {
        (true, Ground::Raised) => (theme.select_raised_bg(), border),
        (true, _) => (theme.select_bg(), border),
        (false, Ground::Raised) => (
            theme.select_raised_disabled_bg(),
            theme.select_raised_disabled_border(),
        ),
        (false, _) => (theme.state_disabled_fill(), theme.state_disabled_border()),
    };
    painter.rect(
        rect,
        theme.select_radius().value(),
        fill.to_egui(),
        egui::Stroke::new(theme.border_width.value(), edge.to_egui()),
        egui::StrokeKind::Inside,
    );
}

pub(crate) fn paint_chevron(
    painter: &egui::Painter,
    center: egui::Pos2,
    color: egui::Color32,
    up: bool,
) {
    /// chevron 반폭(px).
    const HALF_W: f32 = 4.0;
    /// 꼭짓점이 중심선에서 내려가는 깊이(px).
    const DEPTH: f32 = 2.5;
    /// 양 끝이 중심선에서 올라가는 높이(px).
    const RISE: f32 = 2.0;
    /// chevron 선 굵기(px).
    const STROKE_W: f32 = 1.5;

    let dir = if up { -1.0 } else { 1.0 };
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(center.x - HALF_W, center.y - RISE * dir),
            egui::pos2(center.x, center.y + DEPTH * dir),
            egui::pos2(center.x + HALF_W, center.y - RISE * dir),
        ],
        egui::Stroke::new(STROKE_W, color),
    ));
}

/// A dynamic option has a stable value even when translated labels coincide.
pub struct SelectOption<'a> {
    pub id: &'a str,
    pub label: &'a str,
}

/// Select by value identity across frames. The index returned refers to the current slice.
pub fn select_by_id(
    ui: &mut egui::Ui,
    theme: &Theme,
    id_salt: &str,
    selected: &mut usize,
    options: &[SelectOption<'_>],
    width: f32,
    enabled: bool,
) -> bool {
    let (labels, ids): (Vec<_>, Vec<_>) = options.iter().map(|o| (o.label, o.id)).unzip();
    let (picked, _) = select_impl(
        ui,
        theme,
        Ground::Panel,
        id_salt,
        Some(*selected),
        &labels,
        &ids,
        None,
        width,
        enabled,
    );
    if let Some(i) = picked {
        *selected = i;
        true
    } else {
        false
    }
}
