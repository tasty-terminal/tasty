//! `surface.resized` 발행 시점. 레이아웃 스윕이 본 사각형을 surface마다 직전에 알린 크기와 비교하고
//! 150ms leading+trailing으로 줄인다. 규칙: docs/reference/event-catalog.md "쓰로틀".
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::core::host_event::PendingHostEvent;
use crate::model::SurfaceId;

/// 카탈로그가 정한 쓰로틀 간격.
pub(crate) const RESIZE_EVENT_INTERVAL: Duration = Duration::from_millis(150);

type Size = (u32, u32);

struct Entry {
    /// 마지막으로 알린 크기. 처음 그린 크기는 알리지 않고 여기에만 둔다.
    told: Size,
    /// 마지막 발행 시각. 이 시각부터 간격이 지날 때까지 새 크기를 미룬다.
    told_at: Option<Instant>,
    /// 간격 안에 들어와 아직 알리지 않은 크기.
    waiting: Option<Size>,
}

impl Entry {
    fn due(&self) -> Option<Instant> {
        self.waiting?;
        self.told_at.map(|at| at + RESIZE_EVENT_INTERVAL)
    }
    fn tell(&mut self, size: Size, now: Instant) {
        self.told = size;
        self.told_at = Some(now);
        self.waiting = None;
    }
}

fn event(surface_id: SurfaceId, (width_px, height_px): Size) -> PendingHostEvent {
    PendingHostEvent::SurfaceResized {
        surface_id,
        width_px,
        height_px,
    }
}

#[derive(Default)]
pub(crate) struct SurfaceSizes {
    entries: HashMap<SurfaceId, Entry>,
    /// 미룬 크기가 하나라도 있는가. 매 회차의 확인이 항목을 훑지 않게 한다.
    any_waiting: bool,
}

impl SurfaceSizes {
    /// 그리는 surface 하나의 크기를 본다. 매 프레임 불리므로 크기가 그대로면 비교만 한다.
    pub(crate) fn observe(
        &mut self,
        surface: SurfaceId,
        size: Size,
        now: Instant,
    ) -> Option<PendingHostEvent> {
        let Some(entry) = self.entries.get_mut(&surface) else {
            self.entries.insert(
                surface,
                Entry {
                    told: size,
                    told_at: None,
                    waiting: None,
                },
            );
            return None;
        };
        if entry.told == size {
            // 간격 안에 원래 크기로 돌아왔으면 알릴 변화가 없다.
            entry.waiting = None;
            return None;
        }
        if entry
            .told_at
            .is_some_and(|at| now < at + RESIZE_EVENT_INTERVAL)
        {
            entry.waiting = Some(size);
            self.any_waiting = true;
            return None;
        }
        entry.tell(size, now);
        Some(event(surface, size))
    }

    /// 간격이 지난 마지막 크기를 꺼낸다. 그리기와 무관하게 메인 루프가 부른다.
    pub(crate) fn take_due(
        &mut self,
        now: Instant,
        exists: impl Fn(SurfaceId) -> bool,
    ) -> Vec<PendingHostEvent> {
        self.take(now, exists, |entry| entry.due().is_some_and(|at| at <= now))
    }

    /// 끌기 시작·종료와 창 닫기: 미룬 크기를 바로 꺼내고 다음 변화도 바로 알리게 한다.
    pub(crate) fn settle(
        &mut self,
        now: Instant,
        exists: impl Fn(SurfaceId) -> bool,
    ) -> Vec<PendingHostEvent> {
        let events = self.take(now, exists, |_| true);
        for entry in self.entries.values_mut() {
            entry.told_at = None;
        }
        events
    }

    fn take(
        &mut self,
        now: Instant,
        exists: impl Fn(SurfaceId) -> bool,
        ready: impl Fn(&Entry) -> bool,
    ) -> Vec<PendingHostEvent> {
        if !self.any_waiting {
            return Vec::new();
        }
        self.entries.retain(|id, _| exists(*id));
        let mut events = Vec::new();
        let mut left = false;
        for (id, entry) in &mut self.entries {
            match entry.waiting {
                Some(size) if ready(entry) => {
                    entry.tell(size, now);
                    events.push((*id, size));
                }
                Some(_) => left = true,
                None => {}
            }
        }
        self.any_waiting = left;
        events.sort_unstable_by_key(|(id, _)| *id);
        events
            .into_iter()
            .map(|(id, size)| event(id, size))
            .collect()
    }

    /// 미룬 크기 중 가장 이른 발행 시각.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        if !self.any_waiting {
            return None;
        }
        self.entries.values().filter_map(Entry::due).min()
    }

    /// 닫힌 surface의 기록을 지운다.
    pub(crate) fn forget(&mut self, surface: SurfaceId) {
        self.entries.remove(&surface);
    }

    /// surface가 다른 engine으로 옮겨 가도 같은 크기를 다시 알리거나 바뀐 크기를 놓치지 않게 한다.
    pub(crate) fn transfer_to(&mut self, destination: &mut Self, surface: SurfaceId) {
        if let Some(entry) = self.entries.remove(&surface) {
            destination.any_waiting |= entry.waiting.is_some();
            destination.entries.insert(surface, entry);
        }
    }

    #[cfg(test)]
    pub(crate) fn recorded(&self) -> Vec<SurfaceId> {
        let mut ids: Vec<_> = self.entries.keys().copied().collect();
        ids.sort_unstable();
        ids
    }
}

#[cfg(test)]
#[path = "tests/surface_sizes_tests.rs"]
mod tests;
