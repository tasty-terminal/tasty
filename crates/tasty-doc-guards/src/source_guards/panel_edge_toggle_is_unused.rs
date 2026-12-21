//! 패널 경계를 더블 클릭해 접고 펴는 egui 동작을 쓰지 않는다.
//!
//! egui `Panel` 은 `show_collapsible`·`show_switched` 로 열 때만 경계의 더블 클릭을 접기로 읽는다. Tasty 의 패널은
//! 접는 방법을 스스로 가지므로 `show` 로 연다. 메서드 이름만 보므로 이름을 바꿔 감싼 함수는 찾지 못한다.

use crate::source_text::mask_non_code;

const TOGGLING: [&str; 2] = ["show_collapsible", "show_switched"];

fn toggling_calls(source: &str) -> Vec<usize> {
    mask_non_code(source)
        .lines()
        .enumerate()
        .filter(|(_, line)| TOGGLING.iter().any(|name| line.contains(name)))
        .map(|(at, _)| at + 1)
        .collect()
}

#[test]
fn no_panel_opens_with_the_edge_double_click_toggle() {
    let hits: Vec<String> = super::rust_sources()
        .into_iter()
        .flat_map(|(path, text)| {
            toggling_calls(&text)
                .into_iter()
                .map(move |line| format!("{}:{line}", path.display()))
        })
        .collect();
    assert!(
        hits.is_empty(),
        "경계를 더블 클릭하면 접히는 패널이다. `Panel::show` 로 연다:\n{}",
        hits.join("\n")
    );
}

#[test]
fn both_entries_are_found_and_text_about_them_is_not() {
    let call = "Panel::left(id)\n    .show_collapsible(ui, &mut open, |ui| {});\n\
                Panel::show_switched(ui, &mut open, a, b, |ui, x| {});";
    assert_eq!(toggling_calls(call), [2, 3]);
    let fine =
        "// .show_collapsible(\nlet s = \"show_switched\";\nPanel::left(id).show(ui, |ui| {});";
    assert!(toggling_calls(fine).is_empty());
}
