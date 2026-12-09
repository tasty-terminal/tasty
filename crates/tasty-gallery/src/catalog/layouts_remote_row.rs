//! Layouts › Saved remote workspace. 시안 `layouts/remote-row.jsx`의 세 Spec 을 옮긴다.
//! 연결 팝업 콘텐츠, 문구 선택, REMOTE 줄, 로딩 표시, 레일 칩은 본체와 같은 `tasty_ui_widgets` 함수로 그린다.
//! 마지막 화면(탭 바·pane)은 무대용 모형이다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    LoadingPlacement, REMOTE_ROW_POPUP_WIDTH, REMOTE_ROW_USER_BODY_STAY, RemoteRowPopupBody,
    RemoteRowPopupKind, RemoteRowPopupView, RemoteRowReason, RemoteRowState, RowState,
    attach_refusal_avatar_tooltip, attach_refusal_mark, paint_attach_refusal_chip,
    paint_loading_overlay, paint_workspace_mirror_chip, paint_workspace_mirror_chip_offline,
    remote_row_line, remote_row_popup, remote_row_popup_copy,
};

use crate::catalog::icons::{ALERT_TRIANGLE, REMOTE};
use crate::catalog::spec::{StageVariant, TokenChip, cluster, dont, meta, note, stage};
use crate::catalog::widgets::dialog as kit;
use crate::catalog::{Section, Spec};
use crate::i18n::{t_lang, translated_languages};

/// 시안 무대 크기(`size-480` × `size-288`, 좁은 무대 `size-320`).
const FRAME_W: LogicalPx = LogicalPx(480.0);
const FRAME_H: LogicalPx = LogicalPx(288.0);
const NARROW_W: LogicalPx = LogicalPx(320.0);
/// 행 무대 폭(`size-240`)과 레일 아바타(`size-36`), 레일 칸 폭(`size-64`).
const ROWS_W: LogicalPx = LogicalPx(240.0);
const AVATAR: LogicalPx = LogicalPx(36.0);
const RAIL_CELL_W: LogicalPx = LogicalPx(64.0);
/// 첫 프레임의 팝업 높이 어림. 이후 프레임은 잰 값을 쓴다.
const POPUP_H_GUESS: LogicalPx = LogicalPx(160.0);

const NAME: &str = "tasty-core";
const PROFILE: &str = "host";

fn langs() -> impl Iterator<Item = &'static str> {
    std::iter::once("en").chain(translated_languages())
}

pub fn section() -> Section {
    Section {
        id: "remoteworkspace",
        title: "Saved remote workspace",
        specs: vec![
            Spec {
                id: "remote-row-popup-on-the-bare-workspace",
                title: "Not connected yet — the bare workspace and its connection popup",
                when: Some(
                    "after a restart the row has no tabs · the popup is the only place that says how it stands · Workspace-scope, never takes focus, no close button",
                ),
                draw: draw_bare,
            },
            Spec {
                id: "remote-row-popup-over-the-last-screen",
                title: "Dropped while running — the last screen under a scrim, the same popup",
                when: Some(
                    "only a row connected in this run keeps its last screen · the scrim takes the pointer (R-58 Q1) · closed elsewhere keeps the row with Reconnect disabled",
                ),
                draw: draw_last_screen,
            },
            Spec {
                id: "remote-row-marks-sidebar-and-rail",
                title: "Row and rail — the connection state at a glance",
                when: Some(
                    "REMOTE tag stays · off the live state the tag turns neutral and a status word follows · spinner while trying · warning mark on a reason",
                ),
                draw: draw_marks,
            },
        ],
    }
}

#[derive(Clone, Copy)]
struct Pop {
    lang: &'static str,
    kind: RemoteRowPopupKind,
    reason: Option<RemoteRowReason>,
    remote: &'static str,
    shape: bool,
}

impl Pop {
    fn new(kind: RemoteRowPopupKind, shape: bool) -> Self {
        Self {
            lang: "en",
            kind,
            reason: None,
            remote: NAME,
            shape,
        }
    }
    fn reason(mut self, reason: RemoteRowReason) -> Self {
        self.reason = Some(reason);
        self
    }
    fn lang(mut self, lang: &'static str) -> Self {
        self.lang = lang;
        self
    }
}

fn fill(text: &str, arg: &str) -> String {
    text.replacen("{}", arg, 1)
}

fn popup_content(ui: &mut egui::Ui, theme: &Theme, pop: Pop) {
    let tx = |key: &'static str| t_lang(pop.lang, key);
    let copy = remote_row_popup_copy(pop.kind, pop.shape, REMOTE_ROW_USER_BODY_STAY);
    let reason = if pop.kind == RemoteRowPopupKind::Closed {
        Some(RemoteRowReason::WorkspaceMissing)
    } else {
        pop.reason
    };
    let profile = if reason == Some(RemoteRowReason::ProfileMissing) {
        "host-old"
    } else {
        PROFILE
    };
    let body = match copy.body {
        RemoteRowPopupBody::None => None,
        RemoteRowPopupBody::Seconds(key) => Some(fill(tx(key), "300")),
        RemoteRowPopupBody::Plain(key) => Some(tx(key).to_owned()),
        RemoteRowPopupBody::Reason => reason.map(|r| {
            fill(
                tx(r.key()),
                if r.names_profile() {
                    profile
                } else {
                    pop.remote
                },
            )
        }),
    };
    let remote_glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        REMOTE.image(rect.height(), c).paint_at(ui, rect);
    };
    let warn_glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        ALERT_TRIANGLE.image(rect.height(), c).paint_at(ui, rect);
    };
    remote_row_popup(
        ui,
        theme,
        &RemoteRowPopupView {
            name: NAME,
            profile_label: tx("remote.row.popup.profile"),
            profile,
            remote_label: tx("remote.row.popup.remote_workspace"),
            remote: pop.remote,
            title: copy.title.map(tx),
            body: body.as_deref(),
            button: tx(copy.button),
            copy,
            remote_glyph: &remote_glyph,
            warn_glyph: &warn_glyph,
        },
    );
}

/// 마지막 화면 모형: 탭 바 두 탭과 pane 두 개.
fn paint_last_screen(ui: &mut egui::Ui, theme: &Theme, rect: egui::Rect) {
    let p = ui.painter_at(rect);
    let tab_h = theme.tab_height().value();
    let bar = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), tab_h));
    p.rect_filled(bar, 0.0, theme.bg_sidebar().to_egui());
    let caption = egui::FontId::proportional(theme.font_size_caption.value());
    let mut x = bar.left();
    for (i, tab) in ["build", "logs"].iter().enumerate() {
        let galley = p.layout_no_wrap(
            (*tab).to_owned(),
            caption.clone(),
            if i == 0 {
                theme.text_primary().to_egui()
            } else {
                theme.text_muted().to_egui()
            },
        );
        let w = galley.size().x + theme.spacing_md.value() * 2.0;
        let cell = egui::Rect::from_min_size(egui::pos2(x, bar.top()), egui::vec2(w, tab_h));
        if i == 0 {
            p.rect_filled(cell, 0.0, theme.tab_bg_active().to_egui());
        }
        p.galley(
            egui::pos2(
                cell.left() + theme.spacing_md.value(),
                cell.center().y - galley.size().y * 0.5,
            ),
            galley,
            egui::Color32::PLACEHOLDER,
        );
        x += w;
    }
    let sep = theme.tab_separator().to_egui_premultiplied();
    p.hline(
        bar.x_range(),
        bar.bottom(),
        egui::Stroke::new(theme.border_width.value(), sep),
    );
    let body = egui::Rect::from_min_max(egui::pos2(rect.left(), bar.bottom()), rect.max);
    let mid = body.center().x;
    let mono = egui::FontId::monospace(theme.font_size_caption.value());
    let panes: [(egui::Rect, egui::Color32, &[&str]); 2] = [
        (
            egui::Rect::from_min_max(body.min, egui::pos2(mid, body.bottom())),
            theme.surface_bed_focused().to_egui(),
            &[
                "$ cargo build --release",
                "   Compiling tasty-core v0.9.0",
                "   Compiling tasty-remote v0.9.0",
                "error: mismatched types at src/main.rs:42",
            ],
        ),
        (
            egui::Rect::from_min_max(egui::pos2(mid, body.top()), body.max),
            theme.surface_bed_unfocused().to_egui(),
            &[
                "$ tail -f deploy.log",
                "12:04:31 rollout 3/5",
                "12:04:40 rollout 4/5",
            ],
        ),
    ];
    for (pane, bed, lines) in panes {
        p.rect_filled(pane, 0.0, bed);
        let mut y = pane.top() + theme.spacing_sm.value();
        for line in lines {
            let g = p.layout_no_wrap(
                (*line).to_owned(),
                mono.clone(),
                theme.text_primary().to_egui(),
            );
            let h = g.size().y;
            p.galley(
                egui::pos2(pane.left() + theme.spacing_sm.value(), y),
                g,
                egui::Color32::PLACEHOLDER,
            );
            y += h;
        }
    }
    p.vline(
        mid,
        body.y_range(),
        egui::Stroke::new(theme.border_width.value(), sep),
    );
}

/// workspace 콘텐츠 영역 무대. 형상이 있으면 마지막 화면 위에 scrim 을 덮는다. 팝업은 가운데다.
fn frame(ui: &mut egui::Ui, theme: &Theme, width: LogicalPx, pop: Pop) {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(width.value(), FRAME_H.value()),
        egui::Sense::hover(),
    );
    let p = ui.painter_at(rect);
    p.rect_filled(rect, theme.corner_radius.value(), theme.bg_app().to_egui());
    if pop.shape {
        paint_last_screen(ui, theme, rect.shrink(theme.border_width.value()));
        p.rect_filled(rect, 0.0, theme.scrim().to_egui());
    }
    p.rect_stroke(
        rect,
        theme.corner_radius.value(),
        egui::Stroke::new(theme.border_width.value(), theme.border_frame().to_egui()),
        egui::StrokeKind::Inside,
    );
    let md = theme.spacing_md.value();
    let w = (REMOTE_ROW_POPUP_WIDTH.value() * theme.ui_zoom)
        .round()
        .min(rect.width() - md * 2.0);
    let h_id = resp.id.with("popup_h");
    let h = ui
        .data(|d| d.get_temp::<f32>(h_id))
        .unwrap_or(POPUP_H_GUESS.value());
    let top = rect.center().y - h * 0.5;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
        egui::pos2(rect.center().x - w * 0.5, top),
        egui::vec2(w, rect.height()),
    )));
    let card = |ui: &mut egui::Ui| popup_content(ui, theme, pop);
    let fill = theme.bg_panel().to_egui();
    if pop.shape {
        kit::frame_card(&mut child, theme, LogicalPx(w), fill, card);
    } else {
        kit::frame_card_popover(&mut child, theme, LogicalPx(w), fill, card);
    }
    let measured = child.min_rect().height();
    if (measured - h).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(h_id, measured));
        ui.ctx().request_repaint();
    }
}

fn labelled(ui: &mut egui::Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    cluster(ui, theme, label, add);
}

/// 이유 목록의 표본. 원격 workspace 가 없다는 이유는 Connection failed 가 아니라 closed 다(앱의
/// `popup_kind`가 이유보다 closed 를 먼저 본다).
fn reason_specimen(reason: RemoteRowReason) -> (String, Pop) {
    if reason == RemoteRowReason::WorkspaceMissing {
        return (
            format!("reason: {reason:?} → closed · Connect disabled"),
            Pop::new(RemoteRowPopupKind::Closed, false),
        );
    }
    (
        format!("reason: {reason:?}"),
        Pop::new(RemoteRowPopupKind::Failed, false).reason(reason),
    )
}

/// 좁은 workspace 표본. 긴 원격 이름으로 폭을 재며 상태는 정본처럼 closed 다.
fn narrow_specimen() -> Pop {
    let mut pop = Pop::new(RemoteRowPopupKind::Closed, false);
    pop.remote = "release-pipeline-watch-eu-west";
    pop
}

fn draw_bare(ui: &mut egui::Ui, theme: &Theme) {
    use RemoteRowPopupKind as K;
    stage(ui, theme, StageVariant::Wrap, |ui| {
        labelled(
            ui,
            theme,
            "connecting — opened by the user (or right after a restart, L4 a)",
            |ui| {
                frame(ui, theme, FRAME_W, Pop::new(K::Connecting, false));
            },
        );
        labelled(
            ui,
            theme,
            "failed — the remote workspace is in use by another client",
            |ui| {
                frame(
                    ui,
                    theme,
                    FRAME_W,
                    Pop::new(K::Failed, false).reason(RemoteRowReason::Occupied),
                );
            },
        );
        for (label, kind) in [
            (
                "force-detached while connecting, before a screen · Connect",
                K::Server,
            ),
            (
                "held — another row of the same remote workspace was force-detached, or any of them after a restart · Connect",
                K::Held,
            ),
            (
                "the user chose Disconnect while it was connecting · held like any user Disconnect · Connect",
                K::User,
            ),
            (
                "not connected — the active workspace of a window that is not focused · connects when that window is focused",
                K::Idle,
            ),
        ] {
            labelled(ui, theme, label, |ui| {
                frame(ui, theme, FRAME_W, Pop::new(kind, false));
            });
        }
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for reason in [
            RemoteRowReason::ProfileMissing,
            RemoteRowReason::WorkspaceMissing,
            RemoteRowReason::Occupied,
            RemoteRowReason::Chain,
            RemoteRowReason::Endpoint,
            RemoteRowReason::SelfInstance,
            RemoteRowReason::Incompatible,
            RemoteRowReason::TargetChanged,
        ] {
            let (label, pop) = reason_specimen(reason);
            labelled(ui, theme, &label, |ui| frame(ui, theme, FRAME_W, pop));
        }
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in langs() {
            labelled(ui, theme, &format!("{lang} · connecting"), |ui| {
                frame(
                    ui,
                    theme,
                    FRAME_W,
                    Pop::new(K::Connecting, false).lang(lang),
                );
            });
            labelled(ui, theme, &format!("{lang} · failed · chain"), |ui| {
                frame(
                    ui,
                    theme,
                    FRAME_W,
                    Pop::new(K::Failed, false)
                        .reason(RemoteRowReason::Chain)
                        .lang(lang),
                );
            });
            labelled(ui, theme, &format!("{lang} · held"), |ui| {
                frame(ui, theme, FRAME_W, Pop::new(K::Held, false).lang(lang));
            });
        }
        labelled(
            ui,
            theme,
            "narrow workspace — the width less space-md each side",
            |ui| {
                frame(ui, theme, NARROW_W, narrow_specimen());
            },
        );
    });
    meta(
        ui,
        theme,
        &[
            (
                "ground",
                "the workspace content area in bg-app — no tab bar, no pane, no scrim",
            ),
            (
                "popup",
                "Workspace-scope, centred in the content area · 360 wide, at most the area less space-md each side · no title bar, no ×, no drag",
            ),
            (
                "frame",
                "bg-panel · 1px border-strong · radius · shadow-popover (no scrim under it)",
            ),
            (
                "inset · gaps",
                "space-md all round and between blocks · space-xs between the two fields",
            ),
            (
                "head",
                "remote glyph 16 in accent-remote-raised + the row name, body semibold, end-elided",
            ),
            (
                "fields",
                "Profile / Remote workspace — caption labels text-muted · values mono caption text-secondary, end-elided",
            ),
            (
                "state block",
                "title body semibold text-primary + body text-secondary · warning glyph 14 (accent-warning-glyph) only for failed, timed out and closed elsewhere",
            ),
            (
                "remote disconnected",
                "the remote Tasty force-detached this row's own first attempt in this run, before it had a screen · no glyph · title remote.row.popup.user_title · body remote.row.popup.server_body · Connect enabled",
            ),
            (
                "held",
                "the row is held by its remote workspace's force-detach mark and lost no connection of its own · no glyph · title remote.row.popup.idle_title · body remote.row.popup.held_body · Connect enabled",
            ),
            (
                "user disconnected before connecting",
                "Disconnect while it is Connecting… (no screen in this run yet) · the bare workspace form, shadow-popover, no glyph · title remote.row.popup.user_title · body remote.row.popup.user_body_stay · Connect enabled · row mark the plain disconnected word, no warning mark",
            ),
            (
                "not connected",
                "title remote.row.popup.idle_title, no body, no glyph, Connect enabled · only while nothing holds the row and nothing is trying it · never after a failed attempt, a Disconnect or a remote force detach",
            ),
            (
                "action",
                "one primary sm button, right: Connect · while trying: disabled, Spinner 12, Connecting…",
            ),
            (
                "close",
                "not in the popup — Close locally is in the row menu",
            ),
            (
                "focus",
                "never moved: an agent that starts a connection changes the row mark only",
            ),
        ],
        &[
            TokenChip::new("bg-panel", "popup", theme.bg_panel().to_egui()),
            TokenChip::new(
                "border-strong",
                "popup edge",
                theme.border_strong().to_egui(),
            ),
            TokenChip::without_color("shadow-popover", "popup lift, no scrim"),
            TokenChip::new(
                "accent-remote-raised",
                "head glyph",
                theme.accent_remote_raised().to_egui(),
            ),
            TokenChip::new(
                "accent-warning-glyph",
                "failed glyph",
                theme.accent_warning_glyph().to_egui(),
            ),
            TokenChip::without_color("size-360", "popup width"),
        ],
    );
    note(
        ui,
        theme,
        "Copy keys are remote.row.popup.* and remote.row.reason.*. Connect is for a row that has not connected in this run; a row that had a screen says Reconnect, the child graph's word (child_graph.reconnect), because it is the same action.",
    );
    dont(
        ui,
        theme,
        "Don't put Close locally beside Connect. The popup is about the connection; a removal next to the main button turns a missed click into a lost row.",
    );
}

fn draw_last_screen(ui: &mut egui::Ui, theme: &Theme) {
    use RemoteRowPopupKind as K;
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, pop) in [
            (
                "reconnecting — automatic, up to the set time",
                Pop::new(K::Reconnecting, true),
            ),
            ("disconnected — the time ran out", Pop::new(K::GaveUp, true)),
            (
                "disconnected — the user chose Disconnect (L1 a)",
                Pop::new(K::User, true),
            ),
            (
                "disconnected — the remote Tasty force-detached this row · Reconnect",
                Pop::new(K::Server, true),
            ),
            (
                "held — another row of the same remote workspace was force-detached · reconnecting stops · Reconnect",
                Pop::new(K::Held, true),
            ),
            (
                "closed — the remote workspace is gone: another client or the remote Tasty closed it, or a Reconnect found it missing · Reconnect disabled",
                Pop::new(K::Closed, true),
            ),
        ] {
            labelled(ui, theme, label, |ui| frame(ui, theme, FRAME_W, pop));
        }
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in langs() {
            for (word, kind) in [
                ("reconnecting", K::Reconnecting),
                ("timed out", K::GaveUp),
                ("disconnected by the remote Tasty", K::Server),
                ("closed elsewhere", K::Closed),
            ] {
                labelled(ui, theme, &format!("{lang} · {word}"), |ui| {
                    frame(ui, theme, FRAME_W, Pop::new(kind, true).lang(lang));
                });
            }
        }
    });
    meta(
        ui,
        theme,
        &[
            (
                "shown",
                "a row that was connected in this run and is not now — never after a restart",
            ),
            (
                "last screen",
                "drawn as it was, no blur, no change to terminal content (0 ms) · inert under the scrim (R-58 Q1)",
            ),
            (
                "cover",
                "scrim-bg clipped to the workspace content area (tab bar and panes) — sidebar, status bar and other windows stay clear",
            ),
            (
                "pointer",
                "the scrim takes it · no selection, copy, scroll, link or picker on the last screen while the row is not connected, reconnecting and resync included",
            ),
            (
                "popup",
                "same as on the bare workspace · shadow-modal, because it is centred over a scrim",
            ),
            (
                "reconnecting",
                "title Connection lost · body: the reconnect time in s · button disabled, Spinner 12, Reconnecting…",
            ),
            (
                "timed out",
                "warning glyph · Reconnection timed out · how long it tried · Reconnect",
            ),
            (
                "user disconnected",
                "no glyph · Disconnected · user_body_stay (L1 a) · Reconnect",
            ),
            (
                "remote disconnected",
                "the remote Tasty force-detached this row while it was connected (surface or workspace) · no glyph · title remote.row.popup.user_title · body remote.row.popup.server_body · Reconnect enabled",
            ),
            (
                "held over the last screen",
                "another saved row of the same remote workspace was force-detached while this row had its last screen (connected, reconnecting or timed out) · the hold stops its reconnecting · no glyph · title remote.row.popup.user_title · body remote.row.popup.held_body · Reconnect enabled",
            ),
            (
                "failed",
                "warning glyph · Connection failed · reason · Reconnect",
            ),
            (
                "closed elsewhere",
                "warning glyph · remote.row.popup.closed_title · body remote.row.reason.workspace_missing · Reconnect disabled, not hidden",
            ),
            (
                "reconnect time 0",
                "no reconnecting state: the drop goes straight to timed out with 0 s",
            ),
            (
                "links, picker",
                "a link tooltip or picker open when the row drops (into reconnecting too) closes, and does not reopen when the row connects again (Q1-a)",
            ),
        ],
        &[
            TokenChip::new(
                "scrim-bg",
                "cover over the last screen",
                theme.scrim().to_egui(),
            ),
            TokenChip::without_color("shadow-modal", "popup over the scrim"),
        ],
    );
    note(
        ui,
        theme,
        "Toasts: a saved remote row shows no connection toasts (mirror_disconnected, mirror_reconnecting, mirror_reconnected, mirror_reconnect_giveup). The row mark and the popup tell it. An agent mirror does not reconnect, so it gets none of the three reconnect toasts; when it drops it only shows mirror_disconnected. One toast can still name a saved row's failure: mirror_connect_failed, raised when a connection from the Add remote workspace popup (Connect, or Create & connect once created) took over a row that had no screen in this run and then failed (Overlays › Connect failed toast, remote-connect-failed-toast). It never comes for the rows drawn here: for a row that still holds its last screen, Connect in that popup becomes the row's own reconnect and raises no toast. It shows in the window that has the row, which need not be the window where Connect was pressed, and not when that window was closed or shows another View; the row keeps its own notice of the same failure after the card is gone. The row's own attempts (opened, on screen, reconnecting, an agent's request) never raise it.",
    );
    dont(
        ui,
        theme,
        "Don't animate the cover or the screen under it. The only motion is the button's spinner while Tasty is trying.",
    );
}

/// 행 무대의 경우: 설명, 상태, 이유 유무, 실행 수.
/// 행·레일 표본. 셋째 값은 표지·칩을 그리는 이유이며 시안 `remote-row.jsx`의 두 이유 행과 같다.
const ROWS: [(&str, RemoteRowState, Option<RemoteRowReason>); 7] = [
    ("connected", RemoteRowState::Connected, None),
    ("connecting", RemoteRowState::Connecting, None),
    ("reconnecting", RemoteRowState::Reconnecting, None),
    (
        "disconnected (last screen kept)",
        RemoteRowState::Disconnected,
        None,
    ),
    (
        "not connected (after a restart)",
        RemoteRowState::NotConnected,
        None,
    ),
    (
        "disconnected + reason",
        RemoteRowState::Disconnected,
        Some(RemoteRowReason::Occupied),
    ),
    (
        "not connected + reason",
        RemoteRowState::NotConnected,
        Some(RemoteRowReason::ProfileMissing),
    ),
];

/// 이번 실행에서 원격 workspace 가 없다고 확인된 행(시안 `CLOSED_ROWS`). 행은 자기 상태에 workspace_missing
/// 이유를 단 모양이고, closed 는 팝업과 행 메뉴만 바꾼다.
const CLOSED_ROWS: [(&str, RemoteRowState, Option<RemoteRowReason>); 2] = [
    (
        "closed — had a screen in this run",
        RemoteRowState::Disconnected,
        Some(RemoteRowReason::WorkspaceMissing),
    ),
    (
        "closed — no screen in this run",
        RemoteRowState::NotConnected,
        Some(RemoteRowReason::WorkspaceMissing),
    ),
];

/// 이유 표본의 프로필 이름. 프로필이 없어진 이유는 시안처럼 옛 이름을 가리킨다.
fn reason_profile(reason: RemoteRowReason) -> &'static str {
    if reason == RemoteRowReason::ProfileMissing {
        "host-old"
    } else {
        PROFILE
    }
}

/// 행 표지·레일 칩 툴팁. 본체 `sidebar/remote_row.rs::row_tip`처럼 무엇인지, 프로필 → 원격 workspace,
/// 인자를 채운 이유 문장 순이다. 원격 workspace는 시안처럼 행 이름이다.
fn reason_tip(lang: &str, reason: RemoteRowReason) -> String {
    let profile = reason_profile(reason);
    let arg = if reason.names_profile() {
        profile
    } else {
        NAME
    };
    format!(
        "{}\n{profile} \u{2192} {NAME}\n{}",
        t_lang(lang, "attach.mirror_workspace"),
        fill(t_lang(lang, reason.key()), arg)
    )
}

fn row(
    ui: &mut egui::Ui,
    theme: &Theme,
    lang: &'static str,
    state: RemoteRowState,
    reason: Option<RemoteRowReason>,
    active: bool,
) -> Option<egui::Rect> {
    let mut mark = None;
    let row_state = if active {
        RowState::Selected
    } else {
        RowState::Rest
    };
    egui::Frame::new()
        .fill(row_state.fill(theme))
        .inner_margin(egui::Margin::symmetric(
            theme.workspace_row_padding_x().value() as i8,
            theme.spacing_xs.value() as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ROWS_W.value() - theme.workspace_row_padding_x().value() * 2.0);
            ui.horizontal(|ui| {
                // 본체 카드처럼 점 칸 높이는 제목 한 줄 높이다.
                let title_row_h = ui.fonts(|f| {
                    f.row_height(&egui::FontId::proportional(theme.font_size_body.value()))
                });
                let (dot, _) = ui.allocate_exact_size(
                    egui::vec2(theme.workspace_dot_slot().value(), title_row_h),
                    egui::Sense::hover(),
                );
                let color = match (state == RemoteRowState::Connected, active) {
                    (true, true) => theme.status_dot_success_active(),
                    (true, false) => theme.status_dot_success(),
                    (false, true) => theme.status_dot_idle_active(),
                    (false, false) => theme.status_dot_idle(),
                };
                ui.painter().circle_filled(
                    dot.center(),
                    theme.badge_dot_size().value() * 0.5,
                    color.to_egui(),
                );
                // 본체 사이드바처럼 사이드바 배경 위에 행 채움을 받침으로 겹쳐 LNB 로딩을 그린다.
                if state.attempting() {
                    ui.painter()
                        .rect_filled(dot, 0.0, theme.bg_sidebar().to_egui());
                    paint_loading_overlay(
                        ui,
                        theme,
                        dot,
                        LoadingPlacement::Lnb,
                        row_state.fill(theme),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(reason) = reason {
                        let resp = attach_refusal_mark(ui, theme, &reason_tip(lang, reason));
                        mark = Some(resp.rect);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(NAME)
                                .size(theme.font_size_body.value())
                                .color(theme.text_secondary().to_egui()),
                        );
                    });
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(theme.workspace_dot_slot().value() + ui.spacing().item_spacing.x);
                let glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
                    REMOTE.image(rect.height(), c).paint_at(ui, rect);
                };
                remote_row_line(
                    ui,
                    theme,
                    &glyph,
                    Some(state),
                    row_state,
                    active,
                    "remote",
                    &|key| t_lang(lang, key).to_owned(),
                );
            });
        });
    mark
}

fn rows(ui: &mut egui::Ui, theme: &Theme, lang: &'static str, active: bool) {
    rows_of(ui, theme, lang, active, &ROWS);
}

fn rows_of(
    ui: &mut egui::Ui,
    theme: &Theme,
    lang: &'static str,
    active: bool,
    list: &[(&str, RemoteRowState, Option<RemoteRowReason>)],
) {
    ui.allocate_ui_with_layout(
        egui::vec2(ROWS_W.value(), 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(ROWS_W.value());
            egui::Frame::new()
                .fill(theme.bg_sidebar().to_egui())
                .stroke(egui::Stroke::new(
                    theme.border_width.value(),
                    theme.border_frame().to_egui(),
                ))
                .corner_radius(theme.corner_radius.value())
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for &(_, state, reason) in list {
                        row(ui, theme, lang, state, reason, active);
                    }
                });
        },
    );
}

/// `list`의 레일 표본을 그리고 이유가 있는 아바타 rect를 돌려준다(시험이 hover 자리로 쓴다).
fn rail(
    ui: &mut egui::Ui,
    theme: &Theme,
    list: &[(&str, RemoteRowState, Option<RemoteRowReason>)],
) -> Vec<egui::Rect> {
    let mut reasoned = Vec::new();
    egui::Frame::new()
        .fill(theme.bg_sidebar().to_egui())
        .corner_radius(theme.corner_radius.value())
        .inner_margin(egui::Margin::same(theme.spacing_sm.value() as i8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &(label, state, reason) in list {
                    ui.allocate_ui(
                        egui::vec2(RAIL_CELL_W.value(), AVATAR.value() * 2.0),
                        |ui| {
                            ui.vertical_centered(|ui| {
                                ui.set_max_width(RAIL_CELL_W.value());
                                let (avatar, resp) = ui.allocate_exact_size(
                                    egui::vec2(AVATAR.value(), AVATAR.value()),
                                    egui::Sense::hover(),
                                );
                                let p = ui.painter();
                                p.text(
                                    avatar.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "T",
                                    egui::FontId::monospace(theme.font_size_body.value()),
                                    theme.text_muted().to_egui(),
                                );
                                if state.attempting() {
                                    paint_loading_overlay(
                                        ui,
                                        theme,
                                        avatar,
                                        LoadingPlacement::Rail,
                                        egui::Color32::TRANSPARENT,
                                    );
                                }
                                if state == RemoteRowState::Connected {
                                    paint_workspace_mirror_chip(ui, theme, avatar);
                                } else {
                                    paint_workspace_mirror_chip_offline(ui, theme, avatar);
                                }
                                if let Some(reason) = reason {
                                    paint_attach_refusal_chip(
                                        ui,
                                        theme,
                                        avatar,
                                        theme.bg_sidebar().into(),
                                    );
                                    attach_refusal_avatar_tooltip(
                                        ui,
                                        theme,
                                        &resp,
                                        &reason_tip("en", reason),
                                        None,
                                    );
                                    reasoned.push(avatar);
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(label)
                                            .monospace()
                                            .size(theme.font_size_micro.value())
                                            .color(theme.text_muted().to_egui()),
                                    )
                                    .wrap(),
                                );
                            });
                        },
                    );
                }
            });
        });
    reasoned
}

fn draw_marks(ui: &mut egui::Ui, theme: &Theme) {
    stage(ui, theme, StageVariant::Wrap, |ui| {
        labelled(ui, theme, "inactive rows", |ui| {
            rows(ui, theme, "en", false)
        });
        labelled(ui, theme, "active rows", |ui| rows(ui, theme, "en", true));
        labelled(ui, theme, "rail", |ui| {
            ui.set_max_width(RAIL_CELL_W.value() * 4.5);
            rail(ui, theme, &ROWS);
        });
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in langs() {
            labelled(ui, theme, lang, |ui| rows(ui, theme, lang, false));
        }
    });
    // 시안 view `remote-row-marks-closed`: 팝업이 Remote workspace closed 를 말하는 동안의 행.
    stage(ui, theme, StageVariant::Wrap, |ui| {
        labelled(ui, theme, "remote workspace closed · inactive rows", |ui| {
            rows_of(ui, theme, "en", false, &CLOSED_ROWS)
        });
        labelled(ui, theme, "remote workspace closed · active rows", |ui| {
            rows_of(ui, theme, "en", true, &CLOSED_ROWS)
        });
        labelled(ui, theme, "remote workspace closed · rail", |ui| {
            rail(ui, theme, &CLOSED_ROWS);
        });
    });
    meta(
        ui,
        theme,
        &[
            (
                "connected",
                "REMOTE info Tag in the remote hue + the workspace's own dot and running count — unchanged",
            ),
            (
                "off the live state",
                "REMOTE default Tag + status word: caption, text-muted (text-on-active on the active row), end-elided",
            ),
            (
                "words",
                "connecting · reconnecting (status_bar.remote_reconnecting) · disconnected (status_bar.remote_disconnected) · not connected",
            ),
            (
                "dot slot",
                "trying: the LNB loading spinner · otherwise not live: idle dot · running count hidden",
            ),
            (
                "reason",
                "alertTriangle in attach-refusal-glyph after the name · tooltip: what it is, profile → remote workspace, the reason",
            ),
            (
                "remote workspace closed",
                "the workspace_missing reason on the row's own state: disconnected when it had a screen in this run, not connected when it had none · the same reason mark and tooltip as any reason, no word of its own · Connect or Reconnect is disabled in the popup and the row menu, not here · in this run only",
            ),
            (
                "rail BR chip",
                "live: unchanged · not live: 1px border-control, glyph-dim remote glyph on workspace-mirror-chip-bg",
            ),
            (
                "rail trying",
                "the 28 loading ring around the initial; corner chips draw above it",
            ),
            (
                "rail TL chip",
                "the reason chip — alertTriangle 8 on bg-sidebar",
            ),
            (
                "row order",
                "after the name, move glyph · reason mark · badge group · gap = row item spacing (space-sm) · badges stay rightmost so counts line up down the list · the mark never replaces a badge",
            ),
            (
                "rail corners",
                "top-left reason chip (12, alertTriangle 8 on bg-sidebar) · top-right attention dot · bottom-left move chip · bottom-right remote chip · all four can show at once, with no priority rule · same tooltip as the row · not clickable",
            ),
            (
                "agent use (N2)",
                "the row goes to connecting and back; focus stays where it is",
            ),
        ],
        &[
            TokenChip::new("tag-fg", "REMOTE, not live", theme.tag_fg().to_egui()),
            TokenChip::new("text-muted", "status word", theme.text_muted().to_egui()),
            TokenChip::new(
                "attach-refusal-glyph",
                "reason mark",
                theme.attach_refusal_glyph().to_egui(),
            ),
            TokenChip::without_color("attach-refusal-chip-size", "→ avatar-chip-size 12"),
            TokenChip::without_color(
                "attach-refusal-chip-glyph-size",
                "→ avatar-chip-glyph-size 8",
            ),
            TokenChip::new(
                "border-control",
                "rail chip edge, not live",
                theme.border_control().to_egui(),
            ),
            TokenChip::new(
                "glyph-dim",
                "rail chip glyph, not live",
                theme.glyph_dim().to_egui(),
            ),
        ],
    );
    note(
        ui,
        theme,
        "A failed connection shows no banner, and a row's own attempt (opened, on screen, reconnecting, an agent's request) shows no toast. The connection popup shows the reason, which remains available in the row mark and rail chip tooltips. The one toast is for a connection the user started with Connect in the Add remote workspace popup: when it fails, the window where Connect was pressed shows mirror_connect_failed with the reason (Overlays › Connect failed toast), unless that window was closed or shows another View by then. If that attempt had taken over this row, which happens only to a row with no screen in this run, the toast shows in the window that has this row instead, and the row and the toast report the same failure together. They read the same for target changed, incompatible and a mirror of a mirror. For any other error the toast carries the error's own text while the row shows the reason it sorts the error into. After a force-detach before the connection was installed the toast says so in its own words while the row takes its force-detached form. A row that still holds its screen is reconnected as its own attempt instead, with no toast.",
    );
    dont(
        ui,
        theme,
        "Don't drop the REMOTE tag when the connection is down. It is what the row is; the word next to it says how it stands.",
    );
}

#[cfg(test)]
#[path = "layouts_remote_row_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "layouts_remote_row_tooltip_tests.rs"]
mod tooltip_tests;
