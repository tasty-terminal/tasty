//! Resolve a local journal command after its owner and defaults have been fixed at admission.
use super::*;

pub(super) enum LocalDestination {
    Session,
    Preset(Option<u32>),
    Workspace(Result<Option<std::path::PathBuf>, JsonRpcResponse>),
}

impl JournalApplication {
    pub(super) fn resolve_local(
        &mut self,
        ticket: u64,
        method: &str,
        session: &mut EngineSession,
        services: &crate::app::services::AppServices,
        destination: LocalDestination,
    ) {
        match destination {
            LocalDestination::Preset(pane) => self.resolve_preset(ticket, session, services, pane),
            LocalDestination::Workspace(Ok(cwd)) => {
                self.resolve_workspace_creation(ticket, session, cwd)
            }
            LocalDestination::Workspace(Err(response)) => {
                self.reject_resolved_request(ticket, response)
            }
            LocalDestination::Session => match method {
                "terminal.spawn"
                | "terminal.respawn"
                | "pty.attach_surface"
                | "tab.create"
                | "split"
                | "surface.power"
                | "surface.respawn_terminal"
                | "surface.file.open" => self.resolve_public_creation(ticket, session),
                _ => self.resolve_ipc_for_engine(ticket, session),
            },
        }
    }
}
