use super::*;
use crate::plugins::auth_status::StatusTone;

const WARNING: VersionWarningView<'static> = VersionWarningView {
    title: "Different version",
    body: "Made for another version.",
    cancel: "Cancel",
    go: "Install anyway",
    plain: false,
    focus_cancel: false,
};

fn labels() -> HubPluginsLabels<'static> {
    HubPluginsLabels {
        list: HubListLabels {
            intro: "intro",
            find: "Find",
            search_placeholder: "Search",
            loading: "Loading",
            no_match_title: "No match",
            no_match_hint: "Hint",
            empty_title: "Empty",
            load_failed: "Failed",
            try_again: "Try again",
            previous_page: "Previous",
            next_page: "Next",
        },
        install: "Install",
        update: "Update",
        uninstall: "Uninstall",
        cancel: "Cancel",
        certified: "Certified",
        installed: "Installed",
        update_available: "Update available",
    }
}

fn row<'a>(
    installed: Option<&'a str>,
    update: bool,
    job: Option<HubPluginJob<'a>>,
) -> HubPluginRow<'a> {
    HubPluginRow {
        id: "a",
        name: "Alpha",
        summary: "Summary",
        author: "author",
        version: "2.0.0",
        certified: true,
        installed,
        update,
        job,
    }
}

/// 행 하나를 그리고 `press`에 적은 글자의 버튼을 누른다. 그린 글자와 나온 요청을 돌려준다.
fn drawn(
    row: &HubPluginRow<'_>,
    locked: bool,
    press: Option<&str>,
) -> (Vec<String>, Option<HubPluginsAction>) {
    fn texts(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            egui::Shape::Text(text) => out.push((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            _ => {}
        }
    }
    let theme = tasty_themes::mocha_fallback();
    let ctx = tasty_egui_theme::new_context();
    let pass = |events| {
        let mut action = None;
        let raw = egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(720.0, 480.0))),
            ..Default::default()
        };
        let mut out = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let view = HubPluginsView {
                        heading: egui::RichText::new("heading"),
                        labels: labels(),
                        content: Some(HubListContent::List),
                        rows: std::slice::from_ref(row),
                        pager: HubPager::new(1, 1),
                        locked,
                    };
                    action = hub_plugins(ui, &theme, view, &mut String::new());
                });
            });
        });
        out.textures_delta.clear();
        let mut found = Vec::new();
        for clipped in &out.shapes {
            texts(&clipped.shape, &mut found);
        }
        (found, action)
    };
    pass(Vec::new());
    let (found, mut action) = pass(Vec::new());
    if let Some(label) = press {
        let at = found
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label} is not drawn: {found:?}"))
            .1
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        pass(vec![egui::Event::PointerMoved(at), button(true)]);
        action = pass(vec![button(false)]).1;
    }
    (found.into_iter().map(|(text, _)| text).collect(), action)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|t| t == text)
}

#[test]
fn the_buttons_follow_what_is_installed() {
    let (fresh, action) = drawn(&row(None, false, None), false, Some("Install"));
    assert!(!has(&fresh, "Uninstall") && !has(&fresh, "Installed"));
    assert_eq!(action, Some(HubPluginsAction::Go("a".into())));

    let (current, action) = drawn(&row(Some("2.0.0"), false, None), false, Some("Uninstall"));
    assert!(has(&current, "Installed") && !has(&current, "Update"));
    assert_eq!(action, Some(HubPluginsAction::AskUninstall("a".into())));

    let (old, action) = drawn(&row(Some("1.0.0"), true, None), false, Some("Update"));
    assert!(has(&old, "Update available") && has(&old, "1.0.0 → 2.0.0"));
    assert_eq!(action, Some(HubPluginsAction::Go("a".into())));
}

#[test]
fn a_locked_row_takes_no_press() {
    let (_, action) = drawn(&row(None, false, None), true, Some("Install"));
    assert_eq!(action, None);
}

#[test]
fn a_failed_install_offers_another_try_and_a_download_takes_the_buttons_place() {
    let failed = HubPluginJob::Status {
        status: PluginStatus::Line {
            tone: StatusTone::Danger,
            text: "reason",
        },
        running: false,
    };
    let (texts, action) = drawn(&row(None, false, Some(failed)), false, Some("Try again"));
    assert!(has(&texts, "reason"));
    assert_eq!(action, Some(HubPluginsAction::Go("a".into())));

    let running = HubPluginJob::Status {
        status: PluginStatus::Progress("Downloading"),
        running: true,
    };
    let (texts, _) = drawn(&row(None, false, Some(running)), true, None);
    assert!(has(&texts, "Downloading") && !has(&texts, "Install"));
}

/// 묻는 동안에는 질문의 버튼만 있다.
#[test]
fn a_question_takes_over_the_row_and_returns_its_own_answers() {
    for (press, expected) in [
        ("Cancel", HubPluginsAction::Cancel("a".into())),
        ("Install anyway", HubPluginsAction::Proceed("a".into())),
    ] {
        let warning = HubPluginJob::Warning(WARNING);
        let (texts, action) = drawn(&row(None, false, Some(warning)), false, Some(press));
        assert!(!has(&texts, "Install"));
        assert_eq!(action, Some(expected));
    }
    for (press, expected) in [
        ("Cancel", HubPluginsAction::Cancel("a".into())),
        ("Uninstall", HubPluginsAction::Uninstall("a".into())),
    ] {
        let confirm = HubPluginJob::Uninstall(HubPluginUninstall {
            title: "Uninstall Alpha?",
            note: "note",
            needs_confirm: "Your system will ask",
            status: None,
            running: false,
            focus_cancel: false,
        });
        let row = row(Some("2.0.0"), false, Some(confirm));
        let (texts, action) = drawn(&row, false, Some(press));
        assert_eq!(texts.iter().filter(|t| *t == "Uninstall").count(), 1);
        assert_eq!(action, Some(expected));
    }
}

#[test]
fn the_update_strip_is_as_tall_as_measured() {
    let theme = tasty_themes::mocha_fallback();
    let long = "a long reason that wraps in the narrow list column ".repeat(3);
    tasty_egui_theme::new_context()
        .run_pass(Default::default(), |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    for status in [
                        None,
                        Some(PluginStatus::Progress("Checking")),
                        Some(PluginStatus::Line {
                            tone: StatusTone::Danger,
                            text: &long,
                        }),
                    ] {
                        let view = PluginUpdateCheckView {
                            status,
                            button: "Check for updates",
                            enabled: true,
                        };
                        ui.scope(|ui| {
                            let width = theme.plugins_list_width().value();
                            ui.set_max_width(width);
                            let measured = plugin_update_check_height(ui, &theme, &view, width);
                            let drawn = ui.scope(|ui| plugin_update_check(ui, &theme, &view));
                            let height = drawn.response.rect.height();
                            assert!((height - measured).abs() < 1.0, "{height} {measured}");
                        });
                    }
                });
            });
        })
        .textures_delta
        .clear();
}
