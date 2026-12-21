//! Separate process so the startup language cannot affect other tests.
#[test]
fn setup_switches_the_button_and_can_restore_the_startup_table() {
    use tasty_i18n::{current_language, init, preview_language, t};
    init("en");
    let next = t("setup.next");
    for lang in ["ko", "ja", "zh-Hans"] {
        preview_language(lang);
        assert_eq!(current_language(), lang);
        assert_ne!(next, t("setup.next"));
    }
    preview_language("en");
    assert_eq!(current_language(), "en");
    assert_eq!(next, t("setup.next"));
}
