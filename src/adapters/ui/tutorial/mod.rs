//! Host layout, popup routing and progress storage for the in-app tutorial.
mod observation;
mod progress;
pub mod topic_popup;

pub(crate) use progress::History;
use tasty_tutorial::{OverlayLayout, TutorialAction};

use crate::adapters::ui::LayoutContext;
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
                crate::model::popup_kind::PopupScope::Window,
            )
            .centered()
            .focused(),
        )
        .from_user_menu("tutorial.reopen"),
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
    let Some(active) = state.tutorial.active else {
        return;
    };
    let entry = state.tutorial.entry(active.topic);
    let example_layout = entry.plugin.is_none() && entry.id == "layout";
    if example_layout
        && state.tutorial.practice.is_none()
        && !state.tutorial.preparing
        && !state.tutorial.setup_error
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
