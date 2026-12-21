use super::super::{
    cli_path::{self, CliPathStatus as Status, PathConsent},
    wizard::SetupWizard,
};
use tasty_i18n::{t, t_fmt};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::Button;

pub(super) struct Plan {
    status: Status,
    #[cfg(unix)]
    env: Option<cli_path::unix_link::LinkEnv>,
    #[cfg(windows)]
    entry: Option<std::path::PathBuf>,
}

impl Plan {
    pub(super) fn summary_key(&self) -> &'static str {
        summary_key(&self.status)
    }
    pub fn detect(shell: &str) -> Self {
        Self::probe(shell).unwrap_or_else(|e| Self {
            status: Status::Failed(e.to_string()),
            #[cfg(unix)]
            env: None,
            #[cfg(windows)]
            entry: None,
        })
    }
    #[cfg(unix)]
    fn probe(shell: &str) -> anyhow::Result<Self> {
        use cli_path::unix_link::{LinkEnv, RcEnv, rc_target_for};
        let home = tasty_utils::path::os_home_dir()
            .ok_or_else(|| anyhow::anyhow!("user home unavailable"))?;
        let env = LinkEnv {
            entry_point: cli_path::current_entry_point()?,
            host_path: std::env::var_os("PATH"),
            cwd: tasty_utils::path_resolve::absolute_native(".")?,
            rc: rc_target_for(shell, &home, &RcEnv::from_process()),
            home,
        };
        Ok(Self {
            status: env.detect(),
            env: Some(env),
        })
    }
    #[cfg(windows)]
    fn probe(_: &str) -> anyhow::Result<Self> {
        use cli_path::user_path;
        let exe = cli_path::current_entry_point()?;
        let found = cli_path::first_on_path(
            std::env::var_os("PATH").as_deref(),
            &tasty_utils::path_resolve::absolute_native(".")?,
        );
        let folder = exe
            .parent()
            .and_then(std::path::Path::to_str)
            .ok_or_else(|| anyhow::anyhow!("invalid installation folder"))?;
        let status = user_path::detect(
            found.as_deref(),
            &exe,
            &user_path::registry::Registry,
            folder,
        );
        Ok(Self {
            entry: Some(exe),
            status,
        })
    }
    pub fn draw(&mut self, ui: &mut egui::Ui, th: &Theme, wizard: &mut SetupWizard) {
        match &self.status {
            Status::AlreadyOnPath => {
                ui.label(t("setup.cli_ready"));
            }
            Status::OtherFirst(path) => {
                ui.label(t("setup.cli_other_first"));
                ui.monospace(path.display().to_string());
                ui.label(t("setup.cli_other_first_note"));
            }
            Status::Failed(reason) => {
                ui.label(t_fmt("setup.cli_failed", reason));
            }
            #[cfg(unix)]
            Status::Conflict(path) => {
                ui.label(t_fmt("setup.cli_conflict", &path.display().to_string()));
            }
            #[cfg(unix)]
            Status::RcLineUnobserved(path) => {
                ui.label(t_fmt(
                    "setup.cli_rc_unobserved",
                    &path.display().to_string(),
                ));
            }
            #[cfg(any(windows, test))]
            Status::UserPathUnobserved => {
                ui.label(t("setup.cli_path_unobserved"));
            }
            _ => self.plan(ui, th, wizard),
        }
        if Button::new(t("setup.cli_check_again"))
            .show(ui, th)
            .clicked()
        {
            *self = Self::detect(&wizard.preview().general.shell);
        }
    }
    #[cfg(unix)]
    fn plan(&mut self, ui: &mut egui::Ui, th: &Theme, wizard: &mut SetupWizard) {
        let Some(env) = &self.env else { return };
        let link = env.link_path();
        let consent = match self.status {
            Status::Unregistered => {
                ui.label(t("setup.cli_link_plan"));
                ui.monospace(format!(
                    "{} → {}",
                    link.display(),
                    env.entry_point.display()
                ));
                if !Button::new(t("setup.cli_create_link"))
                    .show(ui, th)
                    .clicked()
                {
                    return;
                }
                PathConsent::NotGranted
            }
            Status::LinkedNotOnPath => {
                ui.label(t_fmt(
                    "setup.cli_dir_not_on_path",
                    &link.parent().unwrap_or(&link).display().to_string(),
                ));
                let Some(rc) = &env.rc else { return };
                ui.label(t_fmt("setup.cli_rc_plan", &rc.path.display().to_string()));
                ui.monospace(rc.syntax.path_line());
                if !Button::new(t("setup.cli_add_line")).show(ui, th).clicked() {
                    return;
                }
                PathConsent::Granted
            }
            Status::BrokenLink => {
                ui.label(t_fmt("setup.cli_broken_link", &link.display().to_string()));
                return;
            }
            _ => return,
        };
        let (effects, status) = env.register(consent);
        for effect in effects {
            wizard.record_effect(effect);
        }
        self.status = status;
    }
    #[cfg(windows)]
    fn plan(&mut self, ui: &mut egui::Ui, th: &Theme, wizard: &mut SetupWizard) {
        use cli_path::user_path::{InstallSource, registry};
        let Some(exe) = &self.entry else { return };
        let Some(folder) = exe.parent() else { return };
        let source = InstallSource::detect(exe);
        ui.label(t(match source {
            InstallSource::Msi => "setup.cli_msi",
            InstallSource::Unknown => "setup.cli_unknown_source",
            InstallSource::Zip => "setup.cli_path_plan",
        }));
        ui.monospace(folder.display().to_string());
        if source != InstallSource::Zip {
            return;
        }
        let consent = if Button::new(t("setup.cli_add_to_path"))
            .show(ui, th)
            .clicked()
        {
            PathConsent::Granted
        } else {
            PathConsent::NotGranted
        };
        if consent == PathConsent::NotGranted {
            return;
        }
        match registry::register_executable(exe, consent) {
            Ok(effect) => {
                if let Some(effect) = effect {
                    wizard.record_effect(effect);
                }
                *self = Self::detect(&wizard.preview().general.shell);
            }
            Err(reason) => self.status = Status::Failed(reason),
        }
    }
}

fn summary_key(status: &Status) -> &'static str {
    match status {
        Status::AlreadyOnPath => "setup.summary_cli_ready",
        #[cfg(unix)]
        Status::RcLineUnobserved(_) => "setup.summary_cli_saved",
        #[cfg(any(windows, test))]
        Status::UserPathUnobserved => "setup.summary_cli_saved",
        _ => "setup.summary_cli_not_set",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_distinguishes_saved_path_from_ready_and_unregistered() {
        assert_eq!(
            summary_key(&Status::AlreadyOnPath),
            "setup.summary_cli_ready"
        );
        assert_eq!(
            summary_key(&Status::Unregistered),
            "setup.summary_cli_not_set"
        );
        assert_eq!(
            summary_key(&Status::UserPathUnobserved),
            "setup.summary_cli_saved"
        );
        #[cfg(unix)]
        {
            assert_eq!(
                summary_key(&Status::RcLineUnobserved(".zshrc".into())),
                "setup.summary_cli_saved"
            );
            assert_eq!(
                summary_key(&Status::LinkedNotOnPath),
                "setup.summary_cli_not_set"
            );
        }
    }
}
