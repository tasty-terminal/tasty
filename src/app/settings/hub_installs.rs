//! 허브 항목의 파일 쓰기와 스크립트 등록. 확인 팝업이 맡기고 App이 끝까지 진행한다. 팝업이나 창이 먼저 닫혀도
//! 파일만 놓이고 등록이 빠지는 일이 없게 한다.
use super::settings_change::{self, SettingsChange, SettingsWait};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

/// 파일을 둔 뒤 설정에 등록할 스크립트의 이름과 내용 해시.
pub(crate) struct Script {
    pub(crate) name: String,
    pub(crate) sha256: String,
}

/// 사용자가 확인한 설치 하나.
pub(crate) struct HubInstall {
    /// 파일을 쓰고 놓은 경로를 돌려준다. 다른 프로세스가 같은 파일의 잠금을 쥐고 있으면 오래 걸린다.
    pub(crate) work: Box<dyn FnOnce() -> Result<PathBuf, String> + Send>,
    pub(crate) script: Option<Script>,
    pub(crate) asker: Asker,
}

/// 결과를 보여 줄 팝업. 먼저 닫혔을 수 있다.
pub(crate) struct Asker {
    pub(crate) reply: Sender<Progress>,
    pub(crate) wake: Arc<dyn Fn() + Send + Sync>,
}

pub(crate) enum Progress {
    Done,
    /// 파일을 두었고 설정에 등록하는 중이다.
    Registering(SettingsWait),
    Failed(String),
}

impl Asker {
    /// 팝업이 닫혔으면 결과를 돌려준다.
    fn tell(&self, progress: Progress) -> Result<(), Progress> {
        self.reply.send(progress).map_err(|unsent| unsent.0)?;
        (self.wake)();
        Ok(())
    }
}

pub(crate) struct Running {
    placed: Receiver<Result<PathBuf, String>>,
    script: Option<Script>,
    asker: Asker,
}

impl crate::app::App {
    /// 창과 창 없이 보관된 세션이 맡긴 설치를 시작하고, 끝난 설치를 설정에 등록한다.
    pub(crate) fn poll_hub_installs(&mut self) {
        let mut asked = Vec::new();
        for main in self.main_windows_iter_mut() {
            asked.append(&mut main.state.pending_hub_installs);
        }
        for (state, _engine) in self.engines_mut().parked_sessions() {
            asked.append(&mut state.pending_hub_installs);
        }
        for install in asked {
            self.start_hub_install(install);
        }
        for running in std::mem::take(&mut self.state.hub_installs) {
            match running.placed.try_recv() {
                Ok(result) => self.finish_hub_install(running, result),
                Err(TryRecvError::Empty) => self.state.hub_installs.push(running),
                Err(TryRecvError::Disconnected) => {
                    self.finish_hub_install(running, Err(unavailable()));
                }
            }
        }
    }

    fn start_hub_install(&mut self, install: HubInstall) {
        let HubInstall {
            work,
            script,
            asker,
        } = install;
        let (done, placed) = std::sync::mpsc::sync_channel(1);
        let wake = self.services.reply_wake();
        let running = Running {
            placed,
            script,
            asker,
        };
        let spawned = std::thread::Builder::new()
            .name("hub-install".into())
            .spawn(move || {
                if done.send(work()).is_ok() {
                    wake();
                }
            });
        match spawned {
            Ok(_) => self.state.hub_installs.push(running),
            Err(error) => {
                tracing::error!(%error, "hub install could not start");
                self.finish_hub_install(running, Err(unavailable()));
            }
        }
    }

    fn finish_hub_install(&mut self, running: Running, result: Result<PathBuf, String>) {
        let Running { script, asker, .. } = running;
        let progress = match (result, script) {
            (Ok(path), Some(script)) => {
                let (done, wait) = settings_change::pair(asker.wake.clone());
                self.register_hub_script(path, script, done);
                Progress::Registering(wait)
            }
            (Ok(_), None) => Progress::Done,
            (Err(reason), _) => Progress::Failed(reason),
        };
        // 등록의 실패는 설정 결과가 사용자 출처로 알린다.
        if let Err(Progress::Failed(reason)) = asker.tell(progress) {
            self.toast_settings_result(reason, crate::adapters::ui::ToastKind::Error);
        }
    }

    fn register_hub_script(
        &mut self,
        path: PathBuf,
        Script { name, sha256 }: Script,
        done: settings_change::SettingsDone,
    ) {
        let intent = crate::app::command::DomainIntent::ChangeSettings {
            change: SettingsChange::HubScript { name, path, sha256 },
            done,
        }
        .from_user_menu("hub_install");
        // 맡긴 창이 닫혔을 수 있다. 설정은 모든 세션이 함께 쓰므로 어느 세션에서 바꿔도 같다.
        if let Some(main) = self.main_windows_iter_mut().next() {
            main.state.dispatch_intent(intent);
        } else if let Some((state, _engine)) = self.engines_mut().parked_sessions().next() {
            state.dispatch_intent(intent);
        } else {
            tracing::error!("a hub script was placed but no session can register it");
        }
    }
}

fn unavailable() -> String {
    crate::i18n::t("hub.install.unavailable").into()
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
