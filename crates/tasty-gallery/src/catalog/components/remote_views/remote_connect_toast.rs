//! Overlays › Add remote workspace › 연결 실패 토스트 — 시안
//! `vendor/gallery/overlays-windows/remote-connect-toast.jsx` Spec `remote-connect-failed-toast`.
//! 카드는 본체와 같은 공용 단일 카드 함수이고 모서리 틀은 폰트 거절 토스트의 `main_corner`다.
//! 문구는 본체 lang 이고 조립은 본체 `App::toast_attach_failure`와 같은 규칙이다(기본 문장 뒤 괄호 안 사유,
//! 사유만 `tasty_i18n::fit_fragment`로 줄인다). 오류를 사유로 나누는 일은 본체가 하고 여기서는 결과만 보인다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::RemoteRowReason;

use super::super::settings_pages::settings_font_rejected::{CornerFit, main_corner, themes};
use crate::catalog::spec::{TokenChip, body_column_width, dont, meta, note};
use crate::catalog::toast_card::ToastKind;
use crate::i18n::t_lang;

/// 표본 프로필 이름.
pub(crate) const PROFILE: &str = "host";
/// en target_changed 사유에 남는 자리(26자)보다 긴 프로필 이름. 사유가 줄어든다.
pub(crate) const LONG_PROFILE: &str = "build-farm-eu-west-2-staging-mirror";
/// chain 사유를 채우는 원격 workspace 번호.
pub(crate) const REMOTE_NUMBER: &str = "3";
/// 번역 없는 오류를 대신하는 표본 글. 앱 문구가 아니다.
pub(crate) const RAW_SAMPLE: &str = "connection refused";
/// 시안 `REMOTE_CONNECT_TOAST_LANGS`.
pub(crate) const LANGS: [&str; 4] = ["en", "ko", "ja", "zh-Hans"];

/// `--tasty-size-320`: 테마 틀 하나의 기준 폭(시안 `ThemeFrame`의 `flex: 1 1 size-320`, 테두리 포함).
const THEME_FRAME_BASIS: LogicalPx = LogicalPx(320.0);

/// 시안 View 셋의 이름과 라벨. 이름은 식별자로만 쓰고 화면에는 라벨을 그린다(시안 `View`).
pub(crate) const VIEWS: [(&str, &str); 3] = [
    (
        "remote-connect-toast-reasons",
        "Every reason, en — profile host, remote workspace number 3",
    ),
    (
        "remote-connect-toast-languages",
        "Every language — the longest reason and the shortest",
    ),
    (
        "remote-connect-toast-shortened",
        "Shortened — en target_changed with a 35-character profile name, 200 characters in all",
    ),
];

/// 토스트 괄호 안에 들어가는 사유.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reason<'a> {
    /// `remote.row.reason.target_changed`, 프로필 이름.
    TargetChanged(&'a str),
    /// `remote.row.reason.incompatible`, 프로필 이름.
    Incompatible(&'a str),
    /// `remote.row.reason.chain`, 원격 workspace 번호.
    Chain(&'a str),
    /// `cli.attach.force_detached`.
    ForceDetached,
    /// 번역 없는 오류 원문.
    Raw(&'a str),
}

/// `lang`의 사유 문장. 사유 셋은 저장 행 팝업과 같은 키·인자 규칙(`RemoteRowReason`)을 쓴다.
pub(crate) fn reason(lang: &str, reason: Reason<'_>) -> String {
    let fill = |r: RemoteRowReason, arg: &str| tasty_i18n::fill_args(t_lang(lang, r.key()), &[arg]);
    match reason {
        Reason::TargetChanged(profile) => fill(RemoteRowReason::TargetChanged, profile),
        Reason::Incompatible(profile) => fill(RemoteRowReason::Incompatible, profile),
        Reason::Chain(number) => fill(RemoteRowReason::Chain, number),
        Reason::ForceDetached => t_lang(lang, "cli.attach.force_detached").to_owned(),
        Reason::Raw(text) => text.to_owned(),
    }
}

/// 카드 글: 본체 `App::toast_attach_failure`와 같은 조립.
pub(crate) fn toast_text(lang: &str, reason: &str) -> String {
    let base = t_lang(lang, "attach.toast.mirror_connect_failed");
    tasty_i18n::fit_fragment(reason, |f| format!("{base} ({f})"))
}

/// View 하나의 카드들: (카드 라벨, 카드 글). `view`는 `VIEWS`의 순번이다.
pub(crate) fn view_cards(view: usize) -> Vec<(String, String)> {
    let card = |label: &str, lang: &str, r: Reason<'_>| {
        (label.to_owned(), toast_text(lang, &reason(lang, r)))
    };
    match view {
        0 => vec![
            card(
                "target_changed · the longest reason",
                "en",
                Reason::TargetChanged(PROFILE),
            ),
            card("incompatible", "en", Reason::Incompatible(PROFILE)),
            card(
                "chain · filled with the remote workspace number",
                "en",
                Reason::Chain(REMOTE_NUMBER),
            ),
            card(
                "force-detached before the connection was installed",
                "en",
                Reason::ForceDetached,
            ),
            card(
                "any other error · its own text, not translated (sample text)",
                "en",
                Reason::Raw(RAW_SAMPLE),
            ),
        ],
        1 => LANGS
            .iter()
            .flat_map(|lang| {
                [
                    card(
                        &format!("{lang} · target_changed"),
                        lang,
                        Reason::TargetChanged(PROFILE),
                    ),
                    card(
                        &format!("{lang} · force-detached"),
                        lang,
                        Reason::ForceDetached,
                    ),
                ]
            })
            .collect(),
        _ => vec![card(
            &format!("profile {LONG_PROFILE} · the reason loses its middle"),
            "en",
            Reason::TargetChanged(LONG_PROFILE),
        )],
    }
}

pub fn spec() -> crate::catalog::Spec {
    crate::catalog::spec(
        "remote-connect-failed-toast",
        "Connect failed toast",
        Some(
            "a connection this popup handed over (Connect, or Create & connect once created) that then fails raises one danger card in the window where Connect was pressed, or in the window that has the saved row it took over · not raised when that window was closed or shows another View · base sentence + the reason in parentheses",
        ),
        draw,
    )
}

/// 시안 `.fixed-view`: 틀 위·밖의 캡션, 그 아래 bg-panel 틀(여백 `space-md`). `add`는 틀 안쪽 폭을 받는다.
fn view(
    ui: &mut egui::Ui,
    th: &Theme,
    name: &str,
    label: &str,
    width: f32,
    add: impl FnOnce(&mut egui::Ui, f32),
) {
    ui.push_id(name, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(width);
                ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
                ui.label(
                    egui::RichText::new(label)
                        .monospace()
                        .size(th.font_size_caption.value())
                        .color(th.text_secondary().to_egui()),
                );
                let pad = th.spacing_md.value();
                let border = th.border_width.value();
                let inner = (width - pad * 2.0 - border * 2.0).max(0.0);
                egui::Frame::new()
                    .fill(th.bg_panel().to_egui())
                    .stroke(egui::Stroke::new(border, th.border_default().to_egui()))
                    .corner_radius(th.corner_radius.value())
                    .inner_margin(egui::Margin::same(pad as i8))
                    .show(ui, |ui| {
                        ui.set_width(inner);
                        add(ui, inner);
                    });
            },
        );
    });
}

/// 시안 `ThemePair`: 테마 틀 둘. 기준 폭 둘과 간격이 줄에 들어가면 나란히 남는 폭을 똑같이 나누고,
/// 아니면 Latte 가 다음 줄로 내려간다. `render`는 테마와 틀 안쪽 폭을 받는다.
fn theme_pair(
    ui: &mut egui::Ui,
    theme: &Theme,
    width: f32,
    render: impl Fn(&mut egui::Ui, &Theme, f32),
) {
    let gap = theme.spacing_md.value();
    let side_by_side = width >= THEME_FRAME_BASIS.value() * 2.0 + gap;
    let frame_w = if side_by_side {
        (width - gap) / 2.0
    } else {
        width
    };
    let frames = |ui: &mut egui::Ui| {
        for (name, th) in &themes(theme) {
            ui.push_id(*name, |ui| theme_frame(ui, th, name, frame_w, &render));
        }
    };
    if side_by_side {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            frames(ui);
        });
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = gap;
            frames(ui);
        });
    }
}

/// 시안 `ThemeFrame`: 그 테마의 bg-app 바탕, 테두리, 여백 `space-md`, 맨 위 테마 이름.
fn theme_frame(
    ui: &mut egui::Ui,
    th: &Theme,
    name: &str,
    width: f32,
    render: &impl Fn(&mut egui::Ui, &Theme, f32),
) {
    let pad = th.spacing_md.value();
    let border = th.border_width.value();
    let inner = (width - pad * 2.0 - border * 2.0).max(0.0);
    egui::Frame::new()
        .fill(th.bg_app().to_egui())
        .stroke(egui::Stroke::new(border, th.border_default().to_egui()))
        .corner_radius(th.corner_radius.value())
        .inner_margin(egui::Margin::same(pad as i8))
        .show(ui, |ui| {
            ui.set_width(inner);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = th.spacing_sm.value();
                ui.label(
                    egui::RichText::new(name)
                        .size(th.font_size_caption.value())
                        .strong()
                        .color(th.text_secondary().to_egui()),
                );
                render(ui, th, inner);
            });
        });
}

/// Connect failed toast.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    // 앞선 넓은 예제가 늘린 가용 폭이 아니라 이번 프레임의 본문 열 폭에서 배치를 정한다.
    let width = body_column_width(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_md.value();
        for (i, (name, label)) in VIEWS.iter().enumerate() {
            let cards = view_cards(i);
            view(ui, theme, name, label, width, |ui, row| {
                theme_pair(ui, theme, row, |ui, th, inner| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = th.spacing_md.value();
                        for (label, text) in &cards {
                            main_corner(
                                ui,
                                th,
                                label,
                                ToastKind::Error,
                                CornerFit::Column(inner),
                                std::slice::from_ref(text),
                            );
                        }
                    });
                });
            });
        }
    });
    meta(
        ui,
        theme,
        &[
            (
                "card",
                "Toast variant danger, which is ToastKind::Error in the app · rail and body, no icon, no hint, no button",
            ),
            (
                "text",
                "base sentence attach.toast.mirror_connect_failed + space + the reason in parentheses",
            ),
            (
                "reason",
                "remote.row.reason.target_changed and remote.row.reason.incompatible, filled with the profile name · remote.row.reason.chain, filled with the remote workspace number · cli.attach.force_detached when the remote Tasty force-detached a ready connection before it was installed · any other error: its own text, in the language it came in · the first three are also the saved row's sentences; the last two are the toast's alone",
            ),
            ("unknown profile name", "filled as ?"),
            (
                "length",
                "200 characters at most · only the reason is shortened, in its middle, with one … (about a third of what fits before it, the rest after it) · the base sentence and the parentheses stay whole",
            ),
            (
                "shortened from",
                "a profile name longer than 26 characters in en, 106 in ko and ja, 141 in zh-Hans, for target_changed, the longest reason",
            ),
            (
                "long text",
                "wraps inside toast-max-width · the card grows down, never wider",
            ),
            (
                "once",
                "one request per failed attempt · a request with the same text in the same window merges into the earlier card only while that card is new or held under the pointer; other repeats stack as cards of their own (docs/design/systems/toast.md, merge and limit)",
            ),
            (
                "scope",
                "Window: the window where Connect was pressed · when the attempt took over a saved row: the window that has that row, which can be another window · not raised when that window was closed or shows another View",
            ),
            (
                "raised for",
                "a connection the popup handed over to be installed: Connect on a listed remote workspace · Create & connect after the workspace was created",
            ),
            (
                "not raised",
                "a saved row's own attempts (opened, on screen, reconnecting), an automatic attach, a request over IPC · Connect on a remote workspace whose saved row still holds its screen from this run: it becomes that row's reconnect and moves to the row, and a failure shows in the row's connection popup only",
            ),
            (
                "with a saved row",
                "when the attempt had taken over a saved row, the row reports the same failure by itself: its mark, its tooltips and its connection popup (Layouts › a saved remote workspace) · target_changed, incompatible and chain read the same in both · for any other error the row shows the reason it sorts the error into, so its sentence can differ from the error text in the card · after a force-detach before the connection was installed the row takes its force-detached form, not a failed reason · a failure does not switch to the row: its mark and tooltips are in that window with the card, its connection popup only when the row is the active workspace there, and the card draws above that popup · the toast answers the press, the row keeps its notice after the card is gone",
            ),
            (
                "position",
                "the toast stack of the window in scope, as any Window toast · drawn here in the main window's corner, toast-stack-offset-bottom",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger",
                "rail",
                egui::Color32::from(theme.toast_accent_danger()),
            ),
            TokenChip::without_color("toast-max-width", "card cap"),
            TokenChip::without_color("toast-stack-offset-bottom", "main window offset"),
        ],
    );
    note(
        ui,
        theme,
        "Copy. attach.toast.mirror_connect_failed and cli.attach.force_detached are existing app keys, four languages each. The remote.row.reason.* sentences are the saved row's. The toast adds no words of its own. The shortened frame follows the app's length rule, so its cut points are the ones the app gives for this text. No token and no toast kind was added.",
    );
    dont(
        ui,
        theme,
        "Don't shorten the base sentence or drop the parentheses to make room. The base says what failed in every language; the reason is the part that can lose its middle.",
    );
}
