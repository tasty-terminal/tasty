use crate::i18n::t;
use crate::theme;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    PluginAddBarClicks, PluginAddBarView, PluginAddPickerView, PluginManifestCardView,
    PluginTrustKind, plugin_add_bar, plugin_add_empty_hint, plugin_add_path_picker,
    plugin_add_read_error, plugin_manifest_card, plugin_trust_box, vspace,
};

use super::attention::{fingerprint_line, unverified_cause_key};
use super::{AddError, AddPreview, AddTrustState, PluginsAction, PluginsSnapshot, PluginsUiState};

pub(super) fn draw_add_tab(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    poll_folder_check(ctx, snapshot, ui_state);
    let th = theme::theme();
    let key_owner =
        crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
            .window_run_owner();

    ctx.root_ui(|root_ui| {
        egui::CentralPanel::default().show(root_ui, |ui| {
            vspace(ui, th.spacing_md);
            if let Some((id, _)) = &ui_state.reinstall {
                ui.label(format!("{} · {id}", t("plugins.attn_reinstall")));
            }
            draw_add_form(ui, snapshot, ui_state, actions, &th, key_owner);
        })
    });
}

/// 경로 선택 블록 아래에 안내 상자 또는 매니페스트 카드와 신뢰 판정 상자를 두고,
/// 맨 아래 액션 바에서 추가하거나 취소한다. 경로를 고치면 확인한 매니페스트를 버린다.
fn draw_add_form(
    ui: &mut egui::Ui,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
    th: &theme::Theme,
    key_owner: Option<crate::adapters::ui::popup::PopupInstanceId>,
) {
    // 액션 바가 창 안에 남도록, 같은 내용을 보이지 않게 먼저 그려 높이를 잰다.
    let footer_height = {
        let mut probe = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ui.available_rect_before_wrap())
                .sizing_pass()
                .invisible(),
        );
        draw_add_footer(&mut probe, ui_state, false);
        probe.min_rect().height()
    };
    let scroll_height =
        (ui.available_height() - footer_height - ui.spacing().item_spacing.y).max(0.0);
    // 정본 본문 좌우 여백 `space-xl` 은 창 가장자리에서 잰다. 패널 기본 틀이 이미 둔 몫을 뺀 나머지를
    // 스크롤 본문에만 더한다. 액션 바와 스크롤 막대는 패널 틀 자리 그대로다.
    let pad_x = add_body_pad_x(ui, th);
    // 카드와 신뢰 상자가 같은 폭을 쓰도록 열 폭을 스크롤 영역 밖에서 정한다.
    let column_width = th
        .measure_xl
        .min(LogicalPx(ui.available_width()) - pad_x * 2.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(scroll_height)
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            let margin = egui::Margin {
                left: pad_x.value() as i8,
                right: pad_x.value() as i8,
                top: 0,
                bottom: 0,
            };
            egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                ui.set_width(column_width.value());
                ui.spacing_mut().item_spacing.y = th.spacing_lg.value();
                draw_path_picker(ui, snapshot, ui_state, th);
                if let Some(error) = &ui_state.add_error {
                    plugin_add_read_error(ui, th, t(error.title_key()), error.reason());
                } else if let Some(preview) = &ui_state.add_preview {
                    draw_preview(ui, preview, th, actions);
                } else {
                    let template = t("plugins.add_empty_hint");
                    let (before, after) = template.split_once("{}").unwrap_or((template, ""));
                    plugin_add_empty_hint(ui, th, before, t("plugins.add_confirm_path"), after);
                }
            });
        });

    let preview = ui_state.add_preview.clone();
    let focus_cancel = std::mem::take(&mut ui_state.add_focus_pending);
    let footer = draw_add_footer(ui, ui_state, focus_cancel);
    if footer.add
        && !ui_state.add_in_flight
        && let Some(preview) = &preview
        && let Some(action) = add_action(preview)
    {
        if let Some((id, previous)) = &ui_state.reinstall {
            if &preview.id != id {
                return;
            }
            actions.push(PluginsAction::Reinstall {
                id: id.clone(),
                previous: previous.clone(),
                src_path: preview.src_path.clone(),
                manifest_sha256: preview.manifest_sha256.clone(),
                unverified: preview.trust_state.is_unverified(),
            });
        } else {
            actions.push(action);
        }
        ui_state.add_in_flight = true;
    }
    // 미인증 판정에서는 Esc 가 Cancel 과 같다. 아무것도 설치하지 않고 경로 입력으로 돌아간다.
    // 폴더 선택 창이 키 주인(W1)이면 Esc 는 그 창 것이다.
    let esc_cancels = key_owner.is_none()
        && preview
            .as_ref()
            .is_some_and(|p| p.trust_state.is_unverified())
        && !ui_state.add_in_flight
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if (footer.cancel || esc_cancels) && !ui_state.add_in_flight {
        reset_add_state(ui_state);
        // 누른 버튼이 사라지므로 포커스는 다음에 쓸 경로 입력으로 간다.
        ui.memory_mut(|m| m.request_focus(path_input_id()));
        ui.ctx().request_repaint();
    }
}

/// 경로 입력의 id. 재설치 제목 줄이 사라져 자리가 바뀌어도 같은 입력을 가리킨다.
fn path_input_id() -> egui::Id {
    egui::Id::unique("plugins_add_path")
}

/// 스크롤 본문에 더할 좌우 여백: 정본 `space-xl` 에서 패널 기본 틀의 좌우 몫을 뺀 나머지.
fn add_body_pad_x(ui: &egui::Ui, th: &theme::Theme) -> LogicalPx {
    let panel = LogicalPx(f32::from(
        egui::Frame::central_panel(ui.style()).inner_margin.left,
    ));
    (th.spacing_xl - panel).max(LogicalPx(0.0))
}

/// 추가 버튼이 보낼 동작. 미인증은 사용자의 명시적 선택으로 보낸다.
fn add_action(preview: &AddPreview) -> Option<PluginsAction> {
    if add_blocked_reason_key(preview).is_some() {
        return None;
    }
    let src_path = preview.src_path.clone();
    let manifest_sha256 = preview.manifest_sha256.clone();
    Some(match &preview.trust_state {
        AddTrustState::Trusted => PluginsAction::Install {
            src_path,
            manifest_sha256,
        },
        AddTrustState::UnknownKey { .. }
        | AddTrustState::MissingPubkey { .. }
        | AddTrustState::Unsigned => PluginsAction::InstallUnverified {
            src_path,
            manifest_sha256,
        },
        AddTrustState::SignatureError(_) => return None,
    })
}

/// 경로 입력 · 폴더 찾기 · Verify 와 설명 문단.
fn draw_path_picker(
    ui: &mut egui::Ui,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    th: &theme::Theme,
) {
    let picker = plugin_add_path_picker(
        ui,
        th,
        &PluginAddPickerView {
            label: t("plugins.add_path_label"),
            placeholder: t("plugins.add_path_placeholder"),
            find: t("plugins.add_browse"),
            verify: t("plugins.add_confirm_path"),
            verify_enabled: !ui_state.add_path_input.trim().is_empty(),
            help: t("plugins.add_help"),
            path_id: Some(path_input_id()),
        },
        &mut ui_state.add_path_input,
    );
    if picker.changed {
        ui_state.add_check = None;
        ui_state.add_preview = None;
        ui_state.add_error = None;
    }
    if picker.find {
        ui_state.folder_chooser.open(
            "plugins.add",
            crate::view::file_chooser::FileChooserMode::Folder,
            &ui_state.add_path_input,
        );
    }

    if picker.verify {
        try_validate_path(ui_state, snapshot);
    }
}

/// 확인한 매니페스트의 카드와 신뢰 판정 상자.
fn draw_preview(
    ui: &mut egui::Ui,
    preview: &AddPreview,
    th: &theme::Theme,
    actions: &mut Vec<PluginsAction>,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = th.plugins_inset().value();
        let card = plugin_manifest_card(
            ui,
            th,
            &PluginManifestCardView {
                name: &preview.name,
                version: &preview.version,
                id: &preview.id,
                authors: &preview.authors,
                description: &preview.description,
                surface_kinds_label: t("plugins.surface_kinds"),
                surface_kinds: &preview.surface_kinds,
                source_label: t("plugins.add_source_path"),
                source: &preview.src_path,
                homepage_label: t("plugins.homepage"),
                homepage: &preview.homepage,
                none: t("plugins.add_none"),
            },
        );
        if card.open_homepage {
            actions.push(PluginsAction::OpenHomepage {
                url: preview.homepage.clone(),
            });
        }
        draw_trust_box(ui, &preview.trust_state, th);
    });
}

/// 하단 액션 바. 높이 측정과 실제 그리기가 같은 함수에 같은 상태를 넘긴다.
/// Cancel 은 취소할 것이 있거나 추가 중일 때만 둔다. 추가할 수 없으면 추가 버튼을 disabled로 두고
/// 이유를 왼쪽에 적는다. 미인증이면 추가 버튼이 danger 다.
fn draw_add_footer(
    ui: &mut egui::Ui,
    ui_state: &PluginsUiState,
    focus_cancel: bool,
) -> PluginAddBarClicks {
    let th = theme::theme();
    let preview = ui_state.add_preview.as_ref();
    let blocked_key = preview.and_then(add_blocked_reason_key);
    let left = blocked_key.map_or("", t);
    let add = preview.map(|p| {
        if ui_state.reinstall.is_some() {
            t("plugins.attn_reinstall")
        } else {
            t(add_button_key(p, blocked_key))
        }
    });
    plugin_add_bar(
        ui,
        &th,
        &PluginAddBarView {
            left,
            cancel: t("button.cancel"),
            can_cancel: has_add_state(ui_state),
            add,
            add_enabled: blocked_key.is_none(),
            danger: blocked_key.is_none() && preview.is_some_and(|p| p.trust_state.is_unverified()),
            busy: ui_state.add_in_flight,
            progress: t("plugins.add_adding"),
            focus_cancel,
        },
    )
}

/// 추가 버튼 키. 미인증이면 "그래도"를 버튼에 적는다.
fn add_button_key(preview: &AddPreview, blocked_key: Option<&'static str>) -> &'static str {
    if blocked_key.is_some() {
        return "plugins.add_button";
    }
    match preview.trust_state {
        AddTrustState::Trusted => "plugins.add_button",
        AddTrustState::UnknownKey { .. }
        | AddTrustState::MissingPubkey { .. }
        | AddTrustState::Unsigned => "plugins.add_anyway",
        AddTrustState::SignatureError(_) => "plugins.add_button",
    }
}

/// 이미 설치했거나 서명이 일치하지 않으면 추가를 막는다.
fn add_blocked_reason_key(preview: &AddPreview) -> Option<&'static str> {
    if matches!(preview.trust_state, AddTrustState::SignatureError(_)) {
        return Some("plugins.attn_sig_invalid_label");
    }
    preview
        .already_installed
        .then_some("plugins.add_blocked_installed")
}

/// 신뢰 상태의 상자 종류와 fingerprint.
fn trust_kind(state: &AddTrustState) -> (PluginTrustKind, Option<&str>) {
    match state {
        AddTrustState::Trusted => (PluginTrustKind::Trusted, None),
        AddTrustState::UnknownKey { fingerprint, .. } => {
            (PluginTrustKind::UnknownKey, Some(fingerprint))
        }
        AddTrustState::MissingPubkey { fingerprint } => {
            (PluginTrustKind::MissingPubkey, Some(fingerprint))
        }
        AddTrustState::Unsigned => (PluginTrustKind::Unsigned, None),
        AddTrustState::SignatureError(_) => (PluginTrustKind::SignatureError, None),
    }
}

/// 상자의 제목과 본문 문단. 미인증 세 가지는 같은 제목·위험 문단이고 원인 문장만 다르다.
fn trust_copy(kind: PluginTrustKind) -> (&'static str, Vec<String>) {
    match kind {
        PluginTrustKind::Trusted => ("", vec![t("plugins.trust_trusted_body").to_owned()]),
        _ => {
            let risk = t("plugins.trust_unverified_risk").to_owned();
            (
                t("plugins.trust_unverified_title"),
                vec![t(unverified_cause_key(kind)).to_owned(), risk],
            )
        }
    }
}

/// 매니페스트 카드 아래의 신뢰 판정 상자. 이미 설치된 플러그인도 판정대로 그린다.
fn draw_trust_box(ui: &mut egui::Ui, state: &AddTrustState, th: &theme::Theme) {
    let (kind, fingerprint) = trust_kind(state);
    let (title, body) = match state {
        AddTrustState::SignatureError(reason) => (
            t("plugins.attn_sig_invalid_label"),
            vec![
                t("plugins.trust_cause_signature_error").to_owned(),
                reason.clone(),
            ],
        ),
        _ => trust_copy(kind),
    };
    let body: Vec<&str> = body.iter().map(String::as_str).collect();
    plugin_trust_box(ui, th, kind, title, &body, |ui| {
        if let Some(fp) = fingerprint {
            fingerprint_line(ui, th, fp);
        }
    });
}

/// [`reset_add_state`]가 지울 것이 있는지. 취소 버튼의 표시 조건이며, 지우는 상태를 더하면 여기도 더한다.
/// 취소는 경로의 공백도 지우므로 공백만 있어도 참이다.
fn has_add_state(ui_state: &PluginsUiState) -> bool {
    ui_state.reinstall.is_some()
        || ui_state.add_preview.is_some()
        || ui_state.add_error.is_some()
        || !ui_state.add_path_input.is_empty()
}

/// `Add` 탭의 상태를 초기 입력 화면으로 되돌린다.
pub(super) fn reset_add_state(ui_state: &mut PluginsUiState) {
    ui_state.reinstall = None;
    ui_state.add_check = None;
    ui_state.add_preview = None;
    ui_state.add_error = None;
    ui_state.add_path_input.clear();
    ui_state.add_focus_pending = false;
}

/// 입력 경로로 매니페스트를 로드하고 preview/에러를 채운다.
pub(super) fn begin_reinstall(
    ui_state: &mut PluginsUiState,
    snapshot: &PluginsSnapshot,
    entry: &super::AttentionEntry,
) {
    reset_add_state(ui_state);
    ui_state.approve_current = None;
    ui_state.active_tab = super::PluginsTab::Add;
    ui_state.reinstall = Some((entry.id.clone(), entry.manifest_sha256.clone()));
    if entry.builtin
        && let Some(root) = tasty_host_plugin::bundle_root()
    {
        let source = root.join_local(&entry.id);
        if source.is_dir() {
            ui_state.add_path_input = source.to_string_lossy().into_owned();
            try_validate_path(ui_state, snapshot);
        }
    }
}

/// 확인할 폴더를 정하고 앞선 판정을 버린다. 읽기는 다음에 그릴 때 [`poll_folder_check`]가 시작한다.
fn try_validate_path(ui_state: &mut PluginsUiState, snapshot: &PluginsSnapshot) {
    ui_state.add_error = None;
    ui_state.add_preview = None;
    ui_state.add_check = None;
    let raw = ui_state.add_path_input.trim();
    if raw.is_empty() {
        return;
    }
    let path = std::path::PathBuf::from(raw);
    // 화면 시험은 누른 자리에서 판정을 본다. 기다리는 경로는 `check_tests`가 따로 확인한다.
    if cfg!(test) {
        apply_checked(ui_state, snapshot, check_folder(path));
    } else {
        ui_state.add_check = Some(FolderCheck::Asked(path));
    }
}

/// 확인을 누른 폴더의 읽기.
#[derive(Debug)]
pub(crate) enum FolderCheck {
    Asked(std::path::PathBuf),
    Reading(std::sync::mpsc::Receiver<CheckedFolder>),
}

pub(crate) struct CheckedFolder {
    path: std::path::PathBuf,
    manifest_sha256: String,
    checked: Result<(crate::plugin::Manifest, AddTrustState), AddError>,
}

/// 누른 확인의 읽기를 시작하거나 끝난 결과를 거둔다. 그동안 경로를 고치거나 취소했으면 결과를 버린다.
fn poll_folder_check(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
) {
    use std::sync::mpsc::TryRecvError;
    match ui_state.add_check.take() {
        None => {}
        Some(FolderCheck::Asked(path)) => {
            let (done, result) = std::sync::mpsc::sync_channel(1);
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("plugin-folder-check".into())
                .spawn(move || {
                    if done.send(check_folder(path)).is_ok() {
                        ctx.request_repaint();
                    }
                });
            match spawned {
                Ok(_) => ui_state.add_check = Some(FolderCheck::Reading(result)),
                Err(error) => ui_state.add_error = Some(AddError::Read(error.to_string())),
            }
        }
        Some(FolderCheck::Reading(result)) => match result.try_recv() {
            Ok(checked) => apply_checked(ui_state, snapshot, checked),
            Err(TryRecvError::Empty) => ui_state.add_check = Some(FolderCheck::Reading(result)),
            Err(TryRecvError::Disconnected) => {
                ui_state.add_error = Some(AddError::Read("the folder check stopped".into()));
            }
        },
    }
}

fn check_folder(path: std::path::PathBuf) -> CheckedFolder {
    tasty_utils::loop_thread::assert_may_wait("plugin folder check");
    // 보일 내용을 읽기 전에 digest 를 잡는다. 그 사이 파일이 바뀌면 설치가 거절되고, 보이지 않은
    // 내용이 이 digest 로 승인되는 일은 없다. 읽지 못하면 빈 값이라 설치가 거절된다.
    let manifest_sha256 =
        tasty_host_plugin::trust_verdict::manifest_sha256(&path).unwrap_or_default();
    // 읽기·파싱 실패와 선언 검사 실패는 상자 제목이 다르다.
    // 최소 Tasty 버전은 이 판이 모르는 선언보다 먼저 판정한다(읽기 오류는 아래 read가 알린다).
    let admitted = crate::plugin::Manifest::admit_host_tasty(&path)
        .map_err(|e| AddError::Invalid(tasty_host_plugin::manifest_error::describe(&e)));
    let checked = admitted
        .and_then(|()| {
            crate::plugin::Manifest::read(&path).map_err(|e| AddError::Read(e.to_string()))
        })
        .and_then(|m| {
            m.validate()
                .and_then(|()| crate::plugin_bridge::manifest_validate::validate_bin_extras(&m))
                .map(|()| m)
                .map_err(|e| AddError::Invalid(tasty_host_plugin::manifest_error::describe(&e)))
        })
        .map(|manifest| (manifest, compute_trust_state(&path)));
    CheckedFolder {
        path,
        manifest_sha256,
        checked,
    }
}

fn apply_checked(ui_state: &mut PluginsUiState, snapshot: &PluginsSnapshot, folder: CheckedFolder) {
    let CheckedFolder {
        path,
        manifest_sha256,
        checked,
    } = folder;
    match checked {
        Ok((manifest, trust_state)) => {
            if let Some((id, _)) = &ui_state.reinstall
                && manifest.id != *id
            {
                ui_state.add_error = Some(AddError::Invalid(format!("{} ≠ {id}", manifest.id)));
                return;
            }
            let already = snapshot.plugins.iter().any(|p| p.id == manifest.id);
            // 미인증 판정을 처음 보이면 Cancel 이 포커스를 받는다. Enter 로 설치되지 않는다.
            ui_state.add_focus_pending = trust_state.is_unverified();
            ui_state.add_preview = Some(AddPreview {
                src_path: path.to_string_lossy().to_string(),
                id: manifest.id.clone(),
                name: manifest.name,
                version: manifest.version,
                description: manifest.description,
                authors: manifest.authors,
                homepage: manifest.homepage,
                surface_kinds: manifest
                    .surface_kinds
                    .iter()
                    .map(|k| k.kind.clone())
                    .collect(),
                already_installed: already,
                trust_state,
                manifest_sha256,
            });
        }
        Err(error) => {
            // 오류 원문은 번역하지 않고 상자의 둘째 줄에 그대로 보인다.
            ui_state.add_error = Some(error);
        }
    }
}

/// 설치·부팅과 같은 서명 판정을 UI 상태로 바꾼다.
fn compute_trust_state(dir: &std::path::Path) -> AddTrustState {
    use tasty_host_plugin::trust_verdict::{TrustVerdict, UnverifiedCause, judge};

    let verdict = judge(dir);
    if !cfg!(debug_assertions) && !matches!(verdict, TrustVerdict::Mismatch(_)) {
        return AddTrustState::Unsigned;
    }
    match verdict {
        TrustVerdict::Trusted => AddTrustState::Trusted,
        TrustVerdict::Unverified(UnverifiedCause::UnknownKey { fingerprint }) => {
            AddTrustState::UnknownKey { fingerprint }
        }
        TrustVerdict::Unverified(UnverifiedCause::MissingPubkey { fingerprint }) => {
            AddTrustState::MissingPubkey { fingerprint }
        }
        TrustVerdict::Unverified(UnverifiedCause::Unsigned | UnverifiedCause::Uncertified) => {
            AddTrustState::Unsigned
        }
        TrustVerdict::Mismatch(cause) => {
            tracing::warn!(dir = %dir.display(), error = %cause, "plugin signature check failed");
            AddTrustState::SignatureError(cause)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::plugins::ui::text_probe::visible_text_rects;

    pub(super) fn preview(trust_state: AddTrustState, already_installed: bool) -> AddPreview {
        AddPreview {
            src_path: "/tmp/p".into(),
            id: "com.example.p".into(),
            name: "p".into(),
            version: "0.1.0".into(),
            description: String::new(),
            authors: Vec::new(),
            homepage: String::new(),
            surface_kinds: Vec::new(),
            already_installed,
            trust_state,
            manifest_sha256: "digest".into(),
        }
    }

    fn unverified_states() -> [AddTrustState; 3] {
        [
            AddTrustState::UnknownKey {
                fingerprint: "16:43:83:e3".into(),
            },
            AddTrustState::MissingPubkey {
                fingerprint: "16:43:83:e3:a7:6d:5c:20".into(),
            },
            AddTrustState::Unsigned,
        ]
    }

    #[test]
    fn a_mismatch_has_no_install_action() {
        let broken = preview(
            AddTrustState::SignatureError("invalid signature".into()),
            false,
        );
        assert!(add_blocked_reason_key(&broken).is_some());
        assert!(add_action(&broken).is_none());
    }

    #[test]
    fn an_already_installed_plugin_blocks_adding() {
        let mut states = unverified_states().to_vec();
        states.push(AddTrustState::Trusted);
        for state in states {
            assert_eq!(
                add_blocked_reason_key(&preview(state.clone(), false)),
                None,
                "{state:?}"
            );
            assert_eq!(
                add_blocked_reason_key(&preview(state.clone(), true)),
                Some("plugins.add_blocked_installed"),
                "{state:?}"
            );
        }
    }

    /// 미인증 세 가지는 모두 명시적 선택으로 추가한다. 버튼 문구가 선택의 뜻을 말한다.
    #[test]
    fn each_unverified_state_is_added_by_an_explicit_choice() {
        for state in unverified_states() {
            let p = preview(state.clone(), false);
            assert!(state.is_unverified());
            let (action, key) = (add_action(&p).unwrap(), add_button_key(&p, None));
            assert!(
                matches!(action, PluginsAction::InstallUnverified { .. }),
                "{state:?}"
            );
            assert_eq!(key, "plugins.add_anyway");
        }
        let trusted = preview(AddTrustState::Trusted, false);
        assert!(matches!(
            add_action(&trusted).unwrap(),
            PluginsAction::Install { .. }
        ));
        assert!(!AddTrustState::Trusted.is_unverified());
    }

    /// 추가 동작은 Verify 때 본 매니페스트의 digest 를 싣는다. 설치는 이 값과 지금 내용을 대조한다.
    #[test]
    fn every_add_action_carries_the_reviewed_manifest_digest() {
        let mut states = unverified_states().to_vec();
        states.push(AddTrustState::Trusted);
        for state in states {
            let digest = match add_action(&preview(state.clone(), false)).unwrap() {
                PluginsAction::Install {
                    manifest_sha256, ..
                }
                | PluginsAction::InstallUnverified {
                    manifest_sha256, ..
                } => manifest_sha256,
                other => panic!("{other:?}"),
            };
            assert_eq!(digest, "digest", "{state:?}");
        }
    }

    pub(super) fn run_frames(
        ui_state: &mut PluginsUiState,
        height: f32,
        events: &[Vec<egui::Event>],
    ) -> (Vec<PluginsAction>, egui::FullOutput) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(880.0, height));
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        let mut output = None;
        for frame in events {
            let mut raw = egui::RawInput {
                screen_rect: Some(screen),
                events: frame.clone(),
                ..Default::default()
            };
            let owner = ui_state.folder_chooser.key_owner(
                &ctx,
                crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(&ctx),
            );
            // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
            crate::view::window_input::WindowPopups::window_popups(&mut ui_state.folder_chooser)
                .raw_pass_keys(&ctx, owner, &mut raw.events);
            output = Some({
                let mut output = ctx.run_pass(raw, |ctx| {
                    draw_add_tab(ctx, &PluginsSnapshot::default(), ui_state, &mut actions);
                });
                output.textures_delta.clear();
                output
            });
        }
        (actions, output.expect("drawn"))
    }

    pub(super) fn key(key: egui::Key) -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect()
    }

    /// 미인증 판정에서도 액션 바(Cancel·그래도 추가)가 창 안에 보이고, 충분히 높은 창이면
    /// 상자 제목과 원인 문장도 보인다.
    #[test]
    fn action_bar_stays_inside_the_window_below_an_unverified_warning() {
        // 다른 시험의 전역 번역 초기화와 경쟁하지 않도록 그리기 전에 초기화한다.
        crate::i18n::init("en");
        for trust_state in unverified_states() {
            let p = preview(trust_state.clone(), false);
            let (kind, _) = trust_kind(&trust_state);
            let wanted = [
                t("button.cancel").to_string(),
                t(add_button_key(&p, None)).to_string(),
            ];
            let tall = [
                t("plugins.trust_unverified_title").to_string(),
                t(unverified_cause_key(kind)).to_string(),
            ];
            for height in [300.0, 560.0, 760.0] {
                let mut ui_state = PluginsUiState {
                    add_preview: Some(p.clone()),
                    ..Default::default()
                };
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(880.0, height));
                let (_, output) = run_frames(&mut ui_state, height, &[vec![]]);
                let texts = visible_text_rects(&output, screen);
                // 낮은 창에서는 카드와 신뢰 상자가 스크롤 영역 아래로 밀려도 된다.
                let shown = wanted.iter().chain(tall.iter().filter(|_| height >= 760.0));
                for label in shown {
                    assert!(
                        texts.iter().any(|(text, _)| text == label),
                        "{trust_state:?} at height {height}: {label:?} is not visible inside the window"
                    );
                }
            }
        }
    }

    /// 미인증 판정을 막 보이면 Cancel 이 포커스를 받아 Enter 는 취소한다. Esc 도 취소다.
    /// 어느 쪽도 설치 요청을 보내지 않는다.
    #[test]
    fn enter_and_escape_on_a_fresh_unverified_verdict_cancel() {
        crate::i18n::init("en");
        for keys in [key(egui::Key::Enter), key(egui::Key::Escape)] {
            let mut ui_state = PluginsUiState {
                add_preview: Some(preview(AddTrustState::Unsigned, false)),
                add_path_input: "/tmp/p".into(),
                add_focus_pending: true,
                ..Default::default()
            };
            let (actions, _) = run_frames(&mut ui_state, 760.0, &[vec![], keys, vec![]]);
            assert!(actions.is_empty(), "{actions:?}");
            assert!(ui_state.add_preview.is_none());
            assert!(ui_state.add_path_input.is_empty());
        }
    }

    #[test]
    fn folder_chooser_escape_preserves_an_unverified_preview() {
        crate::i18n::init("en");
        let directory = tempfile::tempdir().unwrap();
        let mut state = PluginsUiState {
            active_tab: super::super::PluginsTab::Add,
            add_preview: Some(preview(AddTrustState::Unsigned, false)),
            add_path_input: "/tmp/p".into(),
            // Cancel 포커스가 남으면 chooser 가 키 주인이 아니다. 그 장면은 아래 포커스 밖 시험이 맡는다.
            add_focus_pending: false,
            ..Default::default()
        };
        state.folder_chooser.open(
            "plugins.add",
            crate::view::file_chooser::FileChooserMode::Folder,
            directory.path().to_str().unwrap(),
        );
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        let mut frame = |state: &mut PluginsUiState, events: Vec<egui::Event>| {
            let owner = state.folder_chooser.key_owner(
                &ctx,
                crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(&ctx),
            );
            // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
            let mut events = events;
            crate::view::window_input::WindowPopups::window_popups(&mut state.folder_chooser)
                .raw_pass_keys(&ctx, owner, &mut events);
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(880.0, 760.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    super::super::draw_plugins_panel(
                        ctx,
                        &PluginsSnapshot::default(),
                        state,
                        &mut actions,
                    )
                },
            )
            .textures_delta
            .clear();
        };
        frame(&mut state, vec![]);
        assert!(
            state
                .folder_chooser
                .key_owner(
                    &ctx,
                    crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(
                        &ctx
                    )
                )
                .is_some(),
            "the chooser owns the keys before the Esc frame"
        );
        frame(&mut state, key(egui::Key::Escape));
        assert_eq!(
            state.add_path_input, "/tmp/p",
            "chooser Esc must preserve the underlying input"
        );
        assert!(state.add_preview.is_some());
        assert!(!state.folder_chooser.is_open());
        frame(&mut state, key(egui::Key::Escape));
        assert!(
            state.add_preview.is_none(),
            "a later Esc keeps the existing unverified-cancel contract"
        );
        assert!(state.add_path_input.is_empty());
        assert!(actions.is_empty());
    }

    /// 창 전체를 한 프레임 그린다. 창 `render`처럼 직전 패스 뒤 포커스 기록으로 키 주인을 정해 넣는다.
    fn window_frame(
        ctx: &egui::Context,
        state: &mut PluginsUiState,
        actions: &mut Vec<PluginsAction>,
        events: Vec<egui::Event>,
    ) {
        let owner = state.folder_chooser.key_owner(
            ctx,
            crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(ctx),
        );
        // 창 `render`처럼 W1 값을 넣고 bare Esc 는 사건 입구처럼 키 주인에 넘긴다.
        let mut events = events;
        crate::view::window_input::WindowPopups::window_popups(&mut state.folder_chooser)
            .raw_pass_keys(ctx, owner, &mut events);
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(880.0, 760.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                super::super::draw_plugins_panel(ctx, &PluginsSnapshot::default(), state, actions)
            },
        )
        .textures_delta
        .clear();
    }

    /// 미인증 미리보기와 폴더 선택 창이 열린 Add 탭. `focus_cancel`이면 첫 프레임에 Cancel 이 포커스를 받는다.
    fn preview_with_chooser(directory: &std::path::Path, focus_cancel: bool) -> PluginsUiState {
        let mut state = PluginsUiState {
            active_tab: super::super::PluginsTab::Add,
            add_preview: Some(preview(AddTrustState::Unsigned, false)),
            add_path_input: "/tmp/p".into(),
            add_focus_pending: focus_cancel,
            ..Default::default()
        };
        assert!(state.folder_chooser.open(
            "plugins.add",
            crate::view::file_chooser::FileChooserMode::Folder,
            directory.to_str().unwrap(),
        ));
        state
    }

    fn next_owner(
        ctx: &egui::Context,
        state: &PluginsUiState,
    ) -> Option<crate::adapters::ui::popup::PopupInstanceId> {
        state.folder_chooser.key_owner(
            ctx,
            crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(ctx),
        )
    }

    /// Given 폴더 선택 창이 키 주인인 미인증 미리보기, When Esc, Then 미리보기는 취소되지 않는다.
    #[test]
    fn preview_ignores_escape_while_the_chooser_owns_keys() {
        crate::i18n::init("en");
        let directory = tempfile::tempdir().unwrap();
        let mut state = preview_with_chooser(directory.path(), false);
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        window_frame(&ctx, &mut state, &mut actions, vec![]);
        assert!(
            next_owner(&ctx, &state).is_some(),
            "the chooser owns the keys"
        );
        window_frame(&ctx, &mut state, &mut actions, key(egui::Key::Escape));
        assert!(state.add_preview.is_some());
        assert_eq!(state.add_path_input, "/tmp/p");
        assert!(actions.is_empty());
    }

    /// Given 폴더 선택 창이 열리고 Cancel 에 포커스가 남은 미인증 미리보기, When Esc, Then 창을 덮은 폴더 선택 창이
    /// 키 주인이라 미리보기는 취소되지 않는다.
    #[test]
    fn preview_ignores_escape_over_an_outside_focus_under_the_chooser() {
        crate::i18n::init("en");
        let directory = tempfile::tempdir().unwrap();
        let mut state = preview_with_chooser(directory.path(), true);
        let ctx = tasty_egui_theme::new_context();
        let mut actions = Vec::new();
        window_frame(&ctx, &mut state, &mut actions, vec![]);
        assert!(
            next_owner(&ctx, &state).is_some(),
            "the covering chooser owns the keys over the Cancel focus"
        );
        window_frame(&ctx, &mut state, &mut actions, key(egui::Key::Escape));
        assert!(state.add_preview.is_some());
        assert_eq!(state.add_path_input, "/tmp/p");
        assert!(actions.is_empty());
    }

    /// 추가 요청을 보낸 뒤 결과가 오기 전에는 두 번째 요청을 보내지 않는다. 실패하면 판정이 남고,
    /// 성공하면 입력 화면으로 돌아간다.
    #[test]
    fn an_add_in_flight_sends_one_request_and_a_failure_keeps_the_verdict() {
        let mut ui_state = PluginsUiState {
            add_preview: Some(preview(AddTrustState::Unsigned, false)),
            add_in_flight: true,
            ..Default::default()
        };
        let (actions, _) = run_frames(&mut ui_state, 760.0, &[vec![], key(egui::Key::Escape)]);
        assert!(actions.is_empty());
        assert!(ui_state.add_preview.is_some(), "busy state ignores Esc");
        ui_state.finish_add(false);
        assert!(!ui_state.add_in_flight);
        assert!(ui_state.add_preview.is_some());
        ui_state.add_in_flight = true;
        ui_state.finish_add(true);
        assert!(ui_state.add_preview.is_none());
    }

    /// Add 탭은 설치·부팅과 같은 판정 함수를 쓰므로 debug 에서도 서명 없는 폴더는 미인증이다.
    #[test]
    fn the_add_tab_judges_an_unsigned_folder_as_unverified() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join_local("tasty-plugin.toml"),
            "id = \"com.example.p\"\n",
        )
        .expect("manifest");
        assert_eq!(compute_trust_state(dir.path()), AddTrustState::Unsigned);
    }

    /// 매니페스트 읽기 실패와 선언 검사 실패는 서로 다른 제목의 오류 상자로 남는다.
    #[test]
    fn validation_failure_is_told_apart_from_a_read_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let validate = |ui_state: &mut PluginsUiState| {
            ui_state.add_path_input = dir.path().to_string_lossy().into_owned();
            try_validate_path(ui_state, &PluginsSnapshot::default());
        };
        let mut ui_state = PluginsUiState::default();

        // 파일이 없으면 읽기 실패다.
        validate(&mut ui_state);
        let missing = ui_state.add_error.clone().expect("missing manifest");
        assert_eq!(missing.title_key(), "plugins.add_read_error");

        // TOML로 읽을 수 없어도 읽기 실패다.
        std::fs::write(dir.path().join_local("tasty-plugin.toml"), "id = ").expect("write");
        validate(&mut ui_state);
        let broken = ui_state.add_error.clone().expect("broken toml");
        assert_eq!(broken.title_key(), "plugins.add_read_error");

        // 읽었지만 선언 검사에 실패하면 검증 실패이고, 둘째 줄은 검사 메시지다.
        std::fs::write(
            dir.path().join_local("tasty-plugin.toml"),
            r#"
                manifest_version = 1
                id = "Not A Valid Id"
                name = "X"
                version = "0.1"
                api_version = "1"
                [entry]
                type = "process"
                command = "x"
            "#,
        )
        .expect("write");
        validate(&mut ui_state);
        let invalid = ui_state.add_error.clone().expect("invalid manifest");
        assert_eq!(invalid.title_key(), "plugins.add_invalid");
        assert!(
            invalid.reason().contains("invalid plugin id"),
            "{invalid:?}"
        );
        assert!(ui_state.add_preview.is_none());
    }
}

/// Picking only supplies the path; existing manifest/trust validation remains the caller's job.
pub(super) fn apply_folder_result(ui_state: &mut PluginsUiState, snapshot: &PluginsSnapshot) {
    if let Some(outcome) = ui_state.folder_chooser.take_outcome("plugins.add") {
        apply_folder_outcome(ui_state, snapshot, outcome);
    }
}

fn apply_folder_outcome(
    ui_state: &mut PluginsUiState,
    snapshot: &PluginsSnapshot,
    outcome: crate::view::file_chooser::FileChooserOutcome,
) {
    if let Some(path) = outcome.into_first_path() {
        ui_state.add_path_input = path.to_string_lossy().into_owned();
        try_validate_path(ui_state, snapshot);
    }
}

#[cfg(test)]
#[path = "add/tests/cancel_tests.rs"]
mod cancel_tests;
#[cfg(test)]
#[path = "add/tests/check_tests.rs"]
mod check_tests;
#[cfg(test)]
#[path = "add/tests/folder_tests.rs"]
mod folder_tests;
