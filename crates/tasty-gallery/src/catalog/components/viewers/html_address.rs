//! Shared address-band specimens. Page pixels are illustrative host placeholders, not WebViews.
use crate::catalog::spec::{self, StageVariant};
use crate::i18n::{t, t_fmt};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HtmlAddressAction, HtmlAddressKind as Kind, HtmlAddressLabels, HtmlAddressState,
    HtmlAddressView, HtmlScriptBannerState, HtmlScriptBannerView, WebviewPageState,
    html_address_bar, html_script_banner, webview_page_tile,
};

pub(crate) mod remote;

// Specimen frame sizes from the address-band design; these are not product control sizes.
const W: LogicalPx = LogicalPx(460.0);
const NARROW: LogicalPx = LogicalPx(360.0);
const H: LogicalPx = LogicalPx(240.0);
const STACK_W: LogicalPx = LogicalPx(560.0);
const STACK_H: LogicalPx = LogicalPx(300.0);

fn labels() -> HtmlAddressLabels<'static> {
    HtmlAddressLabels {
        placeholder: t("html_address.placeholder"),
        back: t("html_address.back"),
        forward: t("html_address.forward"),
        reload: t("html_address.reload"),
        disconnected: t("html_address.disconnected"),
    }
}

pub fn draw_states(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (index, label, kind, address, page, editing, error) in [
            (0, "1 · empty tab", Kind::Empty, "", "empty", false, None),
            (
                1,
                "2 · local file",
                Kind::Local,
                "~/work/tasty/target/report.html",
                "page",
                false,
                None,
            ),
            (
                2,
                "3 · web page",
                Kind::Web,
                "https://docs.example.com/guide/getting-started#install",
                "page",
                false,
                None,
            ),
            (
                3,
                "4 · loading — Reload slot spins",
                Kind::Web,
                "https://docs.example.com/guide/",
                "loading",
                false,
                None,
            ),
            (
                4,
                "5 · load failed — attempted address",
                Kind::Web,
                "https://offline.example",
                "failed",
                false,
                None,
            ),
            (
                5,
                "6 · editing — draft preserved",
                Kind::Local,
                "~/work/tasty/target/rep",
                "page",
                true,
                None,
            ),
            (
                6,
                "7a · input error — missing file",
                Kind::Local,
                "/tmp/x/missing.html",
                "page",
                true,
                Some(t_fmt("html_address.not_found", "/tmp/x/missing.html")),
            ),
            (
                7,
                "7b · input error — no base",
                Kind::Empty,
                "docs/index.html",
                "empty",
                true,
                Some(t("html_address.no_base").into()),
            ),
        ] {
            spec::cluster(ui, theme, label, |ui| {
                let mut state = HtmlAddressState {
                    buffer: address.into(),
                    editing,
                    error,
                };
                tile(
                    ui,
                    theme,
                    index,
                    W,
                    H,
                    &mut state,
                    &HtmlAddressView {
                        address,
                        committed_address: if page == "failed" {
                            "https://example.com/previous"
                        } else {
                            address
                        },
                        kind,
                        can_back: index > 0,
                        can_forward: index == 2,
                        loading: page == "loading",
                        disconnected: false,
                        skipped: (kind == Kind::Mirror)
                            .then_some(("1 skipped", "Declined: hero-video.mp4")),
                        remote_marker: None,
                        focus: false,
                        labels: labels(),
                    },
                    page,
                    0,
                );
            });
        }
    });
}

pub fn draw_placement(ui: &mut egui::Ui, theme: &Theme) {
    remote::draw_states(ui, theme);
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (index, label, width, height, kind, banners) in [
            (8, "8 · script over page", STACK_W, STACK_H, Kind::Local, 1),
            (9, "mirror · read-only + Reload", W, H, Kind::Mirror, 0),
            (10, "narrow · Forward hidden", NARROW, STACK_H, Kind::Web, 1),
            (
                11,
                "mirror placeholder · band hidden",
                W,
                H,
                Kind::MirrorPlaceholder,
                0,
            ),
            (
                12,
                "size over page · script queued",
                STACK_W,
                STACK_H,
                Kind::Mirror,
                2,
            ),
        ] {
            spec::cluster(ui, theme, label, |ui| {
                let address = match kind {
                    Kind::Mirror => "build-eu:~/work/site/index.html",
                    Kind::Web => "https://docs.example.com/guide/getting-started",
                    _ => "~/work/tasty/target/report.html",
                };
                tile(
                    ui,
                    theme,
                    index,
                    width,
                    height,
                    &mut HtmlAddressState::default(),
                    &HtmlAddressView {
                        address,
                        committed_address: address,
                        kind,
                        can_back: true,
                        can_forward: true,
                        loading: false,
                        disconnected: false,
                        skipped: (kind == Kind::Mirror)
                            .then_some(("1 skipped", "Declined: hero-video.mp4")),
                        remote_marker: None,
                        focus: false,
                        labels: labels(),
                    },
                    "page",
                    banners,
                );
            });
        }
    });
}

pub fn draw_live(ui: &mut egui::Ui, theme: &Theme) {
    let id = ui.scope_id().with("live_html_address");
    let mut state = ui
        .ctx()
        .data_mut(|d| d.get_temp::<HtmlAddressState>(id).unwrap_or_default());
    let mut address = ui.ctx().data_mut(|d| {
        d.get_temp::<String>(id.with("commit"))
            .unwrap_or_else(|| "https://example.com/a/".into())
    });
    let out = html_address_bar(
        ui,
        theme,
        id,
        LogicalPx(ui.available_width()),
        &mut state,
        &HtmlAddressView {
            address: &address,
            committed_address: &address,
            kind: Kind::Web,
            can_back: false,
            can_forward: false,
            loading: false,
            disconnected: false,
            skipped: None,
            remote_marker: None,
            focus: false,
            labels: labels(),
        },
    );
    if let HtmlAddressAction::Open(input) = out.action {
        match tasty_utils::html_address::resolve_html_address(&input, Some(&address), None, None) {
            Ok(target) if target.local_path.is_none() => {
                address = target.display(None);
                state.accepted();
            }
            // This gallery never touches the filesystem or opens a WebView.
            _ => state.reject(t("html_address.invalid").into()),
        }
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(id, state);
        d.insert_temp(id.with("commit"), address);
    });
    spec::note(
        ui,
        theme,
        "Live draft / Enter / Esc; HTTP(S) resolution only. No document or filesystem is opened.",
    );
}

#[allow(clippy::too_many_arguments)]
fn tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: usize,
    width: LogicalPx,
    height: LogicalPx,
    state: &mut HtmlAddressState,
    view: &HtmlAddressView<'_>,
    page: &str,
    banners: usize,
) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width.value(), height.value()),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        theme.corner_radius.value(),
        theme.bg_panel().to_egui(),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child.spacing_mut().item_spacing.y = 0.0;
    // Tab strip is a specimen frame, not a second product implementation.
    let (tab, _) = child.allocate_exact_size(
        egui::vec2(width.value(), theme.tab_bar_height.value()),
        egui::Sense::hover(),
    );
    child
        .painter()
        .rect_filled(tab, 0.0, theme.bg_sidebar().to_egui());
    child.painter().text(
        tab.left_center() + egui::vec2(theme.spacing_sm.value(), 0.0),
        egui::Align2::LEFT_CENTER,
        "report.html",
        egui::FontId::proportional(theme.font_size_body.value()),
        theme.text_primary().to_egui(),
    );
    let out = html_address_bar(
        &mut child,
        theme,
        ui.scope_id().with(id),
        width,
        state,
        view,
    );
    let page_rect = rect.with_min_y(out.rect.bottom());
    page_placeholder(&mut child, theme, page_rect, page, view.address);
    if banners > 0 {
        let top = LogicalPx(out.rect.bottom()) + theme.banner_margin();
        let area = egui::Rect::from_min_max(
            egui::pos2(
                (LogicalPx(rect.left()) + theme.banner_margin()).value(),
                top.value(),
            ),
            egui::pos2(
                (LogicalPx(rect.right()) - theme.banner_margin()).value(),
                rect.bottom(),
            ),
        );
        let mut b = child.new_child(
            egui::UiBuilder::new()
                .id_salt((id, "notice"))
                .max_rect(area),
        );
        if banners == 2 {
            remote::size_card(
                &mut b,
                theme,
                width < theme.banner_narrow_below(),
                false,
                false,
            )
        } else {
            html_script_banner(
                &mut b,
                theme,
                &HtmlScriptBannerView {
                    title: t("banner.html_script.title"),
                    body: t("banner.html_script.body"),
                    action: t("banner.html_script.action"),
                    reloading: t("banner.html_script.reloading"),
                    loading_tooltip: t("banner.html_script.action_loading"),
                    state: HtmlScriptBannerState::Blocked,
                    narrow: width < theme.banner_narrow_below(),
                    force_hover: false,
                },
            )
            .rect
        };
    }
    child.painter().rect_stroke(
        rect,
        theme.corner_radius.value(),
        egui::Stroke::new(theme.border_width.value(), theme.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
}

/// 시안 `HtmlAddressSurfaceG`: 주소 띠와 페이지 자리만 있는 표본.
// 이유: 시안 prop 구성을 유지해 비교하기 쉽게 한다.
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn band_surface(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: &str,
    width: LogicalPx,
    height: LogicalPx,
    kind: Kind,
    address: &str,
    editing: bool,
) {
    band_surface_with(ui, theme, id, width, height, kind, address, editing, "page");
}

/// 띠 아래 페이지 자리에 `page` 상태를 그리는 [`band_surface`]. `page`는 [`page_placeholder`]의 값이다.
// 이유: 시안 prop 구성을 유지해 비교하기 쉽게 한다.
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn band_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: &str,
    width: LogicalPx,
    height: LogicalPx,
    kind: Kind,
    address: &str,
    page: &str,
) {
    band_surface_with(ui, theme, id, width, height, kind, address, false, page);
}

// 이유: 시안 prop 구성을 유지해 비교하기 쉽게 한다.
#[allow(clippy::too_many_arguments)]
fn band_surface_with(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: &str,
    width: LogicalPx,
    height: LogicalPx,
    kind: Kind,
    address: &str,
    editing: bool,
    page_state: &str,
) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width.value(), height.value()),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 0.0, theme.bg_panel().to_egui());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child.spacing_mut().item_spacing.y = 0.0;
    let mut state = HtmlAddressState {
        buffer: address.into(),
        editing,
        error: None,
    };
    let view = HtmlAddressView {
        address,
        committed_address: address,
        kind,
        can_back: true,
        can_forward: false,
        loading: false,
        disconnected: false,
        skipped: None,
        remote_marker: None,
        focus: false,
        labels: labels(),
    };
    let out = html_address_bar(
        &mut child,
        theme,
        ui.scope_id().with(id),
        width,
        &mut state,
        &view,
    );
    let page = egui::Rect::from_min_max(egui::pos2(rect.left(), out.rect.bottom()), rect.max);
    // 띠 표본마다 id가 다른 `child`에서 그려야 한 줄에 놓인 두 안내의 스크롤 영역 id가 겹치지 않는다.
    page_placeholder(&mut child, theme, page, page_state, address);
}

/// 페이지 영역의 상태 표본(디자인 `HtmlPageState`). `page`는 `page`·`empty`·`loading`·`failed`와
/// 표시 경로 안내 kind 이름(`native-wayland` 등, [`tasty_ui_widgets::DisplayNotice::design_kind`])이다.
/// `empty`·`loading`·안내는 본체와 같은 [`tasty_ui_widgets::webview_page_tile`]로 그린다.
/// html surface는 띠 kind라 바탕이 `bg-panel`이다(본체 `WebviewTile::Plain`). 본체 html
/// surface처럼 주소창 안내를 넘기므로 loading도 안내 줄 몫을 넣은 위치에 놓인다.
pub(crate) fn page_placeholder(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    page: &str,
    address: &str,
) {
    let hint = t_fmt(
        "html_address.empty_hint",
        if cfg!(target_os = "macos") {
            "⌘L"
        } else {
            "Alt+L"
        },
    );
    let tile = match page {
        "loading" => Some(WebviewPageState::Loading {
            title: t("webview.loading"),
        }),
        "empty" => Some(WebviewPageState::Empty {
            title: t("webview.no_page"),
        }),
        "failed" => Some(WebviewPageState::Failed {
            title: t("webview.error"),
            caption: Some(address),
        }),
        other => tasty_ui_widgets::DisplayNotice::ALL
            .into_iter()
            .find(|kind| kind.design_kind() == other)
            .map(|kind| {
                super::super::viewers::html_display_backend::notice_state(kind, "en", false)
            }),
    };
    if let Some(state) = tile {
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        body.set_clip_rect(ui.clip_rect().intersect(rect));
        webview_page_tile(
            &mut body,
            theme,
            theme.bg_panel().to_egui(),
            rect,
            state,
            Some(&hint),
        );
        return;
    }
    let mut body = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    body.set_clip_rect(ui.clip_rect().intersect(rect));
    body.spacing_mut().item_spacing.y = theme.spacing_sm.value();
    body.add_space(((rect.height() - theme.font_size_body.value()) / 2.0).max(0.));
    body.label(
        egui::RichText::new("Native page area")
            .size(theme.font_size_body.value())
            .color(theme.text_muted().to_egui()),
    );
}
