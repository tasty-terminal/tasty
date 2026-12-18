//! Non-journal observations used by admission. No sockets, channels or execution callbacks.
use crate::core::state::SurfaceMessage;
use std::collections::HashMap;
pub(crate) struct LiveDomainState {
    pub(crate) notifications: crate::notification::NotificationStore,
    pub(crate) occupancy: crate::core::attach::OccupancyRegistry,
    pub(crate) surface_titles: HashMap<u32, tasty_model::SurfaceTitle>,
    pub(crate) last_key_input: HashMap<u32, std::time::Instant>,
    pub(crate) busy_reports: BusyReports,
    pub(crate) busy_surfaces: std::collections::HashSet<u32>,
    // attention은 여러 알림 원인이 공유하며 알림 패널 항목과는 별도 상태다.
    pub(crate) attention: crate::core::state::attention::AttentionStore,
    // busy 폴링에서 얻은 전경 이름으로 마우스 캡처 제한도 계산한다.
    pub(crate) mouse_capture_disabled_surfaces: std::collections::HashSet<u32>,
    /// The shell hint timer runs later than the operation that created the terminal.
    pub(crate) shell_origins: HashMap<u32, tasty_model::banner_kind::BannerOrigin>,
    /// 첫 출력 뒤 OSC 133 경계가 없는 surface에 셸 통합 안내를 고려할 기준 시각.
    pub(crate) shell_integration_first_output_at:
        std::collections::HashMap<u32, std::time::Instant>,
    /// OSC 133 경계를 한 번이라도 받아 안내 대상에서 제외한 surface.
    pub(crate) shell_integration_boundary_seen: std::collections::HashSet<u32>,
    /// 안내 요청 이벤트를 이미 보낸 surface. 배너를 보여줬는지는 창 상태가 따로 기록한다.
    pub(crate) shell_integration_hint_requested: std::collections::HashSet<u32>,
    /// 프롬프트(OSC 133 A)를 그린 PTY 연결의 generation. 그 뒤의 D만 명령 완료로 센다.
    pub(crate) prompt_shown: HashMap<u32, u64>,
    // 매 프레임 OS 프로세스를 조회하지 않도록 busy 폴링의 전경 이름을 재사용한다.
    pub(crate) foreground_names: std::collections::HashMap<u32, String>,
    /// 폴링에서 전경 이름이 바뀔 때 올리는 번호. PID나 실제 프로세스 동일성을 판별하는 값은 아니다.
    pub(crate) foreground_generation: std::collections::HashMap<u32, u64>,
    pub(crate) command_index: crate::core::command_index::CommandIndex,
    pub(crate) surface_messages: HashMap<u32, Vec<SurfaceMessage>>,
    pub(crate) surface_next_message_id: u32,
    /// 큐 도착 알림 줄을 마지막으로 쓴 시각. 큐를 바꾸는 곳에서 함께 정리한다.
    pub(crate) queue_notice_times: crate::core::state::queue_notice::QueueNoticeTimes,
    /// surface별 공통 표시 모드(일반·최소화). 저장하지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) disconnected_surfaces: std::collections::HashSet<u32>,
    pub(crate) display_modes: crate::core::display_mode::DisplayModes,
}

impl Default for LiveDomainState {
    fn default() -> Self {
        Self {
            notifications: crate::notification::NotificationStore::with_counter(
                500,
                std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
            ),
            occupancy: Default::default(),
            surface_titles: HashMap::new(),
            last_key_input: HashMap::new(),
            busy_reports: BusyReports::default(),
            busy_surfaces: std::collections::HashSet::new(),
            attention: crate::core::state::attention::AttentionStore::default(),
            mouse_capture_disabled_surfaces: std::collections::HashSet::new(),
            shell_origins: HashMap::new(),
            shell_integration_first_output_at: std::collections::HashMap::new(),
            shell_integration_boundary_seen: std::collections::HashSet::new(),
            shell_integration_hint_requested: std::collections::HashSet::new(),
            prompt_shown: HashMap::new(),
            foreground_names: std::collections::HashMap::new(),
            foreground_generation: std::collections::HashMap::new(),
            command_index: crate::core::command_index::CommandIndex::new(),
            surface_messages: HashMap::new(),
            surface_next_message_id: 0,
            queue_notice_times: Default::default(),
            #[cfg(feature = "gui")]
            disconnected_surfaces: Default::default(),
            display_modes: Default::default(),
        }
    }
}

impl LiveDomainState {
    pub(crate) fn with_notifications(
        counter: std::sync::Arc<std::sync::atomic::AtomicU64>,
        coalesce: u64,
    ) -> Self {
        Self {
            notifications: crate::notification::NotificationStore::with_counter(coalesce, counter),
            ..Default::default()
        }
    }
}

#[cfg(feature = "gui")]
impl LiveDomainState {
    pub(crate) fn suppresses_body_input(&self, id: u32) -> bool {
        self.disconnected_surfaces.contains(&id)
            || self.display_modes.is_minimized(id)
            || self.occupancy.is_hard_occupied(id)
    }

    pub(crate) fn summarizes(&self, id: u32) -> bool {
        self.disconnected_surfaces.contains(&id)
            || self.display_modes.is_minimized(id)
            || (self.occupancy.is_hard_occupied(id) && !self.occupancy.shows_readonly(id))
    }
}

/// None is the shared CLI/agent report. A plugin may only retract its own report.
#[derive(Default)]
pub(crate) struct BusyReports {
    sources: HashMap<u32, std::collections::HashSet<Option<String>>>,
    changed: bool,
}

impl BusyReports {
    pub(crate) fn contains(&self, sid: u32) -> bool {
        self.sources.contains_key(&sid)
    }

    pub(crate) fn set(&mut self, sid: u32, source: Option<String>, busy: bool) {
        let before = self.contains(sid);
        if busy {
            self.sources.entry(sid).or_default().insert(source);
        } else if let Some(sources) = self.sources.get_mut(&sid) {
            sources.remove(&source);
            if sources.is_empty() {
                self.sources.remove(&sid);
            }
        }
        self.changed |= self.contains(sid) != before;
    }

    pub(crate) fn forget(&mut self, sid: u32) {
        self.changed |= self.sources.remove(&sid).is_some();
    }

    pub(crate) fn retain_plugins(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.sources.len();
        self.sources.retain(|_, sources| {
            sources.retain(|source| source.as_deref().is_none_or(&keep));
            !sources.is_empty()
        });
        self.changed |= self.sources.len() != before;
    }

    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
}
