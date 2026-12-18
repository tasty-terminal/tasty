//! Local file handler destinations. Remote placement has no wire contract yet.
use super::{
    EngineMut, FileDispatchOrigin, FileDispatchPolicy, FileResultPlace, RequestContext, fail_run,
};
use crate::app::command::DomainIntent;
use crate::file::handler::OpenPlacement;
use crate::model::SplitDirection;
use tasty_core::Placement;

fn anchor(
    state: &RequestContext,
    engine: &EngineMut<'_>,
    origin: Option<u32>,
    place: FileResultPlace,
) -> Option<u32> {
    if let Some(id) = origin {
        return Some(id);
    }
    match place {
        FileResultPlace::Pane(id) => {
            let pane = engine.find_pane_by_id(id)?;
            let tab = pane.tabs.get(state.navigation.tab_index(pane))?;
            state.navigation.surface_id(tab)
        }
        FileResultPlace::Unbound => state.focused_surface_id(&engine.read()),
        FileResultPlace::NewLocalWorkspace => None,
    }
}

pub(super) fn local(
    setting: OpenPlacement,
    state: &RequestContext,
    engine: &EngineMut<'_>,
    origin: Option<u32>,
    place: FileResultPlace,
) -> OpenPlacement {
    if setting == OpenPlacement::NewTab
        || anchor(state, engine, origin, place).is_some_and(|id| engine.is_mirror_surface(id))
    {
        OpenPlacement::NewTab
    } else {
        setting
    }
}

pub(super) struct Split {
    pane: bool,
    direction: SplitDirection,
    placement: Placement,
}

pub(super) fn split(setting: OpenPlacement) -> Option<Split> {
    use OpenPlacement::*;
    let direction = match setting {
        NewTab | NewWorkspace => return None,
        PaneUp | PaneDown | SurfaceUp | SurfaceDown => SplitDirection::Horizontal,
        PaneLeft | PaneRight | SurfaceLeft | SurfaceRight => SplitDirection::Vertical,
    };
    let placement = if matches!(setting, PaneLeft | PaneUp | SurfaceLeft | SurfaceUp) {
        Placement::Before
    } else {
        Placement::After
    };
    Some(Split {
        pane: matches!(setting, PaneLeft | PaneUp | PaneRight | PaneDown),
        direction,
        placement,
    })
}

impl Split {
    pub(super) fn queue(
        self,
        state: &mut RequestContext,
        engine: &EngineMut<'_>,
        origin: Option<u32>,
        kind: &str,
        surface_params: serde_json::Value,
        policy: FileDispatchPolicy,
    ) -> bool {
        let Some(sid) = anchor(state, engine, origin, policy.result_place) else {
            fail_run(policy.run, "no live split anchor");
            return false;
        };
        let Some(pane) = engine.find_pane_for_surface(sid) else {
            fail_run(policy.run, "file handler split anchor disappeared");
            return false;
        };
        let intent = if self.pane {
            DomainIntent::SplitPane {
                target_pane_id: pane,
                anchor: Some(sid),
                placement: self.placement,
                direction: self.direction,
                cwd: None,
                cwd_source: Some(sid),
                kind: kind.into(),
                surface_params,
            }
        } else {
            DomainIntent::SplitSurface {
                target_surface_id: sid,
                placement: self.placement,
                direction: self.direction,
                cwd: None,
                kind: kind.into(),
                surface_params,
            }
        };
        state.dispatch_intent(
            match policy.dispatch_origin {
                FileDispatchOrigin::User => intent.from_user_menu("file_dispatch"),
                FileDispatchOrigin::Agent => intent.from_agent_ipc(),
            }
            .with_completion(policy.run),
        );
        true
    }
}
