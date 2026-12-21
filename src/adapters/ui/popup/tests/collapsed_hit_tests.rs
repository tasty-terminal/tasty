//! 접힌 팝업이 보이는 크기를 바꾸는 순간의 클릭과, 잘린 보기 버튼의 툴팁.

use super::*;

struct Rig {
    mgr: PopupManager,
    iid: PopupInstanceId,
    ctx: egui::Context,
    time: f64,
    /// 창 전체를 덮는 클릭 위젯을 팝업 아래에 둔다.
    below: bool,
    /// 마지막 프레임이 그린 것.
    shapes: Vec<egui::epaint::ClippedShape>,
}

impl Rig {
    fn new(focused: bool) -> Self {
        let mut mgr = manager(false, false);
        let mut request = OpenRequest::new(POP, PopupScope::Surface(L));
        if focused {
            request = request.focused();
        }
        let iid = mgr.open_request(&request, true).unwrap();
        Self {
            mgr,
            iid,
            ctx: tasty_egui_theme::new_context(),
            time: 0.0,
            below: true,
            shapes: Vec::new(),
        }
    }

    /// 크기가 `l`인 왼쪽 surface로 한 프레임 그린다. 창 전체를 덮는 아래 위젯이 눌렸는지와 egui가 바로 다음 프레임을
    /// 요청했는지를 돌려준다.
    fn frame(&mut self, l: egui::Vec2, events: Vec<egui::Event>) -> (bool, bool) {
        let mut layout = layout(800.0 - l.x);
        layout.surface_rects[0].1 = egui::Rect::from_min_size(egui::Pos2::ZERO, l);
        self.time += 0.05;
        let raw = egui::RawInput {
            screen_rect: Some(screen()),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut clicked = false;
        let mut out = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    if self.below {
                        clicked |= ui
                            .interact(screen(), egui::Id::unique("below"), egui::Sense::click())
                            .clicked();
                    }
                })
            });
            self.mgr.draw(ctx, &mut |_, _| {}, Some(&layout), &[]);
        });
        out.textures_delta.clear();
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        self.shapes = out.shapes;
        (clicked, delay.is_zero())
    }

    fn frames(&mut self, l: egui::Vec2, count: usize) {
        for _ in 0..count {
            self.frame(l, vec![]);
        }
    }

    fn icon(&self) -> egui::Rect {
        let frame = self.mgr.instance(self.iid).unwrap().collapsed_frame();
        frame.expect("collapsed").rect
    }

    fn tooltips(&self) -> Vec<egui::Rect> {
        let layers = self.ctx.memory(|m| m.areas().visible_layer_ids());
        layers
            .iter()
            .filter(|layer| layer.order == egui::Order::Tooltip)
            .filter_map(|layer| egui::AreaState::load(&self.ctx, layer.id))
            .map(|state| state.rect())
            .collect()
    }
}

/// Given 접힌 팝업이 잘려 보이는 surface, When 폭이 바뀐 그림이 한 번 나온 바로 다음에 누르면, Then 그 그림에서 보이는
/// 자리만 팝업이 받고 잘린 자리는 아래 위젯이 받는다. 전부 가려졌다가 다시 보여도 같다. 이어서 가만히 두면 egui가
/// 쉬지 않고 다시 그리기를 요청하지 않는다.
#[test]
fn a_press_right_after_a_resize_follows_the_part_shown_by_that_frame() {
    let cut = egui::pos2(30.0, 300.0);
    // 폭 40에서만 보이는, 버튼 바깥의 프레임 여백.
    let edge = egui::pos2(30.0, 283.0);
    let cases: [(&[f32], egui::Pos2, (bool, bool)); 7] = [
        (&[40.0, 20.0], cut, (true, false)),
        (&[40.0, 20.0], edge, (true, false)),
        (&[40.0, 0.0], cut, (true, false)),
        (&[40.0, 0.0, 20.0], cut, (true, false)),
        (&[0.0, 20.0], cut, (true, false)),
        (&[20.0, 40.0], edge, (false, false)),
        (&[20.0, 40.0], cut, (false, true)),
    ];
    let mut got = Vec::new();
    for (widths, at, _) in cases {
        let mut rig = Rig::new(false);
        let size = |w| egui::vec2(w, 600.0);
        let (last, before) = widths.split_last().unwrap();
        for w in before {
            rig.frames(size(*w), 4);
        }
        let events = click(at);
        rig.frame(size(*last), vec![events[0].clone()]);
        let icon = rig.icon();
        assert!(icon.contains(at) && icon.min.x < 20.0, "{icon:?}");
        let (pressed, _) = rig.frame(size(*last), vec![events[1].clone()]);
        let (released, _) = rig.frame(size(*last), vec![events[2].clone()]);
        let expanded = rig.mgr.instance(rig.iid).unwrap().expanded();
        rig.frames(size(*last), 20);
        let (_, again) = rig.frame(size(*last), vec![]);
        got.push((widths, at, (pressed || released, expanded), again));
    }
    assert_eq!(got, cases.map(|(w, at, want)| (w, at, want, false)));
}

/// Given 오른쪽이 잘린 보기 버튼의 보이는 부분에 포인터를 올려 연 툴팁, When 포인터를 버튼의 잘린 부분으로 옮기면,
/// Then 툴팁이 닫힌다.
#[test]
fn the_tooltip_closes_when_the_pointer_moves_to_the_cut_off_part_of_the_button() {
    let mut rig = Rig::new(false);
    let size = egui::vec2(20.0, 600.0);
    rig.frames(size, 4);
    rig.frame(
        size,
        vec![egui::Event::PointerMoved(egui::pos2(17.0, 300.0))],
    );
    rig.frames(size, 30);
    assert_eq!(rig.tooltips().len(), 1, "over the shown part");
    rig.frame(
        size,
        vec![egui::Event::PointerMoved(egui::pos2(30.0, 300.0))],
    );
    rig.frames(size, 10);
    assert!(rig.icon().contains(egui::pos2(30.0, 300.0)));
    assert_eq!(rig.tooltips(), [], "over the cut off part");
}

/// Given 아래쪽이 잘린 보기 버튼, When 툴팁이 뜨면(포인터 hover, 키 포커스), Then 잘린 버튼의 아래 끝이 아니라 보이는
/// 부분의 아래 끝에 붙는다.
#[test]
fn the_tooltip_is_placed_by_the_shown_part_of_the_button() {
    let size = egui::vec2(200.0, 20.0);
    let gaps = [false, true].map(|focused| {
        let mut rig = Rig::new(focused);
        rig.frames(size, 4);
        let at = egui::pos2(rig.icon().center().x, 17.0);
        if !focused {
            rig.frame(size, vec![egui::Event::PointerMoved(at)]);
        }
        rig.frames(size, 30);
        let tips = rig.tooltips();
        assert_eq!(tips.len(), 1, "focused {focused}");
        tips[0].min.y - size.y
    });
    // 버튼 전체의 아래 끝은 보이는 끝보다 20px 넘게 아래에 있다.
    assert!(gaps.iter().all(|gap| (0.0..20.0).contains(gap)), "{gaps:?}");
}

/// Given 잘린 보기 버튼 아래에 클릭 위젯이 없고 보이는 부분에 포인터를 올려 연 툴팁, When egui가 가까운 위젯을 골라 주는
/// 거리 안에서 잘린 변 바로 바깥으로 옮기면, Then 툴팁이 닫히고 버튼이 호버 모양을 잃는다.
#[test]
fn just_outside_the_cut_the_button_is_not_hovered() {
    let cases = [
        (egui::vec2(20.0, 600.0), [17.0, 300.0], [21.0, 300.0]),
        (egui::vec2(200.0, 20.0), [100.0, 17.0], [100.0, 21.0]),
    ];
    let mut got = Vec::new();
    for (size, shown, outside) in cases {
        let mut rig = Rig::new(false);
        rig.below = false;
        let mut at = |pos: [f32; 2], count| {
            rig.frame(size, vec![egui::Event::PointerMoved(pos.into())]);
            rig.frames(size, count);
            (rig.tooltips().len(), rig.shapes.clone())
        };
        let (_, rest) = at([700.0, 500.0], 4);
        let (_, hovered) = at(shown, 2);
        assert!(hovered != rest, "the shown part shows the hover, {size:?}");
        let (open, _) = at(shown, 30);
        let (left, outside) = at(outside, 10);
        got.push((open, left, outside == rest));
    }
    assert_eq!(got, [(1, 0, true); 2], "(열린 툴팁, 남은 툴팁, 쉬는 모양)");
}

/// Given 잘린 보기 버튼 아래에 클릭 위젯이 없을 때, When 왼쪽 버튼을 누르고 떼면, Then 누른 자리와 뗀 자리가 모두
/// 보이는 부분일 때만 펼쳐진다.
#[test]
fn a_cut_button_expands_only_when_pressed_and_released_on_its_shown_part() {
    let narrow = egui::vec2(20.0, 600.0);
    let low = egui::vec2(200.0, 20.0);
    let cases = [
        (narrow, [17.0, 300.0], [17.0, 300.0], true),
        (narrow, [21.0, 300.0], [21.0, 300.0], false),
        (narrow, [17.0, 300.0], [21.0, 300.0], false),
        (narrow, [21.0, 300.0], [17.0, 300.0], false),
        (low, [100.0, 17.0], [100.0, 17.0], true),
        (low, [100.0, 21.0], [100.0, 21.0], false),
        (low, [100.0, 17.0], [100.0, 21.0], false),
        (low, [100.0, 21.0], [100.0, 17.0], false),
    ];
    let mut got = Vec::new();
    for (size, press, release, _) in cases {
        let mut rig = Rig::new(false);
        rig.below = false;
        rig.frames(size, 4);
        let (down, up) = (click(press.into()), click(release.into()));
        for event in [&down[0], &down[1], &up[0], &up[2]] {
            rig.frame(size, vec![event.clone()]);
        }
        rig.frame(size, vec![]);
        let expanded = rig.mgr.instance(rig.iid).unwrap().expanded();
        got.push((size, press, release, expanded));
    }
    assert_eq!(got, cases);
}

/// Given 잘린 보기 버튼 아래에 클릭 위젯이 없을 때, When 누름·뗌·이동이 한 프레임에 함께 들어오면, Then 클릭은 왼쪽
/// 버튼의 누름과 그 짝인 뗌의 자리로만 정해진다. 뗀 뒤의 이동과 새 누름은 앞 클릭을 바꾸지 않는다.
#[test]
fn a_click_is_judged_by_its_own_press_and_release_within_one_frame() {
    let (press, release) = (1, 2);
    let button = |at: egui::Pos2, step: usize| click(at)[step].clone();
    let to = egui::Event::PointerMoved;
    let mut got = Vec::new();
    let mut want = Vec::new();
    for (side, size, i, o) in [
        ("right", [20.0, 600.0], [17.0, 300.0], [21.0, 300.0]),
        ("bottom", [200.0, 20.0], [100.0, 17.0], [100.0, 21.0]),
    ] {
        let (i, o) = (egui::Pos2::from(i), egui::Pos2::from(o));
        let cases = [
            (
                "press in | release in, move out",
                vec![vec![button(i, press)], vec![button(i, release), to(o)]],
                true,
            ),
            (
                "press in | release out, move in",
                vec![vec![button(i, press)], vec![button(o, release), to(i)]],
                false,
            ),
            (
                "press in | release in, press out",
                vec![
                    vec![button(i, press)],
                    vec![button(i, release), button(o, press)],
                ],
                true,
            ),
            (
                "press out | release out, press in",
                vec![
                    vec![button(o, press)],
                    vec![button(o, release), button(i, press)],
                ],
                false,
            ),
            (
                "press in, release in",
                vec![vec![button(i, press), button(i, release)]],
                true,
            ),
            (
                "press in, release in, move out",
                vec![vec![button(i, press), button(i, release), to(o)]],
                true,
            ),
            (
                "press in, release out",
                vec![vec![button(i, press), button(o, release)]],
                false,
            ),
            (
                "press out, release in",
                vec![vec![button(o, press), button(i, release)]],
                false,
            ),
            (
                "press out, release out, move in",
                vec![vec![button(o, press), button(o, release), to(i)]],
                false,
            ),
            (
                "press in, release in, press out",
                vec![vec![button(i, press), button(i, release), button(o, press)]],
                true,
            ),
        ];
        for (name, frames, expected) in cases {
            let mut rig = Rig::new(false);
            rig.below = false;
            let size = size.into();
            rig.frames(size, 4);
            rig.frame(size, vec![to(i)]);
            for events in frames {
                rig.frame(size, events);
            }
            rig.frame(size, vec![]);
            let expanded = rig.mgr.instance(rig.iid).unwrap().expanded();
            got.push((side, name, expanded));
            want.push((side, name, expected));
        }
    }
    assert_eq!(got, want);
}
