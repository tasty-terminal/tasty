//! headless engine의 레이아웃 슬롯. 시작할 때 GUI의 첫 창과 같은 규칙으로 슬롯을 골라 열고, 실행 중과
//! 종료 때 surface 내용을 같은 슬롯에 저장한다.

use crate::app::App;
use crate::app::journal::CaptureCause;
use crate::app::ticks::timers::Tick;
use crate::runtime::engine::engine_session::EngineSession;
use crate::runtime::journaling::journal_product::EngineSelection;

/// 저널을 읽기 전에 정하는 슬롯 번호. legacy 슬롯 파일의 가장 낮은 번호, 없으면 1이다. 저널에 은퇴하지
/// 않은 슬롯이 있으면 여는 단계가 그 가운데 가장 낮은 번호로 바꾼다.
pub(super) fn initial_slot() -> crate::core::layout_persistence::LayoutSlotId {
    crate::core::layout_persistence::list_slots()
        .into_iter()
        .min()
        .unwrap_or(1)
}

/// engine을 슬롯에 묶고 복원이 끝날 때까지 기다린다. `general.restore_layout`이 꺼져 있으면 그 슬롯을
/// 비우고 시작한다. 저장소를 열지 못했거나, 기록을 복원하지 못했거나, 첫 workspace를 만들지 못하면 오류를
/// 돌려준다. 임시 저장소로 물러나지 않는다. 그러면 원본 홈의 잠금이 풀려 같은 홈에 다른 프로세스가
/// 들어올 수 있기 때문이다.
pub(super) fn open(app: &mut App, session: &mut EngineSession) -> anyhow::Result<()> {
    let slot = session
        .persistence
        .slot
        .ok_or_else(|| anyhow::anyhow!("headless engine has no layout slot"))?;
    let resume = session.runtime.settings.general.restore_layout;
    app.journal
        .begin_first_engine(session, EngineSelection::Slot { slot, resume })
        .map_err(anyhow::Error::msg)?;
    wait_until_open(app, session)
}

fn wait_until_open(app: &mut App, session: &mut EngineSession) -> anyhow::Result<()> {
    loop {
        match poll(app, session) {
            Ok(true) => return Ok(()),
            Ok(false) => tasty_utils::time::sleep(std::time::Duration::from_millis(1)),
            Err(failure) => return Err(anyhow::Error::msg(failure)),
        }
    }
}

fn poll(app: &mut App, session: &mut EngineSession) -> Result<bool, String> {
    app.journal
        .poll_bootstrap(&mut [session], app.plugin_manager.as_mut())?;
    app.journal.poll_restore_bootstrap(session)?;
    if session.journal_binding.is_none() || !app.journal.is_ready(session.id) {
        return Ok(false);
    }
    if session.core_state.workspaces().is_empty() {
        return Err("the first workspace was not created".into());
    }
    Ok(true)
}

/// 저장할 변경이 있으면 첫 변경 시각에서 debounce 뒤로 저장을 예약하고, 없으면 예약을 지운다.
pub(super) fn sync_flush_timer(
    timers: &mut tasty_timer::TimerHub<Tick>,
    restore_layout: bool,
    persistence: &crate::runtime::engine::engine_session::EnginePersistence,
) {
    let dirty_since = crate::app::persistence::layout_dirty_since(restore_layout, persistence);
    crate::app::ticks::timers::sync_layout_flush_timer(
        timers,
        dirty_since,
        std::time::Instant::now(),
    );
}

/// surface capture를 요청한다. 저장 자격과 dirty 판정은 저널이 한다.
pub(super) fn flush(app: &mut App, session: &EngineSession, force: bool) {
    if app.journal.is_halted() || app.journal.pauses_observation() {
        return;
    }
    app.journal
        .queue_surface_capture(session, force, CaptureCause::Save);
}

/// 종료 전에 마지막 내용을 저장하고 그 기록이 끝나기를 기다린다. 상한을 넘기면 남은 capture를 두고
/// 종료를 이어 간다. 그때 다음 시작은 앞서 저장한 내용으로 복원한다.
pub(super) fn save_at_shutdown(app: &mut App, session: &mut EngineSession) {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
    app.timers.cancel(Tick::LayoutFlush);
    flush(app, session, true);
    let deadline = std::time::Instant::now() + LIMIT;
    while app.journal.has_pending_capture(session.id) && !app.journal.is_halted() {
        if std::time::Instant::now() >= deadline {
            tracing::warn!("headless shutdown stopped waiting for the final layout save");
            break;
        }
        if let Err(error) = app
            .journal
            .poll_bootstrap(&mut [session], app.plugin_manager.as_mut())
            && app.journal.first_halt_report()
        {
            tracing::error!("committed structure publication halted: {error}");
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
#[path = "tests/headless_layout_tests.rs"]
mod tests;
