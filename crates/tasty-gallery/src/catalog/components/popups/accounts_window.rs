//! 계정 창(정본 `gallery/overlays-windows/accounts-window.jsx`). 창 내용은 본체와 같은 공용 `accounts_window`다.
//! 페이지 내용은 플러그인이 그리므로 자리 표시로 둔다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    AccountsPageState, AccountsWindow, AccountsWindowCopy, AccountsWindowOutput, KbRecordSlot,
    SettingsRow, StackRow, accounts_window, kb_record_slot, settings_label_column,
    settings_stack_row,
};

use crate::catalog::layouts_bars_band::view;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{t_lang, t_lang_fill, translated_languages};

/// 정본 `ACCOUNT_PROVIDERS`의 제목. 제목 순이다.
const PROVIDERS: [&str; 2] = ["Claude Code", "Codex"];
/// 정본 `THIRD`를 더한 목록. Tasty 것이 아닌 플러그인의 예다.
const WITH_THIRD: [&str; 3] = ["Acme Agent", "Claude Code", "Codex"];
/// 최소 크기에서 목록이 스크롤하는지 보이는 긴 목록.
const MANY: [&str; 12] = [
    "Acme Agent",
    "Aider",
    "Amp",
    "Claude Code",
    "Codex",
    "Copilot",
    "Cursor",
    "Gemini",
    "Goose",
    "OpenCode",
    "Qwen Code",
    "Review agent with a long account page title",
];

/// 창 견본 하나.
#[derive(Clone, Copy)]
pub(crate) struct Sample<'a> {
    pub(crate) id: &'a str,
    pub(crate) lang: &'a str,
    pub(crate) titles: &'a [&'a str],
    pub(crate) selected: usize,
    pub(crate) state: State,
    pub(crate) os_close: bool,
    pub(crate) list_focused: bool,
    /// 최소 크기로 그린다.
    pub(crate) min: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Ready,
    Loading,
    Stopped,
}

impl<'a> Sample<'a> {
    pub(crate) fn new(id: &'a str) -> Self {
        Self {
            id,
            lang: "en",
            titles: &PROVIDERS,
            selected: 0,
            state: State::Ready,
            os_close: false,
            list_focused: false,
            min: false,
        }
    }
}

/// 견본 창의 안쪽 크기.
pub(crate) fn size(theme: &Theme, min: bool) -> egui::Vec2 {
    let (w, h) = if min {
        (
            theme.accounts_window_min_width(),
            theme.accounts_window_min_height(),
        )
    } else {
        (
            theme.accounts_window_width(),
            theme.accounts_window_height(),
        )
    };
    egui::vec2(w.value(), h.value())
}

/// 창 하나를 그린다. 갤러리에서는 창 틀 자리에 보더를 둔다.
pub(crate) fn window(ui: &mut egui::Ui, theme: &Theme, sample: Sample<'_>) -> AccountsWindowOutput {
    let border = theme.border_width.value();
    let (outer, _) = ui.allocate_exact_size(
        size(theme, sample.min) + egui::Vec2::splat(2.0 * border),
        egui::Sense::hover(),
    );
    let rect = outer.shrink(border);
    let text = |key: &'static str| t_lang(sample.lang, key);
    let plugin = sample.titles.get(sample.selected).copied().unwrap_or("");
    let stopped = t_lang_fill(sample.lang, "accounts_window.stopped_body", None, &[plugin]);
    let view = AccountsWindow {
        copy: AccountsWindowCopy {
            title: text("accounts_window.title"),
            empty_title: text("accounts_window.empty_title"),
            empty_body: text("accounts_window.empty_body"),
            loading: text("accounts_window.loading"),
            stopped_title: text("accounts_window.stopped_title"),
            retry: text("accounts_window.retry"),
            close: text("accounts_window.close"),
        },
        titles: sample.titles,
        selected: sample.selected,
        page: match sample.state {
            State::Ready => AccountsPageState::Ready,
            State::Loading => AccountsPageState::Loading,
            State::Stopped => AccountsPageState::Stopped { body: &stopped },
        },
        os_close: sample.os_close,
        list_focused: sample.list_focused,
    };
    // 자리는 위에서 이미 잡았다. 스코프로 열면 창 아래에 빈 자리가 한 번 더 생긴다.
    let mut inside = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("accounts-window", sample.id))
            .max_rect(rect),
    );
    let out = accounts_window(&mut inside, theme, rect, view, |ui, area| {
        page_stand_in(ui, theme, area);
    });
    ui.painter().rect_stroke(
        outer,
        0.0,
        egui::Stroke::new(border, theme.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
    out
}

/// 플러그인이 그리는 자리.
fn page_stand_in(ui: &egui::Ui, theme: &Theme, area: egui::Rect) {
    ui.painter_at(area).text(
        area.min + egui::Vec2::splat(theme.spacing_lg.value()),
        egui::Align2::LEFT_TOP,
        "The plugin paints this whole area",
        egui::FontId::proportional(theme.font_size_body.value()),
        theme.text_secondary().to_egui(),
    );
}

/// 정본 `LiveWindow`: 목록이 실제로 고른다.
fn live(ui: &mut egui::Ui, theme: &Theme) {
    let id = ui.make_persistent_id("accounts-window-live");
    let mut selected = ui.data(|d| d.get_temp::<usize>(id).unwrap_or(0));
    let out = window(
        ui,
        theme,
        Sample {
            selected,
            ..Sample::new("live")
        },
    );
    if let Some(to) = out.picked {
        selected = to;
        ui.data_mut(|d| d.insert_temp(id, selected));
    }
}

/// 정본 `OpenAccountsRows`: Keybindings › General의 행. 쉬는 모양과 녹화 중을 그린다. 호버는 견본 위에서 바로 본다.
fn open_accounts_rows(ui: &mut egui::Ui, theme: &Theme) {
    egui::Frame::new()
        .fill(theme.bg_panel().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.border_default().to_egui(),
        ))
        .corner_radius(theme.corner_radius.value())
        .inner_margin(egui::Margin::same(theme.spacing_lg.value() as i8))
        .show(ui, |ui| {
            ui.set_width(theme.measure_md.value() - 2.0 * theme.spacing_lg.value());
            ui.spacing_mut().item_spacing.y = theme.kb_row_gap().value();
            let label = t_lang("en", "settings.keybindings.open_accounts_label");
            let col = settings_label_column(ui, theme, &[SettingsRow::new(label)]);
            for (id, slot) in [
                (
                    "rest",
                    KbRecordSlot::Empty(t_lang("en", "settings.keybindings.hint_none")),
                ),
                (
                    "recording",
                    KbRecordSlot::Recording(t_lang("en", "settings.keybindings.hint_press_key")),
                ),
            ] {
                ui.push_id(id, |ui| {
                    let row = StackRow {
                        id: ui.scope_id().with("open_accounts_row"),
                        label_col: col,
                        row_h: theme.kb_record_height(),
                        label,
                        hint: None,
                        align_top: true,
                    };
                    settings_stack_row(ui, theme, row, |ui| {
                        kb_record_slot(ui, theme, slot, theme.kb_record_width(), true);
                    });
                });
            }
        });
}

/// 견본 카드의 가로 줄바꿈 대신 위에서 아래로 쌓는다.
fn stacked(ui: &mut egui::Ui, theme: &Theme, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_lg.value();
        add(ui);
    });
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| live(ui, theme));
    let one = |ui: &mut egui::Ui, name: &str, sample: Sample<'_>| {
        view(ui, theme, name, |ui| {
            window(ui, theme, sample);
        });
    };
    one(
        ui,
        "accounts-window-second · the second page chosen",
        Sample {
            selected: 1,
            ..Sample::new("second")
        },
    );
    one(
        ui,
        "accounts-window-list-focus · the list holds key focus: a ring inside the chosen row",
        Sample {
            list_focused: true,
            ..Sample::new("list-focus")
        },
    );
    one(
        ui,
        "accounts-window-empty · no plugin gives a page: no list, the window still closes",
        Sample {
            titles: &[],
            ..Sample::new("empty")
        },
    );
    one(
        ui,
        "accounts-window-loading · a page chosen, before its first frame",
        Sample {
            state: State::Loading,
            ..Sample::new("loading")
        },
    );
    one(
        ui,
        "accounts-window-stopped · the plugin stopped, or its page did not open: its row stays, Try again opens the page again",
        Sample {
            state: State::Stopped,
            ..Sample::new("stopped")
        },
    );
    one(
        ui,
        "accounts-window-third-party · a page from a plugin that is not Tasty's (Acme Agent, an example)",
        Sample {
            titles: &WITH_THIRD,
            ..Sample::new("third-party")
        },
    );
    one(
        ui,
        "accounts-window-min-size · the smallest size, 641 × 360: the rows scroll",
        Sample {
            titles: &MANY,
            selected: 3,
            min: true,
            ..Sample::new("min-size")
        },
    );
    one(
        ui,
        "accounts-window-os-close · the OS title bar has a close button: none in the header",
        Sample {
            os_close: true,
            ..Sample::new("os-close")
        },
    );
    for lang in translated_languages() {
        view(
            ui,
            theme,
            &format!("accounts-window-{lang} · {lang}: a page, no page, and a stopped plugin"),
            |ui| {
                stacked(ui, theme, |ui| {
                    let base = Sample {
                        lang,
                        ..Sample::new("page")
                    };
                    ui.push_id(lang, |ui| {
                        window(ui, theme, base);
                        window(
                            ui,
                            theme,
                            Sample {
                                id: "none",
                                titles: &[],
                                min: true,
                                ..base
                            },
                        );
                        window(
                            ui,
                            theme,
                            Sample {
                                id: "stopped",
                                state: State::Stopped,
                                min: true,
                                ..base
                            },
                        );
                    });
                });
            },
        );
    }
    let themes = [
        ("mocha", tasty_themes::mocha_fallback()),
        ("latte", crate::host_shell::latte_theme()),
    ];
    view(
        ui,
        theme,
        "accounts-window-themes · Mocha and Latte, the list focused",
        |ui| {
            stacked(ui, theme, |ui| {
                for (name, th) in &themes {
                    window(
                        ui,
                        th,
                        Sample {
                            list_focused: true,
                            ..Sample::new(name)
                        },
                    );
                }
            });
        },
    );
    view(
        ui,
        theme,
        "accounts-open-keybinding · Keybindings › General: Open accounts, no default key · rest, recording · Mocha and Latte",
        |ui| {
            stacked(ui, theme, |ui| {
                for (name, th) in &themes {
                    ui.push_id(name, |ui| open_accounts_rows(ui, th));
                }
            });
        },
    );
    meta(ui, theme);
    spec::do_(
        ui,
        theme,
        "Do name a page after the product whose accounts it manages. The window is already called Accounts.",
    );
    spec::dont(
        ui,
        theme,
        "Don't open a page as a popup from this window, or list a plugin that declares no page.",
    );
}

fn meta(ui: &mut egui::Ui, theme: &Theme) {
    spec::meta(
        ui,
        theme,
        &[
            (
                "window",
                "OS window, as Settings and Plugins · one at a time · opens at 760 × 520 inside, never smaller than 641 × 360 (list 200, rule 1, page 440) · the UI scale applies inside",
            ),
            (
                "opened by",
                "the toolbar item Accounts, third in Toolbar 1 by default · the command open_accounts, no default key · neither brings out a bar or a widget",
            ),
            (
                "open already",
                "the item or the command brings the window to the front",
            ),
            (
                "closing",
                "the OS close button, the header's button, Esc · key focus returns to where it was before the window opened",
            ),
            (
                "header",
                "height 48, bg-sidebar, 1px rule below · glyph user, decorative · title 14 bold · close IconButton only when the OS title bar has none or that can't be told",
            ),
            (
                "list",
                "width 200, bg-sidebar, 1px separator on its right · ListCtrl without chevrons · one row per page, one line, ellipsis · in title order, then plugin id · scrolls when long",
            ),
            (
                "first shown",
                "the page viewed last in this run, if it is still there · otherwise the first row",
            ),
            (
                "keys",
                "Tab: list (one stop), the page in the plugin's own order, the header's close button · in the list Up, Down, Home and End choose as they move and do not wrap",
            ),
            (
                "page area",
                "everything right of the list, bg-panel under the page · the host gives its size, the plugin paints and scrolls it",
            ),
            (
                "switching pages",
                "closes the page before and opens the new one from its loading state",
            ),
            (
                "stopped",
                "the plugin stopped or its page did not open: the row stays · CenterState error with the plugin's name · Try again (secondary sm)",
            ),
            (
                "disabled or removed",
                "its row goes · if it was chosen, the next row is chosen, or the one before when it was last · none left: the empty state · no toast",
            ),
        ],
        &[
            TokenChip::without_color("accounts-window-width", "opening width"),
            TokenChip::without_color("accounts-window-height", "opening height"),
            TokenChip::without_color("accounts-window-min-width", "smallest width"),
            TokenChip::without_color("accounts-window-min-height", "smallest height"),
            TokenChip::without_color("accounts-list-width", "list"),
            TokenChip::without_color("accounts-header-height", "header"),
            TokenChip::without_color("accounts-header-pad-left", "header, before the glyph"),
            TokenChip::without_color("accounts-header-pad-right", "header, after the button"),
            TokenChip::new(
                "accounts-header-glyph",
                "header glyph",
                theme.accounts_header_glyph().into(),
            ),
            TokenChip::new(
                "accounts-list-focus-ring",
                "focused row",
                theme.accounts_list_focus_ring().into(),
            ),
            TokenChip::new(
                "accounts-list-focus-ring-hover",
                "focused row under the pointer",
                theme.accounts_list_focus_ring_hover().into(),
            ),
        ],
    );
}

#[cfg(test)]
#[path = "tests/accounts_window_tests.rs"]
mod tests;
