//! 메뉴 시험이 함께 쓰는 창 하나. 사건은 창처럼 보류 검사(`EditKeyState::hold_front`) → 포커스 정규화 → 끊기·키 판정·
//! egui 게이트(`WindowInput`) 순서로 밟고, 패스는 제품 패스와 같은 순서 함수(`run_input_pass`)로 돈다. 창처럼 다음
//! 패스를 요청한 때에만 더 그린다.

use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Vec2};
use tasty_type_geometry::length::PhysicalPx;
use tasty_utils::local_path::LocalPathExt as _;

use crate::adapters::ui::input::edit_key::LineItem;
use crate::adapters::ui::input::key_route::KeyReceiver;
use crate::adapters::ui::input::shortcuts::{focused_explorer_surface_id, move_list_cursor};
use crate::adapters::ui::popup::key_input::window_input_test_support::{PassHook, WindowInput};
use crate::adapters::ui::{menus::fallback_menu, menus::tools_menu};
use crate::gfx::gpu::edit_keys::{EditKeyOwner, EditKeyState, HeldEvent, LineEntry};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::intent::{DispatchedIntent, OpenRequest, UiIntent};
use crate::platform::native_menu::MenuItem;
use crate::plugin::manifest::ToolAction;
use crate::plugin::tool_registry::ToolItem;
use crate::state::RequestContext;
use tasty_ipc::stream::StructuralOp;
use tasty_model::popup_kind::PopupScope;

pub(in super::super) const SCREEN: Vec2 = egui::vec2(1280.0, 800.0);
/// 메뉴를 여는 자리.
pub(in super::super) const AT: Pos2 = egui::pos2(100.0, 60.0);
pub(in super::super) const PLUGIN: &str = "com.example.tools";
/// 팝업보다 먼저 그리는 두 위젯과 나중에 그리는 위젯. 창의 버튼처럼 egui 포커스를 받을 수 있다.
pub(in super::super) const BEHIND: [&str; 2] = ["menu_test_behind_one", "menu_test_behind_two"];
pub(in super::super) const AFTER: &str = "menu_test_after";
const WIDGET: Vec2 = egui::vec2(20.0, 20.0);
/// 탐색기 창의 탐색기 surface와 그 pane.
const EXPLORER: u32 = 101;
const EXPLORER_PANE: u32 = 10;
/// [`Window::two_panes`]의 왼쪽과 오른쪽에 보이는 surface.
pub(in super::super) const PANE_SURFACES: [u32; 2] = [101, 201];
const WORKSPACE: u32 = 1;
/// 탐색기가 보이는 파일.
pub(in super::super) const FILES: [&str; 3] = ["apple.txt", "banana.txt", "cherry.txt"];
const FADE_IN_PASSES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) enum Kind {
    Tools,
    Fallback,
}

pub(in super::super) const KINDS: [Kind; 2] = [Kind::Tools, Kind::Fallback];

impl Kind {
    fn popup(self) -> &'static str {
        match self {
            Self::Tools => "tools_menu",
            Self::Fallback => fallback_menu::ID,
        }
    }
}

/// 창 입구에 온 사건.
#[derive(Clone, Debug)]
pub(in super::super) enum Ev {
    Key(Key, Modifiers),
    /// 수식키 없는 글자 키. 창처럼 키 사건과 글자 사건이 함께 온다.
    Char(char),
    Escape,
    /// 누르고 있어 되풀이된 Esc.
    EscapeRepeat,
    EscapeUp,
    Press(Pos2),
    Release(Pos2),
}

impl HeldEvent for Ev {
    fn press(&self) -> Option<(&winit::keyboard::Key, winit::keyboard::PhysicalKey)> {
        None
    }
    fn queues_behind_hold(&self) -> bool {
        true
    }
    fn is_pointer(&self) -> bool {
        matches!(self, Self::Press(_) | Self::Release(_))
    }
    fn is_key(&self) -> bool {
        matches!(
            self,
            Self::Key(..) | Self::Char(_) | Self::Escape | Self::EscapeRepeat | Self::EscapeUp
        )
    }
    fn interrupts_await(&self) -> bool {
        matches!(self, Self::Press(_))
    }
}

impl LineEntry<Ev> for Ev {
    fn line_item(&self, at: std::time::Instant) -> LineItem<Ev> {
        LineItem::Event(self.clone(), at)
    }
}

pub(in super::super) fn key(key: Key) -> Ev {
    Ev::Key(key, Modifiers::NONE)
}

pub(in super::super) const BACK_TAB: Ev = Ev::Key(Key::Tab, Modifiers::SHIFT);

/// 이름이 `label`인 도구. 실행하면 그 이름으로 사건을 남긴다.
pub(in super::super) fn tool(label: &str) -> ToolItem {
    let action = ToolAction::Event {
        event_key: format!("{PLUGIN}.run"),
    };
    let mut item = tools_menu::command_item(PLUGIN, label, action);
    item.label_i18n_key = label.into();
    item
}

pub(in super::super) struct Window {
    pub(in super::super) state: RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    pub(in super::super) ctx: egui::Context,
    pub(in super::super) input: WindowInput,
    line: EditKeyState<Ev>,
    /// 창의 크기.
    pub(in super::super) screen: Vec2,
    /// 다음 패스를 그릴 이유가 있는지.
    dirty: bool,
    pub(in super::super) shapes: Vec<egui::Shape>,
    /// 클릭된 창 위젯의 이름.
    pub(in super::super) clicked: Vec<&'static str>,
    /// egui로 가지 않은 키와 창이 정한 수신자. 탐색기의 이동 키와 열기 키는 창의 명령이 처리하고 여기서도 실행한다.
    pub(in super::super) commands: Vec<String>,
    /// 탐색기의 열기 키가 연 것.
    pub(in super::super) opened: Vec<String>,
    /// 패스마다 끝난 뒤의 egui 포커스.
    pub(in super::super) focus_log: Vec<Option<Id>>,
    /// egui가 패스마다 안에서 한 번 더 그리게 한다.
    pub(in super::super) rerun: bool,
    explorer: bool,
    /// 우클릭 메뉴의 라벨. 고른 항목의 이름을 되찾는다.
    labels: Vec<String>,
    /// 생성 중인 탭의 초안이 살아 있는 동안 붙드는 창의 표지.
    draft_view: std::sync::Arc<()>,
}

impl Window {
    /// 플러그인 도구 `tools`가 있는 창. 팝업은 열리지 않았다.
    pub(in super::super) fn new(tools: &[&str]) -> Self {
        Self::with_scene(crate::state::tests::test_state(), false, tools)
    }

    fn with_scene(
        (state, session): (
            RequestContext,
            crate::runtime::engine::engine_session::EngineSession,
        ),
        explorer: bool,
        tools: &[&str],
    ) -> Self {
        crate::i18n::init("en");
        let mut window = Self {
            state,
            session,
            ctx: tasty_egui_theme::new_context(),
            input: WindowInput::default(),
            line: EditKeyState::default(),
            screen: SCREEN,
            dirty: true,
            shapes: Vec::new(),
            clicked: Vec::new(),
            commands: Vec::new(),
            opened: Vec::new(),
            focus_log: Vec::new(),
            rerun: false,
            explorer,
            labels: Vec::new(),
            draft_view: std::sync::Arc::default(),
        };
        window.set_tools(tools);
        window.pass();
        window
    }

    /// 포커스 surface가 `dir`의 [`FILES`]를 그리드로 보이는 탐색기인 창. 그리드에서는 좌우 화살표도 고른 항목을 옮긴다.
    pub(in super::super) fn explorer(dir: &std::path::Path, tools: &[&str]) -> Self {
        use tasty_core::DomainEvent as E;
        for name in FILES {
            std::fs::write(dir.join_local(name), b"").expect("a file in the folder");
        }
        let events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: WORKSPACE,
                name: "workspace".into(),
                category: 0,
                index: 0,
                pane: EXPLORER_PANE,
            },
            E::TabCreated {
                id: EXPLORER,
                pane: EXPLORER_PANE,
                index: 0,
                name: "explorer".into(),
                surface: tasty_core::SurfaceSpec {
                    id: EXPLORER,
                    kind: "explorer".into(),
                    data: None,
                },
            },
        ];
        let (state, mut session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        session.install_surface_object(
            EXPLORER,
            Box::new(tasty_model::ExplorerPanel::new_with_mode(
                EXPLORER,
                dir.into(),
                tasty_model::ExplorerViewMode::Grid,
            )),
        );
        let mut window = Self::with_scene((state, session), true, tools);
        // 첫 조회가 낸 폴더 읽기를 이 스레드에서 끝내고, 둘째 조회가 그 결과를 받는다.
        for _ in 0..2 {
            crate::app::files::local_reads::LocalReads::run_inline(|requests| {
                window.state.explorer_views.poll_local_reads(requests);
            });
        }
        window.passes(2);
        assert_eq!(window.view().shown_entries().len(), FILES.len());
        window
    }

    fn view(&self) -> &crate::explorer_ui::view::ExplorerView {
        self.state
            .explorer_views
            .get(EXPLORER)
            .expect("the explorer is drawn")
    }

    /// 탐색기의 Find를 열어 그 입력칸에 포커스를 둔다.
    pub(in super::super) fn open_find(&mut self) {
        self.state
            .explorer_views
            .get_mut(EXPLORER)
            .expect("the explorer is drawn")
            .open_find();
        self.passes(3);
        assert_eq!(self.focused(), self.view().find_field_id());
    }

    /// 탐색기에서 `name` 파일을 고른다.
    pub(in super::super) fn select_file(&mut self, name: &str) {
        let entries = self.view().shown_entries();
        let path = entries
            .iter()
            .find(|entry| entry.name == name)
            .expect("the file is shown")
            .path
            .clone();
        self.state
            .explorer_views
            .get_mut(EXPLORER)
            .expect("the explorer is drawn")
            .select_only(&path);
    }

    /// 탐색기에서 고른 파일의 이름. 상위 폴더 줄이면 `..`이다.
    pub(in super::super) fn selected_file(&self) -> Option<&'static str> {
        if self.view().selected.parent {
            return Some("..");
        }
        let path = self.view().selected_paths_text()?;
        FILES.into_iter().find(|name| path.ends_with(name))
    }

    /// 열린 Find의 검색어와 입력칸의 커서.
    pub(in super::super) fn find_text(&self) -> Option<(String, Option<usize>)> {
        let query = self.view().find.as_ref()?.query().to_owned();
        let caret = self
            .view()
            .find_field_id()
            .and_then(|id| egui::text_edit::TextEditState::load(&self.ctx, id))
            .and_then(|text| text.cursor.char_range())
            .map(|range| range.primary.index.0);
        Some((query, caret))
    }

    /// 플러그인 도구 목록을 이 순서로 바꾼다.
    pub(in super::super) fn set_tools(&mut self, tools: &[&str]) {
        let items = tools
            .iter()
            .enumerate()
            .map(|(i, label)| ToolItem {
                order_hint: i as i32,
                ..tool(label)
            })
            .collect();
        self.state.tool_registry.set_plugin_items(items);
        self.dirty = true;
    }

    /// 메뉴를 연다. 그리지는 않는다. 우클릭 메뉴의 항목은 도구 메뉴가 그릴 라벨과 같다.
    pub(in super::super) fn open(&mut self, kind: Kind) {
        self.open_at(kind, AT);
    }

    pub(in super::super) fn open_at(&mut self, kind: Kind, at: Pos2) {
        let request = match kind {
            Kind::Tools => OpenRequest::new("tools_menu", PopupScope::Window).at(at),
            Kind::Fallback => {
                let mut labels: Vec<String> = Vec::new();
                let mut item = |label: &str| {
                    labels.push(label.to_owned());
                    MenuItem::new(labels.len() as u32, label)
                };
                let mut items: Vec<MenuItem> = tools_menu::builtin_labels()
                    .iter()
                    .map(|(label, tools)| match tools.as_slice() {
                        [] => item(label),
                        tools => MenuItem::submenu(label, tools.iter().map(|t| item(t)).collect()),
                    })
                    .collect();
                let plugins = self.state.tool_registry.visible_items();
                if !plugins.is_empty() {
                    items.push(MenuItem::separator());
                }
                items.extend(plugins.iter().map(|tool| item(&tool.label_i18n_key)));
                self.labels = labels;
                return self.open_items(&items, at);
            }
        };
        self.open_popup(&request.focused());
    }

    /// `items`의 우클릭 메뉴를 연다. 그리지는 않는다.
    pub(in super::super) fn open_items(&mut self, items: &[MenuItem], at: Pos2) {
        let (menu, pos) = fallback_menu::Menu::new(&self.ctx, items, at);
        self.state.dialogs.fallback_menu = Some(menu);
        let request = OpenRequest::new(fallback_menu::ID, PopupScope::Window).at(pos);
        self.open_popup(&request.focused());
    }

    /// 메뉴를 열고 다 나타날 때까지 그린다. 나타나는 동안에는 색이 옅다.
    pub(in super::super) fn opened(kind: Kind, tools: &[&str]) -> Self {
        let mut window = Self::new(tools);
        window.open(kind);
        window.passes(FADE_IN_PASSES);
        window
    }

    /// 사용자의 열기 요청으로 팝업을 연다. 그리지는 않는다.
    pub(in super::super) fn open_popup(&mut self, request: &OpenRequest) {
        self.intent(UiIntent::OpenPopup(request.clone()).from_user_shortcut("test"));
        assert!(self.state.popups.is_open(request.id), "the popup opens");
    }

    /// 다른 경로(IPC 등)의 요청으로 메뉴를 닫는다. 그리지는 않는다.
    pub(in super::super) fn close_from_outside(&mut self, kind: Kind) {
        self.intent(UiIntent::ClosePopup { id: kind.popup() }.from_agent_ipc());
        assert!(!self.menu_open(kind));
    }

    fn intent(&mut self, intent: DispatchedIntent) {
        let mut engine = self.session.borrow_mut();
        crate::intent::popup::handle(&mut self.state, &mut engine, &intent);
        self.dirty = true;
    }

    /// 만들지 못한 새 탭의 안내를 띄우고 그 닫기 버튼에 egui 포커스를 둔다. 버튼의 위젯 id를 돌려준다. 안내는 팝업보다
    /// 나중에 그린다.
    pub(in super::super) fn focus_failed_draft_button(&mut self) -> Id {
        let draft = {
            let engine = self.session.borrow_mut();
            let read = engine.read();
            let anchor = self.state.focused_surface_id(&read).expect("a surface");
            let op = StructuralOp::NewTab {
                anchor_surface_id: anchor,
                surface_kind: "terminal".into(),
                params: serde_json::json!({}),
                inherit_cwd: None,
            };
            let pending = &mut self.state.attach_pending;
            let draft = pending
                .begin_local(
                    &read,
                    &self.state.navigation,
                    &op,
                    std::sync::Arc::downgrade(&self.draft_view),
                    std::time::Instant::now(),
                    false,
                )
                .expect("a draft of the tab");
            pending.settle_local(draft, None, true);
            draft
        };
        self.passes(3);
        let at = self.row_center(crate::i18n::t("attach.pending.dismiss_error"));
        let layer = egui::LayerId::new(egui::Order::Middle, Id::unique(("attach_draft", draft.0)));
        self.focus_widget(layer, at)
    }

    /// `layer`에서 `at`에 있는 위젯에 egui 포커스를 둔다. 위젯 id를 돌려준다.
    pub(in super::super) fn focus_widget(&mut self, layer: egui::LayerId, at: Pos2) -> Id {
        let widget = self
            .ctx
            .viewport(|v| {
                v.prev_pass
                    .widgets
                    .get_layer(layer)
                    .filter(|w| w.sense.is_focusable() && w.rect.contains(at))
                    .last()
                    .map(|w| w.id)
            })
            .expect("a focusable widget is drawn there");
        self.ctx.memory_mut(|m| m.request_focus(widget));
        self.passes(2);
        widget
    }

    /// 원격 크기 맞춤 실패 배너를 띄우고 그 다시 시도 버튼에 egui 포커스를 둔다. 배너는 팝업보다 나중에 그린다.
    pub(in super::super) fn focus_size_sync_retry(&mut self) -> Id {
        self.show_size_sync_failure(&[EXPLORER]);
        let at = self.row_center(crate::i18n::t("remote.size_sync.retry"));
        self.focus_widget(Self::banner_layer(), at)
    }

    /// `surfaces`의 원격 크기 맞춤 실패 배너를 띄운다. 목록이 바뀌면 배너도 새 인스턴스로 바뀐다.
    pub(in super::super) fn show_size_sync_failure(&mut self, surfaces: &[u32]) {
        self.show_size_sync(surfaces, false);
    }

    /// 다시 시도 응답을 기다리는지(`retrying`)까지 정해 크기 맞춤 실패 배너를 띄운다.
    pub(in super::super) fn show_size_sync(&mut self, surfaces: &[u32], retrying: bool) {
        use crate::adapters::ui::notices::attach_size_sync::SizeSyncFailure;
        let failure = SizeSyncFailure {
            origin: tasty_model::banner_kind::BannerOrigin::User,
            surfaces: surfaces.to_vec(),
            retrying,
        };
        self.state
            .attach_size_syncs
            .replace(std::iter::once((WORKSPACE, failure)).collect());
        self.passes(3);
    }

    /// 하나만 뜬 크기 맞춤 실패 배너의 × 버튼. 배너의 버튼 중 가장 오른쪽이다.
    pub(in super::super) fn size_sync_close(&self) -> Rect {
        self.ctx
            .viewport(|v| {
                v.prev_pass
                    .widgets
                    .get_layer(Self::banner_layer())
                    .filter(|w| w.sense.is_focusable())
                    .map(|w| w.rect)
                    .max_by(|a, b| a.right().total_cmp(&b.right()))
            })
            .expect("the banner has buttons")
    }

    /// 배너의 크기 맞춤을 다시 시도한 횟수. 세면 비운다.
    pub(in super::super) fn take_size_sync_retries(&mut self) -> usize {
        use crate::intent::AttachSizeSyncAction;
        self.take_size_sync_actions(|action| matches!(action, AttachSizeSyncAction::Retry { .. }))
    }

    /// 크기 맞춤 실패 배너를 닫은 횟수. 세면 비운다.
    pub(in super::super) fn take_size_sync_dismissals(&mut self) -> usize {
        use crate::intent::AttachSizeSyncAction;
        self.take_size_sync_actions(|action| matches!(action, AttachSizeSyncAction::Dismiss { .. }))
    }

    fn take_size_sync_actions(
        &mut self,
        wanted: impl Fn(&crate::intent::AttachSizeSyncAction) -> bool,
    ) -> usize {
        use crate::intent::Intent;
        let intents = self.state.take_pending_intents();
        intents
            .iter()
            .filter(|intent| matches!(&intent.body, Intent::AttachSizeSync(a) if wanted(a)))
            .count()
    }

    /// `surface`의 터미널이 탭 제목을 보낸 것으로 둔다.
    pub(in super::super) fn set_terminal_title(&mut self, surface: u32, title: &str) {
        let engine = self.session.borrow_mut();
        let titles = engine.live.surface_titles.entry(surface).or_default();
        titles.osc_title = Some(title.into());
        self.dirty = true;
    }

    /// `surface`의 전경 프로그램 이름을 정한다. 이름을 알면 더보기 메뉴의 두 행을 고를 수 있다.
    pub(in super::super) fn set_foreground_name(&mut self, surface: u32, name: &str) {
        let engine = self.session.borrow_mut();
        engine.live.foreground_names.insert(surface, name.into());
    }

    /// 좌우로 나뉜 두 pane에 터미널이 하나씩 보이는 창. 보이는 surface는 [`PANE_SURFACES`]다.
    pub(in super::super) fn two_panes(tools: &[&str]) -> Self {
        Self::with_scene(crate::state::tests::two_pane_fixture(), false, tools)
    }

    /// 탐색기에 마우스 캡처 배너를 띄우고 ⋯ 버튼에 egui 포커스를 둔다.
    pub(in super::super) fn focus_banner_more_button(&mut self) -> Id {
        self.show_mouse_capture_banner(EXPLORER);
        self.focus_more_button_of(EXPLORER)
    }

    pub(in super::super) fn show_mouse_capture_banner(&mut self, surface: u32) {
        use crate::adapters::ui::notices::banner::{BannerScope, BannerState, defs};
        self.state.banners.push(BannerState::persistent(
            defs::BANNER_MOUSE_CAPTURE,
            BannerScope::Surface(surface),
        ));
        self.passes(2);
    }

    /// `surface`의 배너를 닫는다. 그리지는 않는다.
    pub(in super::super) fn close_banner(&mut self, surface: u32) {
        use crate::adapters::ui::notices::banner::BannerScope;
        let closed = self
            .state
            .banners
            .close_shown(&BannerScope::Surface(surface));
        assert!(closed.is_some(), "a banner is shown on {surface}");
        self.dirty = true;
    }

    /// 배너가 보이는 surface들. 같은 우선순위에서는 이 순서로 그린다.
    pub(in super::super) fn banner_surfaces(&self) -> Vec<u32> {
        use crate::adapters::ui::notices::banner::BannerScope;
        self.state
            .banners
            .shown_banners()
            .filter_map(|banner| match banner.scope {
                BannerScope::Surface(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// `surface`에 그린 마우스 캡처 배너의 카드.
    pub(in super::super) fn banner_card(&self, surface: u32) -> Rect {
        use crate::adapters::ui::notices::banner::{BannerKey, BannerScope, defs};
        self.state
            .banners
            .card_rect(
                &BannerScope::Surface(surface),
                &BannerKey::Host(defs::BANNER_MOUSE_CAPTURE),
            )
            .expect("the banner is drawn")
    }

    /// `surface`의 마우스 캡처 배너에 포인터를 올려 ⋯ 버튼에 egui 포커스를 둔다.
    pub(in super::super) fn focus_more_button_of(&mut self, surface: u32) -> Id {
        self.point(self.banner_card(surface).center());
        self.passes(2);
        self.focus_widget(Self::banner_layer(), self.more_button_at(surface))
    }

    /// `surface`의 마우스 캡처 배너에서 ⋯ 버튼이 있는 자리.
    pub(in super::super) fn more_button_at(&self, surface: u32) -> Pos2 {
        let card = self.banner_card(surface);
        let th = crate::theme::theme();
        let close = card.right() - th.spacing_sm.value();
        let more = close - th.banner_more_reserve().value() * 0.75;
        let top = card.top() + th.banner_padding_y().value() + 12.0;
        egui::pos2(more, top)
    }

    pub(in super::super) fn banner_layer() -> egui::LayerId {
        egui::LayerId::new(egui::Order::Foreground, Id::unique("banner_layer"))
    }

    /// 배너의 더보기 메뉴가 열려 있는지.
    pub(in super::super) fn more_menu_open(&self) -> bool {
        use crate::adapters::ui::menus::mouse_capture_menu::MOUSE_CAPTURE_BANNER_MENU_POPUP_ID;
        self.state
            .popups
            .is_open(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID)
    }

    /// 그리기가 낸 요청을 창처럼 패스 뒤에 처리한다.
    pub(in super::super) fn run_intents(&mut self) {
        for intent in self.state.take_pending_intents() {
            self.intent(intent);
        }
    }

    /// 만들지 못한 새 탭의 안내가 남아 있는지.
    pub(in super::super) fn failed_draft_shown(&self) -> bool {
        self.state
            .attach_pending
            .entries
            .iter()
            .any(|entry| entry.failed)
    }

    pub(in super::super) fn menu_open(&self, kind: Kind) -> bool {
        self.state.popups.is_open(kind.popup())
    }

    /// 열린 메뉴 팝업.
    pub(in super::super) fn popup(&self, kind: Kind) -> &crate::adapters::ui::popup::PopupState {
        self.state
            .popups
            .entries_of(kind.popup())
            .find(|popup| popup.open)
            .expect("the menu is open")
    }

    /// 펼친 하위 상자. 테두리를 포함하고 얕은 상자부터다.
    pub(in super::super) fn submenus(&self, kind: Kind) -> Vec<Rect> {
        let popup = self.popup(kind);
        crate::adapters::ui::popup::menu_boxes::boxes(&self.ctx, popup.instance)
            .into_iter()
            .map(|(_, rect)| rect)
            .collect()
    }

    /// 팝업에 묶이지 않은 키가 egui 포커스 위젯에 간다.
    pub(in super::super) fn press_focused(&mut self, key: Key) {
        self.input.queue_mut().push(Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        self.dirty = true;
    }

    /// 누르고 있던 키를 뗀다. 떼지 않고 다시 누르면 egui가 되풀이로 본다.
    pub(in super::super) fn release(&mut self, key: Key) {
        self.input.queue_mut().push(Event::Key {
            key,
            physical_key: Some(key),
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        self.settle();
    }

    /// 창 입구에 온 사건 하나.
    pub(in super::super) fn enter(&mut self, ev: Ev) {
        self.dirty = true;
        let handed = self.state.popups.has_undrawn_handed_escape();
        if self.line.hold_front(
            &ev,
            EditKeyOwner::Window,
            self.input.queue_mut(),
            handed,
            std::time::Instant::now(),
        ) {
            return;
        }
        let engine = self.session.borrow_mut();
        let read = engine.read();
        if ev.is_key() {
            self.state.normalize_focus(&read);
        }
        let egui_surface =
            crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(&self.state, &read);
        let press = |key, modifiers| Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        match ev {
            Ev::Key(key, modifiers) => {
                let events = vec![press(key, modifiers)];
                let fed = self
                    .input
                    .key_events(&mut self.state, &read, egui_surface, events);
                if fed.is_none() {
                    use crate::adapters::ui::input::key_nodes::KeyDecision;
                    let receiver = match self.input.last_decision() {
                        KeyDecision::Path(routed) => Some(routed.receiver),
                        KeyDecision::Current => None,
                    };
                    self.commands.push(format!("{key:?} {receiver:?}"));
                    if matches!(receiver, Some(KeyReceiver::Shortcut { .. }))
                        && let Some(sid) = focused_explorer_surface_id(&self.state, &read)
                    {
                        let bindings = &read.settings.keybindings;
                        let matches = |id: &str| {
                            bindings.get_bindings(id).is_some_and(|bound| {
                                tasty_key_match::binding_matches_egui(bound, key, modifiers, false)
                            })
                        };
                        if matches("explorer_open") {
                            let actions = self
                                .state
                                .explorer_views
                                .get(sid)
                                .expect("the explorer is drawn")
                                .open_selected_actions();
                            self.opened
                                .extend(actions.iter().map(|action| format!("{action:?}")));
                        } else {
                            move_list_cursor(&mut self.state, sid, matches);
                        }
                    }
                }
            }
            Ev::Char(c) => {
                let key = Key::from_name(&c.to_uppercase().to_string()).expect("a letter key");
                let events = vec![press(key, Modifiers::NONE), Event::Text(c.into())];
                self.input
                    .key_events(&mut self.state, &read, egui_surface, events);
            }
            Ev::Escape => {
                self.input.escape(&self.ctx, &mut self.state, &read, true);
            }
            Ev::EscapeRepeat => {
                self.input.escape_repeat(&self.ctx, &mut self.state, &read);
            }
            Ev::EscapeUp => {
                self.input.escape(&self.ctx, &mut self.state, &read, false);
            }
            Ev::Press(pos) => self.input.press(&mut self.state, &read, pos),
            Ev::Release(pos) => self.input.queue_mut().push(Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }),
        }
    }

    /// 패스 하나. 풀린 줄은 창 입구로 다시 온다.
    pub(in super::super) fn pass(&mut self) {
        let screen = self.screen;
        let clicked = std::cell::RefCell::new(Vec::new());
        let widget = |ui: &egui::Ui, name: &'static str, right: f32| {
            let at = screen.to_pos2() - egui::vec2(right, WIDGET.y);
            let sense = egui::Sense::click();
            if ui
                .interact(Rect::from_min_size(at, WIDGET), Id::unique(name), sense)
                .clicked()
            {
                clicked.borrow_mut().push(name);
            }
        };
        let output = {
            let engine = self.session.borrow_mut();
            let read = engine.read();
            let line = &mut self.line;
            let mut rerun = self.rerun;
            self.state.refresh_frame_key_focus(&read);
            let terminal = crate::adapters::ui::chrome::bay::work_area(
                PhysicalPx(screen.x),
                PhysicalPx(screen.y),
                &self.state.bay_layout,
                crate::adapters::ui::titlebar::top_inset(1.0),
                crate::adapters::ui::chrome::status_bar::status_bar_bottom_inset(1.0),
                1.0,
            );
            let panes = if self.explorer {
                vec![(EXPLORER_PANE, terminal)]
            } else {
                Vec::new()
            };
            self.state.press_snapshot = None;
            self.input
                .run_pass(
                    &mut self.state,
                    &self.ctx,
                    Rect::from_min_size(Pos2::ZERO, screen),
                    &mut HeldPastes::default(),
                    &mut |hook| {
                        if let PassHook::Taken(_, events) = hook {
                            line.input_taken(events);
                        }
                    },
                    |ctx, state| {
                        if std::mem::take(&mut rerun) {
                            ctx.request_discard("the pass is drawn twice");
                        }
                        // 창처럼 팝업이 받는 키는 팝업보다 먼저 그리는 화면에 보이지 않는다.
                        let take = state.surfaces_take_keys();
                        crate::adapters::ui::popup::key_input::body_keys::with_body_keys(
                            ctx,
                            take,
                            || {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                        root_ui,
                                        |ui| {
                                            widget(ui, BEHIND[0], WIDGET.x);
                                            widget(ui, BEHIND[1], WIDGET.x * 3.0);
                                        },
                                    )
                                });
                                crate::adapters::ui::draw_egui_panels(
                                    ctx, state, &read, &panes, 1.0,
                                );
                            },
                        );
                        crate::adapters::ui::draw_popups(ctx, state, &read, &panes, terminal, 1.0);
                        crate::adapters::ui::notices::attach_loading::draw(
                            ctx,
                            state,
                            &read,
                            terminal,
                            1.0,
                            Default::default(),
                        );
                        egui::Area::new(Id::unique("menu_test_after_area"))
                            .fixed_pos(Pos2::ZERO)
                            .show(ctx, |ui| widget(ui, AFTER, WIDGET.x * 5.0));
                    },
                )
                .1
        };
        self.dirty = self.ctx.has_requested_repaint();
        self.clicked.extend(clicked.into_inner());
        self.focus_log.push(self.focused());
        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            flat(&clipped.shape, &mut shapes);
        }
        self.shapes = shapes;
        drop(self.line.after_pass(output.platform_output, &self.ctx));
        if let Some(release) = self.line.take_release(EditKeyOwner::Window) {
            for item in release.split().1 {
                if let Some(ev) = item.event().cloned() {
                    self.enter(ev);
                }
            }
        }
    }

    pub(in super::super) fn passes(&mut self, count: usize) {
        for _ in 0..count {
            self.pass();
        }
    }

    /// 다음 패스를 요청하는 동안 그린다. 그 뒤에 입력이 남아 있으면 그 입력은 다른 사건이 올 때까지 멈춘 것이다.
    pub(in super::super) fn settle(&mut self) {
        for _ in 0..32 {
            if !self.dirty && self.input.is_empty() {
                break;
            }
            self.pass();
        }
        assert!(
            self.input.is_empty() && !self.line.busy(),
            "an event waits for a pass that nobody asked for"
        );
    }

    /// 그사이 그리지 않고 잇달아 온 사건들.
    pub(in super::super) fn run(&mut self, events: impl IntoIterator<Item = Ev>) {
        for ev in events {
            self.enter(ev);
        }
        self.settle();
    }

    /// 창이 OS 포커스를 잃는다. 그 뒤의 뗌은 오지 않는다.
    pub(in super::super) fn lose_focus(&mut self) {
        let releases = self.state.release_on_window_focus(false);
        self.input.queue_mut().extend(releases);
        self.dirty = true;
        self.settle();
    }

    /// 모달이 열린다. 모달이 열린 동안의 뗌은 오지 않는다.
    pub(in super::super) fn enter_modal(&mut self) {
        let releases = self.state.release_on_modal_entry();
        self.input.queue_mut().extend(releases);
        self.dirty = true;
        self.settle();
    }

    /// 키 포커스가 이 메뉴에 있는지.
    pub(in super::super) fn menu_has_keys(&self, kind: Kind) -> bool {
        self.state
            .popups
            .is_instance_focused(self.popup(kind).instance)
    }

    /// 디버그 IPC가 답하는 하위 메뉴의 열림. 그 답은 debug 빌드에만 있다.
    #[cfg(debug_assertions)]
    pub(in super::super) fn child_open(&self, kind: Kind) -> bool {
        let instances = self.state.popups.debug_instances(kind.popup());
        instances[0]["child_open"] == true
    }

    /// 패스 하나를 그리고, 그 패스에 실제로 그린 하위 상자(WebView 덮개 대상)를 얕은 상자부터 돌려준다. 프레임 끝의
    /// 레이어 순서도 창처럼 맞춘다.
    pub(in super::super) fn drawn_pass(&mut self) -> Vec<(egui::LayerId, Rect)> {
        use crate::state::pointer::webview_overlay::{TargetKind, begin_frame, end_frame};
        begin_frame(&self.ctx, &mut self.state.webview_overlay);
        self.pass();
        end_frame(&self.ctx, &mut self.state.webview_overlay);
        crate::adapters::ui::popup::order_drawn_popups(&self.ctx, &self.state);
        self.state
            .webview_overlay
            .targets
            .iter()
            .filter(|target| target.kind == TargetKind::Dropdown)
            .map(|target| (target.layer, target.rect))
            .collect()
    }

    /// 포인터를 옮긴다.
    pub(in super::super) fn point(&mut self, pos: Pos2) {
        self.input.queue_mut().push(Event::PointerMoved(pos));
        self.settle();
    }

    /// 그린 라벨과 그 자리. 위에서 아래 순서다.
    pub(in super::super) fn rows(&self) -> Vec<(String, Rect)> {
        rows(&self.shapes)
    }

    pub(in super::super) fn row_center(&self, label: &str) -> Pos2 {
        self.rows()
            .iter()
            .find(|(name, _)| name == label)
            .unwrap_or_else(|| panic!("{label} is drawn"))
            .1
            .center()
    }

    /// `surface-active`로 칠한 행의 라벨.
    pub(in super::super) fn active(&self) -> Option<String> {
        active(&self.shapes)
    }

    /// 그린 메뉴의 테두리를 포함한 바깥 상자.
    pub(in super::super) fn menu_box(&self) -> Rect {
        let th = crate::theme::theme();
        let edge = th.menu_border().to_egui();
        self.shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.stroke.color == edge && r.stroke_kind == egui::StrokeKind::Outside =>
                {
                    Some(r.rect.expand(r.stroke.width))
                }
                _ => None,
            })
            .expect("the menu edge is drawn")
    }

    pub(in super::super) fn focused(&self) -> Option<Id> {
        self.ctx.memory(|m| m.focused())
    }

    /// egui 포커스를 가진 위젯을 직전 패스에 그린 자리.
    pub(in super::super) fn focused_rect(&self) -> Option<Rect> {
        let id = self.focused()?;
        self.ctx
            .viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect))
    }

    /// 지금부터 [`Self::disturbed`]가 볼 기록을 시작한다.
    pub(in super::super) fn watch(&mut self) {
        self.clicked.clear();
        self.commands.clear();
        self.opened.clear();
        self.focus_log.clear();
    }

    /// `watch` 뒤에 창 위젯이 클릭됐거나 패스가 끝날 때의 포커스가 `focus`가 아니었으면 그 기록.
    pub(in super::super) fn disturbed(&self, focus: Option<Id>) -> Option<String> {
        let moved = self.focus_log.iter().any(|seen| *seen != focus);
        (moved || !self.clicked.is_empty())
            .then(|| format!("clicked {:?}, focus {:?}", self.clicked, self.focus_log))
    }

    /// 메뉴에서 고른 항목의 이름. 고른 순서다.
    pub(in super::super) fn chosen(&self, kind: Kind) -> Vec<String> {
        match kind {
            Kind::Tools => self
                .state
                .pending_tool_events
                .iter()
                .map(|(_, payload)| {
                    payload["tool_id"]
                        .as_str()
                        .and_then(|key| key.strip_prefix(&format!("{PLUGIN}/")))
                        .expect("a plugin tool")
                        .to_owned()
                })
                .collect(),
            Kind::Fallback => self
                .state
                .dialogs
                .fallback_menu
                .as_ref()
                .and_then(|menu| menu.choice)
                .map(|id| self.labels[id as usize - 1].clone())
                .into_iter()
                .collect(),
        }
    }
}

fn flat(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat(s, out)),
        other => out.push(other.clone()),
    }
}

fn rows(shapes: &[egui::Shape]) -> Vec<(String, Rect)> {
    let mut rows: Vec<_> = shapes
        .iter()
        .filter_map(|s| match s {
            // 시험 창에는 이미지 로더가 없어 egui가 아이콘 자리에 이 글자를 그린다.
            egui::Shape::Text(t) if t.galley.text() == "⚠\u{fe0f}" => None,
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

/// `surface-active`로 칠한 행의 라벨. 둘 이상이면 실패한다.
fn active(shapes: &[egui::Shape]) -> Option<String> {
    let fill = crate::theme::theme().surface_active().to_egui();
    let marked: Vec<Rect> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
            _ => None,
        })
        .collect();
    assert!(marked.len() <= 1, "more than one active row: {marked:?}");
    let marked = marked.first()?;
    rows(shapes)
        .into_iter()
        .find(|(_, rect)| marked.contains(rect.center()))
        .map(|(label, _)| label)
}

/// 하위 메뉴를 펼친 우클릭 메뉴 창.
pub(crate) struct OpenSubmenu {
    window: Window,
    /// 테두리를 포함한 본 상자와 하위 상자.
    pub(crate) menu: Rect,
    pub(crate) submenu: Rect,
}

impl OpenSubmenu {
    pub(crate) fn new() -> Self {
        let mut window = Window::new(&[]);
        let items = [
            MenuItem::submenu(
                crate::i18n::t("display_window.list_title"),
                vec![MenuItem::new(11, crate::i18n::t("display_window.new"))],
            ),
            MenuItem::new(1, crate::i18n::t("command_palette.tools_menu_item")),
        ];
        window.open_items(&items, AT);
        window.passes(FADE_IN_PASSES);
        window.run([key(Key::ArrowDown), key(Key::ArrowRight)]);
        window.pass();
        let border = crate::theme::theme().border_width.value();
        Self {
            menu: window.popup(Kind::Fallback).popup_rect().expand(border),
            submenu: window.submenus(Kind::Fallback)[0],
            window,
        }
    }

    /// 이 자리의 누름을 메뉴가 받는지.
    pub(crate) fn takes(&self, pos: Pos2) -> bool {
        self.window
            .popup(Kind::Fallback)
            .takes_pointer_at(&self.window.ctx, None, pos)
    }
}
