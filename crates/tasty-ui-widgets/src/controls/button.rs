//! Theme 토큰으로 채움·외곽선·투명 버튼을 그린다.
//! 호버와 누름 상태는 애니메이션 없이 바로 반영한다.
//! 굵은 UI family(`tasty-ui-bold`, D2Coding Bold)는 등록돼 있지만 버튼은 regular로 그리고, 강조는 글꼴 굵기 대신 색으로 구분한다.
//! disabled는 opacity를 곱하지 않는다. 모든 variant가 같은 중립 상자와 disabled ink로 그려진다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::controls::control::ControlSize;
use crate::controls::icon_button::IconPainter;

/// 디자인 Button variant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Agent,
}

/// 배너 셸 안이라는 문맥을 기록하는 egui 임시 데이터 키. 값은 중첩 깊이다.
fn banner_surface_id() -> egui::Id {
    egui::Id::unique("tasty_ui_widgets::button::banner_surface")
}

/// `content`를 배너 셸 문맥(시안 `data-surface="banner"`)에서 그린다.
/// 이 안의 Secondary 버튼은 배너 배경보다 한 단계 위의 채움과 테두리
/// (`banner_button_bg`·`banner_button_border`)를 쓴다. `banner_shell`이 모든 배너에 적용한다.
pub fn banner_surface<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    banner_surface_ctx(&ctx, || content(ui))
}

/// `content`가 `ctx`에 그리는 동안 배너 셸 문맥을 연다. 루트 `Ui` 없이 한 프레임 전체를
/// 감쌀 때 쓴다. plugin SDK의 egui-mesh 배너가 배너 전용 `Context`의 매 프레임을 이것으로
/// 감싸므로 plugin 작성자는 따로 감싸지 않는다. 끝나면 이전 깊이로 돌아가 같은 plugin의
/// surface·popup에는 새지 않는다.
pub fn banner_surface_ctx<R>(ctx: &egui::Context, content: impl FnOnce() -> R) -> R {
    let id = banner_surface_id();
    let prev = ctx.data(|d| d.get_temp::<u32>(id)).unwrap_or(0);
    ctx.data_mut(|d| d.insert_temp(id, prev + 1));
    let out = content();
    ctx.data_mut(|d| d.insert_temp(id, prev));
    out
}

/// `ctx`에 지금 배너 셸 문맥이 열려 있는지.
pub fn in_banner_surface(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<u32>(banner_surface_id()))
        .unwrap_or(0)
        > 0
}

/// 지금 그리는 위치가 배너 셸 문맥 안인지.
fn on_banner_surface(ui: &egui::Ui) -> bool {
    in_banner_surface(ui.ctx())
}

/// 버튼의 눌림 표시가 키 뗌을 기다리지 않는 문맥을 기록하는 egui 임시 데이터 키. 값은 중첩 깊이다.
fn press_only_keys_id() -> egui::Id {
    egui::Id::unique("tasty_ui_widgets::button::press_only_keys")
}

/// `content`가 `ctx`에 그리는 동안 버튼의 눌림 표시를 키 누름이 든 패스에만 그리는 문맥을 연다.
/// 이 문맥은 egui의 `key_down`을 보지 않으므로 뗌이 늦거나 오지 않아도 표시가 남지 않는다. plugin SDK의
/// `EguiMeshSurface`가 매 프레임을 이것으로 감싼다. 끝나면 이전 깊이로 돌아간다.
pub fn press_only_keys_ctx<R>(ctx: &egui::Context, content: impl FnOnce() -> R) -> R {
    let id = press_only_keys_id();
    let prev = ctx.data(|d| d.get_temp::<u32>(id)).unwrap_or(0);
    ctx.data_mut(|d| d.insert_temp(id, prev + 1));
    let out = content();
    ctx.data_mut(|d| d.insert_temp(id, prev));
    out
}

/// `ctx`에 지금 누름만 보는 문맥([`press_only_keys_ctx`])이 열려 있는지.
pub fn keys_are_press_only(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<u32>(press_only_keys_id()))
        .unwrap_or(0)
        > 0
}

/// Render a plugin surface with the host's activation-key repeat information.
pub fn pane_button_keys_ctx<R>(
    ctx: &egui::Context,
    repeat_only: bool,
    content: impl FnOnce() -> R,
) -> R {
    let id = press_only_keys_id().with("repeated_activation");
    let prev = ctx.data_mut(|data| {
        let prev = data.get_temp::<bool>(id).unwrap_or(false);
        data.insert_temp(id, repeat_only);
        prev
    });
    let result = press_only_keys_ctx(ctx, content);
    ctx.data_mut(|data| data.insert_temp(id, prev));
    result
}

/// 포커스된 버튼에서 Space·Enter가 눌린 상태인지. 보통은 누르고 있는 동안이고,
/// 누름만 보는 문맥([`press_only_keys_ctx`])에서는 누름 사건이 든 패스에서만이다.
fn key_held(ui: &egui::Ui) -> bool {
    let press_only = keys_are_press_only(ui.ctx());
    ui.input(|i| {
        [egui::Key::Space, egui::Key::Enter].into_iter().any(|key| {
            if press_only {
                i.key_pressed(key)
            } else {
                i.key_down(key)
            }
        })
    })
}

/// Button 빌더.
pub struct Button<'a> {
    label: &'a str,
    variant: ButtonVariant,
    size: ControlSize,
    enabled: bool,
    /// 컨테이너 폭을 채운다(디자인 `block`).
    block: bool,
    align_start: bool,
    /// 라벨 앞 leading 아이콘(디자인 `leadingIcon`). icon-size-md, fg 색으로 그려짐.
    leading_icon: Option<IconPainter<'a>>,
    /// leading 아이콘 칸의 변 길이. `None` 이면 icon-size-md.
    leading_icon_size: Option<LogicalPx>,
    /// 라벨 뒤 trailing 아이콘(디자인 `trailingIcon`). icon-size-md, fg 색으로 그려짐.
    trailing_icon: Option<IconPainter<'a>>,
    /// 활성 상태의 글자·아이콘을 accent-danger 로 그린다(디자인 secondary 버튼의 `color: accent-danger`).
    danger_ink: bool,
    /// 놓인 바탕. raised 위 ghost는 글자가 button-ghost-raised-fg다. 다른 variant는 같다.
    ground: crate::Ground,
    /// 키보드 포커스 링을 버튼이 직접 그린다(기본). 링을 다른 조건으로 그리는 호출자는 끈다.
    focus_ring: bool,
    /// 할당 직후 이 버튼에 egui 포커스를 요청한다(초기 포커스). 같은 패스에 링이 그려진다.
    request_focus: bool,
    /// Secondary를 닫힌 Select 트리거로 쓴다. 쉴 때만 채움·테두리가 select-bg·select-border다.
    select_rest: bool,
    /// 버튼을 자르는 범위.
    cut_by: Option<egui::Rect>,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            variant: ButtonVariant::Primary,
            size: ControlSize::Md,
            enabled: true,
            block: false,
            align_start: false,
            leading_icon: None,
            leading_icon_size: None,
            trailing_icon: None,
            danger_ink: false,
            ground: crate::Ground::Panel,
            focus_ring: true,
            request_focus: false,
            select_rest: false,
            cut_by: None,
        }
    }

    /// 참이면 Secondary 버튼을 닫힌 Select 트리거로 그린다: 쉴 때(hover·눌림이 아닐 때) 채움은 select-bg, 테두리는
    /// select-border다. hover·눌림·disabled와 다른 variant는 그대로다.
    pub fn select_rest(mut self, on: bool) -> Self {
        self.select_rest = on;
        self
    }

    /// 키보드 포커스 링을 그릴지(기본 참). 접힌 팝업처럼 링 조건이 다른 호출자가 끈다.
    pub fn focus_ring(mut self, focus_ring: bool) -> Self {
        self.focus_ring = focus_ring;
        self
    }

    /// 참이면 이번 패스에 버튼을 할당하자마자 egui 포커스를 요청한다. 링 판정보다 앞이라 첫 표시 패스에 링이 있다.
    pub fn request_focus(mut self, request: bool) -> Self {
        self.request_focus = request;
        self
    }

    /// 놓인 바탕(시안 `ground`). surface-raised 카드 위 ghost는 `Ground::Raised`.
    pub fn ground(mut self, ground: crate::Ground) -> Self {
        self.ground = ground;
        self
    }

    /// 이 사각형으로 잘린 변 바깥의 포인터는 받지 않는다([`crate::drawing::cut_pointer`]).
    pub(crate) fn cut_by(mut self, clip: egui::Rect) -> Self {
        self.cut_by = Some(clip);
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(crate) fn align_start(mut self) -> Self {
        self.align_start = true;
        self
    }

    pub fn block(mut self, block: bool) -> Self {
        self.block = block;
        self
    }

    /// 라벨 앞 leading 아이콘(디자인 `leadingIcon`).
    pub fn leading_icon(mut self, icon: IconPainter<'a>) -> Self {
        self.leading_icon = Some(icon);
        self
    }

    /// leading 아이콘 칸의 변 길이. 시안이 leading 자리에 icon-size-md 가 아닌 요소
    /// (예: Spinner 14)를 둘 때 그 크기로 칸을 잡는다.
    pub fn leading_icon_size(mut self, size: LogicalPx) -> Self {
        self.leading_icon_size = Some(size);
        self
    }

    /// 라벨 뒤 trailing 아이콘(디자인 `trailingIcon`).
    pub fn trailing_icon(mut self, icon: IconPainter<'a>) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    /// 채움과 테두리는 variant 그대로 두고 글자와 아이콘만 accent-danger 로 그린다.
    /// disabled 에서는 다른 버튼과 같은 disabled ink 를 쓴다.
    pub fn danger_ink(mut self, danger_ink: bool) -> Self {
        self.danger_ink = danger_ink;
        self
    }

    /// variant 가 정한 글자색에 `danger_ink` 를 적용한다.
    fn label_ink(&self, theme: &Theme, fg: egui::Color32) -> egui::Color32 {
        if self.enabled && self.danger_ink {
            match self.ground {
                crate::Ground::Active => fg,
                _ => theme.accent_danger_raised().to_egui(),
            }
        } else {
            fg
        }
    }

    /// 채움 없는 버튼과 Secondary의 아이콘. 채움 버튼의 아이콘은 라벨과 같은 잉크다.
    fn icon_ink(&self, theme: &Theme, label: egui::Color32) -> egui::Color32 {
        if !self.enabled || self.danger_ink {
            return label;
        }
        match self.variant {
            ButtonVariant::Ghost if self.ground == crate::Ground::Active => {
                theme.text_on_active().to_egui()
            }
            ButtonVariant::Ghost | ButtonVariant::Secondary => theme.text_secondary().to_egui(),
            _ => label,
        }
    }

    /// block 이 아닐 때 차지할 폭. 버튼을 줄바꿈할지 정하려고 그리기 전에 잰다.
    pub fn desired_width(&self, ui: &egui::Ui, theme: &Theme) -> LogicalPx {
        let font_id = egui::FontId::proportional(self.size.font_size(theme));
        let galley =
            ui.painter()
                .layout_no_wrap(self.label.to_owned(), font_id, egui::Color32::PLACEHOLDER);
        self.content_width(theme, LogicalPx(galley.rect.size().x))
    }

    fn content_width(&self, theme: &Theme, label_w: LogicalPx) -> LogicalPx {
        let icon_glyph = theme.icon_glyph_size_md;
        let leading_glyph = self.leading_icon_size.unwrap_or(icon_glyph);
        let gap = theme.button_gap();
        let none = LogicalPx(0.0);
        let icons_w = (if self.leading_icon.is_some() {
            leading_glyph + gap
        } else {
            none
        }) + (if self.trailing_icon.is_some() {
            icon_glyph + gap
        } else {
            none
        });
        label_w + icons_w + LogicalPx(self.size.pad_x(theme)) * 2.0
    }

    pub fn show(self, ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
        let height = self.size.height(theme);
        let radius = theme.button_radius().value();
        let bw = theme.border_width.value();
        let icon_glyph = theme.icon_glyph_size_md.value();
        let leading_glyph = self
            .leading_icon_size
            .map_or(icon_glyph, |size| size.value());
        let gap = theme.button_gap().value();
        let has_leading = self.leading_icon.is_some();
        let has_trailing = self.trailing_icon.is_some();

        // 글자를 배치한 뒤 상태별 색을 지정한다.
        let font_id = egui::FontId::proportional(self.size.font_size(theme));
        let galley =
            ui.painter()
                .layout_no_wrap(self.label.to_owned(), font_id, egui::Color32::PLACEHOLDER);

        let content_w = self
            .content_width(theme, LogicalPx(galley.rect.size().x))
            .value();
        let desired_w = if self.block {
            ui.available_width().max(content_w)
        } else {
            content_w
        };
        let sense = if self.enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(desired_w, height), sense);
        filter_activation(ui, &mut resp, false);
        crate::drawing::cut_pointer::drop_cut_pointer(ui, &mut resp, self.cut_by);
        // 초기 포커스는 할당 직후 요청한다(즉시 반영되어 이 패스의 링 판정에 든다).
        request_initial_focus(&resp, self.request_focus && self.enabled);

        // 포커스된 버튼에서 Space·Enter가 눌린 상태(`key_held`)도 포인터 누름과 같은 눌림 상태다.
        // 보통은 누르고 있는 동안이고, 누름만 보는 문맥에서는 누름 사건이 든 패스에서만이다.
        let key_look = resp.has_focus() && key_held(ui);
        // 누름만 보는 문맥에서는 다음 패스가 이 모양을 지운다. 같은 패스에서 누름 사건이 소비되면
        // egui가 남은 사건으로 다음 패스를 요청하지 않으므로 여기서 직접 요청한다.
        if key_look && keys_are_press_only(ui.ctx()) {
            ui.ctx().request_repaint();
        }
        let pressed = resp.is_pointer_button_down_on() || key_look;
        let (fill, border, fg) = if !self.enabled {
            // accent 채움은 빠지고 모든 variant가 같은 중립 상자를 쓴다. Ghost는 상자가 없다.
            let fg = theme.button_disabled_fg().to_egui();
            match self.variant {
                ButtonVariant::Ghost => (None, None, fg),
                _ => (
                    Some(theme.button_disabled_bg().to_egui()),
                    Some(theme.button_disabled_border().to_egui()),
                    fg,
                ),
            }
        } else {
            match self.variant {
                ButtonVariant::Primary => (
                    Some(theme.button_primary_bg().to_egui()),
                    None,
                    theme.button_primary_fg().to_egui(),
                ),
                ButtonVariant::Agent => (
                    Some(theme.button_agent_bg().to_egui()),
                    None,
                    theme.button_agent_fg().to_egui(),
                ),
                ButtonVariant::Danger => (
                    Some(theme.button_danger_bg().to_egui()),
                    None,
                    theme.button_danger_fg().to_egui(),
                ),
                // 배너 위에서는 채움과 테두리가 배너 배경보다 한 단계 위이며 hover에도 테두리가 그대로다.
                ButtonVariant::Secondary
                    if on_banner_surface(ui) || self.ground == crate::Ground::Raised =>
                {
                    let edge = if resp.hovered() || pressed {
                        theme.border_frame()
                    } else {
                        theme.banner_button_border()
                    };
                    let label = if pressed {
                        theme.text_on_active_hover()
                    } else {
                        theme.text_primary()
                    };
                    (
                        Some(theme.banner_button_bg().to_egui()),
                        Some(edge.to_egui()),
                        label.to_egui(),
                    )
                }
                ButtonVariant::Secondary => {
                    let (bg, edge, label) =
                        secondary_colors(theme, pressed, resp.hovered(), self.select_rest);
                    (Some(bg.to_egui()), Some(edge.to_egui()), label.to_egui())
                }
                ButtonVariant::Ghost => {
                    let f = ghost_label(theme, self.ground, resp.hovered(), pressed);
                    (None, None, f.to_egui())
                }
            }
        };

        if let Some(f) = fill {
            ui.painter().rect_filled(rect, radius, f);
        }
        if let Some(b) = border {
            ui.painter().rect_stroke(
                rect,
                radius,
                egui::Stroke::new(bw, b),
                egui::StrokeKind::Inside,
            );
        }
        if self.enabled {
            if pressed {
                ui.painter().rect_filled(
                    rect,
                    radius,
                    theme.button_overlay_active().to_egui_premultiplied(),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    radius,
                    theme.button_overlay_hover().to_egui_premultiplied(),
                );
            }
        }

        let label_w = galley.rect.size().x;
        let group_w = label_w
            + (if has_leading {
                leading_glyph + gap
            } else {
                0.0
            })
            + (if has_trailing { icon_glyph + gap } else { 0.0 });
        let mut x = if self.align_start {
            rect.left() + self.size.pad_x(theme)
        } else {
            rect.center().x - group_w * 0.5
        };
        let cy = rect.center().y;
        let fg_col = self.label_ink(theme, fg);
        let icon_col = self.icon_ink(theme, fg_col);

        if let Some(paint) = self.leading_icon {
            let irect = egui::Rect::from_center_size(
                egui::pos2(x + leading_glyph * 0.5, cy),
                egui::vec2(leading_glyph, leading_glyph),
            );
            paint(ui, irect, icon_col);
            x += leading_glyph + gap;
        }
        let text_pos = egui::pos2(x, cy - galley.rect.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg_col);
        x += label_w;
        if let Some(paint) = self.trailing_icon {
            x += gap;
            let irect = egui::Rect::from_center_size(
                egui::pos2(x + icon_glyph * 0.5, cy),
                egui::vec2(icon_glyph, icon_glyph),
            );
            paint(ui, irect, icon_col);
        }

        // 키보드 포커스: 상자에서 focus-ring-offset 띄운 컨트롤 링(정본 base.css `:focus-visible`), 색은 바탕으로 정한다.
        let ring =
            self.focus_ring && crate::controls::focus_ring::shows_focus(ui, &resp, self.enabled);
        paint_ring_if(ui, theme, ring, rect, radius, self.ground);

        resp
    }
}

/// `request`이면 이 버튼에 키보드 포커스를 요청한다.
fn request_initial_focus(resp: &egui::Response, request: bool) {
    if request {
        resp.request_focus();
    }
}

/// `ring`이면 버튼 상자에 컨트롤 포커스 링을 그린다.
fn paint_ring_if(
    ui: &egui::Ui,
    theme: &Theme,
    ring: bool,
    rect: egui::Rect,
    radius: f32,
    ground: crate::Ground,
) {
    if ring {
        crate::controls::focus_ring::paint_control_ring(
            ui.painter(),
            theme,
            rect,
            radius,
            crate::controls::focus_ring::control_ring_gap(theme),
            crate::controls::focus_ring::control_ring_color(theme, ground),
        );
    }
}

/// Secondary 버튼의 상태별 채움·테두리·글자색. 눌림·hover가 앞서고, 쉴 때 `select_rest`면 select-bg·select-border다.
fn secondary_colors(
    theme: &Theme,
    pressed: bool,
    hovered: bool,
    select_rest: bool,
) -> (
    tasty_type_appearance::color::HexColor,
    tasty_type_appearance::color::HexColor,
    tasty_type_appearance::color::HexColor,
) {
    let bg = theme.button_secondary_bg();
    if pressed {
        (bg, theme.border_default(), theme.text_on_active())
    } else if hovered {
        (
            bg,
            theme.button_secondary_border_hover(),
            theme.text_on_active(),
        )
    } else if select_rest {
        (theme.select_bg(), theme.select_border(), theme.button_fg())
    } else {
        (bg, theme.button_secondary_border(), theme.button_fg())
    }
}

/// ghost 라벨. 채움이 없어 놓인 바탕과 상태로 칸을 고른다.
/// `Panel`의 hover·press는 crust와 mantle 칸을 읽으며 base+hover에서도 등급을 지킨다.
fn ghost_label(
    theme: &Theme,
    ground: crate::Ground,
    hovered: bool,
    pressed: bool,
) -> tasty_type_appearance::color::HexColor {
    match (ground, hovered || pressed) {
        (crate::Ground::Panel, false) => theme.button_ghost_fg(),
        (crate::Ground::Panel, true) => theme.text_secondary_raised(),
        (crate::Ground::Raised, false) => theme.button_ghost_raised_fg(),
        (crate::Ground::Raised, true) => theme.button_ghost_raised_fg_hover(),
        (crate::Ground::Active, false) => theme.text_on_active(),
        (crate::Ground::Active, true) => theme.text_on_active_hover(),
    }
}

pub(crate) fn filter_activation(ui: &egui::Ui, resp: &mut egui::Response, stepper: bool) {
    let keys = if resp.has_focus() {
        ui.input(|input| ButtonActivation::from_events(&input.events))
    } else {
        ButtonActivation::default()
    };
    keys.apply(ui, resp, stepper);
}

/// Activation events supplied by the owner of a control's keyboard input.
#[derive(Default)]
pub struct ButtonActivation(Vec<(egui::Key, bool, bool)>);

impl ButtonActivation {
    pub fn from_events(events: &[egui::Event]) -> Self {
        Self(
            events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key {
                        key: key @ (egui::Key::Enter | egui::Key::Space),
                        pressed,
                        repeat,
                        ..
                    } => Some((*key, *pressed, *repeat)),
                    _ => None,
                })
                .collect(),
        )
    }

    /// Keep pointer and accessibility actions intact. Only the focused stepper that
    /// saw the initial key down may repeat Enter or activate on Space release.
    pub fn apply(&self, ui: &egui::Ui, resp: &mut egui::Response, stepper: bool) {
        use egui::{Key, response::Flags};
        let flag = Flags::FAKE_PRIMARY_CLICKED;
        let id = resp.id.with("activation_keys");
        let focused = resp.has_focus() && resp.enabled();
        let mut held = if focused && stepper {
            ui.data(|d| d.get_temp::<(bool, bool)>(id))
                .unwrap_or_default()
        } else {
            (false, false)
        };
        let repeat_only = ui.ctx().data(|d| {
            d.get_temp::<bool>(press_only_keys_id().with("repeated_activation"))
                .unwrap_or(false)
        });
        let mut saw = false;
        let mut fire = false;
        if focused {
            for (key, pressed, repeat) in &self.0 {
                let repeat = *repeat || (*pressed && repeat_only);
                saw |= *pressed;
                if !stepper {
                    fire |= *pressed && !repeat;
                    continue;
                }
                match key {
                    Key::Enter => {
                        if !repeat {
                            held.0 = *pressed;
                        }
                        fire |= *pressed && held.0;
                    }
                    _ => {
                        if !pressed {
                            fire |= held.1;
                            held.1 = false;
                        } else if !repeat {
                            held.1 = true;
                        }
                    }
                }
            }
        }
        if stepper {
            ui.data_mut(|d| d.insert_temp(id, held));
        }
        if (saw && !fire) || (!stepper && repeat_only) {
            resp.flags.remove(flag);
        } else if stepper && fire {
            resp.flags.insert(flag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_belongs_to_the_original_press() {
        for (stepper, pane) in [(false, false), (true, false), (true, true), (false, true)] {
            for key in [egui::Key::Enter, egui::Key::Space] {
                let ctx = tasty_egui_theme::new_context();
                let theme = latte();
                let frame = |pressed: Option<bool>, repeat: bool| {
                    let events = pressed
                        .map(|pressed| egui::Event::Key {
                            key,
                            pressed,
                            repeat,
                            physical_key: None,
                            modifiers: Default::default(),
                        })
                        .into_iter()
                        .collect();
                    let mut click = false;
                    ctx.run_pass(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            let draw = || {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().show(root_ui, |ui| {
                                        let r = if stepper {
                                            crate::IconButton::new().stepper(true).show(
                                                ui,
                                                &theme,
                                                &|_, _, _| {},
                                            )
                                        } else {
                                            Button::new("Open").show(ui, &theme)
                                        };
                                        r.request_focus();
                                        click = r.clicked();
                                    })
                                })
                            };
                            if pane {
                                pane_button_keys_ctx(ctx, repeat, draw);
                            } else {
                                let mut draw = draw;
                                draw();
                            }
                        },
                    )
                    .textures_delta
                    .clear();
                    click
                };
                frame(None, false);
                if pane {
                    assert!(!frame(Some(true), true));
                    assert!(!frame(Some(false), false));
                }
                let release = stepper && key == egui::Key::Space;
                assert_eq!(frame(Some(true), false), !release);
                assert_eq!(frame(Some(true), true), stepper && !release);
                assert_eq!(frame(Some(false), false), release);
                assert_eq!(frame(Some(true), false), !release);
            }
        }
    }

    fn latte() -> Theme {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        Theme::with_colors(colors, is_light.unwrap_or(true))
    }

    /// 쉬는 Secondary 버튼 하나를 그리고 그 상자의 채움·테두리 색을 돌려준다.
    fn rest_box(theme: &Theme, select_rest: bool) -> (egui::Color32, egui::Color32) {
        let ctx = tasty_egui_theme::new_context();
        let mut boxes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        Button::new("Open")
                            .variant(ButtonVariant::Secondary)
                            .select_rest(select_rest)
                            .show(ui, theme);
                    })
                });
            });
            out.textures_delta.clear();
            let rects: Vec<egui::epaint::RectShape> = out
                .shapes
                .into_iter()
                .filter_map(|c| match c.shape {
                    egui::Shape::Rect(r) => Some(r),
                    _ => None,
                })
                .collect();
            // Button은 채움과 테두리를 따로 그린다. 테두리 사각형과 같은 자리의 채움 사각형을 짝짓는다.
            boxes = rects
                .iter()
                .filter(|r| r.stroke.width > 0.0)
                .map(|edge| {
                    let fill = rects
                        .iter()
                        .find(|r| r.rect == edge.rect && r.stroke.width == 0.0)
                        .map_or(egui::Color32::TRANSPARENT, |r| r.fill);
                    (fill, edge.stroke.color)
                })
                .collect();
        }
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        boxes[0]
    }

    /// 쉬는 Secondary 버튼은 button-secondary 채움·테두리다. `select_rest`를 켠 버튼만 select-bg·select-border다.
    #[test]
    fn only_a_select_rest_secondary_button_takes_the_select_tokens_at_rest() {
        for theme in [tasty_themes::mocha_fallback(), latte()] {
            // 한 테마에서는 select-border와 button-secondary-border가 같은 값이라 채움·테두리 짝으로 가른다.
            assert_ne!(
                (theme.select_bg(), theme.select_border()),
                (theme.button_secondary_bg(), theme.button_secondary_border())
            );
            assert_eq!(
                rest_box(&theme, false),
                (
                    theme.button_secondary_bg().to_egui(),
                    theme.button_secondary_border().to_egui()
                ),
                "기본 Secondary"
            );
            assert_eq!(
                rest_box(&theme, true),
                (theme.select_bg().to_egui(), theme.select_border().to_egui()),
                "select_rest"
            );
        }
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// 첫 패스에 포커스를 준 Primary 버튼을 패스마다 `frames`의 사건으로 그린다. 패스마다 눌림 덮개
    /// (button-overlay-active 채움)를 그렸는지와 클릭했는지를 돌려준다. `press_only`면 매 패스를 누름만
    /// 보는 문맥으로 감싼다.
    fn press_frames(press_only: bool, frames: &[Vec<egui::Event>]) -> Vec<(bool, bool)> {
        let theme = tasty_themes::mocha_fallback();
        let overlay = theme.button_overlay_active().to_egui_premultiplied();
        let ctx = tasty_egui_theme::new_context();
        let mut out = Vec::new();
        for (n, events) in std::iter::once(&Vec::new()).chain(frames).enumerate() {
            let raw = egui::RawInput {
                events: events.clone(),
                ..Default::default()
            };
            let mut clicked = false;
            let mut full = ctx.run_pass(raw, |ctx| {
                let mut draw = || {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            clicked = Button::new("Run")
                                .request_focus(n == 0)
                                .show(ui, &theme)
                                .clicked();
                        })
                    });
                };
                if press_only {
                    press_only_keys_ctx(ctx, draw);
                } else {
                    draw();
                }
            });
            full.textures_delta.clear();
            let pressed_look = full.shapes.iter().any(|c| {
                matches!(&c.shape, egui::Shape::Rect(r) if r.fill == overlay && r.stroke.width == 0.0)
            });
            if n > 0 {
                out.push((pressed_look, clicked));
            }
        }
        out
    }

    /// 누름만 보는 문맥에서는 Space·Enter 누름의 눌림 덮개가 누른 패스에만 있고 다음 패스에 풀린다.
    /// 그 문맥 밖에서는 뗌이 든 패스에서 풀린다. 두 경우 모두 클릭은 누른 패스에 한 번이다.
    #[test]
    fn a_key_press_look_ends_next_pass_only_in_a_press_only_context() {
        for k in [egui::Key::Space, egui::Key::Enter] {
            let frames = [
                vec![key(k, true)],
                Vec::new(),
                vec![key(k, false)],
                Vec::new(),
            ];
            assert_eq!(
                press_frames(true, &frames),
                [(true, true), (false, false), (false, false), (false, false)],
                "{k:?} 누름만 보는 문맥"
            );
            assert_eq!(
                press_frames(false, &frames),
                [(true, true), (true, false), (false, false), (false, false)],
                "{k:?} 누름만 보는 문맥 밖"
            );
        }
    }

    #[test]
    fn press_only_keys_marks_only_its_own_scope_and_nests() {
        let ctx = tasty_egui_theme::new_context();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(!keys_are_press_only(ctx));
            press_only_keys_ctx(ctx, || {
                assert!(keys_are_press_only(ctx));
                press_only_keys_ctx(ctx, || assert!(keys_are_press_only(ctx)));
                assert!(keys_are_press_only(ctx));
            });
            assert!(!keys_are_press_only(ctx));
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn banner_surface_marks_only_its_own_scope_and_nests() {
        let ctx = tasty_egui_theme::new_context();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(!on_banner_surface(ui));
                    banner_surface(ui, |ui| {
                        assert!(on_banner_surface(ui));
                        banner_surface(ui, |ui| assert!(on_banner_surface(ui)));
                        assert!(on_banner_surface(ui));
                    });
                    assert!(!on_banner_surface(ui));
                })
            });
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn danger_ink_paints_the_label_danger_only_while_enabled() {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let fg = theme.button_fg().to_egui();
        let danger = theme.accent_danger().to_egui();
        assert_ne!(fg, danger);
        let button = |enabled: bool, danger_ink: bool| {
            Button::new("Uninstall")
                .variant(ButtonVariant::Secondary)
                .enabled(enabled)
                .danger_ink(danger_ink)
        };
        assert_eq!(button(true, false).label_ink(&theme, fg), fg);
        assert_eq!(button(true, true).label_ink(&theme, fg), danger);
        assert_eq!(button(false, true).label_ink(&theme, fg), fg);
    }
}
