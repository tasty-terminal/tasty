//! winit 창, egui 입력과 렌더링, 모달·포커스를 관리하는 GUI 어댑터.
//! View trait은 src/view/ui.rs에 있다.

pub(crate) mod accounts;
pub(crate) mod base;
pub(crate) mod file_chooser;
pub(crate) mod hub_plugins;
pub(crate) mod hub_themes;
pub(crate) mod judged_event;
pub(crate) mod main;
pub(crate) mod modal;
pub(crate) mod network;
pub(crate) mod os_resize_press;
pub(crate) mod plugins;
pub(crate) mod preset;
pub(crate) mod quit;
pub(crate) mod settings;
pub(crate) mod setup_wizard;
pub(crate) mod sync_hold;
pub(crate) mod ui;
pub(crate) mod window_input;

pub(crate) use base::ViewBase;
pub(crate) use judged_event::judged_window_event;
pub(crate) use main::MainView;
pub(crate) use modal::ModalView;
pub(crate) use plugins::PluginsView;
pub(crate) use preset::PresetView;
pub(crate) use quit::QuitView;
pub(crate) use repaint::{RepaintSource, install_redraw_caps};
pub(crate) use settings::SettingsView;
pub(crate) use setup_wizard::SetupWizardView;
pub(crate) use tasty_view::{key_event, repaint, state};

use std::collections::{HashMap, HashSet};

use winit::event_loop::EventLoopProxy;
use winit::window::WindowId;

use crate::AppEvent;

/// `Box<dyn View>`에서 `MainView` 소유권을 추출한다.
/// 인자가 MainView가 아니면 `None` — 호출자가 인지 후 다르게 처리.
pub(crate) fn unbox_main(w: Box<dyn ui::View>) -> Option<Box<MainView>> {
    if !w.as_any().is::<MainView>() {
        return None;
    }
    let any: Box<dyn std::any::Any> = w;
    any.downcast::<MainView>().ok()
}

/// 자체 키 처리를 가진 egui 전용 창(설정·마법사·종료 확인·Preset·Plugins·계정)이 다시 그리기 전에 부른다. 편집 키
/// 판정이 보류했다 푼 이벤트를 받은 순서대로 `handle`(egui와 창 자체 처리)에 다시 준다. 원래 키는 판정한
/// 편집으로 한 번만 넘기고, 보류 중에 온 이벤트는 그 도착 시각으로 판정부터 다시 거친다. 창이 닫히면 그 결과를
/// 돌려준다.
pub(crate) fn replay_edit_keys<V: ui::View>(
    view: &mut V,
    handle: fn(
        &mut V,
        winit::event::WindowEvent,
        Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction,
) -> Option<ViewAction> {
    use crate::gfx::gpu::edit_keys::Replayed;
    let release = view.base_mut().gpu.take_edit_release()?;
    crate::gfx::gpu::edit_keys::replay_release(
        release,
        |action| !matches!(action, ViewAction::None),
        |step| match step {
            Replayed::Event(event, judged, at) => {
                // 줄 선 사건은 처음 도착한 시각으로 다시 처리한다(더블탭·힌트 홀드 판정).
                let before = view.base_mut().gpu.replace_event_arrival(at);
                let action = handle(view, event, judged);
                view.base_mut().gpu.replace_event_arrival(before);
                action
            }
            // 줄 선 debug 주입은 그 창의 주입 입구를 다시 지난다.
            #[cfg(debug_assertions)]
            Replayed::Debug(input) => {
                // 재생에는 IPC 응답이 없다. 줄에 다시 섰는지·넣은 것은 그 주입 입구가 처리했다.
                let _ = window_input::enter_window_debug(view, input);
                ViewAction::None
            }
        },
    )
}

pub(crate) type ViewAction = tasty_view::key_event::ViewAction<AppEvent>;

/// 이벤트 핸들러에 함께 전달되는 맥락.
pub(crate) struct ViewCtx<'a> {
    /// 이 창의 이번 키에 맞은 plugin 명령과 그 대상.
    pub(crate) plugin_bindings: crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings,
    /// 현재 모달 View 가 활성 상태인지. true면 비모달 View 는 입력을 차단해야 한다.
    pub(crate) modal_active: bool,
    /// 이 창에 연결된 engine. App이 engine registry의 창 루트에서 찾아 넘긴다. 모달 View는 None이다.
    pub(crate) engine: Option<crate::runtime::engine::engine_read::EngineRead<'a>>,
}

/// 열린 모달의 종류. 창을 열 때 기록해 debug 조회에서 모달을 구분한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModalKind {
    Settings,
    SetupWizard,
    Plugins,
    Accounts,
    Quit,
}

impl ModalKind {
    /// debug IPC 응답에 쓰는 이름. 내부 판정은 enum을 사용한다.
    #[cfg(debug_assertions)]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::SetupWizard => "setup_wizard",
            Self::Plugins => "plugins",
            Self::Accounts => "accounts",
            Self::Quit => "quit",
        }
    }
}

/// 활성 모달의 창 ID와 종류. 둘은 항상 함께 바뀐다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveModal {
    pub(crate) id: WindowId,
    pub(crate) kind: ModalKind,
}

pub(crate) struct ViewRegistry {
    /// Strong native display owner for foreign-queue integrations.
    pub(crate) display_owner: Option<winit::event_loop::OwnedDisplayHandle>,
    /// winit event loop 의 proxy. AppEvent 를 enqueue 하기 위한 채널.
    /// View 영역은 GUI 어댑터로서 winit 과 직접 결합되어 있다.
    pub proxy: EventLoopProxy<AppEvent>,
    /// 활성 모달의 유일한 원본. Some이면 다른 View는 입력을 무시한다. 모달은 최대 1개다.
    /// 쓰기는 `set_active_modal`/`take_active_modal`만 사용하도록 필드를 비공개로 둔다.
    active_modal: Option<ActiveModal>,
    /// The view that currently has focus (receives IPC commands targeting "focused" view).
    pub focused_view_id: Option<WindowId>,
    /// 에이전트가 열었고 OS 포커스를 받은 적이 없는 창. `focused_view_id`가 되면 요청 대상으로는 쓰고,
    /// 조회 응답에는 포커스로 알리지 않는다.
    awaiting_os_focus: HashSet<WindowId>,
    /// 모든 View(모달 포함). `active_modal`로 현재 활성 모달을 식별한다.
    /// 모달도 여기에 들어가며, 모달은 엔진 전역에 최대 1개라는 불변식을 유지한다.
    /// key 는 winit `WindowId`.
    pub views: HashMap<WindowId, Box<dyn ui::View>>,
}

impl ViewRegistry {
    pub(crate) fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        Self {
            display_owner: None,
            proxy,
            active_modal: None,
            focused_view_id: None,
            awaiting_os_focus: HashSet::new(),
            views: HashMap::new(),
        }
    }

    /// 새 창을 등록한 뒤의 포커스 창을 정한다.
    pub(crate) fn focus_registered(
        &mut self,
        id: WindowId,
        origin: crate::app::event::WindowRequestOrigin,
    ) {
        use crate::app::event::WindowRequestOrigin::Agent;
        if matches!(origin, Agent) {
            self.awaiting_os_focus.insert(id);
        } else {
            self.awaiting_os_focus.remove(&id);
        }
        self.focused_view_id = crate::app::startup::window_lifecycle::focus_after_register(
            self.focused_view_id,
            id,
            origin,
        );
    }

    /// 창 `id`가 OS 포커스를 받았다.
    pub(crate) fn note_os_focus(&mut self, id: WindowId) {
        self.awaiting_os_focus.remove(&id);
    }

    /// 닫힌 창 `id`의 기록을 지운다. OS가 그 ID를 다시 쓸 수 있다.
    pub(crate) fn forget_closed_window(&mut self, id: WindowId) {
        self.awaiting_os_focus.remove(&id);
    }

    /// 조회 응답의 `focused`. 요청 대상인 창이면 앱이 뒤로 가도 참이고, 에이전트가 연 창은 OS 포커스를 받은 적이
    /// 있어야 참이다.
    pub(crate) fn reports_focus(&self, id: WindowId) -> bool {
        self.focused_view_id == Some(id) && !self.awaiting_os_focus.contains(&id)
    }

    /// Check if a modal is active.
    pub fn is_modal_active(&self) -> bool {
        self.active_modal.is_some()
    }

    /// debug IPC와 Linux 종료 창 시험만 종류까지 읽는다. 다른 호출부는 `active_modal_id`를 사용한다.
    #[cfg(any(debug_assertions, all(test, target_os = "linux")))]
    pub(crate) fn active_modal(&self) -> Option<ActiveModal> {
        self.active_modal
    }

    pub(crate) fn active_modal_id(&self) -> Option<WindowId> {
        self.active_modal.map(|m| m.id)
    }

    pub(crate) fn set_active_modal(&mut self, id: WindowId, kind: ModalKind) {
        self.active_modal = Some(ActiveModal { id, kind });
        self.note_modal_to_webviews(true);
    }

    pub(crate) fn take_active_modal(&mut self) -> Option<ActiveModal> {
        self.note_modal_to_webviews(false);
        self.active_modal.take()
    }

    /// native WebView 콜백은 host 큐보다 먼저 편집 키를 실행하므로 모달 상태를 바로 알린다.
    fn note_modal_to_webviews(&mut self, open: bool) {
        for view in self.views.values_mut() {
            if let Some(main) = view.as_main_mut() {
                main.webview_key_bridge.set_modal_open(open);
            }
        }
    }
}
