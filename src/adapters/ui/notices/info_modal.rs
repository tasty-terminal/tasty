//! 부팅 오류 등을 큐에 담아 차례로 보여주는 안내 팝업.
//! 닫기 버튼·Enter·Escape로 현재 메시지를 닫고 큐가 비면 팝업도 닫는다.
//!
//! 본문과 버튼 행은 갤러리와 같은 `tasty_ui_widgets::info_modal`이 그린다. 제목은 팝업
//! 타이틀바에 있고, 셸 배경·타이틀바 글자 크기·선 색은 `popup/draw.rs`가 이 팝업 id로 고른다.

use crate::adapters::ui::popup::{self, PopupAction};
use crate::i18n::t;
use crate::state::MainViewState;
use crate::theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{ButtonVariant, InfoModalStyle, InfoModalView};

#[derive(Debug, Clone)]
pub enum InfoModalButtonAction {
    OpenLink(&'static str),
    /// Tasty의 권한 화면(설정 > 일반 > 권한)을 연다. 이 버튼을 눌러도 안내 모달은 열린
    /// 채로 남고 [확인]으로만 닫힌다. 설정 창은 별도 창이라 안내를 가릴 수 있어서, 창을
    /// 닫은 뒤에도 무엇을 왜 허용해야 하는지 다시 읽을 수 있어야 하기 때문이다.
    ///
    /// 팝업을 그리는 코드는 `MainViewState`만 가지고 있어 winit 이벤트 루프에 접근할 수 없다.
    /// 그래서 `dialogs.permission_settings_requested`만 표시해 두고 App 계층이 이를 읽어
    /// 창을 연다.
    // 이유: 이 값을 만드는 곳이 macOS 전용 안내 하나뿐이라 다른 OS 빌드에는 생성처가 없다.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    OpenPermissionSettings,
}

#[derive(Debug, Clone)]
pub struct InfoModalButton {
    pub label: String,
    pub action: InfoModalButtonAction,
}

#[derive(Debug, Clone)]
pub(crate) struct Review {
    pub reply: std::sync::mpsc::SyncSender<()>,
    pub deadline: std::time::Instant,
}

#[derive(Debug, Clone)]
pub struct InfoModal {
    pub(crate) review: Option<Review>,
    pub title: String,
    pub body: String,
    /// 닫기 버튼 왼쪽에 그려지는 추가 버튼들. 비어 있으면 닫기 버튼 하나만 나온다.
    pub extra_buttons: Vec<InfoModalButton>,
    pub style: InfoModalStyle,
}

pub const INFO_MODAL_ID: &str = "info_modal";

/// 안내 인스턴스의 데이터. 맨 앞 안내를 보이고 나머지는 차례를 기다린다.
#[derive(Debug, Default)]
pub struct InfoModalQueue {
    pub(crate) items: std::collections::VecDeque<crate::state::Queued<InfoModal>>,
    /// 맨 앞 안내의 본문 높이를 직전 프레임에 잰 값. sizer가 셸 높이를 정할 때 읽는다.
    pub(crate) body_height: Option<LogicalPx>,
}

impl InfoModalQueue {
    fn of(payload: &popup::PopupPayload) -> Option<&Self> {
        match payload {
            popup::PopupPayload::InfoModal(queue) => Some(queue),
            _ => None,
        }
    }
}

/// 차례를 기다리는 `items`를 데이터로 싣고 창 가운데에 여는 요청.
fn open_request(
    items: std::collections::VecDeque<crate::state::Queued<InfoModal>>,
) -> crate::intent::OpenRequest {
    crate::intent::OpenRequest::new(INFO_MODAL_ID, tasty_model::popup_kind::PopupScope::Window)
        .centered()
        .focused()
        .with_payload(popup::PopupPayload::InfoModal(InfoModalQueue {
            items,
            body_height: None,
        }))
}

/// 안내를 연다. 이미 열려 있으면 그 인스턴스의 차례 뒤에 잇는다. 부팅 안내는 에이전트 요청이 아니므로
/// 사용자 입력을 받는 팝업으로 연다.
pub fn show_info_modal(state: &mut MainViewState, modal: InfoModal) {
    let origin = crate::core::origin::IntentOrigin::User {
        source: crate::core::origin::UserSource::Menu("info_modal"),
    };
    let open = open_request(std::collections::VecDeque::from([crate::state::Queued {
        item: modal,
        origin,
    }]));
    state.dispatch_intent(crate::intent::UiIntent::OpenPopup(open).from_user_menu("info_modal"));
}

/// 같은 안내를 여러 번 넣지 않는다. 다른 안내가 먼저 열려 있으면 그 차례를 지킨다.
pub(crate) fn show_about(state: &mut MainViewState) {
    let position = state
        .popups
        .instances_of(INFO_MODAL_ID)
        .find_map(|p| InfoModalQueue::of(&p.payload))
        .and_then(|queue| {
            queue
                .items
                .iter()
                .position(|m| matches!(m.style, InfoModalStyle::About(_)))
        });
    if let Some(index) = position {
        if index == 0 {
            state.popups.set_focused(INFO_MODAL_ID, true);
        }
        return;
    }
    show_info_modal(
        state,
        InfoModal {
            review: None,
            title: t("about.title").to_owned(),
            body: t("about.description").to_owned(),
            style: InfoModalStyle::About(env!("CARGO_PKG_VERSION")),
            extra_buttons: vec![
                InfoModalButton {
                    label: t("about.website").to_owned(),
                    action: InfoModalButtonAction::OpenLink("https://tasty.zilhak.org/"),
                },
                InfoModalButton {
                    label: t("about.repository").to_owned(),
                    action: InfoModalButtonAction::OpenLink(env!("CARGO_PKG_REPOSITORY")),
                },
            ],
        },
    );
}

pub fn info_modal_title(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &crate::adapters::ui::popup::PopupPayload,
) -> String {
    InfoModalQueue::of(payload)
        .and_then(|q| q.items.front())
        .map(|m| m.title.clone())
        .unwrap_or_default()
}

/// 셸 높이는 직전 프레임에 잰 본문 높이로 정한다. 처음 여는 프레임은 아직 잰 값이 없어
/// 글자 수로 줄 수를 어림한다. 어림이 틀려도 다음 프레임에 맞춰진다.
pub fn info_modal_sizer(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let th = theme::theme();
    let queue = InfoModalQueue::of(payload);
    let body_h = queue.and_then(|q| q.body_height).unwrap_or_else(|| {
        if queue
            .and_then(|q| q.items.front())
            .is_some_and(|m| matches!(m.style, InfoModalStyle::About(_)))
        {
            return th.spacing_md * 2.0
                + th.loading_screen_wordmark_icon_size()
                + th.spacing_sm
                + th.info_modal_para_gap()
                + LogicalPx(th.font_size_body.value() * th.line_height_ui * 2.0);
        }
        let (chars, paragraphs) = queue
            .and_then(|q| q.items.front())
            .map(|m| (m.body.chars().count(), m.body.split("\n\n").count()))
            .unwrap_or((0, 1));
        // 셸 폭 440에서 본문 13px 한 줄에 들어가는 글자 수의 어림값.
        const APPROX_CHARS_PER_LINE: usize = 60;
        let lines = chars.div_ceil(APPROX_CHARS_PER_LINE).max(1) as f32 + paragraphs as f32;
        let line_h = th.font_size_body.value() * th.line_height_ui;
        LogicalPx(lines * line_h)
            + th.info_modal_para_gap() * paragraphs.saturating_sub(1) as f32
            + th.spacing_md * 2.0
    });
    let h = tasty_ui_widgets::info_modal_shell_height(&th, popup::title_bar_height(), body_h);
    egui::vec2(th.info_modal_width().value(), h.value())
}

/// 확인 버튼을 포함한 모든 닫기 경로가 여기서 맨 앞 안내를 꺼낸다. 남은 안내는 새 인스턴스의 데이터로
/// 옮겨, 맨 앞 안내를 넣은 요청의 출처로 연다. 사용자 출처가 아니면 포커스 없이 열린다. 그 사이 새 안내가
/// 열려 있으면 남은 안내를 그 차례 앞에 넣는다([`popup::PopupManager::reopen_queue_rest`]).
pub fn on_close_info_modal(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    let Some(rest) = remaining_after_front(&closed.payload) else {
        return;
    };
    let by_user = rest.front().is_some_and(|next| next.origin.is_user());
    // intent-exempt: popup 자기-close cleanup — 이 훅에서 큐의 다음 안내를 잇는다
    state.popups.reopen_queue_rest(&open_request(rest), by_user);
}

/// 닫힌 인스턴스의 맨 앞 안내를 뺀 나머지. 남은 안내가 없으면 `None`이다.
fn remaining_after_front(
    payload: &popup::PopupPayload,
) -> Option<std::collections::VecDeque<crate::state::Queued<InfoModal>>> {
    let rest: std::collections::VecDeque<_> = InfoModalQueue::of(payload)?
        .items
        .iter()
        .skip(1)
        .cloned()
        .collect();
    (!rest.is_empty()).then_some(rest)
}

pub fn draw_info_modal(
    ui: &mut egui::Ui,
    permission_settings_requested: &mut bool,
    os_opens: &mut Vec<crate::app::files::os_open::WindowOpen>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    let th = theme::theme();

    let Some(current) = InfoModalQueue::of(cx.payload)
        .and_then(|q| q.items.front())
        .map(|q| q.item.clone())
    else {
        return PopupAction::Close;
    };

    let mut buttons: Vec<tasty_ui_widgets::InfoModalButton<'_>> = current
        .extra_buttons
        .iter()
        .map(|b| tasty_ui_widgets::InfoModalButton {
            label: &b.label,
            variant: ButtonVariant::Secondary,
        })
        .collect();
    if let Some(review) = &current.review {
        let remaining = review
            .deadline
            .saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return PopupAction::Close;
        }
        ui.ctx().request_repaint_after(remaining);
        buttons.push(tasty_ui_widgets::InfoModalButton {
            label: t("plugin_auth.later"),
            variant: ButtonVariant::Secondary,
        });
    }
    buttons.push(tasty_ui_widgets::InfoModalButton {
        label: if current.review.is_some() {
            t("plugin_auth.update")
        } else if matches!(current.style, InfoModalStyle::About(_)) {
            t("about.close")
        } else {
            t("button.ok")
        },
        variant: ButtonVariant::Primary,
    });
    let out = tasty_ui_widgets::info_modal(
        ui,
        &th,
        &InfoModalView {
            // 다음 메시지가 앞 메시지의 스크롤 위치를 물려받지 않도록 메시지마다 id를 바꾼다.
            id_salt: egui::Id::unique(INFO_MODAL_ID).with((&current.title, &current.body)),
            body: &current.body,
            style: current.style,
            buttons: &buttons,
            scroll_to: None,
        },
    );
    if let popup::PopupPayload::InfoModal(queue) = cx.payload {
        queue.body_height = Some(out.body_content_height);
    }

    let dismiss_idx = buttons.len() - 1;
    // 터미널에서 누른 Enter가 검토를 통과시키지 않도록 확인 버튼만 응답한다.
    if let Some(review) = current.review {
        if out.clicked == Some(dismiss_idx)
            && std::time::Instant::now() < review.deadline
            && review.reply.try_send(()).is_err()
        {
            tracing::debug!("plugin review is no longer pending");
        }
        return if out.clicked.is_some() {
            PopupAction::Close
        } else {
            PopupAction::None
        };
    }
    // passive로 열린 안내는 다른 팝업·surface에서 누른 키로 닫히지 않는다(통로가 키 주인에게만 준다).
    let confirm = out.clicked == Some(dismiss_idx)
        || cx.keys.consume(popup::key_input::keys::BasicKey::Confirm);
    if let Some(i) = out.clicked
        && let Some(button) = current.extra_buttons.get(i)
    {
        match button.action {
            InfoModalButtonAction::OpenPermissionSettings => *permission_settings_requested = true,
            InfoModalButtonAction::OpenLink(url) => {
                os_opens.push(crate::app::files::os_open::WindowOpen {
                    program: None,
                    uri: url.to_string(),
                    failure: None,
                    run: None,
                    picked: None,
                });
            }
        }
    }

    // 닫기 훅이 맨 앞 안내를 꺼내고 다음 안내를 그 출처로 다시 연다.
    if confirm {
        PopupAction::Close
    } else {
        PopupAction::None
    }
}

#[cfg(test)]
#[path = "tests/info_modal_queue_tests.rs"]
mod queue_tests;
