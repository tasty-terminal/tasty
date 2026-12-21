//! 원격 프로필, Attach 대상, 연결 설정 폼 예제.
//! 공용 탭·프로토콜 필터·SSH config 목록 뷰를 사용하며 실제 연결은 하지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, IconButton, IconButtonVariant, LocalSshHost, LocalSshSectionData,
    ProtocolFilterItem, ProtocolFilterLabels, RemoteRowChip, Spinner, TabStripData, TextWrap,
    draw_local_ssh_section, draw_protocol_filter_body, draw_protocol_filter_button,
    draw_tab_strip_with_focus_look, remote_list_row, remote_row_title, select, selectable_text,
    warn_badge, warn_badge_width,
};

use crate::catalog::icons;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

mod forms;
mod passkeys;
pub(in super::super) use passkeys::passkeys_frame;
#[cfg(test)]
#[path = "remote/tests/attach_meta_tests.rs"]
mod attach_meta_tests;
#[cfg(test)]
#[path = "remote/tests/attach_rows_tests.rs"]
mod attach_rows_tests;
#[cfg(test)]
#[path = "remote/tests/forms_tests.rs"]
mod forms_tests;
#[cfg(test)]
#[path = "remote/tests/local_ssh_rows_tests.rs"]
mod local_ssh_rows_tests;
#[cfg(test)]
#[path = "remote/tests/passkeys_meta_tests.rs"]
mod passkeys_meta_tests;
mod segment_rule;
#[cfg(test)]
#[path = "remote/tests/type_hint_tests.rs"]
mod type_hint_tests;
pub use forms::{draw_generic_passkey_forms, draw_profile_form};
pub use passkeys::draw_passkeys;
pub use segment_rule::draw_segment_rule;

/// SSH config 빈 상태 카드 폭. 디자인 "From ssh config" Spec 의 Stage 액자 값이다.
const SSH_STATE_WIDTH: LogicalPx = LogicalPx(300.0);

struct Profile {
    name: &'static str,
    label: &'static str,
    tag: &'static str,
    target: &'static str,
    passkey: &'static str,
    /// ssh 프로필의 셸. ssh 가 아니면 빈 문자열이다.
    shell: &'static str,
    detecting: bool,
    /// 감지에 실패해 비활성으로 표시한다(시안 `state: "failed"`).
    failed: bool,
}

const PROFILES: &[Profile] = &[
    Profile {
        name: "prod-web",
        label: "us-east",
        tag: "ssh",
        target: "deploy@10.0.4.12",
        passkey: "ed25519-main",
        shell: "zsh",
        detecting: false,
        failed: false,
    },
    Profile {
        name: "db-primary",
        label: "",
        tag: "ssh",
        target: "postgres@db.internal:2222",
        passkey: "",
        shell: "bash",
        detecting: false,
        failed: false,
    },
    Profile {
        name: "edge-cache",
        label: "staging",
        tag: "ssh",
        target: "root@edge.example.com",
        passkey: "edge-pem",
        shell: "auto",
        detecting: true,
        failed: false,
    },
    Profile {
        name: "legacy-box",
        label: "",
        tag: "ssh",
        target: "admin@203.0.113.40",
        passkey: "old-rsa",
        shell: "sh",
        detecting: false,
        failed: true,
    },
    Profile {
        name: "media-nas",
        label: "lab",
        tag: "smb",
        target: "host=nas.local  share=media",
        passkey: "nas-cred",
        shell: "",
        detecting: false,
        failed: false,
    },
    Profile {
        name: "scratch",
        label: "",
        tag: "snb",
        target: "endpoint=10.2.2.9",
        passkey: "",
        shell: "",
        detecting: false,
        failed: false,
    },
];

/// 시안 seed 의 passkey 이름. 이 밖을 가리키는 프로필은 `passkey missing` 배지를 단다.
const PASSKEY_NAMES: &[&str] = &["ed25519-main", "edge-pem", "nas-cred", "deploy-token"];

/// 본체 Profiles 탭이 아는 type. 이 밖은 Tag 대신 경고 배지로 보인다. `tasty-remote-profiles` 의 목록을 옮긴
/// 사본이며 doc-guards `remote_profile_kinds_match_the_gallery` 가 대조한다.
const KNOWN_PROFILE_TYPES: &[&str] = &["ssh", "smb", "http"];

/// 로컬 ssh config 항목 — 본체와 같은 타입으로 둔다(공용 view 의 입력).
///
/// tasty 레코드가 아니라 사용자의 `~/.ssh/config` 라 행 액션은 가져오기 하나뿐이고,
/// 이미 가져온 alias 는 액션 대신 Tag 로 상태만 보인다.
///
/// `in_profiles` 는 본체 `imported_as` 처럼 alias 가 [`PROFILES`] ssh 프로필의 host 와 같은지로 정한 값이다.
/// 대상 줄은 표시 전용이라 판정에 쓰지 않는다.
const LOCAL_HOSTS: &[LocalSshHost<'static>] = &[
    LocalSshHost {
        alias: "host",
        target: "maya@host.local:22",
        in_profiles: false,
    },
    // 별칭만 맞는다: HostName 이 없어 대상 줄이 alias 를 쓰고, db-primary 의 host 가 이 alias 다.
    LocalSshHost {
        alias: "db.internal",
        target: "maya@db.internal:22",
        in_profiles: true,
    },
    // 대상만 맞는다: 대상 줄이 edge-cache 와 같지만 alias 가 어느 프로필의 host 도 아니다.
    LocalSshHost {
        alias: "edge",
        target: "root@edge.example.com:22",
        in_profiles: false,
    },
    // 긴 별칭으로 오른쪽 동작 버튼을 유지하며 말줄임되는지 확인한다.
    LocalSshHost {
        alias: "eu-west-build-farm-bastion-01",
        target: "ci-runner@bastion-01.eu-west.build.example.com:2222",
        in_profiles: false,
    },
];

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        remote_window(ui, theme, |ui| {
            header_region(ui, theme, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                    kit::icon(
                        ui,
                        icons::REMOTE,
                        theme.icon_glyph_size_md,
                        theme.text_secondary().to_egui(),
                    );
                    kit::title(ui, theme, "Remote connections");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // 정본 RemoteChromeG·본체 머리처럼 닫기는 sm(item_height_tab)이다.
                        IconButton::new()
                            .variant(IconButtonVariant::Ghost)
                            .size(tasty_ui_widgets::ControlSize::Sm)
                            .show(ui, theme, &|ui, rect, c| {
                                icons::CLOSE.image(rect.height(), c).paint_at(ui, rect)
                            });
                    });
                });
            });
            tab_bar(ui, theme, 0);

            // 서로 다른 프로토콜이 둘 이상인 예제이므로 필터 버튼을 표시한다.
            add_bar_region(ui, theme, |ui| {
                ui.horizontal(|ui| {
                    Button::new(crate::i18n::t("remote_tool.profile_add"))
                        .variant(ButtonVariant::Secondary)
                        .size(tasty_ui_widgets::ControlSize::Sm)
                        .leading_icon(&|ui, rect, c| {
                            icons::PLUS.image(rect.height(), c).paint_at(ui, rect)
                        })
                        .show(ui, theme);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        draw_protocol_filter_button(ui, theme, "Filter", false);
                    });
                });
            });

            // 프로필과 SSH config 목록을 같은 스크롤 영역에 둔다.
            list_region(ui, theme, |ui| {
                for p in PROFILES {
                    profile_row(ui, theme, p);
                }
                local_ssh_section(ui, theme);
            });
        });
        // 호스트 없음·파일 없음·못 읽음은 한 줄 muted 문구만 바뀐다. 못 읽음은 원인을 나누지 않는다.
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_md.value();
            ssh_state_card(
                ui,
                theme,
                "no hosts",
                crate::i18n::t("remote_tool.local_ssh_empty"),
            );
            ssh_state_card(
                ui,
                theme,
                "no file",
                crate::i18n::t("remote_tool.local_ssh_missing"),
            );
            ssh_state_card(
                ui,
                theme,
                "unreadable config (any open error · directory · not UTF-8)",
                crate::i18n::t("remote_tool.local_ssh_unreadable"),
            );
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            ("frame", "520×460 · bg-panel"),
            ("tabs", "Remote profiles / Attach / Passkeys · bg-sidebar"),
            (
                "add-bar",
                "Add profile (left) · protocol filter (right) once two protocols are stored",
            ),
            ("row", "name · status Tag · target mono · passkey/detecting"),
            ("detecting", "Spinner remote-detect-spinner-size 11"),
            ("actions", "IconButton sm ×3 (right)"),
            (
                "local ssh",
                "section header · 2-line row · ghost Add profile · Tag when already in profiles",
            ),
            (
                "local ssh box",
                "rule border-frame · margin-top space-md · padding-top space-sm",
            ),
            (
                "local ssh header",
                "caption uppercase + mono path + count · gap space-sm · pad size-2 / space-xs",
            ),
            (
                "local ssh row",
                "pad space-xs · gap space-sm · alias ↔ target label-detail-gap · separator below",
            ),
            (
                "empty / failure",
                "one caption line · text-muted · no error tone",
            ),
        ],
        &[
            TokenChip::new("bg-sidebar", "tab strip", theme.bg_sidebar().to_egui()),
            TokenChip::new("accent-success", "online", theme.accent_success().to_egui()),
            TokenChip::new("accent-agent", "passkey", theme.accent_agent().to_egui()),
            TokenChip::new("text-muted", "target mono", theme.text_muted().to_egui()),
        ],
    );

    spec::note(
        ui,
        theme,
        "Remote profiles store connection details for their protocol. SSH profiles supply the connection and authentication settings; Attach records add the remote Tasty executable and port discovery options.",
    );
}

/// 프로필 아래 SSH config 목록. 공용 목록 뷰가 구분선과 간격을 포함하므로 중복해서 그리지 않는다.
/// 표본 창 안에서는 스크롤 아래에 있어, 시험은 이 함수를 따로 그려 행을 본다.
fn local_ssh_section(ui: &mut egui::Ui, theme: &Theme) {
    draw_local_ssh_section(
        ui,
        theme,
        &LocalSshSectionData {
            heading: crate::i18n::t("remote_tool.local_ssh_heading"),
            path: "~/.ssh/config",
            in_profiles_tag: crate::i18n::t("remote_tool.local_ssh_in_profiles"),
            add_label: crate::i18n::t("remote_tool.local_ssh_add"),
            empty_message: crate::i18n::t("remote_tool.local_ssh_empty"),
            hosts: LOCAL_HOSTS,
        },
    );
}

/// SSH config 섹션의 빈 상태 한 장. 목록 없이 같은 공용 view 를 부른다.
fn ssh_state_card(ui: &mut egui::Ui, theme: &Theme, label: &str, message: &str) {
    spec::cluster(ui, theme, label, |ui| {
        kit::frame_card(ui, theme, SSH_STATE_WIDTH, kit::panel_fill(theme), |ui| {
            kit::region_sym(ui, theme.spacing_md, theme.spacing_sm, |ui| {
                draw_local_ssh_section(
                    ui,
                    theme,
                    &LocalSshSectionData {
                        heading: crate::i18n::t("remote_tool.local_ssh_heading"),
                        path: "~/.ssh/config",
                        in_profiles_tag: crate::i18n::t("remote_tool.local_ssh_in_profiles"),
                        add_label: crate::i18n::t("remote_tool.local_ssh_add"),
                        empty_message: message,
                        hosts: &[],
                    },
                );
            });
        });
    });
}

/// 본체 헤더 구역과 같은 여백: 왼쪽 `remote_pad_x`, 오른쪽·위아래 `spacing_md`.
fn header_region(ui: &mut egui::Ui, theme: &Theme, add: impl FnOnce(&mut egui::Ui)) {
    let md = theme.spacing_md.value() as i8;
    let margin = egui::Margin {
        left: theme.remote_pad_x().value() as i8,
        right: md,
        top: md,
        bottom: md,
    };
    kit::region(ui, margin, add);
}

/// 본체 본문 구역의 위쪽(add-bar 줄): 좌우 `remote_pad_x`, 위 `remote_content_pad_top`, 아래 `spacing_sm`.
fn add_bar_region(ui: &mut egui::Ui, theme: &Theme, add: impl FnOnce(&mut egui::Ui)) {
    let x = theme.remote_pad_x().value() as i8;
    let margin = egui::Margin {
        left: x,
        right: x,
        top: theme.remote_content_pad_top().value() as i8,
        bottom: theme.spacing_sm.value() as i8,
    };
    kit::region(ui, margin, add);
}

/// 정본 RemoteFrame 처럼 바깥(border-box) 크기가 `remote_window_width` × `remote_window_height` 인 원격
/// 연결 창. 프레임 카드는 받은 폭을 안쪽에 쓰므로 테두리를 뺀 안쪽 크기를 잡고, 넘치는 내용은 창 안에서
/// 자른다(목록은 [`list_region`] 이 스크롤한다).
pub(in super::super) fn remote_window(
    ui: &mut egui::Ui,
    theme: &Theme,
    add: impl FnOnce(&mut egui::Ui),
) {
    let width = kit::border_box_inner(theme, theme.remote_window_width());
    let height = kit::border_box_inner(theme, theme.remote_window_height());
    kit::frame_card(ui, theme, width, kit::panel_fill(theme), |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(width.value(), height.value()),
            egui::Sense::hover(),
        );
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        inner.set_clip_rect(rect.intersect(ui.clip_rect()));
        add(&mut inner);
    });
}

/// 본체 본문 구역의 목록 줄: 좌우 `remote_pad_x`. 정본·본체처럼 창 아래까지 남은 높이 안에서 스크롤한다.
fn list_region(ui: &mut egui::Ui, theme: &Theme, add: impl FnOnce(&mut egui::Ui)) {
    let x = theme.remote_pad_x().value() as i8;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| kit::region(ui, egui::Margin::symmetric(x, 0), add));
}

/// 공용 탭 바에 라벨과 활성 항목을 전달한다. 배경은 카드 전체 폭을 채운다.
fn tab_bar(ui: &mut egui::Ui, theme: &Theme, active: usize) {
    #[cfg(test)]
    super::super::chrome::window_tab_focus::note_remote_strip(ui.scope_id());
    let focus_look = match super::super::chrome::window_tab_focus::look() {
        Some(super::super::chrome::window_tab_focus::FocusLook::RemoteTab(i)) => Some(i),
        _ => None,
    };
    draw_tab_strip_with_focus_look(
        ui,
        theme,
        &TabStripData {
            labels: &["Remote profiles", "Attach", "Passkeys"],
            active,
            x_range: ui.max_rect().x_range(),
        },
        focus_look,
    );
}

struct Attach {
    name: &'static str,
    label: &'static str,
    mode: &'static str,
    target: &'static str,
    tasty: &'static str,
    port: &'static str,
    inactive: bool,
    /// 참조한 ssh 프로필이 없다. 본체 `attach_status`처럼 이름은 그대로 두고 대상 줄 옆에 배지를 단다.
    missing: bool,
}

const ATTACHES: &[Attach] = &[
    Attach {
        name: "host",
        label: "us-east",
        mode: "profile",
        target: "→ prod-web",
        tasty: "tasty",
        port: "auto",
        inactive: false,
        missing: false,
    },
    Attach {
        name: "edge-direct",
        label: "",
        mode: "inline",
        target: "root@edge.example.com",
        tasty: "/opt/tasty/bin/tasty",
        port: "file-unix",
        inactive: false,
        missing: false,
    },
    Attach {
        name: "legacy-attach",
        label: "",
        mode: "profile",
        target: "→ legacy-box",
        tasty: "tasty",
        port: "subcommand",
        inactive: true,
        missing: false,
    },
    Attach {
        name: "old-attach",
        label: "",
        mode: "profile",
        target: "→ retired-box",
        tasty: "tasty",
        port: "auto",
        inactive: false,
        missing: true,
    },
];

/// Attach 탭이 열린 원격 연결 창.
pub(in super::super) fn attach_frame(ui: &mut egui::Ui, theme: &Theme) {
    remote_window(ui, theme, |ui| {
        attach_header(ui, theme);
        tab_bar(ui, theme, 1);

        add_bar_region(ui, theme, |ui| {
            ui.horizontal(|ui| {
                Button::new("Add attach")
                    .variant(ButtonVariant::Secondary)
                    .size(tasty_ui_widgets::ControlSize::Sm)
                    .leading_icon(&|ui, rect, c| {
                        icons::PLUS.image(rect.height(), c).paint_at(ui, rect)
                    })
                    .show(ui, theme);
            });
        });

        list_region(ui, theme, |ui| {
            for a in ATTACHES {
                attach_row(ui, theme, a);
            }
        });
    });
}

pub fn draw_attach(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| attach_frame(ui, theme));

    spec::meta(
        ui,
        theme,
        &[
            ("frame", "520×460 · bg-panel · middle tab"),
            ("row1", "name · (label) · mode Tag · inactive badge"),
            (
                "row2",
                "target mono (→ profile | user@host[:port]) · profile missing badge beside it",
            ),
            ("row3", "tasty: + port: captions · gap 12"),
            (
                "profile missing",
                "warning badge (referenced profile missing)",
            ),
            ("add-bar", "Add attach only — no protocol filter"),
        ],
        &[
            TokenChip::new(
                "accent-warning",
                "inactive / profile-missing",
                theme.accent_warning_raised().to_egui(),
            ),
            TokenChip::new("text-muted", "inactive name", theme.text_muted().to_egui()),
            TokenChip::without_color("separator", "row dividers"),
            TokenChip::new("text-muted", "target mono", theme.text_muted().to_egui()),
            TokenChip::new("bg-sidebar", "tab strip", theme.bg_sidebar().to_egui()),
        ],
    );

    spec::do_(
        ui,
        theme,
        "Keep remote_tasty and port discovery on the Attach, not the ssh profile — an \
         ssh profile is reusable connection info; how to find the remote tasty binary \
         is attach-specific.",
    );
}

fn attach_header(ui: &mut egui::Ui, theme: &Theme) {
    header_region(ui, theme, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            kit::icon(
                ui,
                icons::REMOTE,
                theme.icon_glyph_size_md,
                theme.text_secondary().to_egui(),
            );
            kit::title(ui, theme, "Remote connections");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // 정본 RemoteChromeG·본체 머리처럼 닫기는 sm(item_height_tab)이다.
                IconButton::new()
                    .variant(IconButtonVariant::Ghost)
                    .size(tasty_ui_widgets::ControlSize::Sm)
                    .show(ui, theme, &|ui, rect, c| {
                        icons::CLOSE.image(rect.height(), c).paint_at(ui, rect)
                    });
            });
        });
    });
}

fn attach_row(ui: &mut egui::Ui, theme: &Theme, a: &Attach) {
    let mut chips = vec![RemoteRowChip::Tag(a.mode)];
    if a.inactive {
        chips.push(RemoteRowChip::Warn {
            text: "inactive",
            tooltip: crate::i18n::t("remote_tool.attach_inactive_hint"),
        });
    }
    remote_list_row(
        ui,
        theme,
        2,
        |ui, w| {
            let label = (!a.label.is_empty()).then_some(a.label);
            remote_row_title(ui, theme, a.name, label, a.inactive, &chips, w);
            // 본체 attach 행처럼 대상 줄은 배지 폭과 간격을 뺀 만큼에서 말줄임하고 그 뒤에 배지를 둔다.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                let missing_text = crate::i18n::t("remote_tool.attach_profile_missing");
                let missing_w = if a.missing {
                    LogicalPx(warn_badge_width(ui, theme, missing_text)) + theme.spacing_sm
                } else {
                    LogicalPx(0.0)
                };
                selectable_text(
                    ui,
                    a.target,
                    theme.text_muted(),
                    theme.font_size_caption,
                    true,
                    false,
                    TextWrap::Truncate((LogicalPx(w) - missing_w).max(LogicalPx(0.0))),
                );
                if a.missing {
                    warn_badge(
                        ui,
                        theme,
                        missing_text,
                        crate::i18n::t("remote_tool.attach_profile_missing_hint"),
                    );
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
                kit::caption(ui, theme, &format!("tasty: {}", a.tasty), true);
                kit::caption(ui, theme, &format!("port: {}", a.port), true);
            });
        },
        |ui| row_actions(ui, theme, &[(icons::TRASH, true), (icons::EDIT, true)]),
    );
}

/// 행 오른쪽 동작 묶음. 오른쪽부터 그린다(삭제가 맨 오른쪽).
fn row_actions(ui: &mut egui::Ui, theme: &Theme, buttons: &[(icons::Icon, bool)]) {
    for (glyph, enabled) in buttons {
        IconButton::new()
            .variant(IconButtonVariant::Ghost)
            .size(tasty_ui_widgets::ControlSize::Sm)
            .enabled(*enabled)
            .show(ui, theme, &|ui, rect, c| {
                glyph.image(rect.height(), c).paint_at(ui, rect)
            });
    }
}

/// 폼 라벨 컬럼 폭 — 디자인 `--tasty-remote-label-col`(size-112).
const LABEL_COL: LogicalPx = LogicalPx(112.0);
/// 폼 카드 폭 — 디자인 `RemoteFormFrame` maxWidth 460 (raw).
const FORM_WIDTH: LogicalPx = LogicalPx(460.0);

pub fn draw_attach_form(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for inline in [false, true] {
            // 같은 폼을 두 개 그리므로 위젯 ID의 범위를 나눈다. 두 폼이 칸을 넘으면 다음 줄로 간다.
            ui.push_id(inline, |ui| {
                spec::wrap_item(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                    kit::caption(
                        ui,
                        theme,
                        if inline {
                            "inline ssh info"
                        } else {
                            "reference an ssh profile"
                        },
                        false,
                    );
                    attach_form_card(ui, theme, inline);
                });
            });
        }
    });

    spec::meta(
        ui,
        theme,
        &[
            ("toggle", "SSH profile ↔ Direct (inline)"),
            ("ref", "ssh_ref dropdown of ssh profiles"),
            ("inline", "host · user · port · shell · passkey"),
            ("remote tasty", "Executable (def. tasty)"),
            ("port", "auto / subcommand / file-unix / file-windows"),
            (
                "port file",
                crate::i18n::t("remote_tool.attach_port_file_ph"),
            ),
        ],
        &[
            TokenChip::new(
                "accent-primary",
                "active segment / active tab / Save",
                theme.accent_primary().to_egui(),
            ),
            TokenChip::new(
                "text-on-accent",
                "active segment ink",
                theme.text_on_accent().to_egui(),
            ),
            TokenChip::new("text-muted", "labels / hints", theme.text_muted().to_egui()),
            TokenChip::without_color("separator", "footer + tab divider"),
            TokenChip::without_color("remote-label-col", "shared 112 label column"),
        ],
    );
}

/// 창 안 탭 포커스 예제가 쓰는 Attach 폼(SSH profile 선택).
pub(in super::super) fn attach_form_frame(ui: &mut egui::Ui, theme: &Theme) {
    attach_form_card(ui, theme, false);
}

fn attach_form_card(ui: &mut egui::Ui, theme: &Theme, inline: bool) {
    kit::frame_card(ui, theme, FORM_WIDTH, kit::panel_fill(theme), |ui| {
        attach_header(ui, theme);
        tab_bar(ui, theme, 1);

        kit::region_sym(ui, theme.spacing_lg, theme.spacing_md, |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            ui.label(
                egui::RichText::new("New attach")
                    .size(theme.font_size_body.value())
                    .strong()
                    .color(theme.text_primary().to_egui()),
            );
            form_row(ui, theme, "Name", |ui| {
                kit::field(ui, theme, None, "host", false, false);
            });
            form_row(ui, theme, "Label", |ui| {
                if inline {
                    kit::field(ui, theme, None, "optional", true, false);
                } else {
                    kit::field(ui, theme, None, "us-east", false, false);
                }
            });
            form_row(ui, theme, "Connection", |ui| {
                seg_pair(ui, theme, ["SSH profile", "Direct (inline)"], inline);
            });
            if inline {
                form_row(ui, theme, "Host", |ui| {
                    kit::field(ui, theme, None, "edge.example.com", false, true);
                });
                form_row(ui, theme, "User", |ui| {
                    kit::field(ui, theme, None, "root", false, false);
                });
                form_row(ui, theme, "Port", |ui| {
                    kit::field(
                        ui,
                        theme,
                        Some(theme.remote_port_field_width()),
                        "22",
                        false,
                        true,
                    );
                });
                form_row(ui, theme, "Shell", |ui| {
                    let mut sel = 0usize;
                    select(
                        ui,
                        theme,
                        "remote_attach_shell",
                        &mut sel,
                        &["auto", "bash", "zsh", "fish"],
                        ui.available_width(),
                        true,
                    );
                });
                form_row(ui, theme, "Passkey", |ui| {
                    let mut sel = 0usize;
                    select(
                        ui,
                        theme,
                        "remote_attach_passkey",
                        &mut sel,
                        &["(none)", "edge-pem"],
                        ui.available_width(),
                        true,
                    );
                });
            } else {
                form_row(ui, theme, "SSH profile", |ui| {
                    let mut sel = 0usize;
                    select(
                        ui,
                        theme,
                        "remote_attach_ssh_ref",
                        &mut sel,
                        &[
                            "(select a profile)",
                            "prod-web (us-east)",
                            "db-primary",
                            "legacy-box",
                        ],
                        ui.available_width(),
                        true,
                    );
                });
            }
            ui.add_space(theme.spacing_xs.value());
            ui.label(
                egui::RichText::new("REMOTE TASTY")
                    .family(tasty_ui_widgets::label_font_family())
                    .size(theme.font_size_micro.value())
                    .color(theme.text_muted().to_egui()),
            );
            form_row(ui, theme, "Executable", |ui| {
                kit::field(
                    ui,
                    theme,
                    None,
                    if inline {
                        "/opt/tasty/bin/tasty"
                    } else {
                        "tasty"
                    },
                    false,
                    true,
                );
            });
            form_row(ui, theme, "Port mode", |ui| {
                let mut sel = 0usize;
                // 두 variant 카드가 같은 spec 에 그려지므로 salt 를 분리한다.
                let salt = if inline {
                    "remote_attach_port_mode_inline"
                } else {
                    "remote_attach_port_mode_ref"
                };
                select(
                    ui,
                    theme,
                    salt,
                    &mut sel,
                    &["auto", "subcommand", "file-unix", "file-windows"],
                    ui.available_width(),
                    true,
                );
            });
            form_row(ui, theme, "Port file", |ui| {
                if inline {
                    kit::field(ui, theme, None, "/run/user/1000/tasty/port", false, true);
                } else {
                    kit::field(ui, theme, None, "optional path", true, true);
                }
            });
            // hint — 입력 컬럼(112+12)에 맞춰 들여쓴 캡션.
            ui.horizontal(|ui| {
                ui.add_space((LABEL_COL + theme.spacing_md).value());
                // 시안 카드(maxWidth 460)처럼 입력 컬럼 안에서 줄을 바꾼다. 가로 배치의 글자는 기본으로
                // 줄을 바꾸지 않아 카드를 넓힌다.
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Optional — an explicit path takes precedence over the port mode.",
                        )
                        .size(theme.font_size_caption.value())
                        .color(theme.text_muted().to_egui()),
                    )
                    .wrap(),
                );
            });
        });

        kit::hsep(ui, theme);
        kit::region_sym(ui, theme.spacing_lg, theme.spacing_md, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                Button::new("Save")
                    .variant(ButtonVariant::Primary)
                    .show(ui, theme);
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .show(ui, theme);
            });
        });
    });
}

/// 폼 한 행 — 디자인 grid `[--tasty-remote-label-col 1fr]` columnGap 12 전사.
fn form_row(ui: &mut egui::Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
        ui.allocate_ui_with_layout(
            egui::vec2(LABEL_COL.value(), theme.item_height_interactive.value()),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(label)
                        .size(theme.font_size_body.value())
                        .color(theme.text_muted().to_egui()),
                );
            },
        );
        add(ui);
    });
}

/// 연결 방식은 값을 고르는 항목이므로 밑줄 탭 대신 채운 세그먼트로 표시한다. 그림은 앱 위젯과 같고, 고정 표본이라
/// 포커스 정지점을 만들지 않는다.
fn seg_pair(ui: &mut egui::Ui, theme: &Theme, labels: [&str; 2], second: bool) {
    tasty_ui_widgets::segment_row(
        ui,
        theme,
        &labels,
        usize::from(second),
        egui::Sense::hover(),
        match super::super::chrome::window_tab_focus::look() {
            Some(super::super::chrome::window_tab_focus::FocusLook::Segment(i)) => Some(i),
            _ => None,
        },
    );
}

fn profile_row(ui: &mut egui::Ui, theme: &Theme, p: &Profile) {
    let kind_chip = if KNOWN_PROFILE_TYPES.contains(&p.tag) {
        RemoteRowChip::TagMono(p.tag)
    } else {
        RemoteRowChip::Warn {
            text: p.tag,
            tooltip: crate::i18n::t("remote_tool.type_unknown_hint"),
        }
    };
    let ssh = p.tag == "ssh";
    // 본체 행과 같이 오른쪽부터 삭제 · 편집 · 재탐지(ssh 만, 탐지 중이면 비활성)를 둔다.
    let mut actions = vec![(icons::TRASH, true), (icons::EDIT, true)];
    if ssh {
        actions.push((icons::REFRESH, !p.detecting));
    }
    remote_list_row(
        ui,
        theme,
        actions.len(),
        |ui, w| {
            let label = (!p.label.is_empty()).then_some(p.label);
            remote_row_title(ui, theme, p.name, label, p.failed, &[kind_chip], w);
            selectable_text(
                ui,
                p.target,
                theme.text_muted(),
                theme.font_size_caption,
                true,
                false,
                TextWrap::Truncate(LogicalPx(w)),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                let passkey = if p.passkey.is_empty() {
                    "—"
                } else {
                    p.passkey
                };
                kit::caption(ui, theme, &format!("passkey: {passkey}"), true);
                if !p.passkey.is_empty() && !PASSKEY_NAMES.contains(&p.passkey) {
                    warn_badge(
                        ui,
                        theme,
                        "passkey missing",
                        crate::i18n::t("remote_tool.passkey_missing_hint"),
                    );
                }
                if ssh {
                    kit::caption(ui, theme, &format!("shell: {}", p.shell), true);
                }
                if p.detecting {
                    Spinner::new()
                        .size(theme.remote_detect_spinner_size().value())
                        .show(ui, theme);
                    kit::caption(ui, theme, "detecting…", false);
                }
                if p.failed {
                    ui.label(
                        egui::RichText::new(crate::i18n::t("remote_tool.detect_failed"))
                            .size(theme.font_size_caption.value())
                            .color(theme.accent_danger_raised().to_egui()),
                    );
                }
            });
        },
        |ui| row_actions(ui, theme, &actions),
    );
}

/// 필터 목록의 프로토콜 — 디자인 seed 와 같은 넷이고 마지막 하나가 미지 kind 다.
const FILTER_PROTOCOLS: &[(&str, bool)] = &[
    ("ssh", false),
    ("smb", false),
    ("http", false),
    ("snb", true),
];

/// 공용 프로토콜 필터의 닫힌 버튼과 열린 목록을 나란히 보여준다.
pub fn draw_filter(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            kit::caption(ui, theme, "closed · nothing hidden", false);
            draw_protocol_filter_button(ui, theme, "Filter", false);
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            kit::caption(ui, theme, "closed · 1 of 4 hidden", false);
            draw_protocol_filter_button(ui, theme, "Filter · 3/4", true);
        });
    });
    // 목록 높이가 확보되도록 열린 드롭다운은 별도 행에 놓는다.
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        // 미지원 프로토콜을 제외한 상태를 보여준다. draft는 숨길 항목의 집합이다.
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            kit::caption(ui, theme, "open · draft = hidden set", false);
            let mut draft: std::collections::HashSet<String> =
                std::iter::once("snb".to_string()).collect();
            let items: Vec<ProtocolFilterItem<'_>> = FILTER_PROTOCOLS
                .iter()
                .map(|(name, unknown)| ProtocolFilterItem {
                    name,
                    unknown: *unknown,
                })
                .collect();
            // 토큰은 테두리를 포함한 폭이다. 이 카드 프레임은 좌우 테두리만 가진다.
            kit::frame_card_menu(
                ui,
                theme,
                tasty_ui_widgets::filter_dropdown_content_width(
                    theme,
                    LogicalPx(theme.border_width.value() * 2.0),
                ),
                |ui| {
                    // 구획 여백과 구분선은 공용 본문이 그린다. 카드는 안쪽 여백 없이 담는다.
                    draw_protocol_filter_body(
                        ui,
                        theme,
                        &items,
                        &ProtocolFilterLabels {
                            title: "Filter by protocol",
                            select_all: "Select all",
                            deselect_all: "Deselect all",
                            reset: "Reset",
                            apply: "Apply",
                            unknown: "unknown",
                            unknown_hint: crate::i18n::t("remote_tool.type_unknown_hint"),
                            empty: crate::i18n::t("remote_tool.filter_empty"),
                        },
                        &mut draft,
                    );
                },
            );
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            (
                "button",
                "funnel + label · raised when idle, accent when filtering",
            ),
            (
                "label",
                "Filter · <selected>/<total> once something is hidden",
            ),
            (
                "dropdown",
                "remote-filter-dropdown-width 240 border-box · menu container frame · title · checkbox list · bulk row · Reset/Apply",
            ),
            ("commit", "apply-on-confirm — the draft is the hidden set"),
        ],
        &[
            TokenChip::new(
                "accent-primary",
                "button fill while filtering",
                theme.accent_primary().to_egui(),
            ),
            TokenChip::new(
                "surface-raised",
                "idle button",
                theme.surface_raised().to_egui(),
            ),
            TokenChip::new(
                "border-strong",
                "idle button border",
                theme.border_strong().to_egui(),
            ),
            TokenChip::new("menu-bg", "dropdown fill", theme.menu_bg().to_egui()),
            TokenChip::new(
                "menu-border",
                "dropdown border",
                theme.menu_border().to_egui(),
            ),
            TokenChip::without_color("menu-radius", "dropdown corners"),
            TokenChip::without_color("shadow-popover", "dropdown shadow"),
            TokenChip::new(
                "menu-separator",
                "protocol filter menu rules",
                theme.menu_separator().to_egui(),
            ),
            TokenChip::new(
                "accent-warning-raised",
                "filter unknown badge glyph (raised menu)",
                theme.accent_warning_raised().to_egui(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "The button only appears when the stored profiles carry two or more protocols — \
         one protocol has nothing to filter. Checking a box does not hide a row: the draft \
         is committed on Apply, which is what makes a multi-box change one decision.",
    );
}
