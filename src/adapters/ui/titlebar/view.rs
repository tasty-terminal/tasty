//! 앱·OS 상태에 직접 접근하지 않는 타이틀바 렌더링. 클릭·드래그 결과는 호출부에서 처리한다.

use crate::theme::Theme;

/// Linux에서 그릴 창 버튼. macOS는 네이티브 버튼, Windows는 caption.rs를 사용한다.
// 이유: Linux DE 버튼만 이 enum 을 구성한다 — macOS 신호등·Windows 캡션 빌드엔 생성처가 없다.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// 컨트롤 버튼 클러스터의 측면. Linux DE 관습(GNOME/KDE=우측, 일부 좌측).
// 이유: `WindowButton` 과 같다 — 이 측면 값을 만드는 곳이 Linux DE 프리셋뿐이다.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSide {
    // 이유: 현재 os_controls는 오른쪽 배치만 사용하며 왼쪽 배치는 생성하지 않는다.
    #[allow(dead_code)]
    Left,
    Right,
}

/// tasty 가 그리는 DE 가변 버튼 묶음 (집합·순서·측면). 디자인 `titlebar_linux.jsx`
/// 의 `buttons`/`side` props 에 대응. 비어 있으면 버튼을 그리지 않는다.
#[derive(Debug, Clone)]
pub struct TitlebarControls {
    /// 좌→우(또는 측면 기준) 순서대로 그릴 버튼.
    pub buttons: Vec<WindowButton>,
    /// 클러스터를 titlebar 의 어느 쪽에 붙일지.
    pub side: ControlSide,
}

/// 타이틀바 화면 입력.
pub struct TitlebarProps<'a> {
    pub theme: &'a Theme,
    /// 윈도우 포커스 여부 — active/inactive 디밍 결정.
    pub active: bool,
    /// 창 이름(설정 마법사 창). 창 너비의 가운데에 한 줄로 그리고 넘치면 끝을 말줄임한다. 포인터를 받지 않아 그 자리도
    /// 창을 옮긴다. 창 안에 이름이 따로 있는 창은 `None`이다.
    pub title: Option<&'a str>,
    /// 닫기 버튼이 지금 동작하지 않는다(설정 마법사가 설치·저장하는 동안). 자리는 그대로 두고 hover 채움·툴팁·포커스·
    /// 클릭이 없다.
    pub close_disabled: bool,
    /// titlebar 높이 (logical points = egui 좌표). theme `titlebar_height` 토큰.
    pub height: f32,
    /// 좌측 컨트롤 슬롯 폭 (logical points). macOS 네이티브 신호등
    /// (standardWindowButton)이 좌상단에 OS 렌더되는 영역 — 이 폭만큼은 드래그 hit 를
    /// 두지 않아 신호등 클릭이 드래그로 새지 않게 한다. 신호등 없는 OS 에서는 0.
    pub left_inset: f32,
    /// tasty 가 직접 그리는 윈도우 컨트롤 버튼 (Linux DE 가변). `None` 이면 그리지
    /// 않는다(macOS 네이티브 신호등; Windows 는 전용 caption.rs 로 그림).
    pub controls: Option<TitlebarControls>,
    /// 윈도우 maximize 상태 — Windows 캡션 버튼의 maximize↔restore 글리프 토글에
    /// 사용한다. 캡션 버튼이 없는 OS 에서는 무시된다.
    // 이유: 이 필드를 읽는 곳이 Windows 캡션 버튼의 글리프 토글뿐이다(위).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub maximized: bool,
    /// 창 버튼이 키보드 포커스 표시를 갖는 창이다(Linux 설정창). 참이면 포커스를 받은 버튼에 포커스 링을 그리고,
    /// 이름 툴팁을 디자인 시스템 Tooltip으로 버튼 아래 오른쪽 끝 맞춤에 hover와 포커스 때 띄운다.
    /// 메인 창은 키 입력이 터미널로 가서 거짓이고, 그때 창 버튼은 포인터만 받아 Tab 순회에 들지 않는다. 드래그 영역은
    /// 두 창 모두 포인터만 받는다(설정창 정본도 Tab 정지점은 닫기 버튼뿐이다).
    pub keyboard_focus: bool,
    /// 빈 영역 드래그가 시작된 패스에 왼쪽 버튼만 눌려 있을 때만 창 이동으로 보고한다(Linux 설정창, 디자인 정본은
    /// 왼쪽 드래그만 이동이다). 거짓이면 어느 버튼의 드래그든 이동이다(메인 창).
    pub primary_drag_only: bool,
    /// 이번 패스의 키 주인이 팝업이다(Linux 설정창). 참이면 창 버튼이 Tab 포커스를 받지 않아, 팝업이 닫힌 뒤
    /// Space·Enter가 그 포커스로 버튼을 누르지 않는다.
    // 이유: 참으로 넘기는 곳이 Linux 설정창뿐이고, 이 값을 읽는 Linux DE 버튼도 Linux 빌드에만 그려진다.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub popup_owns_keys: bool,
}

/// titlebar view 가 보고하는 사용자 의도. wrapper 가 winit window 조작 / app 이벤트로 변환.
///
/// `Minimize`/`Close` 는 Linux DE 버튼(`draw_window_buttons`)·Windows 캡션
/// (`caption.rs`)에서 생성된다. macOS 는 네이티브 신호등이라 StartDrag/ToggleMaximize
/// 만 생성하므로 그 빌드에선 미사용 variant 의 dead_code 를 허용한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// 이유: macOS 는 네이티브 신호등이라 `Minimize`/`Close` 생성처가 그 빌드에 없다(위).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum TitlebarAction {
    /// 비인터랙티브(드래그) 영역에서 드래그 시작 → 윈도우 이동.
    StartDrag,
    /// 드래그 영역 더블클릭 또는 maximize 버튼 → maximize 토글.
    ToggleMaximize,
    /// minimize 버튼 → 윈도우 최소화.
    Minimize,
    /// close 버튼 → 윈도우 닫기(quit/close 라이프사이클 라우팅).
    Close,
}

/// [`draw_titlebar_view`] 의 반환값 — 사용자 액션 + 가장자리 리사이즈 우선권 판정.
pub struct TitlebarDrawResult {
    /// wrapper 가 winit window 조작/app 이벤트로 변환할 사용자 의도.
    pub actions: Vec<TitlebarAction>,
    /// 버튼 위에서만 가장자리 리사이즈보다 버튼 조작을 우선한다. 빈 여백은 제외한다.
    pub resize_priority_hovered: bool,
    /// 이번 프레임의 닫기 버튼 영역. 저장이 멈춘 동안에도 이 버튼은 포인터를 받는다.
    pub close_rect: Option<egui::Rect>,
    /// 이번 프레임 타이틀바 패널의 배치 영역(논리 좌표). 아래 변은 작업 영역의 위 변이다.
    pub panel_rect: egui::Rect,
}

/// 제목 줄 빈 영역(창 이동)의 egui id 이름. 창 가장자리 판정이 이 영역을 위젯으로 보지 않게 한다.
pub const DRAG_AREA_ID: &str = "tasty_titlebar_drag";

/// 타이틀바와 창 버튼을 그린다. 버튼·macOS 네이티브 버튼 영역은 드래그에서 제외한다.
pub fn draw_titlebar_view(ctx: &egui::Context, props: &TitlebarProps) -> TitlebarDrawResult {
    draw_with_caption(ctx, props, None)
}
pub(super) fn draw_with_caption(
    ctx: &egui::Context,
    props: &TitlebarProps,
    caption: Option<&str>,
) -> TitlebarDrawResult {
    let th = props.theme;
    let mut actions = Vec::new();
    let mut resize_priority_hovered = false;
    let mut close_rect = None;

    let bg = if props.active {
        th.titlebar_bg()
    } else {
        th.titlebar_bg_inactive()
    };

    let panel = ctx.root_ui(|root_ui| {
        egui::Panel::top("tasty_titlebar")
            .exact_size(props.height)
            .frame(egui::Frame::new().fill(bg.to_egui()))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                let rect = ui.max_rect();

                let mut left_controls_w = 0.0_f32;
                let mut right_controls_w = 0.0_f32;
                if let Some(controls) = &props.controls
                    && !controls.buttons.is_empty()
                {
                    let strip = draw_window_buttons(
                        ui,
                        rect,
                        props,
                        controls,
                        &mut actions,
                        &mut resize_priority_hovered,
                        &mut close_rect,
                    );
                    match controls.side {
                        ControlSide::Left => left_controls_w = strip,
                        ControlSide::Right => right_controls_w = strip,
                    }
                }

                // Windows는 별도 캡션 버튼을 오른쪽에 배치한다.
                #[cfg(target_os = "windows")]
                {
                    let caption_w = super::caption::cluster_width(th);
                    let caption_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.right() - caption_w, rect.top()),
                        rect.max,
                    );
                    let caption_result =
                        super::caption::draw_caption_buttons(ui, caption_rect, props);
                    actions.extend(caption_result.actions);
                    resize_priority_hovered |= caption_result.hovered;
                    close_rect = close_rect.or(caption_result.close_rect);
                    right_controls_w = right_controls_w.max(caption_w);
                }

                if let Some(title) = props.title {
                    draw_title(
                        ui,
                        rect,
                        props,
                        title,
                        left_controls_w.max(right_controls_w),
                    );
                }

                // 창 버튼 영역을 뺀 나머지에서만 드래그를 시작한다.
                let drag_left = rect.left() + props.left_inset + left_controls_w;
                let drag_right = rect.right() - right_controls_w;
                if drag_right > drag_left {
                    let drag_rect = egui::Rect::from_min_max(
                        egui::pos2(drag_left, rect.top()),
                        egui::pos2(drag_right, rect.bottom()),
                    );
                    if let Some(text) = caption {
                        ui.painter().with_clip_rect(drag_rect).text(
                            drag_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            tasty_ui_widgets::label_font(th.font_size_body.value()),
                            th.text_primary().to_egui(),
                        );
                    }
                    let resp = ui.interact(
                        drag_rect,
                        egui::Id::unique(DRAG_AREA_ID),
                        egui::Sense::CLICK.union(egui::Sense::DRAG),
                    );
                    let drag_started = if props.primary_drag_only {
                        resp.drag_started() && only_primary_down(ui)
                    } else {
                        resp.drag_started()
                    };
                    if resp.double_clicked() {
                        actions.push(TitlebarAction::ToggleMaximize);
                    } else if drag_started {
                        actions.push(TitlebarAction::StartDrag);
                    }
                }

                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    egui::Stroke::new(
                        th.border_width.value(),
                        th.titlebar_border().to_egui_premultiplied(),
                    ),
                );
            })
    });

    TitlebarDrawResult {
        actions,
        resize_priority_hovered,
        close_rect,
        panel_rect: panel.response.rect,
    }
}

/// 창 이름을 `rect` 가운데에 그린다. 양쪽에서 버튼 자리(`reserved`)만큼 비워 창 너비의 가운데에 온다.
fn draw_title(ui: &egui::Ui, rect: egui::Rect, props: &TitlebarProps, title: &str, reserved: f32) {
    let th = props.theme;
    let fg = if props.active {
        th.titlebar_fg()
    } else {
        th.titlebar_fg_inactive()
    };
    let galley = tasty_ui_widgets::elided_line(
        ui,
        title,
        tasty_ui_widgets::label_font(th.font_size_body.value()),
        fg.to_egui(),
        rect.width() - reserved * 2.0,
    );
    let pos = rect.center() - galley.size() * 0.5;
    ui.painter().galley(pos, galley, fg.to_egui());
}

/// 지금 왼쪽 버튼만 눌려 있는지. egui는 드래그 후보를 만든 누름의 버튼을 공개하지 않으므로, 설정창 제목 줄은
/// 드래그가 시작된 패스에 다른 버튼(오른쪽·가운데·추가 버튼)이 하나라도 눌려 있으면 이동하지 않는다.
fn only_primary_down(ui: &egui::Ui) -> bool {
    use egui::PointerButton as B;
    ui.input(|i| {
        i.pointer.button_down(B::Primary)
            && [B::Secondary, B::Middle, B::Extra1, B::Extra2]
                .into_iter()
                .all(|b| !i.pointer.button_down(b))
    })
}

/// DE 가변 버튼 클러스터를 측면에 그리고, 차지한 strip 폭(logical px)을 반환한다.
/// 클릭은 `actions` 로, 버튼 hover 는 `hovered` 로 보고한다(OR 누적 — 호출부가
/// 매 프레임 `false` 로 초기화한 값을 넘긴다).
fn draw_window_buttons(
    ui: &egui::Ui,
    rect: egui::Rect,
    props: &TitlebarProps,
    controls: &TitlebarControls,
    actions: &mut Vec<TitlebarAction>,
    hovered: &mut bool,
    close_rect: &mut Option<egui::Rect>,
) -> f32 {
    let th = props.theme;
    let d = th.window_button_size.value(); // 원형 버튼 지름
    let edge_pad = th.spacing_sm.value(); // 측면 끝 여백
    let gap = th.spacing_xs.value(); // 버튼 간 간격
    let n = controls.buttons.len();
    let strip_w = edge_pad * 2.0 + d * n as f32 + gap * (n.saturating_sub(1)) as f32;
    let cy = rect.center().y;

    let (mut cx, step) = match controls.side {
        ControlSide::Right => (rect.right() - edge_pad - d * 0.5, -(d + gap)),
        ControlSide::Left => (rect.left() + edge_pad + d * 0.5, d + gap),
    };

    // 오른쪽 배치에서는 마지막 버튼이 바깥쪽에 오도록 역순으로 그린다.
    let order: Vec<&WindowButton> = match controls.side {
        ControlSide::Right => controls.buttons.iter().rev().collect(),
        ControlSide::Left => controls.buttons.iter().collect(),
    };

    for (i, &&button) in order.iter().enumerate() {
        let center = egui::pos2(cx, cy);
        let btn_rect = egui::Rect::from_center_size(center, egui::vec2(d, d));
        let id = egui::Id::unique(("tasty_titlebar_btn", i, button as u8 as usize));
        let label = match button {
            WindowButton::Minimize => crate::i18n::t("titlebar.minimize"),
            WindowButton::Maximize => crate::i18n::t("titlebar.maximize"),
            WindowButton::Close => crate::i18n::t("titlebar.close"),
        };
        let is_close = matches!(button, WindowButton::Close);
        let disabled = is_close && props.close_disabled;
        let sense = if disabled {
            egui::Sense::hover()
        } else if props.keyboard_focus && !props.popup_owns_keys {
            egui::Sense::click()
        } else {
            egui::Sense::CLICK
        };
        let resp = ui.interact(btn_rect, id, sense);
        if disabled {
            // 누르기 전에 받은 포커스가 남으면 다시 켜졌을 때 Space·Enter가 버튼을 누른다.
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        let resp = if disabled {
            resp
        } else if props.keyboard_focus {
            let shown = tasty_ui_widgets::tooltip_hover_delay_elapsed(
                ui.ctx(),
                th,
                resp.id,
                resp.hovered(),
            ) || resp.has_focus();
            if shown {
                tasty_ui_widgets::Tooltip::new(label)
                    .id_source(("tasty_titlebar_btn_tooltip", resp.id))
                    .below_end(ui.ctx(), th, btn_rect)
                    .show(ui, th, btn_rect);
            }
            resp
        } else {
            resp.on_hover_text(label)
        };
        *hovered |= resp.hovered();

        if is_close {
            *close_rect = Some(btn_rect);
        }
        let (bg, fg) = if disabled {
            (None, th.state_disabled_fg())
        } else {
            button_colors(props, is_close, &resp)
        };
        if let Some(bg) = bg {
            ui.painter().circle_filled(center, d * 0.5, bg);
        }

        let stroke = egui::Stroke::new(th.border_width.value(), fg.to_egui());
        draw_button_glyph(
            ui.painter(),
            center,
            th.titlebar_window_glyph_size().value() * 0.5,
            &button,
            stroke,
        );
        if props.keyboard_focus && !disabled && resp.has_focus() {
            // 버튼 둘레에서 focus-ring-offset만큼 띄운 focus-ring-width 링. 띄움은 버튼처럼 UI 배율 밖이고 링 굵기
            // (focus_ring_width)는 배율을 받는다.
            // epaint 원 획은 반지름 바깥으로 그리므로 반지름은 링의 안쪽 변이다.
            let ring = th.focus_ring_width.value();
            let offset = th.focus_ring_offset.value();
            ui.painter().circle_stroke(
                center,
                d * 0.5 + offset,
                egui::Stroke::new(ring, th.border_focus().to_egui()),
            );
        }

        if resp.clicked() {
            actions.push(match button {
                WindowButton::Minimize => TitlebarAction::Minimize,
                WindowButton::Maximize => TitlebarAction::ToggleMaximize,
                WindowButton::Close => TitlebarAction::Close,
            });
        }

        cx += step;
    }

    strip_w
}

/// 켜진 버튼의 채움과 글리프 색.
fn button_colors(
    props: &TitlebarProps,
    is_close: bool,
    resp: &egui::Response,
) -> (
    Option<egui::Color32>,
    tasty_type_appearance::color::HexColor,
) {
    let th = props.theme;
    let pressed = resp.is_pointer_button_down_on();
    let bg = if is_close && (pressed || resp.hovered()) {
        Some(th.accent_window_close().to_egui())
    } else if pressed {
        Some(th.active_overlay.to_egui_premultiplied())
    } else if resp.hovered() {
        Some(th.hover_overlay.to_egui_premultiplied())
    } else {
        None
    };
    let fg = if is_close && resp.hovered() {
        th.text_on_window_close()
    } else if props.active {
        th.titlebar_fg()
    } else {
        th.titlebar_fg_inactive()
    };
    (bg, fg)
}

/// 버튼 글리프(min=가로선, max=사각형, close=×)를 중심 기준으로 그린다. `g`는 중심에서 각 변까지의 거리로
/// titlebar-window-glyph-size의 절반이다.
fn draw_button_glyph(
    painter: &egui::Painter,
    center: egui::Pos2,
    g: f32,
    button: &WindowButton,
    stroke: egui::Stroke,
) {
    match button {
        WindowButton::Minimize => {
            painter.line_segment(
                [
                    egui::pos2(center.x - g, center.y),
                    egui::pos2(center.x + g, center.y),
                ],
                stroke,
            );
        }
        WindowButton::Maximize => {
            let r = egui::Rect::from_center_size(center, egui::vec2(g * 2.0, g * 2.0));
            painter.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Inside);
        }
        WindowButton::Close => {
            painter.line_segment(
                [
                    egui::pos2(center.x - g, center.y - g),
                    egui::pos2(center.x + g, center.y + g),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x - g, center.y + g),
                    egui::pos2(center.x + g, center.y - g),
                ],
                stroke,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `props` 타이틀바만 그린 패스를 12번 돌리며 첫 패스 뒤마다 Tab을 넣고, 패스마다 egui 포커스를 모은다.
    fn focus_per_tab(props: &TitlebarProps) -> Vec<Option<egui::Id>> {
        let ctx = tasty_egui_theme::new_context();
        (0..12)
            .map(|k| {
                let events = if k == 0 {
                    Vec::new()
                } else {
                    vec![egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::default(),
                    }]
                };
                ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 400.0),
                        )),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        drop(draw_titlebar_view(ctx, props));
                    },
                )
                .textures_delta
                .clear();
                ctx.memory(|m| m.focused())
            })
            .collect()
    }

    /// 메인 창 타이틀바(keyboard_focus 거짓)는 키보드 정지점이 아니다. 드래그 영역과 창 버튼이 모두 그려진 줄에 Tab을
    /// 여러 번 넣어도 egui 포커스가 생기지 않는다. 키 입력은 터미널로 간다.
    #[test]
    fn tab_never_stops_on_the_main_window_titlebar() {
        let theme = tasty_themes::mocha_fallback();
        let props = TitlebarProps {
            theme: &theme,
            active: true,
            title: None,
            close_disabled: false,
            height: theme.titlebar_height.value(),
            left_inset: 0.0,
            controls: Some(TitlebarControls {
                buttons: vec![
                    WindowButton::Minimize,
                    WindowButton::Maximize,
                    WindowButton::Close,
                ],
                side: ControlSide::Right,
            }),
            maximized: false,
            keyboard_focus: false,
            primary_drag_only: false,
            popup_owns_keys: false,
        };
        for (k, focused) in focus_per_tab(&props).into_iter().enumerate() {
            assert_eq!(focused, None, "pass {k}");
        }
    }

    /// 설정창 타이틀바(keyboard_focus 참, 닫기 버튼 하나)에서 Tab이 멈추는 곳은 닫기 버튼뿐이다. 링이 없는 드래그
    /// 영역에는 멈추지 않는다(정본 settings-titlebar-linux). 설정창 제목 줄은 Linux에만 있다.
    #[cfg(target_os = "linux")]
    #[test]
    fn tab_stops_only_on_the_settings_titlebar_close_button() {
        let theme = tasty_themes::mocha_fallback();
        let props = TitlebarProps {
            theme: &theme,
            active: true,
            title: None,
            close_disabled: false,
            height: theme.titlebar_height.value(),
            left_inset: 0.0,
            controls: Some(super::super::close_only_controls()),
            maximized: false,
            keyboard_focus: true,
            primary_drag_only: true,
            popup_owns_keys: false,
        };
        let stops = focus_per_tab(&props);
        let drag = egui::Id::unique(DRAG_AREA_ID);
        assert!(!stops.contains(&Some(drag)), "{stops:?}");
        // 정지점이 하나뿐이면 egui Tab은 그 버튼과 포커스 없음을 번갈아 오간다.
        let held: Vec<_> = stops.iter().flatten().collect();
        assert!(!held.is_empty(), "Tab reaches the close button: {stops:?}");
        assert!(
            held.windows(2).all(|w| w[0] == w[1]),
            "one stop only: {stops:?}"
        );
    }

    /// `props` 타이틀바를 폭 `width`인 화면에 `events`마다 한 패스씩 그리고 (보고한 동작, 마지막 패스의 도형)을 돌려준다.
    #[cfg(target_os = "linux")]
    fn draw_passes(
        props: &TitlebarProps,
        width: f32,
        events: Vec<Vec<egui::Event>>,
    ) -> (Vec<TitlebarAction>, Vec<egui::epaint::ClippedShape>) {
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        let mut shapes = Vec::new();
        for events in events {
            let mut out = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 400.0),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ctx| actions.extend(draw_titlebar_view(ctx, props).actions),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        (actions, shapes)
    }

    #[cfg(target_os = "linux")]
    fn wizard_props<'a>(
        theme: &'a Theme,
        title: &'a str,
        close_disabled: bool,
    ) -> TitlebarProps<'a> {
        TitlebarProps {
            theme,
            active: true,
            title: Some(title),
            close_disabled,
            height: theme.titlebar_height.value(),
            left_inset: 0.0,
            controls: Some(super::super::close_only_controls()),
            maximized: false,
            keyboard_focus: true,
            primary_drag_only: true,
            popup_owns_keys: false,
        }
    }

    /// Given 이름이 있는 제목 줄, Then 이름은 창 너비의 가운데에 있고, When 창이 이름보다 좁으면 Then 말줄임하며 닫기
    /// 버튼과 겹치지 않는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_title_is_centered_in_the_window_and_elided() {
        let theme = tasty_themes::mocha_fallback();
        let props = wizard_props(&theme, "Tasty setup wizard", false);
        let title = |width: f32| {
            let (_, shapes) = draw_passes(&props, width, vec![Vec::new()]);
            shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some((t.pos.x, t.galley.size().x, t.galley.elided)),
                    _ => None,
                })
                .expect("the title is drawn")
        };
        let (x, w, elided) = title(600.0);
        assert!((x + w * 0.5 - 300.0).abs() < 1.0, "x {x} width {w}");
        assert!(!elided);
        let (x, w, elided) = title(120.0);
        assert!(elided);
        let strip = theme.spacing_sm.value() * 2.0 + theme.window_button_size.value();
        assert!(x >= strip && x + w <= 120.0 - strip, "x {x} width {w}");
    }

    /// Given 닫기 버튼, When 누르거나 포커스를 주고 Space를 누르면 Then 닫기를 보고하고, When 비활성이면 Then 두 입력
    /// 모두 아무 일도 하지 않는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_disabled_close_button_takes_no_click_and_no_key() {
        let theme = tasty_themes::mocha_fallback();
        let d = theme.window_button_size.value();
        let at = egui::pos2(
            600.0 - theme.spacing_sm.value() - d * 0.5,
            theme.titlebar_height.value() * 0.5,
        );
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        };
        let click = || {
            vec![
                Vec::new(),
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
            ]
        };
        let keys = || {
            vec![
                Vec::new(),
                vec![key(egui::Key::Tab, true)],
                vec![key(egui::Key::Space, true)],
                vec![key(egui::Key::Space, false)],
            ]
        };
        let on = wizard_props(&theme, "t", false);
        let off = wizard_props(&theme, "t", true);
        assert_eq!(draw_passes(&on, 600.0, click()).0, [TitlebarAction::Close]);
        assert_eq!(draw_passes(&on, 600.0, keys()).0, [TitlebarAction::Close]);
        assert_eq!(draw_passes(&off, 600.0, click()).0, []);
        assert_eq!(draw_passes(&off, 600.0, keys()).0, []);
    }
}
