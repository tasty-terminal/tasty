//! HTML 안내의 상태와 문서에 묶인 허용·닫기 요청을 공용 배너 카드에 연결한다.
use crate::runtime::surfaces::html_script::{HtmlAction, HtmlActionKind, HtmlSnapshot};
use tasty_html_script::{BannerPhase, RemoteMarker};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HtmlRemoteBannerView, HtmlRemoteMarkerKind, HtmlScriptBannerState, HtmlScriptBannerView,
    html_remote_banner, html_script_banner,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Notice {
    Remote,
    Script,
}

fn visible_phase(phase: BannerPhase, failed: bool) -> Option<HtmlScriptBannerState> {
    if failed {
        return None;
    }
    match phase {
        BannerPhase::Hidden => None,
        BannerPhase::Blocked => Some(HtmlScriptBannerState::Blocked),
        BannerPhase::Loading => Some(HtmlScriptBannerState::Loading),
        BannerPhase::Reloading => Some(HtmlScriptBannerState::Reloading),
    }
}

pub(crate) fn remote_address_marker(
    snapshot: &HtmlSnapshot,
    queued: bool,
) -> Option<HtmlRemoteMarkerKind> {
    if snapshot.load_failed {
        return None;
    }
    if snapshot.remote_phase != BannerPhase::Hidden {
        return queued.then_some(HtmlRemoteMarkerKind::Blocked);
    }
    snapshot.remote_marker.map(|m| match m {
        RemoteMarker::Blocked => HtmlRemoteMarkerKind::Blocked,
        RemoteMarker::Allowed => HtmlRemoteMarkerKind::Allowed,
    })
}

fn script_copy(web: bool, remote_body: bool) -> (&'static str, &'static str, &'static str) {
    if web {
        return (
            "banner.html_script.title_web",
            "banner.html_script.body_web",
            "banner.html_script.action_web",
        );
    }
    let body = if remote_body {
        "banner.html_script.body_remote"
    } else {
        "banner.html_script.body"
    };
    (
        "banner.html_script.title",
        body,
        "banner.html_script.action",
    )
}

/// 원격 안내의 제목·본문 문구 키. 버튼과 재로드 문구는 로컬 문서와 공유한다.
/// sandbox가 꺼진 페이지는 스크립트 안내가 없으므로 네트워크 스크립트를 차단 목록에 넣은 본문을 쓴다.
/// 매 프레임 스냅샷 값으로 고르므로 안내가 떠 있는 동안 설정이 바뀌면 다음 프레임에 바뀐다.
fn remote_copy(web: bool, sandbox: bool) -> (&'static str, &'static str) {
    if web {
        (
            "banner.html_remote.title_web",
            if sandbox {
                "banner.html_remote.body_web"
            } else {
                "banner.html_remote.body_web_sandbox_off"
            },
        )
    } else {
        ("banner.html_remote.title", "banner.html_remote.body")
    }
}

pub(crate) fn draw_one(
    ui: &mut egui::Ui,
    theme: &Theme,
    snapshot: &HtmlSnapshot,
    actions: &mut Vec<HtmlAction>,
    narrow: bool,
    notice: Notice,
    force_hover: bool,
) -> Option<egui::Rect> {
    let state = visible_phase(
        match notice {
            Notice::Script => snapshot.phase,
            Notice::Remote => snapshot.remote_phase,
        },
        snapshot.load_failed,
    )?;
    let t = crate::i18n::t;
    let (out, allow, dismiss) = match notice {
        Notice::Script => {
            let (title, body, action) = script_copy(snapshot.web, snapshot.remote_body);
            let view = HtmlScriptBannerView {
                title: t(title),
                body: t(body),
                action: t(action),
                reloading: t("banner.html_script.reloading"),
                loading_tooltip: t("banner.html_script.action_loading"),
                state,
                narrow,
                force_hover,
            };
            (
                html_script_banner(ui, theme, &view),
                HtmlActionKind::Allow,
                HtmlActionKind::Dismiss,
            )
        }
        Notice::Remote => {
            let (title, body) = remote_copy(snapshot.web, snapshot.sandbox);
            let view = HtmlRemoteBannerView {
                title: t(title),
                body: t(body),
                action: t("banner.html_remote.action"),
                reloading: t("banner.html_remote.reloading"),
                loading_tooltip: t("banner.html_remote.action_loading"),
                state,
                narrow,
                force_hover,
            };
            (
                html_remote_banner(ui, theme, &view),
                HtmlActionKind::RemoteAllow,
                HtmlActionKind::RemoteDismiss,
            )
        }
    };

    if out.allow_clicked {
        actions.push(snapshot.request(allow));
    } else if out.dismiss_clicked {
        actions.push(snapshot.request(dismiss));
    }
    Some(out.rect)
}

#[cfg(test)]
mod tests;
