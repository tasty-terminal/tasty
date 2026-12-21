//! Reopen the remote workspace selected as a graph base without taking another client's grant.
use crate::{
    app::App,
    request_runs::{RunGuard, RunState},
    runtime::engine::engine_session::EngineId,
};
use tasty_model::RemoteBinding;

#[derive(Debug, Clone)]
pub(crate) struct GraphReconnect {
    pub binding: RemoteBinding,
    pub surface: u32,
    pub run: RunGuard,
}

impl App {
    pub(crate) fn reconnect_graph_base(
        &mut self,
        engine: EngineId,
        request: &GraphReconnect,
    ) -> anyhow::Result<()> {
        let GraphReconnect {
            binding,
            surface,
            run,
        } = request;
        if let Some(row) = self.saved_row_for_binding(binding) {
            self.connect_saved_row_with_run(row, true, Some(run.take()));
            return Ok(());
        }
        if let Some(link) = self.remote.sessions.iter().find(|s| {
            s.state.profile.as_deref() == Some(binding.profile.as_str())
                && s.state.remote_workspace == binding.remote_workspace
        }) {
            let connected = link.state.phase
                == tasty_remote::client_session::SessionState::Connected
                && link.state.stop_after_events.is_none()
                && link.transport.frame_tx.epoch().is_active();
            let present = connected
                && link.state.remote_to_local.get(surface).is_some_and(|id| {
                    self.engines.graph_sessions().any(|session| {
                        session
                            .read()
                            .find_surface_by_id(*id)
                            .is_some_and(|s| s.kind() == "terminal")
                    })
                });

            crate::request_runs::finish(
                run.id(),
                if present {
                    RunState::Succeeded
                } else {
                    RunState::Failed
                },
                "existing remote workspace",
                serde_json::json!({"graph_surface_gone": connected && !present}),
            );
            return Ok(());
        }
        let mut target = self.mirror_install_target(Some(engine), None, None, false)?;
        target.graph_surface = Some(*surface);
        target.profile = Some(binding.profile.clone());
        target.run = Some(run.clone());
        let endpoint = tasty_remote::transport::AttachEndpoint::profile(binding.profile.clone());
        self.queue_browser_mirror(
            target,
            endpoint.port(),
            binding.remote_workspace,
            Some(endpoint),
        )
    }
}
