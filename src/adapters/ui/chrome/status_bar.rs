//! 현재 포커스된 surface의 정보를 읽어 공용 상태바에 전달하고 클릭 동작을 처리한다.
//! 상태바 레이어·위치는 본체에서 정하며 갤러리는 같은 공용 화면 함수를 사용한다.
//! 표시 항목: docs/features/workspace-status-bar/index.md.

use crate::runtime::engine::engine_read::EngineRead;
use egui::emath::GuiRounding as _;
use tasty_type_geometry::length::{LogicalPx, PhysicalPx};
use tasty_type_geometry::rect::PhysicalRect;
use tasty_ui_widgets::{StatusBarAction, StatusBarData, StatusBarRemote, draw_status_bar_view};

use crate::state::MainViewState;
use crate::state::branch::HeadState;
use crate::theme;

/// Area 생성과 egui_bridge의 레이어 정렬에서 공유하는 상태바 ID.
pub(crate) const STATUS_BAR_AREA_ID: &str = "workspace_status_bar";

/// 배너 위에 놓을 상태바 Foreground 레이어.
pub(crate) fn status_bar_layer_id() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique(STATUS_BAR_AREA_ID),
    )
}

/// 터미널 영역에서 제외할 상태바 높이. Theme에서 읽고 물리 픽셀로 반환한다.
pub fn status_bar_bottom_inset(scale_factor: f32) -> PhysicalPx {
    theme::theme().status_bar_height.to_physical(scale_factor)
}

/// 터미널 영역 바로 아래에 상태바를 그리고 반환된 클릭 동작을 처리한다.
pub fn draw_status_bar(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    terminal_rect: PhysicalRect,
    scale_factor: f32,
) {
    let th = theme::theme();
    let bar_h_logical = th.status_bar_height.value();

    let logical = terminal_rect.to_logical(scale_factor);
    let x = logical.x.value().round_ui();
    let y = (logical.y + logical.height).value().round_ui();
    let w = logical.width.value().round_ui();
    let rect = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, bar_h_logical));
    state.status_bar_rect = Some(rect);

    let surface_id = state.focused_surface_id(engine);
    // 그리드·프로세스·Git 정보는 캐시에서 읽어 프레임마다 시스템·파일 조회를 반복하지 않는다.
    let grid = surface_id
        .and_then(|sid| engine.terminals.get(sid))
        .map(|term| (term.cols(), term.rows()));
    let shell = surface_id.and_then(|sid| {
        engine
            .foreground_name(sid)
            .map(tasty_utils::program_stem)
            .map(str::to_owned)
    });
    let branch = surface_id
        .and_then(|sid| state.status_bar_branch(sid))
        .map(head_display);
    let pane_id = surface_id.and_then(|sid| engine.find_pane_for_surface(sid));
    let palette_keys = engine
        .settings
        .keybindings
        .toggle_command_palette
        .first()
        .map(|b| tasty_settings::KeybindingSettings::format_display(b, &engine.settings.general))
        .unwrap_or_default();

    let remote = remote_of(engine, surface_id);

    let data = StatusBarData {
        remote,
        branch,
        surface_id,
        pane_id,
        shell,
        grid,
        theme_is_light: th.is_light,
        palette_keys,
        palette_tooltip: crate::i18n::t("status_bar.palette_tooltip").to_owned(),
        theme_tooltip: crate::i18n::t("status_bar.theme_tooltip").to_owned(),
        lead_inset: lead_inset(ctx, state, &th),
    };

    let result = egui::Area::new(egui::Id::unique(STATUS_BAR_AREA_ID))
        .fixed_pos(rect.min)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            draw_status_bar_view(ui, &th, LogicalPx(rect.width()), &data)
        })
        .inner;
    state.resize_edge_widget_hovered |= result.resize_priority_hovered;

    for action in result.actions {
        match action {
            StatusBarAction::OpenPalette => {
                use crate::intent::UiIntent;
                state.dispatch_intent(
                    UiIntent::TogglePopup(
                        crate::intent::OpenRequest::new(
                            crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID,
                            tasty_model::popup_kind::PopupScope::Window,
                        )
                        .centered()
                        .focused(),
                    )
                    .from_user_menu("status_bar.palette"),
                );
            }
            StatusBarAction::ToggleTheme => {
                // 디자인 onTheme: latte ↔ mocha. 그 외 테마에서 누르면 latte 로.
                let target = if engine.settings.appearance.theme == tasty_themes::BUILTIN_LATTE_ID {
                    tasty_themes::BUILTIN_MOCHA_ID
                } else {
                    tasty_themes::BUILTIN_LATTE_ID
                };
                let mut new_settings = engine.settings.clone();
                tasty_themes::apply_theme(&mut new_settings.appearance, target);
                state.dispatch_intent(
                    crate::app::command::DomainIntent::UpdateSettings(new_settings)
                        .from_user_menu("status_bar.theme_toggle"),
                );
            }
        }
    }
}

/// 포커스 surface 가 mirror workspace 에 있으면 원격 항목, 로컬이면 None.
/// 상태 표시줄 첫 칸의 시작 자리. 하단바가 접혀 그 다시 여는 탭이 상태 표시줄 왼쪽 끝에 보이는 동안은 탭 끝과
/// `space-xs`이고, 탭이 없으면 `None`(제 여백)이다. 탭은 상태 표시줄보다 늦게(배너 카드 자리가 정해진 뒤) 그리므로 직전
/// 패스에 탭을 보이게 그렸는지로 정하고, 탭을 그린 뒤 [`settle_lead`]가 이번 패스와 맞는지 확인한다. 크기를 재는 첫
/// 패스나 배너 카드와 겹쳐 탭을 그리지 않은 프레임에는 첫 칸을 밀지 않는다.
fn lead_inset(
    ctx: &egui::Context,
    state: &MainViewState,
    th: &tasty_type_appearance::theme::Theme,
) -> Option<LogicalPx> {
    let folded = state
        .bay_layout
        .bay(tasty_bay_layout::BaySide::Bottom)
        .is_some_and(|bay| bay.hidden);
    let pushed = folded && state.bar_reopen_shown[1].is_some();
    ctx.data_mut(|d| d.insert_temp(lead_id(), pushed));
    pushed.then(|| tasty_ui_widgets::bar_reopen_status_lead(th))
}

/// 이번 패스의 상태 표시줄이 첫 칸을 밀었는지 적어 두는 임시 기억.
fn lead_id() -> egui::Id {
    egui::Id::unique("status_bar_lead_pushed")
}

/// 하단바 다시 여는 탭을 그린 뒤 부른다. 이번 패스에 탭을 보이게 그렸는지가 상태 표시줄이 첫 칸을 정한 값과
/// 다르면 이 패스를 버리고 다시 그려, 탭을 실제로 그린 프레임에만 첫 칸이 밀리게 한다.
pub(crate) fn settle_lead(ctx: &egui::Context, state: &MainViewState) {
    let Some(pushed) = ctx.data_mut(|d| d.remove_temp::<bool>(lead_id())) else {
        return;
    };
    if pushed != state.bar_reopen_shown[1].is_some() {
        ctx.request_discard("the bottom bar's reopen tab changed under the status bar");
    }
}

fn remote_of(engine: &EngineRead<'_>, surface_id: Option<u32>) -> Option<StatusBarRemote> {
    let sid = surface_id?;
    let location = engine.mirror_location_of(sid)?;
    let mut item = remote_item(location);
    if location.guess_paths
        && let Some(crate::core::state::SurfaceCwd::Remote(cwd)) = engine.surface_cwd(sid)
        && !cwd.as_str().is_empty()
    {
        use tasty_utils::host_path::PathSyntax;
        let name = match PathSyntax::guess(cwd.as_str()) {
            PathSyntax::Windows => "Windows",
            PathSyntax::Posix => "POSIX",
        };
        item.path_hint = Some(crate::i18n::t_fmt("attach.path_format_guessed", name));
    }
    // 재연결을 멈춘 저장 행은 형상을 남긴 채 끊겨 있다. 같은 읽기 전용 모양에 끊김 상태어를 쓰고
    // 툴팁은 연결된 항목과 같다.
    if location.stopped
        || engine.mirror_workspace_of(sid).is_some_and(|ws| {
            engine.remote_row_state(ws) == tasty_ui_widgets::RemoteRowState::Disconnected
        })
    {
        item.reconnecting = true;
        item.reconnecting_label = crate::i18n::t("status_bar.remote_disconnected").to_owned();
        item.tooltip = crate::i18n::t("attach.mirror_workspace").to_owned();
    }
    Some(item)
}

/// mirror 위치 값을 상태바 원격 항목으로 바꾼다. 재연결 중이면 툴팁 첫 줄도 끊김 안내로 바꾼다.
fn remote_item(location: &crate::remote::state::MirrorLocation) -> StatusBarRemote {
    let tooltip = if location.reconnecting {
        "attach.toast.mirror_reconnecting"
    } else {
        "attach.mirror_workspace"
    };
    StatusBarRemote {
        path_hint: None,
        host: location.host.clone(),
        reconnecting: location.reconnecting,
        empty_label: crate::i18n::t("attach.mirror_pill_label").to_owned(),
        reconnecting_label: crate::i18n::t("status_bar.remote_reconnecting").to_owned(),
        tooltip: crate::i18n::t(tooltip).to_owned(),
    }
}

/// detached HEAD는 같은 이름의 브랜치와 구분하도록 @를 붙인다.
/// HeadState는 창 상태 타입이라 공용 위젯에 넘기기 전에 표시 문자열로 바꾼다.
fn head_display(head: &HeadState) -> String {
    match head {
        HeadState::Branch(name) => name.clone(),
        HeadState::Detached(short_sha) => format!("@ {short_sha}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{HeadState, head_display, remote_item, remote_of};
    use crate::remote::state::MirrorLocation;

    /// 같은 surface 라도 mirror workspace 에 있을 때만 원격 항목이 생긴다.
    #[test]
    fn only_a_mirror_surface_gets_the_remote_item() {
        crate::i18n::init("en");
        let location = MirrorLocation {
            guess_paths: false,
            host: "work-laptop-attach".into(),
            stopped: false,
            reconnecting: false,
        };
        let (_state, mut local, sid, _root) = crate::state::tests::explorer_fixture(false);
        // 로컬 workspace 는 위치 값이 있어도 표시하지 않는다.
        local
            .remote
            .client
            .mirror_locations
            .insert(sid, location.clone());
        assert!(remote_of(&local.read(), Some(sid)).is_none());

        let (_state, mut mirror, sid, _root) = crate::state::tests::explorer_fixture(true);
        // 연결 정보가 아직 없으면 항목도 없다.
        assert!(remote_of(&mirror.read(), Some(sid)).is_none());
        mirror.remote.client.mirror_locations.insert(sid, location);
        let item = remote_of(&mirror.read(), Some(sid)).expect("mirror surface");
        assert_eq!(item.host, "work-laptop-attach");
        assert!(remote_of(&mirror.read(), None).is_none());
        assert!(item.path_hint.is_none());
        let loc = mirror.remote.client.mirror_locations.get_mut(&sid).unwrap();
        loc.host.clear();
        loc.guess_paths = true;
        for (path, format) in [("/srv/app", "POSIX"), (r"C:\src", "Windows")] {
            mirror
                .remote
                .client
                .mirror_surface_cwd
                .insert(sid, crate::core::state::RemoteCwd::new(path));
            for reconnecting in [false, true] {
                mirror
                    .remote
                    .client
                    .mirror_locations
                    .get_mut(&sid)
                    .unwrap()
                    .reconnecting = reconnecting;
                let item = remote_of(&mirror.read(), Some(sid)).unwrap();
                assert_eq!(
                    item.path_hint,
                    Some(crate::i18n::t_fmt("attach.path_format_guessed", format))
                );
                assert!(item.host.is_empty());
            }
        }
        mirror
            .remote
            .client
            .mirror_locations
            .get_mut(&sid)
            .unwrap()
            .guess_paths = false;
        assert!(
            remote_of(&mirror.read(), Some(sid))
                .unwrap()
                .path_hint
                .is_none()
        );
        mirror
            .remote
            .client
            .mirror_locations
            .get_mut(&sid)
            .unwrap()
            .stopped = true;
        let stopped = remote_of(&mirror.read(), Some(sid)).unwrap();
        assert_eq!(
            stopped.reconnecting_label,
            crate::i18n::t("status_bar.remote_disconnected")
        );
    }

    /// mirror 는 호스트 글자와 연결 상태를 그대로 넘기고, 재연결 중이면 상태어와 끊김 툴팁을 쓴다.
    #[test]
    fn a_mirror_location_becomes_the_remote_item() {
        crate::i18n::init("en");
        let live = remote_item(&MirrorLocation {
            guess_paths: false,
            host: "host".into(),
            stopped: false,
            reconnecting: false,
        });
        assert_eq!(live.host, "host");
        assert!(!live.reconnecting);
        assert_eq!(live.tooltip, crate::i18n::t("attach.mirror_workspace"));
        assert_eq!(live.empty_label, crate::i18n::t("attach.mirror_pill_label"));
        let lost = remote_item(&MirrorLocation {
            guess_paths: false,
            host: "work-laptop-attach".into(),
            stopped: false,
            reconnecting: true,
        });
        assert_eq!(lost.host, "work-laptop-attach");
        assert!(lost.reconnecting);
        assert_eq!(lost.reconnecting_label, "reconnecting");
        assert_eq!(
            lost.tooltip,
            crate::i18n::t("attach.toast.mirror_reconnecting")
        );
    }

    /// 하단바가 접혀 그 다시 여는 탭을 그린 동안 상태 표시줄의 보이는 첫 칸이 탭 끝과 `space-xs` 뒤에서 시작하고,
    /// 하단바를 다시 열거나 끄면 제 여백으로 돌아간다. 배너 카드와 겹쳐 탭을 그리지 않은 프레임은 접혀 있어도 제
    /// 여백이다. 프레임 배치 확정, 상태 표시줄 그리기(`draw_status_bar`), 그 뒤의 다시 여는 탭 그리기를 그대로 지난다.
    /// 새 영역의 크기 재기를 끝낸 뒤에는 바뀔 때마다 `ctx.run` 한 번의 최종 출력에서 탭 표시와 첫 칸을 함께 본다.
    #[test]
    fn the_first_cell_moves_past_the_tab_while_the_bottom_bar_is_folded() {
        crate::i18n::init("en");
        // 포커스 surface가 있어 왼쪽 클러스터에 surface id 칸이 선다.
        let (mut state, session, _sid, _root) = crate::state::tests::explorer_fixture(false);
        let ctx = tasty_egui_theme::new_context();
        let rect = tasty_type_geometry::rect::PhysicalRect {
            x: tasty_type_geometry::length::PhysicalPx(0.0),
            y: tasty_type_geometry::length::PhysicalPx(0.0),
            width: tasty_type_geometry::length::PhysicalPx(900.0),
            height: tasty_type_geometry::length::PhysicalPx(500.0),
        };
        // `ctx.run` 한 번을 돌리고 (상태 표시줄에 그린 글자 가운데 가장 왼쪽의 x, 탭을 그렸는지)를 돌려준다.
        let frame = |state: &mut crate::state::MainViewState,
                     settings: &crate::settings::Settings| {
            state.settle_bay_layout(settings);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            };
            let mut bar = None;
            let mut out = ctx.run_pass(raw, |ctx| {
                super::draw_status_bar(ctx, state, &session.read(), rect, 1.0);
                bar = state.status_bar_rect;
                drop(
                    crate::adapters::ui::chrome::sidebar::reopen::draw_reopen_tabs(ctx, state, 1.0),
                );
            });
            out.textures_delta.clear();
            let bar = bar.expect("status bar drawn");
            let first = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) if bar.contains(t.pos + egui::vec2(0.0, 1.0)) => {
                        Some(t.pos.x - bar.left())
                    }
                    _ => None,
                })
                .fold(f32::INFINITY, f32::min);
            (first, state.bar_reopen_shown[1].is_some())
        };
        let th = crate::theme::theme();
        let lead = tasty_ui_widgets::bar_reopen_status_lead(&th).value();
        let mut settings = crate::settings::Settings::default();
        settings.bars.bottom.on = true;
        // 처음 만드는 영역(상태 표시줄, 탭)은 크기를 재는 패스에 보이지 않게 그린다. 열림·접힘을 두 번씩 그려 끝낸다.
        frame(&mut state, &settings);
        let (open, _) = frame(&mut state, &settings);
        assert!(open.is_finite() && open < lead, "{open}");
        state.bottom_bar_visible = false;
        frame(&mut state, &settings);
        state.bottom_bar_visible = true;
        assert_eq!(frame(&mut state, &settings), (open, false));

        // 여기부터는 바뀔 때마다 한 번이다.
        state.bottom_bar_visible = false;
        assert_eq!(frame(&mut state, &settings), (lead, true), "folded");
        let tab = state.bar_reopen_shown[1].expect("the tab is drawn");
        for round in 0..2 {
            // 배너 카드가 탭 자리를 덮으면 탭을 그리지 않고 첫 칸도 밀지 않는다.
            state.banners.place_card_for_test(tab.expand(4.0));
            assert_eq!(
                frame(&mut state, &settings),
                (open, false),
                "card in, round {round}"
            );
            state.banners = crate::adapters::ui::BannerManager::new();
            assert_eq!(
                frame(&mut state, &settings),
                (lead, true),
                "card out, round {round}"
            );
        }
        state.bottom_bar_visible = true;
        assert_eq!(frame(&mut state, &settings), (open, false), "reopened");
        // 꺼진 바는 접힘 값과 무관하게 탭이 없다.
        state.bottom_bar_visible = false;
        settings.bars.bottom.on = false;
        assert_eq!(frame(&mut state, &settings), (open, false), "bar off");
    }

    #[test]
    fn detached_gets_the_marker_and_a_branch_does_not() {
        assert_eq!(head_display(&HeadState::Branch("main".into())), "main");
        assert_eq!(
            head_display(&HeadState::Detached("4af6ac9".into())),
            "@ 4af6ac9"
        );
    }

    /// 표지처럼 생긴 **이름**은 이름 그대로 나간다. 표지가 덧붙지 않는다.
    #[test]
    fn a_branch_that_looks_like_the_marker_is_not_decorated() {
        assert_eq!(
            head_display(&HeadState::Branch("@4af6ac9".into())),
            "@4af6ac9"
        );
    }
}
