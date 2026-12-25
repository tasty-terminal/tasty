//! 저장할 문서에 무엇이 들어가고, 무엇이 빠지거나 사라지는지.

use std::sync::Arc;

use super::*;
use crate::app::hub_account::tests::stored::{document, section};
use crate::test_support::TastyHomeGuard;

const HERE: [SectionKind; 2] = [SectionKind::Overlay, SectionKind::Keybindings];

fn parsed(text: &[u8]) -> Arc<Document> {
    Arc::new(Document::parse(text).expect("a document"))
}

/// 이 플랫폼에서 저장한 오버레이와 단축키, 이 앱이 모르는 섹션이 든 칸.
fn in_slot() -> Arc<Document> {
    let platform = current_platform().as_str();
    let sections = [
        section("overlay", platform, "[overlay]\ntoast_duration_ms = 1234"),
        section("keybindings", platform, "[keybindings]"),
        section("later", platform, "[later]\nword = \"KEPT-31\""),
    ];
    parsed(&document("old", &sections.concat()))
}

fn make(document: Option<Arc<Document>>, mode: HubSaveMode, sections: &[SectionKind]) -> SlotMake {
    SlotMake {
        number: 1,
        document,
        mode,
        sections: sections.to_vec(),
        device_name: Some("desk".to_owned()),
        slot_name: Some("mine".to_owned()),
    }
}

/// 단축키를 문서에 담을 수 없는 설정.
fn unwritable() -> Settings {
    let mut settings = Settings::default();
    settings.keybindings.set_field("zoom_in", "plus");
    settings
}

fn run(make: &SlotMake, settings: &Settings) -> Made {
    let _home = TastyHomeGuard::new();
    make_document(make, settings, &ShortcutOverrides::new())
}

fn ready(made: Made) -> MadeSlot {
    match made {
        Made::Ready(made) => made,
        Made::Nothing => panic!("nothing"),
        Made::Failed(words) => panic!("{words:?}"),
        Made::LeftOut(ids) => panic!("{ids:?}"),
        Made::TooLarge(size) => panic!("{size}"),
    }
}

fn names(document: &Document) -> Vec<String> {
    let target = desktop_target(current_platform());
    let listed = document.list(&target).into_iter();
    listed.map(|entry| entry.name.to_owned()).collect()
}

/// 덮어쓰기는 고르지 않은 섹션을 모르는 것까지 남기고, 새로 저장은 고른 것만 담는다. 이름은 이번 저장의 것이다.
#[test]
fn the_mode_decides_what_stays_in_the_slot() {
    for (mode, kept) in [(HubSaveMode::Overwrite, true), (HubSaveMode::New, false)] {
        let make = make(Some(in_slot()), mode, &[SectionKind::Overlay]);
        let made = ready(run(&make, &Settings::default()));
        let document = parsed(&made.bytes);
        assert!(names(&document).contains(&"overlay".to_owned()));
        assert_eq!(names(&document).contains(&"keybindings".to_owned()), kept);
        assert_eq!(document.as_str().contains("KEPT-31"), kept);
        assert!(!document.as_str().contains("1234"), "it is replaced");
        assert_eq!(document.header().slot_name.as_deref(), Some("mine"));
        assert_eq!(document.header().device_name.as_deref(), Some("desk"));
        assert!(made.left_out.is_empty() && made.losses.is_empty());
    }
}

/// 담을 수 없는 섹션은 빼고 저장한다. 새로 저장이 그 섹션을 칸에서 지우게 되면 만들지 않고 먼저 알린다.
#[test]
fn a_section_that_cannot_be_written_is_left_out() {
    let settings = unwritable();
    let left_out = ["keybindings"];
    for (slot, mode) in [
        (Some(in_slot()), HubSaveMode::Overwrite),
        (None, HubSaveMode::Overwrite),
        (None, HubSaveMode::New),
    ] {
        let has = slot.is_some();
        let made = ready(run(&make(slot, mode, &HERE), &settings));
        assert_eq!(made.left_out, left_out);
        assert_eq!(made.kept, has, "the slot keeps its own");
        assert_eq!(
            names(&parsed(&made.bytes)).contains(&"keybindings".to_owned()),
            has
        );
    }
    let made = run(&make(Some(in_slot()), HubSaveMode::New, &HERE), &settings);
    assert!(matches!(made, Made::LeftOut(ids) if ids == left_out));
    let only = make(None, HubSaveMode::New, &[SectionKind::Keybindings]);
    assert!(matches!(run(&only, &settings), Made::Nothing));
}

/// 다른 플랫폼에서 저장한 섹션은 어느 방식으로든 덮기 전에 알린다. 고르지 않은 섹션은 말하지 않는다.
#[test]
fn a_section_of_another_platform_is_told_before_it_is_replaced() {
    let other = if current_platform().as_str() == "macos" {
        "linux"
    } else {
        "macos"
    };
    let sections = [
        section("overlay", other, "[overlay]"),
        section("language", other, "[language]\nlanguage = \"ko\""),
    ];
    let old = parsed(&document("old", &sections.concat()));
    for mode in [HubSaveMode::Overwrite, HubSaveMode::New] {
        let make = make(Some(old.clone()), mode, &[SectionKind::Overlay]);
        let losses = ready(run(&make, &Settings::default())).losses;
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].section, SectionKind::Overlay);
        assert_eq!(losses[0].written_by.as_str(), other);
    }
}

/// 상한을 넘으면 만들지 않고 크기를 알린다. 남길 것이 커서 넘은 것이면 새로 저장은 된다.
#[test]
fn a_document_over_the_limit_is_not_made() {
    let platform = current_platform().as_str();
    let big = |bytes: usize| {
        let body = format!("[later]\nword = \"{}\"", "a".repeat(bytes));
        document("old", &section("later", platform, &body))
    };
    let room = MAX_DOCUMENT_BYTES - big(0).len();
    let full = parsed(&big(room));
    assert_eq!(full.as_str().len(), MAX_DOCUMENT_BYTES);
    let overlay = [SectionKind::Overlay];
    let over = make(Some(full.clone()), HubSaveMode::Overwrite, &overlay);
    let Made::TooLarge(size) = run(&over, &Settings::default()) else {
        panic!("it fits");
    };
    assert!(size > MAX_DOCUMENT_BYTES);
    ready(run(
        &make(Some(full), HubSaveMode::New, &overlay),
        &Settings::default(),
    ));
}

/// 고쳐서 담은 값은 섹션으로만 말한다. 문서의 경로는 화면에 쓰지 않는다.
#[test]
fn a_repaired_value_is_told_by_its_section() {
    let mut settings = Settings::default();
    settings.bars.left.width = "gigantic".into();
    let chosen = [SectionKind::Overlay, SectionKind::Bars];
    let made = ready(run(&make(None, HubSaveMode::Overwrite, &chosen), &settings));
    assert_eq!(made.repaired, ["bars"]);
}
