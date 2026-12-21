//! 저장된 원격 행의 우클릭 메뉴(연결 상태별)와 "원격 워크스페이스 닫기" 확인 대화.
//! 시안 overlays-popups `remote-row-context-menu-by-connection-state`와 overlays-dialogs
//! `close-remote-workspace-destructive-confirm`을 옮긴다. 켜짐 규칙과 확인 콘텐츠는 본체와 같은
//! `tasty_ui_widgets::remote_row_menu`·`close_remote_confirm`을 쓴다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    CloseRemoteConfirmView, MenuItemVariant, REMOTE_ROW_CLOSE_LOCAL_KEY,
    REMOTE_ROW_CLOSE_REMOTE_KEY, REMOTE_ROW_DISCONNECT_KEY, RemoteRowState, close_remote_confirm,
    menu_item, menu_separator, remote_row_menu,
};

use crate::catalog::icons;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::catalog::widgets::menu_submenu::{
    MENU_MIN_W, ParentLook, menu_box, parent_menu_width, parent_row, with_submenu,
};
use crate::i18n::{t_lang, translated_languages};

/// 캡션과 메뉴 사이 간격 6(시안 stage gap).
const CAPTION_GAP: LogicalPx = LogicalPx(6.0);
/// 확인 대화 무대 높이(시안 Backdrop 300 · last 320).
const CONFIRM_STAGE_H: LogicalPx = LogicalPx(300.0);
const CONFIRM_LAST_STAGE_H: LogicalPx = LogicalPx(340.0);
/// 예시 행 이름·프로필(시안 기본값).
const ROW_NAME: &str = "tasty-core";
const PROFILE: &str = "host";

/// 예시 행이 옮겨 갈 수 있는 카테고리(시안 기본값).
const TARGETS: &[&str] = &["Workspaces", "Services"];

enum Row {
    Item(String, bool),
    /// "카테고리로 이동"과 옮길 카테고리가 있는지. 대상은 하위 메뉴에만 있다.
    Parent(String, bool),
    Sep,
}

/// 저장 행 메뉴의 항목. 순서는 본체 workspace 메뉴와 `saved_row_menu_items`와 같다.
/// 강제 끊기는 없다. mirror 는 다른 client 가 점유할 수 없어 종류상 없는 액션이다.
/// `categories`는 옮길 수 있는 카테고리다. None 이면 카테고리를 꺼 묶음이 없고, 비었으면 다른 카테고리가
/// 없어 "카테고리로 이동"이 꺼진 채 남는다.
fn rows(lang: &str, state: RemoteRowState, closed: bool, categories: Option<&[&str]>) -> Vec<Row> {
    let on = remote_row_menu(state, closed);
    let tx = |key: &'static str| t_lang(lang, key).to_owned();
    let mut rows = vec![
        Row::Item(tx("context_menu.rename_title"), true),
        Row::Item(tx("context_menu.rename_subtitle"), true),
        Row::Sep,
        Row::Item(tx("context_menu.move_up"), true),
        Row::Item(tx("context_menu.move_down"), true),
        Row::Sep,
        Row::Item(tx("preset.context.save_as_workspace_preset"), true),
    ];
    if let Some(targets) = categories {
        rows.push(Row::Sep);
        rows.push(Row::Parent(
            tx("workspace_category.move_to_category"),
            !targets.is_empty(),
        ));
        rows.push(Row::Sep);
        rows.push(Row::Item(tx("workspace_category.new_category"), true));
    }
    rows.extend([
        Row::Sep,
        Row::Item(tx(on.connect_key), on.connect),
        Row::Item(tx(REMOTE_ROW_DISCONNECT_KEY), on.disconnect),
        Row::Sep,
        Row::Item(tx(REMOTE_ROW_CLOSE_LOCAL_KEY), on.close_local),
        Row::Item(tx(REMOTE_ROW_CLOSE_REMOTE_KEY), on.close_remote),
    ]);
    rows
}

/// 메뉴 하나를 그리고 "카테고리로 이동" 행의 자리를 돌려준다. `look`은 대상이 있는 그 행의 모습이다.
fn menu_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    rows: &[Row],
    look: ParentLook,
) -> Option<egui::Rect> {
    let width = rows
        .iter()
        .find_map(|row| match row {
            Row::Parent(label, _) => Some(parent_menu_width(ui.ctx(), theme, false, label)),
            _ => None,
        })
        .unwrap_or(MENU_MIN_W);
    menu_box(ui, theme, width, |ui| {
        let mut parent = None;
        for row in rows {
            match row {
                Row::Sep => menu_separator(ui, theme),
                Row::Parent(label, on) => {
                    let look = if *on { look } else { ParentLook::Off };
                    parent = Some(parent_row(ui, theme, None, label, look));
                }
                Row::Item(label, enabled) => {
                    menu_item(
                        ui,
                        theme,
                        None,
                        label,
                        None,
                        MenuItemVariant::Normal,
                        false,
                        *enabled,
                    );
                }
            }
        }
        parent
    })
    .flatten()
}

/// 캡션을 붙인 표본 하나.
fn specimen(ui: &mut egui::Ui, theme: &Theme, caption: &str, add: impl FnOnce(&mut egui::Ui)) {
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = CAPTION_GAP.value();
        ui.label(
            egui::RichText::new(caption)
                .monospace()
                .size(theme.font_size_micro.value())
                .color(theme.text_muted_raised().to_egui()),
        );
        add(ui);
    });
}

fn menu(ui: &mut egui::Ui, theme: &Theme, caption: &str, rows: &[Row]) {
    specimen(ui, theme, caption, |ui| {
        menu_rows(ui, theme, rows, ParentLook::Rest);
    });
}

const STATES: [(&str, RemoteRowState); 5] = [
    ("connecting", RemoteRowState::Connecting),
    ("reconnecting", RemoteRowState::Reconnecting),
    (
        "disconnected (last screen kept)",
        RemoteRowState::Disconnected,
    ),
    (
        "not connected (after a restart)",
        RemoteRowState::NotConnected,
    ),
    ("connected", RemoteRowState::Connected),
];

/// Overlays 페이지의 원격 닫기 확인 구역.
pub fn close_remote_section() -> crate::catalog::Section {
    crate::catalog::section(
        "closeonremote",
        "Remote workspace close confirmation",
        vec![crate::catalog::spec(
            "close-remote-workspace-destructive-confirm",
            "Saved remote row — destructive confirm before closing it on the remote",
            Some("440px · danger glyph and button · Cancel has default focus · last-tab line"),
            draw_close_remote,
        )],
    )
}

/// 사이드바 메뉴 구역에 놓는 저장된 원격 행 메뉴 표본.
pub fn menu_spec() -> crate::catalog::Spec {
    crate::catalog::spec(
        "remote-row-context-menu-by-connection-state",
        "Saved remote workspace — the row menu by connection state",
        Some("OS menu · connection group and close group at the end · disabled, not hidden"),
        draw_menu,
    )
}

/// Overlays › Workspace categories — 저장된 원격 행의 우클릭 메뉴, 연결 상태별.
pub fn draw_menu(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(theme.spacing_xl.value(), 0.0);
                menu(
                    ui,
                    theme,
                    "connected · categories on",
                    &rows("en", RemoteRowState::Connected, false, Some(TARGETS)),
                );
                menu(
                    ui,
                    theme,
                    "connected · no other category",
                    &rows("en", RemoteRowState::Connected, false, Some(&[])),
                );
                for (caption, state) in &STATES[..4] {
                    menu(ui, theme, caption, &rows("en", *state, false, None));
                }
                menu(
                    ui,
                    theme,
                    "closed elsewhere (remote workspace gone)",
                    &rows("en", RemoteRowState::Disconnected, true, None),
                );
            },
        );
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        specimen(
            ui,
            theme,
            "connected, categories on · pointer on Move to category · submenu open",
            |ui| {
                let rows = rows("en", RemoteRowState::Connected, false, Some(TARGETS));
                with_submenu(ui, theme, TARGETS, None, |ui| {
                    menu_rows(ui, theme, &rows, ParentLook::Marked)
                });
            },
        );
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(theme.spacing_xl.value(), 0.0);
                for lang in translated_languages() {
                    for (word, state, categories) in [
                        (
                            "connected · categories on",
                            RemoteRowState::Connected,
                            Some(TARGETS),
                        ),
                        ("disconnected", RemoteRowState::Disconnected, None),
                    ] {
                        menu(
                            ui,
                            theme,
                            &format!("{lang} · {word}"),
                            &rows(lang, state, false, categories),
                        );
                    }
                }
            },
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "order",
                "Rename · Change Subtitle | Move Up · Move Down | Save as workspace preset | (categories) | Connect or Reconnect · Disconnect | Close locally · Close remote workspace…",
            ),
            (
                "Connect / Reconnect",
                "enabled: disconnected, not connected · disabled: connected, connecting, reconnecting, and a row whose remote workspace was closed elsewhere (not hidden; after a restart that row is not connected and Connect is enabled) · Reconnect when the row had a screen in this run",
            ),
            (
                "Disconnect",
                "enabled: connected, connecting, reconnecting · while connecting or reconnecting it cancels the attempt in progress and leaves the row disconnected by the user · no automatic reconnect after it",
            ),
            (
                "Close locally",
                "always · the remote workspace keeps running · no confirmation",
            ),
            (
                "Close remote workspace…",
                "connected only · opens the confirmation (Close remote workspace)",
            ),
            (
                "replaces",
                "Disconnect Workspace and Close Workspace on a saved remote row",
            ),
            (
                "Force detach",
                "not on this menu · a saved remote row is a mirror and no other client can hold one, so the item and its separator are left out, not disabled (local workspace menus only)",
            ),
            (
                "agent mirror",
                "today's menu, unchanged · no Force detach either",
            ),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "The app draws this menu with the OS menu, so only order, wording, separators and disabled items carry over. Each connection item is disabled, not hidden, where it cannot act. The menu opens with or without categories; the category block (the parent Move to category with the categories in its submenu, then New category) appears only with categories on. With no other category the parent stays in its place, disabled. Copy: remote.row.popup.connect · child_graph.reconnect · remote.row.menu.disconnect · remote.row.menu.close_local · remote.row.menu.close_remote.",
    );
    spec::dont(
        ui,
        theme,
        "Don't label the local one plain “Close”. On a remote row the word alone reads as closing the remote workspace, which is the other item.",
    );
}

fn confirm_card(ui: &mut egui::Ui, theme: &Theme, lang: &str, last: bool) {
    let title = t_lang(lang, "remote.row.close_remote.title").replacen("{}", ROW_NAME, 1);
    let body = t_lang(lang, "remote.row.close_remote.body").replacen("{}", PROFILE, 1);
    let glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        icons::ALERT_TRIANGLE
            .image(rect.height(), c)
            .paint_at(ui, rect);
    };
    kit::frame_card(
        ui,
        theme,
        theme.info_modal_width(),
        theme.bg_panel().to_egui(),
        |ui| {
            close_remote_confirm(
                ui,
                theme,
                &CloseRemoteConfirmView {
                    title: &title,
                    last: last.then(|| t_lang(lang, "remote.row.close_remote.last")),
                    body: &body,
                    cancel: t_lang(lang, "button.cancel"),
                    confirm: t_lang(lang, "remote.row.close_remote.confirm"),
                    glyph: &glyph,
                    focus_cancel: false,
                },
            );
        },
    );
}

/// Overlays › Close remote workspace — 원격 닫기 확인. 메뉴와 마지막 탭·pane 닫기 두 형태.
pub fn draw_close_remote(ui: &mut egui::Ui, theme: &Theme) {
    let stage_w = theme.info_modal_width() + theme.spacing_xl * 2.0;
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        spec::cluster(ui, theme, "from the row menu", |ui| {
            kit::scrim_backdrop(
                ui,
                theme,
                stage_w,
                CONFIRM_STAGE_H,
                theme.spacing_xl,
                |ui| confirm_card(ui, theme, "en", false),
            );
        });
        spec::cluster(ui, theme, "closing the last tab or pane", |ui| {
            kit::scrim_backdrop(
                ui,
                theme,
                stage_w,
                CONFIRM_STAGE_H,
                theme.spacing_xl,
                |ui| confirm_card(ui, theme, "en", true),
            );
        });
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in translated_languages() {
            spec::cluster(ui, theme, &format!("{lang} · last tab"), |ui| {
                kit::scrim_backdrop(
                    ui,
                    theme,
                    stage_w,
                    CONFIRM_LAST_STAGE_H,
                    theme.spacing_xl,
                    |ui| confirm_card(ui, theme, lang, true),
                );
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            ("scope", "Window · centred on the scrim · shadow-modal"),
            ("width", "info-modal-width 440, at most the window"),
            (
                "head",
                "alertTriangle 16 in accent-danger-raised · title (font-size-max, semibold) with the workspace name",
            ),
            (
                "body",
                "last-tab line (only when opened by closing the last tab or pane) · then what ends on which profile · text-secondary",
            ),
            (
                "buttons",
                "Cancel ghost (default focus) · danger button with the action",
            ),
            ("dismiss", "Esc, Cancel — nothing happens"),
            (
                "opened by",
                "Close remote workspace… in the row menu · closing the last tab or pane of a connected saved remote row",
            ),
            (
                "not for",
                "Close locally · a local workspace's last tab · an agent mirror",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger",
                "glyph + button",
                theme.accent_danger_raised().to_egui(),
            ),
            TokenChip::new("bg-panel", "frame", theme.bg_panel().to_egui()),
            TokenChip::without_color("info-modal-width", "width 440"),
        ],
    );
    spec::note(
        ui,
        theme,
        "After it closes: when this Tasty closes the workspace on the remote, from this confirm or by closing the last tab or pane, the row goes away with it. When the remote workspace is closed elsewhere, the row stays and says why (Remote workspace closed over the workspace-missing reason).",
    );
    spec::dont(
        ui,
        theme,
        "Don't skip the confirm for the last tab because a local workspace does. Locally it only drops a layout; here it ends processes on another machine.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 저장된 원격 행(mirror)에는 강제 끊기가 없다.
    #[test]
    fn a_saved_remote_row_has_no_force_detach() {
        for state in [RemoteRowState::Connected, RemoteRowState::Disconnected] {
            let rows = rows("en", state, false, Some(&["Workspaces"]));
            assert!(
                !rows
                    .iter()
                    .any(|r| matches!(r, Row::Item(label, _) if label == "Force detach"))
            );
        }
    }

    /// 카테고리를 끈 메뉴에는 묶음이 없고, 다른 카테고리가 없는 메뉴에는 꺼진 부모가 남는다.
    #[test]
    fn the_category_parent_is_left_out_only_when_categories_are_off() {
        let parent = |categories| {
            rows("en", RemoteRowState::Connected, false, categories)
                .into_iter()
                .find_map(|row| match row {
                    Row::Parent(_, on) => Some(on),
                    _ => None,
                })
        };
        assert_eq!(parent(None), None);
        assert_eq!(parent(Some(&[])), Some(false));
        assert_eq!(parent(Some(TARGETS)), Some(true));
    }
}
