//! 플러그인 관리 화면: 설치 목록, 확인 필요 항목, 새 플러그인 추가.
//! PluginsSnapshot을 표시하고 조작은 PluginsAction 큐로 보낸다.

use crate::app::plugins::plugin_glue::hub_install::{HubInstall, HubProgress};
use crate::i18n::t;
use crate::theme;
use tasty_ui_widgets::{PluginsHeader, PluginsHeaderFilter, PluginsHeaderTab, plugins_header};

/// 상세 패널에 표시할 plugin command 한 줄.
#[derive(Debug, Clone)]
pub struct PluginCommandEntry {
    /// 표시 라벨 i18n 키 (plugin lang_dir 의 `title_i18n_key`). `t()` 로 해석.
    pub title_key: String,
    /// 효과 단축키 (override 우선, 없으면 매니페스트 default). `None` 이면 미할당.
    pub keybinding: Option<String>,
}

/// 한 plugin의 화면 표시용 스냅샷.
#[derive(Debug, Clone)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub homepage: String,
    pub enabled: bool,
    pub running: bool,
    /// spawn 반복 실패로 자동 비활성화된 error 상태인지. 디자인의 error dot
    /// (목록) + 경고 박스(상세) 표시 기준.
    pub health_error: bool,
    pub builtin: bool,
    pub surface_kinds: Vec<String>,
    /// plugin 이 contribute 한 command 목록 (`[[contributes.commands]]`).
    pub commands: Vec<PluginCommandEntry>,
    pub log_path: String,
    /// 플러그인 설치 디렉터리.
    pub install_dir: String,
}

#[derive(Debug, Clone, Default)]
pub struct PluginsSnapshot {
    pub plugins: Vec<PluginEntry>,
    /// 등록 거부(서명/신뢰) 또는 실행 실패(health error) 로 "확인 필요" 한
    /// plugin 들. `Attention` 탭 목록 + 사이드바 경고 배지가 소비.
    pub attention: Vec<AttentionEntry>,
    /// Commands 절 키캡의 플랫폼과 수식키 표시 스타일(설정 › 일반).
    pub keycap_style: tasty_ui_widgets::PluginKeycapStyle,
}

/// "확인 필요" 사유 — `host-plugin` 의 `RejectionReason` + health error 를 합친 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionKind {
    /// Tasty에 내장되지 않은 키로 서명 → 등록 거부.
    UnknownKey,
    /// 서명 누락/손상/검증 실패 → 등록 거부.
    SignatureInvalid,
    ApprovalRequired(tasty_host_plugin::install_approval::record::Problem),
    /// enable 됐으나 런타임 반복 실패로 자동 비활성화.
    HealthError,
    /// 공식 목록에 없는 `com.tasty.*` id 라 등록하지 않은 폴더. 제거만 할 수 있다.
    ReservedId,
}

impl AttentionKind {
    /// danger(등록 거부) 면 true, warning(실행 오류) 면 false.
    pub fn is_danger(self) -> bool {
        matches!(
            self,
            Self::UnknownKey
                | Self::SignatureInvalid
                | Self::ReservedId
                | Self::ApprovalRequired(_)
        )
    }

    /// 매니페스트의 설명을 보여도 되는 사유인가. 서명이 깨진 번들은 매니페스트가
    /// 서명한 내용 그대로라는 보장이 없어 그 글을 보이지 않는다. 신뢰하지 않은 키의
    /// 서명은 내용이 그 키로 서명된 그대로이며, 추가 탭의 매니페스트 카드도 같은 경우에 보인다.
    /// 예약 id 의 매니페스트는 공식 플러그인처럼 적혀 있을 수 있어 보이지 않는다.
    pub fn shows_manifest_text(self) -> bool {
        !matches!(self, Self::SignatureInvalid | Self::ReservedId)
    }
}

/// 확인 필요 목록에서 항목을 구별하는 값. 같은 id 의 예약 id 폴더가 둘일 수 있어 폴더도 함께 본다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionKey {
    id: String,
    folder: Option<std::path::PathBuf>,
}

/// "확인 필요" 목록의 한 항목.
#[derive(Debug, Clone)]
pub struct AttentionEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    /// 매니페스트 설명. [`AttentionKind::shows_manifest_text`] 가 false 인 사유면 비운다.
    pub description: String,
    /// 매니페스트 homepage. 설명처럼 [`AttentionKind::shows_manifest_text`] 가 false 면 비운다.
    pub homepage: String,
    pub builtin: bool,
    pub kind: AttentionKind,
    /// 서명 키 지문 (UnknownKey). 표시용.
    pub fingerprint: Option<String>,
    /// HealthError 일 때 표시할 사유 (로그 경로 등). 없으면 일반 문구.
    pub health_detail: Option<String>,
    /// SignatureInvalid 일 때 서명 검증이 실패한 원인. 표시용.
    pub cause: Option<String>,
    /// 서명 사유일 때 미인증 원인 이름(`unknown-key` · `missing-pubkey` · `unsigned` ·
    /// `signature-error`). 신뢰 상자의 원인 문장을 고른다.
    pub unverified: Option<&'static str>,
    /// 탐색 때 읽은 매니페스트의 SHA-256. "그래도 등록"이 이 값을 실어 본 내용만 등록하게 한다.
    pub manifest_sha256: String,
    /// 예약 id 사유의 폴더 경로. 다른 사유는 비운다.
    pub folder: Option<std::path::PathBuf>,
}

impl AttentionEntry {
    pub fn key(&self) -> AttentionKey {
        AttentionKey {
            id: self.id.clone(),
            folder: self.folder.clone(),
        }
    }
}

/// `PluginsView`가 메인 루프에 발행하는 동작.
#[derive(Debug, Clone)]
pub enum PluginsAction {
    SetEnabled {
        id: String,
        enabled: bool,
    },
    Uninstall {
        id: String,
    },
    /// Tasty Hub에서 받아 푼 플러그인을 설치한다.
    HubInstall(HubInstall),
    /// 설치된 플러그인을 Tasty Hub에서 받아 푼 것으로 바꾼다.
    HubUpdate(HubInstall),
    /// Tasty Hub 탭의 확인에서 누른 제거. 진행과 결과를 그 행이 보인다.
    HubUninstall {
        id: String,
        progress: HubProgress,
    },
    /// 이 모달을 닫고 설정의 Plugins 탭을 연다.
    OpenSettings,
    /// 확인 필요 탭의 예약 id 폴더를 지운다. 경로는 호스트가 실행 시점에 다시 확인한다.
    RemoveReserved {
        dir: std::path::PathBuf,
    },
    /// 헤더 X 버튼 — 모달을 닫는다. OS 제목 줄에 닫기 버튼이 없는 창에서만 보인다.
    Close,
    /// 설치 디렉터리를 OS 파일 매니저로 연다.
    OpenInstallDir {
        path: String,
    },
    /// 매니페스트의 homepage 를 기본 브라우저로 연다. 실패는 이 창의 토스트로 알린다.
    OpenHomepage {
        url: String,
    },
    /// 외부 디렉터리를 데이터 루트의 plugins/<id>로 복사한다. 키로 확인된 플러그인만 설치한다.
    Install {
        src_path: String,
        /// 화면이 보인 매니페스트의 SHA-256. 설치 시점의 내용이 다르면 설치하지 않는다.
        manifest_sha256: String,
    },
    /// 미인증 경고를 보고 "그래도 추가"를 골랐다. 선택을 기록하고 설치한다.
    InstallUnverified {
        src_path: String,
        manifest_sha256: String,
    },
    /// 확인 필요 탭의 "그래도 등록". 플러그인 폴더에 있는 미인증 플러그인을 등록한다.
    Reinstall {
        id: String,
        previous: String,
        src_path: String,
        manifest_sha256: String,
        unverified: bool,
    },
    RegisterUnverified {
        id: String,
        /// 확인 필요 탭이 보인 매니페스트의 SHA-256.
        manifest_sha256: String,
    },
}

/// 현재 활성 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginsTab {
    #[default]
    List,
    Attention,
    /// Tasty Hub의 공식 플러그인.
    Hub,
    Add,
}

/// `Add` 탭에서 사용자가 경로를 검증한 결과 — 추가/취소 확인 단계로 진입.
#[derive(Debug, Clone)]
pub struct AddPreview {
    pub src_path: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub homepage: String,
    pub surface_kinds: Vec<String>,
    /// 같은 id의 플러그인이 이미 설치됐다. 추가 버튼을 끄고 액션 바에 이유를 적는다.
    pub already_installed: bool,
    /// 매니페스트 sig 검증으로 결정된 trust 상태. 신뢰 상자의 종류를 정한다.
    pub trust_state: AddTrustState,
    /// Verify 때 읽은 매니페스트의 SHA-256. 추가 동작이 이 값을 실어 본 내용만 설치하게 한다.
    pub manifest_sha256: String,
}

/// 매니페스트 신뢰 판정 — 신뢰 상자와 추가 버튼을 정한다. 미인증 플러그인은 매번 경고를 보인다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddTrustState {
    /// 임베드 키로 서명이 검증된다. 바로 install 가능.
    Trusted,
    /// 미인증 — Tasty에 내장되지 않은 키. 공개 키 파일의 키로 서명이 검증된다.
    UnknownKey {
        /// 공개 키의 SHA-256 지문.
        fingerprint: String,
    },
    /// 미인증 — Tasty에 내장되지 않은 키이고 공개 키 파일이 없거나 읽을 수 없다.
    MissingPubkey { fingerprint: String },
    /// 미인증 — 서명 파일이 없다.
    Unsigned,
    /// 매니페스트 서명 불일치. 원인을 표시하고 설치를 거절한다.
    SignatureError(String),
}

impl AddTrustState {
    /// 서명 검토 화면에서 취소를 기본 동작으로 쓸지 판정한다.
    pub fn is_unverified(&self) -> bool {
        !matches!(self, AddTrustState::Trusted)
    }
}

impl crate::view::window_input::WindowPopups for PluginsUiState {
    fn window_popups(&mut self) -> &mut crate::adapters::ui::popup::PopupManager {
        self.folder_chooser.window_popups()
    }
}

/// 모달 자체 상태 (탭, 선택, 검색 입력 등).
#[derive(Debug, Default)]
pub struct PluginsUiState {
    pub(crate) folder_chooser: crate::view::file_chooser::WindowFileChooser,
    pub(crate) hub: crate::view::hub_plugins::HubPlugins,
    /// OS 제목 줄에 닫기 버튼이 있어 헤더에 X를 두지 않는다. 기본값은 확인되지 않은 창처럼 X를 보인다.
    pub os_close: bool,
    pub active_tab: PluginsTab,
    pub selected_id: Option<String>,
    /// 지난 프레임의 Installed 목록에 보인 선택 항목. 선택이 바뀌거나 필터가 가린 순간을 안다.
    pub selected_shown: Option<String>,
    /// `Attention` 탭의 선택 항목 — `selected_id`(Installed) 와 독립.
    pub attention_selected: Option<AttentionKey>,
    pub approve_current: Option<(String, String)>,
    pub reinstall: Option<(String, String)>,
    /// 제거 확인 중인 예약 id 폴더. 선택이 바뀌거나 Esc·Cancel 이면 지운다.
    pub confirm_remove_folder: Option<std::path::PathBuf>,
    /// 제거 확인이 막 열렸다. 다음 프레임에 Cancel 로 포커스를 옮기고 지운다.
    pub remove_focus_pending: bool,
    /// 지우는 중인 예약 id 폴더. 끝날 때까지 취소 경로가 없어 Esc 와 선택 변경을 무시한다.
    pub removing_folder: Option<std::path::PathBuf>,
    /// 제거 확인 중인 plugin id. 선택이 바뀌거나 Esc·Cancel 이면 지운다.
    pub confirm_uninstall_id: Option<String>,
    /// 제거 확인이 막 열렸다. 다음 프레임에 Cancel 로 포커스를 옮기고 지운다.
    pub confirm_focus_pending: bool,
    /// `Installed` 탭 목록 검색/필터 입력 버퍼 (name/authors/description 부분일치).
    pub filter: String,
    /// `Add` 탭의 경로 입력 버퍼.
    pub add_path_input: String,
    /// 검증 후 preview 정보. 있으면 추가/취소 화면을 보여준다.
    pub add_preview: Option<AddPreview>,
    /// 매니페스트를 읽지 못했거나 검사에 실패한 이유. 있으면 안내 상자 자리에 오류 상자를 둔다.
    pub add_error: Option<AddError>,
    /// 확인을 누른 폴더. 매니페스트와 서명은 창 스레드 밖에서 읽는다.
    pub(crate) add_check: Option<add::FolderCheck>,
    /// 추가 요청을 보냈고 App의 결과를 기다린다. 그동안 두 버튼을 끈다.
    pub add_in_flight: bool,
    /// 미인증 판정을 막 보였다. 다음 프레임에 Cancel 로 포커스를 옮기고 지운다.
    pub add_focus_pending: bool,
}

impl PluginsUiState {
    /// Add 탭의 추가가 끝났다. 성공하면 입력 화면으로 되돌리고, 실패하면 판정을 남긴다.
    pub fn finish_add(&mut self, installed: bool) {
        self.add_in_flight = false;
        self.approve_current = None;
        if installed {
            add::reset_add_state(self);
        }
    }

    /// 예약 id 폴더의 제거 확인을 닫는다. 지우는 중에는 닫지 않는다.
    pub fn cancel_remove_confirm(&mut self) {
        if self.removing_folder.is_none() {
            self.confirm_remove_folder = None;
            self.remove_focus_pending = false;
        }
    }

    /// 예약 id 폴더 제거가 끝났다. 실패해도 바는 평소로 돌아간다.
    pub fn finish_remove_reserved(&mut self) {
        self.removing_folder = None;
        self.cancel_remove_confirm();
    }

    /// 제거 확인을 닫는다. 아직 옮기지 않은 포커스 요청도 버린다.
    pub fn cancel_uninstall_confirm(&mut self) {
        self.confirm_uninstall_id = None;
        self.confirm_focus_pending = false;
    }
}

/// `Add` 탭 오류 상자의 종류. 제목만 다르고 둘째 줄은 원문 메시지를 번역하지 않고 보인다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddError {
    /// 파일이 없거나 TOML로 읽을 수 없다.
    Read(String),
    /// 읽었지만 선언 검사(바이너리 경로·감지기 등)에 실패했다.
    Invalid(String),
}

impl AddError {
    /// 상자 제목의 번역 키.
    pub fn title_key(&self) -> &'static str {
        match self {
            AddError::Read(_) => "plugins.add_read_error",
            AddError::Invalid(_) => "plugins.add_invalid",
        }
    }

    /// 상자 둘째 줄에 보일 원문.
    pub fn reason(&self) -> &str {
        match self {
            AddError::Read(reason) | AddError::Invalid(reason) => reason,
        }
    }
}

/// modal 메인 그리기. snapshot은 읽기 전용, action은 큐에 추가.
pub fn draw_plugins_panel(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    let th = theme::theme();
    ui_state.hub.poll(actions, ctx);

    // 제거 확인이 열린 동안에는 탭과 관계없이 창 어디서든 Esc 가 확인을 닫는다. 다른 탭에 가려진
    // 확인도 닫혀, Installed 로 돌아와도 다시 보이지 않는다. 확인이 없으면 Esc 를 소비하지 않는다.
    // 예약 id 폴더를 지우는 중에는 취소 경로가 없으므로 그 확인으로는 Esc 를 소비하지 않는다.
    let remove_cancellable =
        ui_state.confirm_remove_folder.is_some() && ui_state.removing_folder.is_none();
    // 폴더 선택 창이 이 패스 키 주인이면 Esc 는 그 창 것이다.
    let widget_keys =
        crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
            .window_widget_takes_keys(ctx);
    if widget_keys
        && (ui_state.confirm_uninstall_id.is_some()
            || remove_cancellable
            || ui_state.hub.takes_escape()
            || (ui_state.approve_current.is_some() && !ui_state.add_in_flight))
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        ui_state.cancel_uninstall_confirm();
        ui_state.cancel_remove_confirm();
        // 도는 작업에는 취소가 없다. 그동안의 Esc는 여기서 받기만 하고 아무것도 닫지 않는다.
        ui_state.hub.dismiss();
        if !ui_state.add_in_flight {
            ui_state.approve_current = None;
        }
    }

    // 폴더 선택 창이 키 주인이면 앞에 그리는 창 위젯은 그 키를 보지 않는다. 키는 그 창을 그리기 전에 돌려놓는다.
    crate::adapters::ui::popup::key_input::body_keys::with_body_keys(ctx, widget_keys, || {
        ctx.root_ui(|root_ui| {
            egui::Panel::top("plugins_header")
                .exact_size(th.plugins_header_height().value())
                .frame(header_frame(ctx, &th))
                .show(root_ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        let tab = |label, count, danger, which| PluginsHeaderTab {
                            label,
                            count,
                            danger,
                            selected: ui_state.active_tab == which,
                        };
                        let tabs = [
                            tab(
                                t("plugins.tab_list"),
                                Some(snapshot.plugins.len()),
                                false,
                                PluginsTab::List,
                            ),
                            // 확인 필요 plugin 개수를 danger 배지로 노출.
                            tab(
                                t("plugins.tab_attention"),
                                Some(snapshot.attention.len()),
                                true,
                                PluginsTab::Attention,
                            ),
                            // 제품 이름이라 언어마다 같다.
                            tab("Tasty Hub", None, false, PluginsTab::Hub),
                            tab(t("plugins.tab_add"), None, false, PluginsTab::Add),
                        ];
                        // 검색/필터는 목록이 있는 Installed 탭에서만 동작 (Add 탭은
                        // 로컬 경로 설치 폼이라 필터 대상 목록이 없다).
                        let filter = (ui_state.active_tab == PluginsTab::List).then(|| {
                            PluginsHeaderFilter {
                                text: &mut ui_state.filter,
                                placeholder: t("plugins.filter_placeholder"),
                            }
                        });
                        let out = plugins_header(
                            ui,
                            &th,
                            PluginsHeader {
                                title: t("plugins.title"),
                                tabs: &tabs,
                                filter,
                                close: !ui_state.os_close,
                            },
                        );
                        if let Some(i) = out.picked {
                            let picked = [
                                PluginsTab::List,
                                PluginsTab::Attention,
                                PluginsTab::Hub,
                                PluginsTab::Add,
                            ][i];
                            if picked != ui_state.active_tab {
                                ui_state.hub.drop_idle_job();
                            }
                            ui_state.active_tab = picked;
                        }
                        if out.close {
                            actions.push(PluginsAction::Close);
                        }
                    });
                })
        });

        match ui_state.active_tab {
            PluginsTab::List => draw_list_tab(ctx, snapshot, ui_state, actions),
            PluginsTab::Attention => draw_attention_tab(ctx, snapshot, ui_state, actions),
            PluginsTab::Hub => hub::draw_hub_tab(ctx, snapshot, ui_state, actions),
            PluginsTab::Add => draw_add_tab(ctx, snapshot, ui_state, actions),
        }
    });
    ui_state.folder_chooser.draw(ctx);
    add::apply_folder_result(ui_state, snapshot);
}

/// 헤더 밴드 틀. 정본 헤더 padding `plugins-header-pad-left`·`-right` 는 창 1px 보더 안쪽 값이라 보더가 없는
/// 앱 창 기준으로는 `border_width` 를 더한다. 위아래는 패널 기본 틀 그대로다.
fn header_frame(ctx: &egui::Context, th: &theme::Theme) -> egui::Frame {
    let mut frame = egui::Frame::side_top_panel(&ctx.global_style());
    frame.inner_margin.left = (th.plugins_header_pad_left() + th.border_width).value() as i8;
    frame.inner_margin.right = (th.plugins_header_pad_right() + th.border_width).value() as i8;
    frame
}

mod add;
mod attention;
#[cfg(test)]
#[path = "ui/tests/header_tests.rs"]
mod header_tests;
mod hub;
mod list;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod text_probe;

use add::draw_add_tab;
use attention::draw_attention_tab;
use list::draw_list_tab;
