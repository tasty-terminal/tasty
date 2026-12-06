//! Reopen the remote workspace selected as a graph base without taking another client's grant.
use crate::{
    app::App,
    model::RemoteBinding,
    request_runs::{RunGuard, RunState},
    runtime::engine_session::EngineId,
};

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
            let present = link.state.remote_to_local.contains_key(surface);
            crate::request_runs::finish(
                run.id(),
                if present {
                    RunState::Succeeded
                } else {
                    RunState::Failed
                },
                "existing remote workspace",
                serde_json::json!({"graph_surface_gone": !present}),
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
