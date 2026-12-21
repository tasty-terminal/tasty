//! 서명·실행 오류로 확인이 필요한 플러그인과 가능한 조치를 표시한다.

use crate::i18n::t;
use crate::theme;
use tasty_type_geometry::length::LogicalPx;

/// semantic 역할을 지정하지 않은 primitive 폰트 크기. ui_scale을 적용하지 않는다.
/// 토큰으로 바꾸면 표시 크기가 달라질 수 있어 디자인 검토가 필요하다(docs/design/systems/theme.md).
const ATTN_PRIMITIVE_12: LogicalPx = LogicalPx(12.0);

use super::{AttentionEntry, AttentionKind, PluginsAction, PluginsSnapshot, PluginsUiState};
use tasty_ui_widgets::tokens::PLUGIN_LIST_ROW_HEIGHT;
use tasty_ui_widgets::{
    PluginAttentionBarAction, PluginAttentionBarView, PluginAttentionRowView,
    PluginFingerprintLineView, PluginIdentityView, PluginMetaView, PluginTrustKind,
    PluginUninstallConfirmView, is_web_homepage, margin_all, paint_plugin_attention_row,
    plugin_attention_bar, plugin_detail_bar_height, plugin_detail_desc_hidden,
    plugin_detail_description, plugin_detail_identity, plugin_fingerprint_line, plugin_folder_path,
    plugin_label_header, plugin_reserved_id_banner, plugin_signature_invalid_detail,
    plugin_trust_box, plugin_uninstall_confirm_bar, plugin_uninstall_confirm_bar_height, vspace,
};

/// 사유별 (라벨 키, 설명 키). 색은 `AttentionKind::is_danger` 로 분기.
fn reason_text(kind: AttentionKind) -> (&'static str, &'static str) {
    use tasty_host_plugin::install_approval::record::Problem;
    match kind {
        AttentionKind::ApprovalRequired(Problem::Missing) => (
            "plugins.attn_no_approval_label",
            "plugins.attn_no_approval_blurb",
        ),
        AttentionKind::ApprovalRequired(Problem::Changed) => (
            "plugins.attn_files_changed_label",
            "plugins.attn_files_changed_blurb",
        ),
        AttentionKind::ApprovalRequired(Problem::Damaged) => (
            "plugins.attn_record_damaged_label",
            "plugins.attn_record_damaged_blurb",
        ),
        AttentionKind::UnknownKey => (
            "plugins.attn_unknown_key_label",
            "plugins.attn_unknown_key_blurb",
        ),
        AttentionKind::SignatureInvalid => (
            "plugins.attn_sig_invalid_label",
            "plugins.attn_sig_invalid_blurb",
        ),
        AttentionKind::HealthError => ("plugins.attn_health_label", "plugins.attn_health_blurb"),
        AttentionKind::ReservedId => (
            "plugins.attn_reserved_id_label",
            "plugins.attn_reserved_id_blurb",
        ),
    }
}

/// 라벨·배너 제목·상태 문구의 색. Latte mantle 대비 때문에 모든 사유가 raised 잉크다.
/// 점·선택 가장자리·배너 tint 는 `sev_color` 를 쓴다.
fn sev_ink(th: &theme::Theme, kind: AttentionKind) -> egui::Color32 {
    if kind.is_danger() {
        egui::Color32::from(th.accent_danger_raised())
    } else {
        egui::Color32::from(th.accent_warning_raised())
    }
}

fn sev_color(th: &theme::Theme, kind: AttentionKind) -> egui::Color32 {
    if kind.is_danger() {
        egui::Color32::from(th.accent_danger())
    } else {
        egui::Color32::from(th.accent_warning())
    }
}

pub(super) fn draw_attention_tab(
    ctx: &egui::Context,
    snapshot: &PluginsSnapshot,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    let th = theme::theme();
    let items = &snapshot.attention;

    // 선택 보정 — 비어있거나 선택이 사라졌으면 첫 항목으로.
    let valid = ui_state
        .attention_selected
        .as_ref()
        .is_some_and(|key| items.iter().any(|e| &e.key() == key));
    if !valid {
        // 제거로 행이 빠졌다면 진행 상태도 끝났다.
        ui_state.removing_folder = None;
        ui_state.cancel_remove_confirm();
        ui_state.attention_selected = items.first().map(AttentionEntry::key);
    }

    ctx.root_ui(|root_ui| {
        egui::Panel::left("plugins_attention_list")
            .exact_size(th.plugins_attention_list_width().value())
            .resizable(false)
            .frame(super::list::list_panel_frame(ctx))
            .show(root_ui, |ui| {
                vspace(ui, th.spacing_sm);
                if items.is_empty() {
                    return; // 빈 상태는 CentralPanel 에서 안내.
                }
                egui::ScrollArea::vertical()
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .show(ui, |ui| {
                        for entry in items {
                            let selected =
                                ui_state.attention_selected.as_ref() == Some(&entry.key());
                            let color = sev_color(&th, entry.kind);
                            // 행 높이는 아바타에서 나온다 — 디자인 행이 `padding: space-sm`
                            // 위아래에 32px 아바타가 앉는 flex 행이다.
                            let row_h = PLUGIN_LIST_ROW_HEIGHT.value();
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), row_h),
                                egui::Sense::click(),
                            );
                            let (label_key, _) = reason_text(entry.kind);
                            paint_plugin_attention_row(
                                ui.painter(),
                                &th,
                                rect,
                                &PluginAttentionRowView {
                                    name: &entry.name,
                                    label: t(label_key),
                                    selected,
                                    hovered: resp.hovered(),
                                    severity: color,
                                    label_ink: sev_ink(&th, entry.kind),
                                },
                            );
                            // 지우는 중에는 취소 경로가 없어 선택을 옮기지 않는다.
                            if resp.clicked() && ui_state.removing_folder.is_none() {
                                ui_state.cancel_remove_confirm();
                                ui_state.attention_selected = Some(entry.key());
                            }
                            // 행 사이는 정본 `plugins-list-row-gap` 이다. 세로 item_spacing 이 이미 들어가므로
                            // 그 나머지만 더한다.
                            vspace(ui, super::list::list_row_gap_rest(ui, &th));
                        }
                    });
            })
    });

    let selected = ui_state
        .attention_selected
        .as_ref()
        .and_then(|key| items.iter().find(|e| &e.key() == key))
        .cloned();
    let Some(entry) = selected else {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                if items.is_empty() {
                    draw_empty_state(ui, &th);
                } else {
                    vspace(ui, th.spacing_xl);
                    ui.label(t("plugins.none_selected"));
                }
            })
        });
        return;
    };

    // Installed 와 같이 액션 바는 상세 열의 여백 밖, 열 폭 전체로 열 아래 끝에 붙는다.
    // 키보드 초점 순서가 화면 순서(본문 → 바)를 따르도록 같은 패널 안에서 본문을 먼저 만든다.
    let recovery = matches!(entry.kind, AttentionKind::ApprovalRequired(_))
        || (!cfg!(debug_assertions) && entry.kind == AttentionKind::SignatureInvalid);
    if ui_state
        .approve_current
        .as_ref()
        .is_some_and(|(id, digest)| id != &entry.id || digest != &entry.manifest_sha256)
    {
        ui_state.approve_current = None;
    }
    let confirming_files = ui_state.approve_current.is_some();
    let recovery_bar = tasty_ui_widgets::PluginRecoveryBar {
        title: if confirming_files {
            t("plugins.attn_approve_title")
        } else {
            t("plugins.attn_not_started")
        },
        note: if ui_state.add_in_flight {
            t("plugin_auth.waiting")
        } else if confirming_files {
            t("plugins.attn_approve_note")
        } else {
            t("plugins.attn_recover_note")
        },
        secondary: if confirming_files {
            Some(t("button.cancel"))
        } else if entry.kind == AttentionKind::SignatureInvalid {
            None
        } else {
            Some(t("plugins.attn_approve_files"))
        },
        primary: if confirming_files {
            t("plugins.attn_approve")
        } else if entry.builtin {
            t("plugins.attn_reinstall")
        } else {
            t("plugins.attn_reinstall_pick")
        },
        confirming: confirming_files,
        busy: ui_state.add_in_flight,
    };
    let panel_frame = egui::Frame::central_panel(&ctx.global_style());
    let margin = panel_frame.inner_margin;
    let confirming = entry.folder.is_some() && ui_state.confirm_remove_folder == entry.folder;
    let removing = confirming && ui_state.removing_folder == entry.folder;
    let focus_cancel =
        confirming && !removing && std::mem::take(&mut ui_state.remove_focus_pending);
    let confirm_title = crate::i18n::t_fmt("plugins.attn_remove_confirm_title", &entry.name);
    let confirm_view = confirming.then(|| PluginUninstallConfirmView {
        title: &confirm_title,
        note: t("plugins.attn_remove_note"),
        cancel: t("button.cancel"),
        uninstall: t("plugins.attn_remove"),
        focus_cancel,
        busy: removing.then(|| t("plugins.attn_removing")),
        wrap: true,
    });
    ctx.root_ui(|root_ui| {
        egui::CentralPanel::default()
            .frame(panel_frame.inner_margin(egui::Margin::ZERO))
            .show(root_ui, |ui| {
                let full = ui.max_rect();
                // 확인 바는 글에 따라 커지고 좁으면 줄이 나뉜다. 본문은 그 높이를 뺀 나머지다.
                let bar_h = match &confirm_view {
                    Some(view) => plugin_uninstall_confirm_bar_height(ui, &th, view, full.width()),
                    None if recovery => recovery_bar.height(&th),
                    None => plugin_detail_bar_height(&th),
                };
                let split = full.max.y - bar_h;
                let body_rect = egui::Rect::from_min_max(
                    full.min + egui::vec2(margin.leftf(), margin.topf()),
                    egui::pos2(full.max.x - margin.rightf(), split),
                );
                let mut body = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                draw_detail(&mut body, &th, &entry, actions);

                let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(
                    egui::Rect::from_min_max(egui::pos2(full.min.x, split), full.max),
                ));
                if recovery {
                    use tasty_ui_widgets::PluginRecoveryClick;
                    match recovery_bar.show(&mut bar_ui, &th) {
                        PluginRecoveryClick::Secondary if confirming_files => {
                            ui_state.approve_current = None
                        }
                        PluginRecoveryClick::Secondary => {
                            ui_state.approve_current =
                                Some((entry.id.clone(), entry.manifest_sha256.clone()))
                        }
                        PluginRecoveryClick::Primary if confirming_files => {
                            ui_state.add_in_flight = true;
                            actions.push(PluginsAction::RegisterUnverified {
                                id: entry.id.clone(),
                                manifest_sha256: entry.manifest_sha256.clone(),
                            });
                        }
                        PluginRecoveryClick::Primary => {
                            super::add::begin_reinstall(ui_state, snapshot, &entry)
                        }
                        PluginRecoveryClick::None => {}
                    }
                } else if let Some(view) = &confirm_view {
                    draw_remove_confirm(&mut bar_ui, &th, view, ui_state, actions);
                } else {
                    draw_action_bar(&mut bar_ui, &th, &entry, ui_state, actions);
                }
            })
    });
}

/// 예약 id 폴더의 제거 확인 바. 바의 내용을 그 자리에서 바꾼다.
fn draw_remove_confirm(
    ui: &mut egui::Ui,
    th: &theme::Theme,
    view: &PluginUninstallConfirmView<'_>,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    let clicks = plugin_uninstall_confirm_bar(ui, th, view);
    if clicks.uninstall
        && let Some(dir) = ui_state.confirm_remove_folder.clone()
    {
        ui_state.removing_folder = Some(dir.clone());
        actions.push(PluginsAction::RemoveReserved { dir });
    } else if clicks.cancel {
        ui_state.cancel_remove_confirm();
    }
}

/// 확인 필요 plugin 0 건 — success 톤 빈 상태.
fn draw_empty_state(ui: &mut egui::Ui, th: &theme::Theme) {
    vspace(ui, th.spacing_xl * 2.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(t("plugins.attn_empty_title"))
                .size(th.font_size_heading.value())
                .color(egui::Color32::from(th.text_secondary())),
        );
        vspace(ui, th.spacing_xs);
        ui.label(
            egui::RichText::new(t("plugins.attn_empty_body"))
                .size(th.font_size_term_sm.value())
                .color(egui::Color32::from(th.text_muted())),
        );
    });
}

fn draw_detail(
    ui: &mut egui::Ui,
    th: &theme::Theme,
    entry: &AttentionEntry,
    actions: &mut Vec<PluginsAction>,
) {
    let color = sev_color(th, entry.kind);
    let (label_key, blurb_key) = reason_text(entry.kind);

    vspace(ui, th.spacing_sm);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            // 디자인은 정체 블록 · 설명 · 배너 · 사유 detail 을 `space-lg` 간격으로 쌓는다. 블록 안의
            // 줄 간격은 원래 값을 쓰도록 블록마다 되돌린다.
            let inner_gap = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = th.spacing_lg.value();

            // identity — Installed 와 같은 위젯. Attention 메타 줄의 homepage 는 웹 주소일 때만
            // 링크로 싣고, 다른 값이나 서명이 깨진 사유의 값은 싣지 않는다.
            let authors = entry.authors.join(", ");
            let homepage = if entry.kind.shows_manifest_text() && is_web_homepage(&entry.homepage) {
                entry.homepage.as_str()
            } else {
                ""
            };
            let open_homepage = plugin_detail_identity(
                ui,
                th,
                &PluginIdentityView {
                    name: &entry.name,
                    version: &entry.version,
                    builtin_tag: entry.builtin.then(|| t("plugins.builtin_badge")),
                    meta: PluginMetaView {
                        authors: &authors,
                        id: &entry.id,
                        homepage,
                        wrap_long: entry.kind == AttentionKind::ReservedId,
                    },
                },
            );
            if open_homepage {
                actions.push(PluginsAction::OpenHomepage {
                    url: homepage.to_string(),
                });
            }
            if !entry.kind.shows_manifest_text() {
                let hidden = if entry.kind == AttentionKind::ReservedId {
                    "plugins.attn_reserved_desc_hidden"
                } else {
                    "plugins.attn_desc_hidden"
                };
                plugin_detail_desc_hidden(ui, th, t(hidden));
            } else if !entry.description.is_empty() {
                plugin_detail_description(ui, th, &entry.description);
            }

            if entry.kind == AttentionKind::ReservedId
                || matches!(entry.kind, AttentionKind::ApprovalRequired(_))
            {
                plugin_reserved_id_banner(ui, th, t(label_key), t(blurb_key));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = inner_gap;
                    draw_reason_detail(ui, th, entry);
                });
                return;
            }

            // 서명 사유는 Add 탭과 같은 미인증 상자다. fingerprint 는 아래 Signature 절이 보인다.
            if let Some(kind) = unverified_kind(entry) {
                plugin_trust_box(
                    ui,
                    th,
                    kind,
                    t("plugins.trust_unverified_title"),
                    &[
                        t(unverified_cause_key(kind)),
                        t("plugins.trust_unverified_risk"),
                    ],
                    |_| {},
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = inner_gap;
                    draw_reason_detail(ui, th, entry);
                });
                return;
            }

            // 사유 배너 (severity 색 프레임) — tinted 채움/테두리 짝
            // (`tint-fill-alpha` / `tint-border-alpha`).
            egui::Frame::new()
                .fill(color.gamma_multiply(th.tint_fill_alpha()))
                .stroke(egui::Stroke::new(
                    th.border_width.value(),
                    color.gamma_multiply(th.tint_border_alpha()),
                ))
                .corner_radius(th.corner_radius.value())
                .inner_margin(margin_all(th.spacing_md))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = inner_gap;
                    ui.label(
                        egui::RichText::new(t(label_key))
                            .strong()
                            .size(th.font_size_body.value())
                            .color(sev_ink(th, entry.kind)),
                    );
                    vspace(ui, th.spacing_xs);
                    ui.label(
                        egui::RichText::new(t(blurb_key))
                            .size(ATTN_PRIMITIVE_12.value())
                            .color(egui::Color32::from(th.text_secondary())),
                    );
                });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = inner_gap;
                draw_reason_detail(ui, th, entry);
            });
        });
}

/// 서명 사유의 미인증 상자 종류. 거부 기록의 원인 이름이 없으면 사유로 정한다.
fn unverified_kind(entry: &AttentionEntry) -> Option<PluginTrustKind> {
    let by_reason = match entry.kind {
        AttentionKind::UnknownKey => PluginTrustKind::UnknownKey,
        AttentionKind::SignatureInvalid => PluginTrustKind::SignatureError,
        AttentionKind::ApprovalRequired(_)
        | AttentionKind::HealthError
        | AttentionKind::ReservedId => return None,
    };
    Some(match entry.unverified {
        Some("unknown-key") => PluginTrustKind::UnknownKey,
        Some("missing-pubkey") => PluginTrustKind::MissingPubkey,
        Some("unsigned") => PluginTrustKind::Unsigned,
        Some("signature-error") => PluginTrustKind::SignatureError,
        _ => by_reason,
    })
}

/// 미인증 상자의 원인 문장 키. Add 탭과 같은 문장이다.
pub(super) fn unverified_cause_key(kind: PluginTrustKind) -> &'static str {
    match kind {
        PluginTrustKind::UnknownKey => "plugins.trust_cause_unknown_key",
        PluginTrustKind::MissingPubkey => "plugins.trust_cause_missing_pubkey",
        PluginTrustKind::Unsigned if !cfg!(debug_assertions) => "plugins.artifact_uncertified",
        PluginTrustKind::Unsigned => "plugins.trust_cause_unsigned",
        _ => "plugins.trust_cause_signature_error",
    }
}

/// 사유별 추가 정보 — 서명 지문 / health 상세.
fn draw_reason_detail(ui: &mut egui::Ui, th: &theme::Theme, entry: &AttentionEntry) {
    // 디자인 `Mono` 머리글(대문자 font-label micro · text-muted · letter-spacing-caps).
    let label_header = |ui: &mut egui::Ui, key: &str| plugin_label_header(ui, th, t(key));
    match entry.kind {
        AttentionKind::UnknownKey | AttentionKind::SignatureInvalid => {
            label_header(ui, "plugins.attn_signature");
            vspace(ui, th.spacing_xs);
            // 서명 무효는 fingerprint가 가리킬 서명 자체가 깨졌으므로 줄을 두지 않고
            // 고정 설명과 실패 원인을 둔다.
            if entry.kind == AttentionKind::SignatureInvalid {
                plugin_signature_invalid_detail(
                    ui,
                    th,
                    t("plugins.attn_sig_invalid_note"),
                    entry.cause.as_deref(),
                );
            } else if let Some(fp) = &entry.fingerprint {
                fingerprint_line(ui, th, fp);
            }
        }
        AttentionKind::ApprovalRequired(_) => {
            if entry.unverified.is_some() {
                ui.label(t("plugins.artifact_uncertified"));
            }
        }
        AttentionKind::HealthError => {
            // 오류 본문이 아니라 로그 위치를 Folder 와 같은 muted·선택 가능 mono 로 보인다.
            if let Some(log_path) = &entry.health_detail {
                plugin_folder_path(ui, th, t("plugins.attn_error"), log_path);
            }
        }
        AttentionKind::ReservedId => {
            if let Some(folder) = &entry.folder {
                plugin_folder_path(ui, th, t("plugins.attn_folder"), &folder.to_string_lossy());
            }
        }
    }
}

/// fingerprint 라벨, 줄인 값, 복사 IconButton을 한 줄에 그린다. 툴팁과 복사는 전체 값이다.
pub(super) fn fingerprint_line(ui: &mut egui::Ui, th: &theme::Theme, fingerprint: &str) {
    plugin_fingerprint_line(
        ui,
        th,
        &PluginFingerprintLineView {
            label: t("plugins.attn_fingerprint"),
            value: fingerprint,
            copy_tooltip: t("plugins.attn_copy_fingerprint"),
        },
    );
}

/// 상태 점과 문구, 사유별 조치 버튼 — Installed 와 같은 바 틀의 공용 위젯.
fn draw_action_bar(
    ui: &mut egui::Ui,
    th: &theme::Theme,
    entry: &AttentionEntry,
    ui_state: &mut PluginsUiState,
    actions: &mut Vec<PluginsAction>,
) {
    let status_key = if entry.kind.is_danger() {
        "plugins.attn_not_registered"
    } else {
        "plugins.attn_needs_review"
    };
    let action = match entry.kind {
        AttentionKind::ApprovalRequired(_) => None,
        AttentionKind::HealthError => {
            Some(PluginAttentionBarAction::Configure(t("plugins.configure")))
        }
        // 누르기 전에는 등록하지 않는다. 행을 골라도 이 버튼으로 포커스를 옮기지 않는다.
        AttentionKind::SignatureInvalid if entry.unverified != Some("unsigned") => None,
        AttentionKind::UnknownKey | AttentionKind::SignatureInvalid => Some(
            PluginAttentionBarAction::RegisterAnyway(t("plugins.attn_register_anyway")),
        ),
        // 행을 골라도 이 버튼으로 포커스를 옮기지 않는다.
        AttentionKind::ReservedId => {
            Some(PluginAttentionBarAction::Remove(t("plugins.attn_remove")))
        }
    };
    let clicked = plugin_attention_bar(
        ui,
        th,
        &PluginAttentionBarView {
            status: t(status_key),
            dot: sev_color(th, entry.kind),
            ink: sev_ink(th, entry.kind),
            action,
        },
    );
    if clicked && entry.kind == AttentionKind::ReservedId {
        ui_state.confirm_remove_folder = entry.folder.clone();
        ui_state.remove_focus_pending = true;
        return;
    }
    if clicked {
        actions.push(match entry.kind {
            AttentionKind::ApprovalRequired(_)
            | AttentionKind::UnknownKey
            | AttentionKind::SignatureInvalid => PluginsAction::RegisterUnverified {
                id: entry.id.clone(),
                manifest_sha256: entry.manifest_sha256.clone(),
            },
            AttentionKind::HealthError | AttentionKind::ReservedId => PluginsAction::OpenSettings,
        });
    }
}

#[cfg(test)]
mod tests;
