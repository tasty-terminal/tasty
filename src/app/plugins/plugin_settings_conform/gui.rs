//! GUI 의 연결: 매니저 pump 를 부르는 자리(일반 루프·새 창 보류 루프)는 [`App::pump_plugin_manager`] 로 pump 앞뒤에
//! 기록을 꺼내 맞추고, 첫 창 부팅 세션은 [`conform_boot_session`] 을 부팅 pump 앞과 부팅 pump 직후(hello 등록 전)에
//! 부른다.

use std::time::Instant;

use super::{ConformedPlugin, any_change, apply, apply_where_untouched, conform_records};
use crate::app::App;
use crate::app::journal::JournalApplication;
use crate::app::services::AppServices;
use crate::plugin::PluginManager;
use crate::runtime::engine::engine_session::EngineSession;
use crate::view::ui::View as _;

impl App {
    /// 매니저 pump 를 한 번 돈다. pump 직전(그 밖에서 띄운 기동)과 직후(그 pump 가 띄운 기동)에 기록을 꺼내 맞춰,
    /// 이 pump 가 수거한 hello 의 마무리와 플러그인 IPC 처리가 맞춘 값을 보게 한다. 수거한 hello 를 돌려준다.
    pub(crate) fn pump_plugin_manager(&mut self, now: Instant) -> Vec<(String, String)> {
        self.conform_started_plugin_settings();
        let hello = match self.plugin_manager.as_mut() {
            Some(mgr) => mgr.pump(now),
            None => Vec::new(),
        };
        self.conform_started_plugin_settings();
        self.deliver_plugin_settings_notices();
        hello
    }

    /// 쌓인 기동 기록을 꺼내 모든 세션(창·parked·새 창 보류)과 적용을 기다리는 설정 작업의 사본에 맞춘 값을 합치고
    /// 저장을 넣는다.
    pub(crate) fn conform_started_plugin_settings(&mut self) {
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        if !conform_sessions(
            mgr,
            self.engines.all_sessions_mut(),
            &mut self.services,
            Some(&mut *self.journal),
        ) {
            return;
        }
        for main in self.main_windows_iter_mut() {
            main.mark_dirty();
        }
        self.settle_settings_saves();
    }
}

/// 첫 창 부팅 세션(일반 루프 전)의 맞춤. 저장 결과는 일반 루프의 저장 정산이 거둔다.
pub(crate) fn conform_boot_session(
    plugins: Option<&mut PluginManager>,
    session: Option<&mut EngineSession>,
    services: &mut AppServices,
) {
    if let (Some(mgr), Some(session)) = (plugins, session) {
        conform_sessions(mgr, std::iter::once(session), services, None);
    }
}

/// 기록을 꺼내 세션들의 설정에 맞춘 키를 합치고 설정 저장을 넣는다. 바뀐 것이 있으면 참.
fn conform_sessions<'s>(
    mgr: &mut PluginManager,
    sessions: impl Iterator<Item = &'s mut EngineSession>,
    services: &mut AppServices,
    journal: Option<&mut JournalApplication>,
) -> bool {
    if !mgr.has_start_records() {
        return false;
    }
    let records = mgr.take_start_records();
    let mut sessions: Vec<&mut EngineSession> = sessions.collect();
    let Some(base) = sessions
        .first()
        .map(|s| s.runtime.settings.clone())
        .or_else(|| services.latest_settings().cloned())
    else {
        return false;
    };
    let conformed: Vec<ConformedPlugin> = conform_records(records, &base.plugin_settings);
    services.plugin_settings_notices.started(&conformed);
    if !any_change(&conformed) {
        return false;
    }
    for session in &mut sessions {
        apply(&mut session.runtime.settings.plugin_settings, &conformed);
    }
    if let Some(journal) = journal {
        journal.patch_pending_settings(|settings, edited| {
            apply_where_untouched(&mut settings.plugin_settings, edited, &conformed);
        });
    }
    services
        .settings_saves_mut()
        .seed_plugin_baseline(&base.plugin_settings);
    let mut next = base;
    apply(&mut next.plugin_settings, &conformed);
    services.submit_settings_save(next, None, None);
    true
}
