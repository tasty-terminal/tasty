//! Host layout, popup routing and progress storage for the in-app tutorial.
pub(crate) mod network;
mod observation;
mod progress;
pub mod topic_popup;

pub(crate) use network::NetworkReader;
pub(crate) use progress::History;
use tasty_tutorial::{CommandShell, OverlayLayout, TutorialAction};

use crate::adapters::ui::LayoutContext;
use crate::app::remote::remote_browser::BrowserRequest;
use crate::app::remote::tutorial_remote::TutorialRequest;
use crate::intent::UiIntent;
use crate::state::MainViewState;
use crate::state::focusing::focus_node::FocusNode;
use tasty_type_appearance::theme::Theme;

pub fn open_catalog(state: &mut MainViewState) {
    state.tutorial_history.open_catalog(&mut state.tutorial);
}

pub fn interrupt_and_reopen(state: &mut MainViewState) {
    if let Some(a) = state.tutorial.active {
        state.tutorial.interrupt();
        state
            .tutorial_history
            .save_progress(&mut state.tutorial, a.topic);
    }
    state.dispatch_intent(
        UiIntent::OpenPopup(
            crate::intent::OpenRequest::new(
                topic_popup::TUTORIAL_TOPICS_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Window,
            )
            .centered()
            .focused(),
        )
        .from_user_menu("tutorial.reopen"),
    );
}

/// 전경 프로세스의 이름이 뜻하는 셸. 셸이 아닌 프로그램이면 `None`이다. WSL은 POSIX 셸을 띄운다.
fn command_shell(foreground: &str) -> Option<CommandShell> {
    let shell = tasty_terminal::foreground_process::is_known_shell_name(foreground)
        || tasty_utils::program_stem(foreground).eq_ignore_ascii_case("wsl");
    shell.then(|| CommandShell::of_process(foreground))
}

#[test]
fn a_program_in_the_practice_terminal_does_not_change_the_shell() {
    for (name, expected) in [
        ("powershell.exe", Some(CommandShell::WindowsPowerShell)),
        ("cmd.exe", Some(CommandShell::Cmd)),
        ("pwsh.exe", Some(CommandShell::Standard)),
        ("wsl.exe", Some(CommandShell::Standard)),
        ("claude", None),
        ("node.exe", None),
    ] {
        assert_eq!(command_shell(name), expected, "{name}");
    }
}

fn send_remote(state: &mut MainViewState, request: TutorialRequest) {
    state.dispatch_intent(
        crate::intent::Intent::RemoteBrowser(BrowserRequest::Tutorial(request))
            .from_user_menu("tutorial.remote"),
    );
}

pub fn draw_tutorial_overlay(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    layout: &LayoutContext,
    content: egui::Rect,
    theme: &Theme,
) {
    if !state.tutorial_history.loading() {
        state.tutorial.start_pending();
    }
    state
        .tutorial_network
        .poll(ctx, &mut state.tutorial, engine, || {
            crate::network_nodes::serving().map(|nodes| nodes.show(false))
        });
    let Some(active) = state.tutorial.active else {
        return;
    };
    let entry = state.tutorial.entry(active.topic);
    let example_layout = entry.plugin.is_none() && entry.id == "layout";
    if example_layout
        && state.tutorial.practice.is_none()
        && !state.tutorial.preparing
        && state.tutorial.setup_error.is_none()
    {
        let ticket = state.tutorial.begin_preparation();
        state.dispatch_intent(
            crate::intent::Intent::PrepareTutorial {
                ticket,
                example_layout,
                cwd_source: None,
            }
            .from_user_menu("tutorial.prepare"),
        );
        return;
    }
    // A popup that is the focus node owns the input, host or plugin. The palette itself fulfills the
    // discovery step. The focus node is the one of the input segment this pass draws: a press later in
    // the same batch moves the live focus node, but the keys before it still belong to the callout.
    let node = state.pass_focus_node(engine);
    if matches!(node, FocusNode::Popup(_) | FocusNode::Stage) {
        return;
    }
    let in_workspace = state.tutorial.practice.is_none_or(|c| {
        engine
            .workspace_at(state.active_workspace_index(engine))
            .is_some_and(|w| w.id == c.workspace)
    });
    let pane_id = state
        .tutorial
        .practice
        .map(|c| c.pane)
        .or_else(|| state.focused_pane(engine).map(|p| p.id));
    let pane = pane_id
        .and_then(|id| layout.pane_rects.iter().find(|(pid, _)| *pid == id))
        .map(|(_, r)| *r);
    let surface_id = if let Some(c) = state.tutorial.practice {
        engine
            .find_pane_by_id(c.pane)
            .and_then(|p| p.tabs.get(state.navigation.tab_index(p)))
            .and_then(|t| state.navigation.surface_id(t))
    } else {
        state.focused_surface_id(engine)
    };
    if state.tutorial.practice.is_some()
        && let Some(name) = surface_id.and_then(|id| engine.foreground_name(id))
        && let Some(shell) = command_shell(name)
    {
        state.tutorial.observe_practice_shell(shell);
    }
    let surface = surface_id
        .and_then(|id| layout.surface_rects.iter().find(|(sid, _)| *sid == id))
        .map(|(_, r)| *r);
    use tasty_sidebar::SidebarAnchor;
    let frame = OverlayLayout {
        sidebar: [
            SidebarAnchor::Workspaces,
            SidebarAnchor::Tools,
            SidebarAnchor::Plugins,
            SidebarAnchor::Settings,
        ]
        .map(|anchor| {
            crate::adapters::ui::chrome::bars::tutorial_anchor(ctx, engine.settings, anchor)
        }),
        categories_enabled: engine.settings.general.workspace_categories_enabled,
        content,
        pane,
        surface,
        in_workspace,
        keyboard_focus: node == FocusNode::Tutorial,
    };
    let action = state.tutorial.draw(ctx, theme, frame, |action| {
        engine
            .settings
            .keybindings
            .get_bindings(action)?
            .first()
            .map(|binding| {
                tasty_settings::KeybindingSettings::format_display(
                    binding,
                    &engine.settings.general,
                )
            })
    });
    match action {
        TutorialAction::Prepare(ticket) if state.tutorial.remote_master().is_some() => {
            send_remote(state, TutorialRequest::Prepare { ticket });
        }
        TutorialAction::Check(ticket) => {
            if let Some(profile) = state.tutorial.selected_profile().map(str::to_owned) {
                send_remote(state, TutorialRequest::Check { ticket, profile });
            }
        }
        TutorialAction::Prepare(ticket) => {
            let cwd_source = state.focused_surface_id(engine);
            state.dispatch_intent(
                crate::intent::Intent::PrepareTutorial {
                    ticket,
                    example_layout,
                    cwd_source,
                }
                .from_user_menu("tutorial.prepare"),
            );
        }
        TutorialAction::Save { topic, completed } => {
            state
                .tutorial_history
                .save_progress(&mut state.tutorial, topic);
            if completed {
                interrupt_and_reopen(state);
            }
        }
        TutorialAction::OpenCatalog => interrupt_and_reopen(state),
        TutorialAction::None => {}
    }
}
