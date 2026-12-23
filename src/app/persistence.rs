//! 레이아웃 변경을 타이머·종료·창 닫기 시점에 저장한다.

#[cfg(feature = "gui")]
use crate::app::App;

#[cfg(feature = "gui")]
impl App {
    /// 창과 parked engine을 저장한다. debounce는 호출자가 처리한다.
    /// force이면 내용 복원 설정에 따라 dirty가 없어도 저장할 수 있다.
    /// 저장 가능 여부와 dirty 해제는 Core가 판단한다.
    pub(crate) fn flush_layout_persistence(&mut self, force: bool) {
        if self.journal.is_halted() || self.journal.pauses_observation() {
            return;
        }
        let mut captures = Vec::new();
        for (window, view, engine) in self.engines().window_pairs() {
            if self.plugin_windows.contains(window) {
                continue;
            }
            if engine.runtime.settings.general.restore_layout
                && let Some(binding) = self
                    .engines
                    .of_window(window)
                    .and_then(|id| self.engines.journal_binding(id))
            {
                let active = engine
                    .workspace_at(view.state.active_workspace_index(&engine))
                    .map(|workspace| workspace.id);
                captures.push(
                    crate::runtime::journaling::journal_product::view_record::StoredView::capture(
                        binding.clone(),
                        &engine,
                        active,
                        &view.state.navigation,
                    ),
                );
            }
        }
        for (id, state, engine) in self.engines.parked_sessions() {
            if engine.runtime.settings.general.restore_layout
                && let Some(binding) = self.engines.journal_binding(id)
            {
                let active = engine
                    .workspace_at(state.active_workspace_index(&engine))
                    .map(|workspace| workspace.id);
                captures.push(
                    crate::runtime::journaling::journal_product::view_record::StoredView::capture(
                        binding.clone(),
                        &engine,
                        active,
                        &state.navigation,
                    ),
                );
            }
        }
        for capture in captures {
            self.journal.queue_view(capture);
        }
        for session in self.engines.all_sessions_mut() {
            if !captures_on_save(session) {
                continue;
            }
            self.journal.queue_surface_capture(
                session,
                force,
                crate::app::journal::CaptureCause::Save,
            );
        }
    }

    /// 저장 가능한 engine 중 가장 이른 변경 시각. 없으면 저장 타이머를 해제한다.
    /// 저장을 꺼도 dirty는 남겨 두어 다시 켤 때 그동안의 변경을 저장한다.
    pub(crate) fn earliest_layout_dirty_since(&self) -> Option<std::time::Instant> {
        self.engines()
            .windowed_and_parked()
            .filter_map(|e| {
                layout_dirty_since(e.runtime.settings.general.restore_layout, e.persistence)
            })
            .min()
    }
}

/// engine 하나의 저장 예약 시각. 저장 자격은 슬롯이 아니라 영속 레이아웃 stream(슬롯이나 디스플레이)이다.
/// headless engine도 이 값으로 저장을 예약한다.
pub(crate) fn layout_dirty_since(
    restore_layout: bool,
    persistence: &crate::runtime::engine::engine_session::EnginePersistence,
) -> Option<std::time::Instant> {
    schedulable_dirty_since(
        restore_layout,
        persistence.layout_stream().is_some(),
        persistence.dirty.dirty_since(),
    )
}

/// 저장을 건너뛰면서 dirty를 남기는 engine에는 저장 타이머를 예약하지 않는다.
/// `JournalApplication::queue_surface_capture`의 저장 꺼짐·영속 레이아웃 없음 조건과 맞춰야 한다.
/// 영속 레이아웃은 메인 슬롯이나 디스플레이 레이아웃이다(`EnginePersistence::layout_stream`).
pub(crate) fn schedulable_dirty_since(
    restore_layout: bool,
    has_layout_stream: bool,
    dirty_since: Option<std::time::Instant>,
) -> Option<std::time::Instant> {
    if restore_layout && has_layout_stream {
        dirty_since
    } else {
        None
    }
}

/// 저장할 때 내용을 capture할 engine인가. 아직 저널에 묶이지 않은 engine(여는 중인 창이나 workflow
/// workspace의 engine)은 capture할 확정 구조가 없다. 묶인 뒤의 저장에서 capture한다.
#[cfg(feature = "gui")]
fn captures_on_save(session: &crate::runtime::engine::engine_session::EngineSession) -> bool {
    session.first_plugin_surface.is_none() && session.journal_binding.is_some()
}

#[cfg(all(test, feature = "gui"))]
mod captures_on_save_tests {
    /// 여는 중이라 저널에 묶이지 않은 engine은 저장 대상이 아니다. 대상에 넣으면 묶임 없는 capture가
    /// 저널을 멈춘다.
    #[test]
    fn an_engine_that_is_not_bound_to_the_journal_yet_is_left_out() {
        let (_state, mut session) = crate::state::tests::test_state();
        session.journal_binding = None;
        assert!(!super::captures_on_save(&session));
    }
}

#[cfg(test)]
mod schedulable_dirty_tests {
    use super::schedulable_dirty_since;
    use std::time::Instant;

    #[test]
    fn a_dirty_engine_that_will_never_save_is_not_schedulable() {
        let t = Instant::now();
        assert_eq!(
            schedulable_dirty_since(false, true, Some(t)),
            None,
            "저장 꺼짐"
        );
        assert_eq!(
            schedulable_dirty_since(true, false, Some(t)),
            None,
            "슬롯 없음"
        );
        assert_eq!(schedulable_dirty_since(false, false, Some(t)), None);
    }

    #[test]
    fn a_dirty_engine_that_will_save_keeps_its_deadline() {
        let t = Instant::now();
        assert_eq!(schedulable_dirty_since(true, true, Some(t)), Some(t));
    }

    #[test]
    fn display_save_eligibility_follows_stream() {
        use super::layout_dirty_since;
        let mut slotless = crate::runtime::engine::engine_session::EnginePersistence::new(None);
        slotless.dirty.mark_dirty();
        assert_eq!(layout_dirty_since(true, &slotless), None, "slotless engine");
        let mut display = crate::runtime::engine::engine_session::EnginePersistence::new(None);
        display.display = Some(crate::runtime::journaling::layout_stream::DisplayId(1));
        display.dirty.mark_dirty();
        assert!(
            layout_dirty_since(true, &display).is_some(),
            "a display layout has no slot but still saves"
        );
        assert_eq!(layout_dirty_since(false, &display), None);
        let mut main = crate::runtime::engine::engine_session::EnginePersistence::new(Some(2));
        main.dirty.mark_dirty();
        assert!(layout_dirty_since(true, &main).is_some());
    }

    #[test]
    fn a_clean_engine_is_never_schedulable() {
        assert_eq!(schedulable_dirty_since(true, true, None), None);
        assert_eq!(schedulable_dirty_since(false, true, None), None);
    }
}
