//! 도구 메뉴와 직접 그리는 우클릭 메뉴에 같은 항목을 주고, 같은 키와 포인터 입력에 같은 행이 활성이 되고
//! 같은 항목이 골라지는지 비교한다. 활성 행은 화면에 그린 `surface-active` 채움으로 읽는다.

use super::menus::menu_test_support::{AT, Ev, KINDS, Kind, Window};

const TOOLS: [&str; 2] = ["Parity tool one", "Parity tool two"];

/// 입력 하나.
#[derive(Clone, Copy, Debug)]
enum Step {
    Wait,
    Key(egui::Key, egui::Modifiers),
    /// 이 번호의 행 위로 포인터를 옮긴다.
    Point(usize),
    Click(usize),
}

const fn key(key: egui::Key) -> Step {
    Step::Key(key, egui::Modifiers::NONE)
}

/// 도구 메뉴가 그리는 라벨 전체. 두 메뉴에 같은 목록을 준다.
fn labels() -> Vec<String> {
    let window = Window::opened(Kind::Tools, &TOOLS);
    window.rows().into_iter().map(|(label, _)| label).collect()
}

/// 메뉴를 열고 입력을 차례로 준다. 입력마다 활성 행을, 끝에 고른 항목을 돌려준다. 메뉴는 첫 행이 이미 있는
/// 포인터 아래에 오도록 연다.
fn drive(kind: Kind, labels: &[String], steps: &[Step]) -> (Vec<Option<String>>, Option<String>) {
    let mut w = Window::new(&TOOLS);
    w.point(AT + egui::vec2(40.0, 18.0));
    w.open(kind);
    w.passes(11);
    let drawn: Vec<String> = w.rows().into_iter().map(|(label, _)| label).collect();
    assert_eq!(drawn, labels, "{kind:?} draws the same rows");
    w.watch();
    let mut trace = Vec::new();
    for step in steps {
        let center = |i: usize| w.rows()[i].1.center();
        match *step {
            Step::Wait => {}
            Step::Key(key, modifiers) => w.run([Ev::Key(key, modifiers)]),
            Step::Point(i) => w.point(center(i)),
            Step::Click(i) => {
                let pos = center(i);
                w.point(pos);
                w.run([Ev::Press(pos)]);
                w.run([Ev::Release(pos)]);
            }
        }
        // 입력을 처리한 다음 패스의 그림에서 활성 행을 읽는다.
        w.pass();
        trace.push(w.active());
        assert!(
            w.disturbed(None).is_none(),
            "{kind:?} {step:?} reached a widget behind the menu: {:?}",
            w.disturbed(None)
        );
    }
    (trace, w.chosen(kind).pop())
}

/// 단계마다 (입력, 그 뒤 활성 행 번호)를 두 메뉴에서 확인한다. 실패하면 두 메뉴의 결과를 함께 보인다.
fn check(script: &[(Step, Option<usize>)], expected_choice: Option<usize>) {
    let labels = labels();
    assert!(labels.len() > 5, "{labels:?}");
    let steps: Vec<Step> = script.iter().map(|(step, _)| *step).collect();
    let name = |row: Option<usize>| row.map(|i| labels[i].clone());
    let expected = (
        script.iter().map(|(_, row)| name(*row)).collect::<Vec<_>>(),
        name(expected_choice),
    );
    let [tools, fallback] = KINDS.map(|kind| drive(kind, &labels, &steps));
    assert!(
        tools == expected && fallback == expected,
        "steps {steps:?}\nexpected {expected:?}\ntools    {tools:?}\nfallback {fallback:?}"
    );
}

fn last() -> usize {
    labels().len() - 1
}

#[test]
fn a_menu_opened_under_the_pointer_marks_no_row_in_either_menu() {
    check(&[(Step::Wait, None)], None);
}

#[test]
fn the_arrow_keys_wrap_at_both_ends_in_both_menus() {
    let last = last();
    check(
        &[
            (key(egui::Key::ArrowDown), Some(0)),
            (key(egui::Key::ArrowUp), Some(last)),
            (key(egui::Key::ArrowDown), Some(0)),
            (key(egui::Key::ArrowDown), Some(1)),
        ],
        None,
    );
}

#[test]
fn tab_and_shift_tab_move_the_mark_in_both_menus() {
    let last = last();
    let back = Step::Key(egui::Key::Tab, egui::Modifiers::SHIFT);
    check(
        &[
            (key(egui::Key::Tab), Some(0)),
            (key(egui::Key::Tab), Some(1)),
            (back, Some(0)),
            (back, Some(last)),
            (key(egui::Key::Tab), Some(0)),
        ],
        None,
    );
}

#[test]
fn the_mark_follows_the_pointer_and_then_the_keys_in_both_menus() {
    check(
        &[
            (key(egui::Key::ArrowDown), Some(0)),
            (Step::Point(3), Some(3)),
            (key(egui::Key::ArrowDown), Some(4)),
            (Step::Wait, Some(4)),
            (Step::Point(2), Some(2)),
        ],
        None,
    );
}

#[test]
fn enter_and_a_click_choose_the_same_item_in_both_menus() {
    let last = last();
    check(
        &[
            (key(egui::Key::ArrowUp), Some(last)),
            (key(egui::Key::ArrowUp), Some(last - 1)),
            (key(egui::Key::Enter), None),
        ],
        Some(last - 1),
    );
    check(&[(Step::Click(last), None)], Some(last));
}
