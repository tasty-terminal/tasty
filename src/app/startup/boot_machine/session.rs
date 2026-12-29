//! Commit the original GUI session from its slot before advertising it to clients.
//! The storage, plugin and restoration steps do not borrow the native window.
use super::{
    BootPhase, BootProgress, PLUGIN_WAIT_DEADLINE, boot_engine_error_info, first_workspace_error,
    journal_error_info, journal_failure_falls_back,
};
use crate::app::command::CoreEvent;
use crate::app::journal::JournalApplication;
use crate::runtime::engine::engine_session::EngineSession;
use std::time::{Duration, Instant};

pub(in crate::app) struct SessionBoot<'a> {
    pub(in crate::app) journal: &'a mut JournalApplication,
    pub(in crate::app) session: &'a mut EngineSession,
    pub(in crate::app) plugins: Option<&'a mut crate::plugin::PluginManager>,
    pub(in crate::app) services: &'a mut crate::app::services::AppServices,
}

impl SessionBoot<'_> {
    fn recover(&mut self, error: &str) -> bool {
        if !journal_failure_falls_back(self.journal.home_in_use(), self.journal.is_ephemeral()) {
            return false;
        }
        match self
            .journal
            .poll_boot_recovery(self.session, self.plugins.as_deref_mut(), error)
        {
            Ok(()) => true,
            Err(error) => {
                tracing::error!("temporary structure journal recovery failed: {error:#}");
                false
            }
        }
    }

    fn storage_error(&mut self, error: String) -> Result<bool, crate::gpu::BootErrorInfo> {
        if self.recover(&error) {
            return Ok(false);
        }
        let home = self
            .journal
            .home_in_use()
            .then(tasty_utils::path::tasty_home)
            .flatten();
        Err(journal_error_info(home.as_deref(), &anyhow::anyhow!(error)))
    }

    pub(in crate::app) fn begin(
        &mut self,
        progress: &mut BootProgress,
    ) -> Result<bool, crate::gpu::BootErrorInfo> {
        let slot = self
            .session
            .persistence
            .slot
            .expect("initial GUI engine has a slot");
        let resume = self.session.runtime.settings.general.restore_layout;
        progress.phase = BootPhase::WaitingJournal;
        match self.journal.begin_first_engine(
            self.session,
            crate::runtime::journaling::journal_product::EngineSelection::Slot { slot, resume },
        ) {
            Ok(()) => Ok(false),
            Err(error) => self.storage_error(error),
        }
    }

    pub(in crate::app) fn poll(
        &mut self,
        progress: &mut BootProgress,
        events: &mut Vec<CoreEvent>,
    ) -> Result<bool, crate::gpu::BootErrorInfo> {
        match &progress.phase {
            BootPhase::WaitingJournal => self.poll_journal(progress),
            BootPhase::WaitingPlugins {
                started,
                deadline,
                needed,
            } => {
                self.pump(events);
                let satisfied = needed.iter().all(|kind| {
                    self.session
                        .runtime
                        .surface_registry
                        .get_live(kind)
                        .is_some()
                });
                if satisfied || Instant::now() >= *deadline {
                    tracing::info!(target: "tasty::boot", ms=started.elapsed().as_secs_f64()*1000., reason=if satisfied {"satisfied"} else {"deadline"}, deadline_ms=PLUGIN_WAIT_DEADLINE.as_millis() as u64, "T4 layout_wait_plugins");
                    progress.journal_plugins_waited = true;
                    progress.phase = BootPhase::WaitingJournal;
                }
                Ok(false)
            }
            BootPhase::RestoringLayout { started, deadline } => {
                self.pump(events);
                let done = self
                    .plugins
                    .as_ref()
                    .is_none_or(|p| !p.has_pending_surface_restores());
                if done || Instant::now() >= *deadline {
                    tracing::info!(target: "tasty::boot", ms=started.elapsed().as_secs_f64()*1000., reason=if done {"satisfied"} else {"deadline"}, "T6 remote_surface_wait (deadline 500ms)");
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            BootPhase::GpuInit | BootPhase::WaitingEngine { .. } => self.begin(progress),
        }
    }

    fn pump(&mut self, events: &mut Vec<CoreEvent>) {
        let hello = self.pump_plugins();
        events.extend(
            crate::app::plugins::plugin_glue::lifecycle::register_plugin_hellos(
                &self.services.registries,
                self.plugins.as_deref_mut(),
                hello,
            ),
        );
    }

    /// 매니저 pump 를 한 번 돌고, 그 pump 후반에서 띄운 기동을 hello 마무리 전에 맞춘다. 수거한 hello 를 돌려준다.
    /// pump 밖에서 띄운 기동은 부팅 단계가 이 pump 앞에서 맞춘다.
    pub(in crate::app) fn pump_plugins(&mut self) -> Vec<(String, String)> {
        let Some(manager) = self.plugins.as_deref_mut() else {
            return Vec::new();
        };
        let hello = manager.pump(Instant::now());
        crate::app::plugins::plugin_settings_conform::conform_boot_session(
            Some(manager),
            Some(&mut *self.session),
            self.services,
        );
        hello
    }

    fn poll_journal(
        &mut self,
        progress: &mut BootProgress,
    ) -> Result<bool, crate::gpu::BootErrorInfo> {
        if let Err(error) = self
            .journal
            .poll_bootstrap(&mut [self.session], self.plugins.as_deref_mut())
        {
            return self.storage_error(error);
        }
        if self.session.journal_binding.is_some() && !progress.journal_plugins_waited {
            let needed = crate::app::startup::window_lifecycle::boot_plugin_kinds(
                &self.session.as_ref(),
                self.plugins.as_deref(),
            );
            if !needed.is_empty() {
                let started = Instant::now();
                progress.phase = BootPhase::WaitingPlugins {
                    started,
                    deadline: started + PLUGIN_WAIT_DEADLINE,
                    needed,
                };
                return Ok(false);
            }
            progress.journal_plugins_waited = true;
        }
        if let Err(error) = self.journal.poll_restore_bootstrap(self.session) {
            return self.storage_error(error);
        }
        if self.session.journal_binding.is_none() || !self.journal.is_ready(self.session.id) {
            return Ok(false);
        }
        if self.session.core_state.workspaces().is_empty() {
            let message =
                first_workspace_error(self.journal.take_first_workspace_failure(self.session.id));
            if self.recover(&message) {
                return Ok(false);
            }
            return Err(boot_engine_error_info(&anyhow::anyhow!(message)));
        }
        progress.restored_idx = self.journal.take_restored_presentation(self.session.id);
        let started = Instant::now();
        progress.phase = BootPhase::RestoringLayout {
            started,
            deadline: started + Duration::from_millis(500),
        };
        Ok(false)
    }
}
