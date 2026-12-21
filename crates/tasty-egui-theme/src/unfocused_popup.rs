//! 팝오버 Area 를 Tab 이동 대상에서 뺀 `popup_below_widget` 판. 팝오버 키(Escape)를 읽는 이 크레이트의 유일한
//! 자리라 따로 둔다.

/// `egui::popup_below_widget` 과 같은 자리·틀·닫기 규칙으로 팝오버를 열되, 팝오버 Area 자체는 Tab 이동 대상에서
/// 뺀다(egui 는 interactable Area 에 `Sense::click()` 을 주어 Area 가 한 칸의 포커스를 받는다). 안의 위젯은 버튼 바로
/// 뒤의 Tab 순서에 그대로 든다. egui 판과 달리 부모 레이어의 열린 팝업 목록에는 올리지 않는다(egui 내부 상태라
/// 바깥에서 쓸 수 없다). 그 목록은 같은 레이어의 tooltip 을 숨기는 데만 쓰이므로, 열린 동안 tooltip 을 숨기려면
/// 호출부가 그 레이어의 모든 위젯에서 `popup_id` 가 열렸으면 hover text 를 붙이지 않는다. 포트 창은 머리 세 버튼,
/// 본문 별 두 칸(즐겨찾기 행·표), PID Tag, 말줄임 두 자리(즐겨찾기 상세·프로세스 이름)다. egui 가 스스로 붙이는
/// tooltip(잘린 `Label` 의 전체 글자 등)도 호출부가 끄고 같은 판정을 거쳐 다시 붙여야 한다. 본문도 같은 id 를 읽도록
/// 호출부가 id 를 레이어로 정한다. Esc 로 닫으면 포커스를 버튼으로 돌린다(egui
/// 는 Esc 에 포커스를 비운다). 메뉴 틀은 [`crate::with_popover_frame`] 클로저 안에서 불러야 입는다.
pub fn popup_below_widget_unfocused<R>(
    parent_ui: &egui::Ui,
    popup_id: egui::Id,
    widget_response: &egui::Response,
    close_behavior: egui::PopupCloseBehavior,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    if !egui::Popup::is_id_open(parent_ui.ctx(), popup_id) {
        return None;
    }
    // egui는 이번 pass에 다시 열리지 않은 팝업을 pass 끝에 닫는다.
    egui::Popup::open_id(parent_ui.ctx(), popup_id);
    let mut pos = widget_response.rect.left_bottom();
    if let Some(to_global) = parent_ui
        .ctx()
        .layer_transform_to_global(parent_ui.layer_id())
    {
        pos = to_global * pos;
    }
    let frame = egui::Frame::popup(parent_ui.style());
    let inner_width = (widget_response.rect.width() - frame.total_margin().sum().x).max(0.0);
    let response = egui::Area::new(popup_id)
        .kind(egui::UiKind::Popup)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .default_width(inner_width)
        .pivot(egui::Align2::LEFT_TOP)
        // 누름은 받아 앞으로 올리되 포커스는 받지 않는다.
        .sense(egui::Sense::CLICK)
        .show(parent_ui.ctx(), |ui| {
            frame
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                        ui.set_min_width(inner_width);
                        add_contents(ui)
                    })
                    .inner
                })
                .inner
        });
    let should_close = match close_behavior {
        egui::PopupCloseBehavior::CloseOnClick => widget_response.clicked_elsewhere(),
        egui::PopupCloseBehavior::CloseOnClickOutside => {
            widget_response.clicked_elsewhere() && response.response.clicked_elsewhere()
        }
        egui::PopupCloseBehavior::IgnoreClicks => false,
    };
    let escape = parent_ui.input(|i| i.key_pressed(egui::Key::Escape));
    if escape || should_close {
        egui::Popup::close_id(parent_ui.ctx(), popup_id);
    }
    if escape {
        widget_response.request_focus();
    }
    Some(response.inner)
}

/// egui 0.31 의 `popup_below_widget` 과 같은 자리·틀·닫기 규칙. 0.37 의 `Popup` 으로 감싸지 않는 이유는 닫기 규칙이다.
/// `Popup` 은 버튼을 누른 것도 바깥 누름으로 보아 닫으므로, 그린 뒤에 여닫는 호출부에서 다시 열린다. 부모 레이어의 열린
/// 팝업 목록에는 올려 같은 레이어의 tooltip 을 숨긴다.
pub fn popup_below_widget<R>(
    parent_ui: &egui::Ui,
    popup_id: egui::Id,
    widget_response: &egui::Response,
    close_behavior: egui::PopupCloseBehavior,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    if !egui::Popup::is_id_open(parent_ui.ctx(), popup_id) {
        return None;
    }
    keep_open_in_layer(parent_ui, popup_id);
    let mut pos = widget_response.rect.left_bottom();
    if let Some(to_global) = parent_ui
        .ctx()
        .layer_transform_to_global(parent_ui.layer_id())
    {
        pos = to_global * pos;
    }
    let frame = egui::Frame::popup(parent_ui.style());
    let inner_width = (widget_response.rect.width() - frame.total_margin().sum().x).max(0.0);
    let response = egui::Area::new(popup_id)
        .kind(egui::UiKind::Popup)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .default_width(inner_width)
        .pivot(egui::Align2::LEFT_TOP)
        .show(parent_ui.ctx(), |ui| {
            frame
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                        ui.set_min_width(inner_width);
                        add_contents(ui)
                    })
                    .inner
                })
                .inner
        });
    let should_close = match close_behavior {
        egui::PopupCloseBehavior::CloseOnClick => widget_response.clicked_elsewhere(),
        egui::PopupCloseBehavior::CloseOnClickOutside => {
            widget_response.clicked_elsewhere() && response.response.clicked_elsewhere()
        }
        egui::PopupCloseBehavior::IgnoreClicks => false,
    };
    if parent_ui.input(|i| i.key_pressed(egui::Key::Escape)) || should_close {
        egui::Popup::close_id(parent_ui.ctx(), popup_id);
    }
    Some(response.inner)
}

/// 이번 pass 에도 팝업을 열어 두고 부모 레이어의 열린 팝업 목록에 올린다. 두 값 모두 egui 안에 있어 `Popup::show` 로만
/// 바꿀 수 있다. 이 팝업에는 기억한 포인터 자리가 없으므로 `PointerFixed` 는 자리를 얻지 못하고, `show` 는 두 값을
/// 바꾼 뒤 아무것도 그리지 않고 끝난다.
fn keep_open_in_layer(parent_ui: &egui::Ui, popup_id: egui::Id) {
    let shown = egui::Popup::new(
        popup_id,
        parent_ui.ctx().clone(),
        egui::PopupAnchor::PointerFixed,
        parent_ui.layer_id(),
    )
    .open_memory(None)
    .show(|_| ());
    debug_assert!(
        shown.is_none(),
        "the popup was opened at a pointer position"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Id, PopupCloseBehavior, Pos2, RawInput, Rect, pos2, vec2};

    struct Scene {
        ctx: egui::Context,
        time: f64,
        button: Pos2,
        hint: Pos2,
    }

    const POPUP: &str = "popup_below_widget_test";

    impl Scene {
        fn new() -> Self {
            let ctx = crate::new_context();
            let mut scene = Self {
                ctx,
                time: 0.0,
                button: Pos2::ZERO,
                hint: Pos2::ZERO,
            };
            scene.pass(vec![]);
            scene
        }

        fn open(&self) -> bool {
            egui::Popup::is_id_open(&self.ctx, Id::unique(POPUP))
        }

        /// 버튼은 팝업을 그린 뒤에 여닫는다. 툴팁이 그려졌는지 돌려준다.
        fn pass(&mut self, events: Vec<Event>) -> bool {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let id = Id::unique(POPUP);
            let (mut button, mut hint) = (Pos2::ZERO, Pos2::ZERO);
            let mut out = self.ctx.run_pass(input, |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let toggle = ui.button("toggle");
                        button = toggle.rect.center();
                        popup_below_widget(
                            ui,
                            id,
                            &toggle,
                            PopupCloseBehavior::CloseOnClickOutside,
                            |ui| ui.label("body"),
                        );
                        if toggle.clicked() {
                            egui::Popup::toggle_id(ui.ctx(), id);
                        }
                        ui.allocate_space(vec2(1.0, 200.0));
                        let hovered = ui.button("hint").on_hover_text("tooltip text");
                        hint = hovered.rect.center();
                    });
                });
            });
            out.textures_delta.clear();
            (self.button, self.hint) = (button, hint);
            out.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "tooltip text"),
            )
        }

        fn click(&mut self, at: Pos2) {
            for pressed in [true, false] {
                self.pass(vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        }
    }

    #[test]
    fn the_button_closes_its_popup_and_a_click_outside_does_too() {
        let mut s = Scene::new();
        let button = s.button;
        s.click(button);
        for _ in 0..3 {
            s.pass(vec![]);
            assert!(s.open(), "it stays open without being opened again");
        }
        s.click(button);
        s.pass(vec![]);
        assert!(!s.open(), "the button closes it");
        s.click(button);
        assert!(s.open());
        s.click(pos2(550.0, 380.0));
        assert!(!s.open(), "a click elsewhere closes it");
    }

    #[test]
    fn a_tooltip_of_the_same_layer_waits_until_the_popup_closes() {
        let mut s = Scene::new();
        let (button, hint) = (s.button, s.hint);
        // 포인터가 멈춘 뒤 툴팁이 뜰 만큼 기다린다.
        let hover = |s: &mut Scene| {
            s.pass(vec![Event::PointerMoved(hint)]);
            (0..20).any(|_| s.pass(vec![]))
        };
        assert!(hover(&mut s), "the tooltip shows without a popup");
        s.click(button);
        assert!(s.open());
        assert!(!hover(&mut s), "the open popup hides it");
        egui::Popup::close_all(&s.ctx);
        s.pass(vec![]);
        assert!(hover(&mut s));
    }
}
