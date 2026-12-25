//! native WebView 키를 공통 정책으로 판정해 host 요청 큐에 넣는다. 실제 실행은 큐를 읽는 호출자가 맡는다.
//! 수식키 유무와 관계없이 바인딩된 조합을 가져간다(Tasty 단축키 우선). plugin·새로고침 조합은 페이지 예약 키와도 비교한다.
//! modifier 조합은 물리 US 배열 문자를 우선하고 물리 위치를 모르면 레이아웃 문자를 사용한다.
//! repeat는 [`WebViewKeySink::consumes_repeat`]로 다시 실행하지 않고 막을지만 정한다. Linux의 키 press는
//! repeat 표시가 없어 반복 이벤트도 일반 press로 전달한다.

use crate::adapters::ui::input::key_level::{KeyLevel, PathLevels};
use crate::plugin_bridge::key_dispatch::WebViewCommandBinding;
use crate::settings::KeybindingSettings;
use std::cell::RefCell;
use std::rc::Rc;
use tasty_plugin_manifest::CommandScope;

use winit::keyboard::{Key, ModifiersState, PhysicalKey};

/// 사용자 편집 바인딩이 native WebView에 실행할 엔진 편집 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebViewEditAction {
    Copy,
    Cut,
    Paste,
    SelectAll,
    /// 페이지 텍스트 편집의 실행 취소. Explorer 파일 이력과 별개다.
    Undo,
    Redo,
}

impl WebViewEditAction {
    pub const ALL: [WebViewEditAction; 6] = [
        Self::Copy,
        Self::Cut,
        Self::Paste,
        Self::SelectAll,
        Self::Undo,
        Self::Redo,
    ];

    /// 같은 동작의 `KeybindingSettings` 필드 ID.
    pub fn field_id(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Cut => "cut",
            Self::Paste => "paste",
            Self::SelectAll => "select_all",
            Self::Undo => "page_undo",
            Self::Redo => "page_redo",
        }
    }

    pub fn from_field_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.field_id() == id)
    }

    /// 바인딩에 있어도 Tasty가 실행하지 않고 엔진과 페이지 keydown에 그대로 두는 키. Tasty 단축키가 먼저 받는다는
    /// 원칙의 예외이며 Windows의 실행 취소·다시 실행 엔진 키(Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y)만 해당한다. 웹 앱이
    /// 실제 키 keydown으로 자기 실행 취소를 처리하게 둔다. 복사·잘라내기·붙여넣기·전체 선택은 엔진 키여도
    /// Tasty가 실행하고 키를 넘기지 않는다. Linux WebKitGTK는 이 임베딩에서 Ctrl+Z 계열을 스스로 실행하지
    /// 않으므로 Tasty가 받는다. macOS는 호스트 단축키 판정 후 응답자 체인으로 넘긴다.
    fn is_engine_default(self, key: &Key, mods: ModifiersState) -> bool {
        cfg!(windows) && matches!(self, Self::Undo | Self::Redo) && self.is_engine_key(key, mods)
    }

    /// 엔진이 바인딩과 관계없이 스스로 편집으로 처리할 수 있는 키. 입력을 막은 동안에는 바인딩에
    /// 없어도 페이지로 보내지 않는다. macOS는 표준 편집 조합을 확인한다.
    pub(super) fn is_engine_key(self, key: &Key, mods: ModifiersState) -> bool {
        if cfg!(target_os = "macos") {
            let Key::Character(ch) = key else {
                return false;
            };
            let expected = match self {
                Self::Copy => "c",
                Self::Cut => "x",
                Self::Paste => "v",
                Self::SelectAll => "a",
                Self::Undo | Self::Redo => "z",
            };
            let required = if self == Self::Redo {
                ModifiersState::SUPER | ModifiersState::SHIFT
            } else {
                ModifiersState::SUPER
            };
            return mods == required && ch.eq_ignore_ascii_case(expected);
        }
        let ctrl_only = mods == ModifiersState::CONTROL;
        let shift_only = mods == ModifiersState::SHIFT;
        let ch = |c: &str| matches!(key, Key::Character(k) if k.eq_ignore_ascii_case(c));
        let named = |n: winit::keyboard::NamedKey| matches!(key, Key::Named(k) if *k == n);
        use winit::keyboard::NamedKey::{Delete, Insert};
        match self {
            Self::Copy => ctrl_only && (ch("c") || named(Insert)),
            Self::Cut => (ctrl_only && ch("x")) || (shift_only && named(Delete)),
            Self::Paste => (ctrl_only && ch("v")) || (shift_only && named(Insert)),
            Self::SelectAll => ctrl_only && ch("a"),
            Self::Undo => ctrl_only && ch("z"),
            Self::Redo => {
                (mods == ModifiersState::CONTROL | ModifiersState::SHIFT && ch("z"))
                    || (ctrl_only && ch("y"))
            }
        }
    }
}

/// 편집 액션 바인딩과 별개로 엔진 키 표가 붙인 편집 키. 입력을 막은 동안에만 쓰며, 그 밖의 처리는
/// 엔진에 그대로 둔다. Chromium(WebView2)은 Ctrl+Shift+V 서식 없이 붙여넣기와 Windows의 Alt+Backspace
/// 실행 취소·Alt+Shift+Backspace 다시 실행을, WebKitGTK는 Ctrl+Shift+V 일반 텍스트 붙여넣기와 Ctrl+/ 전체 선택을 둔다.
fn is_engine_extra_edit_key(key: &Key, mods: ModifiersState) -> bool {
    if cfg!(target_os = "macos") {
        return false;
    }
    let ch = |c: &str| matches!(key, Key::Character(k) if k.eq_ignore_ascii_case(c));
    let backspace = matches!(key, Key::Named(winit::keyboard::NamedKey::Backspace));
    let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
    let alt_shift = ModifiersState::ALT | ModifiersState::SHIFT;
    (mods == ctrl_shift && ch("v"))
        || (cfg!(windows) && backspace && (mods == ModifiersState::ALT || mods == alt_shift))
        || (cfg!(target_os = "linux") && mods == ModifiersState::CONTROL && ch("/"))
}

/// 입력 시점에 각 범위에서 고른 첫 명령. 소유자가 있는 페이지는 그 플러그인의 명령만 받는다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReceivedCommands {
    #[cfg(any(target_os = "macos", windows, test))]
    pub(crate) edit: Option<super::edit_probe::Probe>,
    pub(crate) host: PathLevels,
    pub(crate) actions: crate::shortcuts::captured::HostCommands,
    pub(crate) surface: Option<(String, String)>,
    pub(crate) global: Option<(String, String)>,
}

pub(crate) enum ReceivedBinding<'a> {
    Plugin(CommandScope, &'a (String, String)),
    Host(KeyLevel),
}

impl ReceivedCommands {
    pub(crate) fn ordered(&self) -> impl Iterator<Item = ReceivedBinding<'_>> {
        PathLevels::all().toward_root().flat_map(|level| {
            let plugin = match level {
                KeyLevel::Surface => self
                    .surface
                    .as_ref()
                    .map(|c| ReceivedBinding::Plugin(CommandScope::Surface, c)),
                KeyLevel::Engine => self
                    .global
                    .as_ref()
                    .map(|c| ReceivedBinding::Plugin(CommandScope::Global, c)),
                _ => None,
            };
            plugin.into_iter().chain(
                self.host
                    .contains(level)
                    .then_some(ReceivedBinding::Host(level)),
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebViewKeyEvent {
    /// 창 bridge 안에서 가져간 순서대로 늘어나는 일련번호. 처리 결과를 키를 가져간 WebView의 사본에 짝짓는다.
    pub id: u64,
    /// 입력을 받은 surface. 큐를 처리할 때 대상이 남아 있는지 확인하는 데 쓴다.
    pub surface_id: u32,
    /// 물리 위치 폴백을 적용한 조회 키.
    pub key: Key,
    pub mods: ModifiersState,
    pub(crate) commands: ReceivedCommands,
}

fn shortcut_lookup_key(key: Key, physical: &PhysicalKey, mods: ModifiersState) -> Key {
    tasty_key_match::shortcut_lookup_key(&key, physical, mods)
}

#[derive(Debug, Clone, Default)]
pub struct ShortcutSources {
    /// 페이지 예약 액션을 호출자가 미리 제외한 host 조합.
    pub host: Vec<String>,
    /// 같은 의미의 plugin 조합을 제외할 페이지 예약 목록.
    pub page_reserved: Vec<String>,
    pub commands: Vec<WebViewCommandBinding>,
    /// 주소 띠가 있는 html 페이지에서만 host가 가져갈 조합(주소창 포커스).
    pub address: Vec<String>,
    /// 공통 새로고침 조합. 페이지 예약 조합과 같으면 가져가지 않는다.
    pub refresh: Vec<String>,
    /// 편집 액션별 사용자 조합. 엔진 기본 편집 키가 아닌 조합만 native 명령으로 실행한다.
    pub edit: Vec<(WebViewEditAction, Vec<String>)>,
}

/// 설정에서 만든 host 키 조합의 사본. 호출자가 변경 시 교체해야 한다.
#[derive(Debug, Clone, Default)]
pub struct HostShortcutPolicy {
    keybindings: Rc<KeybindingSettings>,
    address_keybindings: Rc<KeybindingSettings>,
    categories_enabled: bool,
    host: Vec<String>,
    commands: Vec<WebViewCommandBinding>,
    address: Vec<String>,
    edit: Vec<(WebViewEditAction, Vec<String>)>,
}

impl HostShortcutPolicy {
    #[cfg(test)]
    pub fn new(sources: ShortcutSources) -> Self {
        let mut kb = crate::adapters::ui::input::key_path::path_keybindings(
            &KeybindingSettings::default(),
            Some(PathLevels::empty()),
        );
        kb.toggle_left_sidebar = sources.host.clone();
        kb.refresh = sources.refresh.clone();
        kb.explorer_focus_address = sources.address.clone();
        Self::from_bindings(sources, kb, false)
    }

    pub(crate) fn from_bindings(
        sources: ShortcutSources,
        mut kb: KeybindingSettings,
        categories_enabled: bool,
    ) -> Self {
        let ShortcutSources {
            host,
            page_reserved,
            mut commands,
            address,
            refresh,
            edit,
        } = sources;
        // 수식키 없는 조합도 담는다. 웹 화면에서 동작할 수 없는 동작은 호출자가 미리 뺀다.
        fn push(combos: &mut Vec<String>, combo: String) {
            if !combo.is_empty() && !combos.contains(&combo) {
                combos.push(combo);
            }
        }
        // 표기 대소문자·modifier 순서가 달라도 같은 단축키이면 페이지 예약 조합으로 본다.
        let reserved = |combo: &str| {
            page_reserved
                .iter()
                .any(|r| tasty_key_match::bindings_equivalent(r, combo))
        };

        let mut host_only: Vec<String> = Vec::new();
        for combo in host {
            push(&mut host_only, combo);
        }
        // 페이지 예약 편집 조합이 먼저다. 같은 조합의 새로고침은 페이지에 남긴다.
        for combo in refresh {
            if !reserved(&combo) {
                push(&mut host_only, combo);
            }
        }

        for command in &mut commands {
            command.keys.retain(|combo| !reserved(combo));
        }
        commands.retain(|command| !command.keys.is_empty());
        kb.refresh.retain(|combo| !reserved(combo));
        let address_keybindings = Rc::new(kb.clone());
        kb.explorer_focus_address.clear();
        Self {
            keybindings: Rc::new(kb),
            address_keybindings,
            categories_enabled,
            host: host_only,
            commands,
            address,
            edit,
        }
    }

    #[cfg(test)]
    pub(crate) fn combos(&self) -> Vec<String> {
        let mut combos = self.host.clone();
        for command in self
            .commands
            .iter()
            .filter(|c| c.scope == CommandScope::Global)
        {
            for key in &command.keys {
                if !combos.contains(key) {
                    combos.push(key.clone());
                }
            }
        }
        combos
    }

    #[cfg(test)]
    pub fn claims(&self, key: &Key, mods: ModifiersState) -> bool {
        self.capture(key, mods, None, false).is_some()
    }

    pub(crate) fn capture(
        &self,
        key: &Key,
        mods: ModifiersState,
        owner: Option<&str>,
        address: bool,
    ) -> Option<ReceivedCommands> {
        if self.matches_edit_binding(key, mods) {
            return None;
        }
        let mut matched = ReceivedCommands::default();
        for command in &self.commands {
            if owner.is_some_and(|id| id != command.plugin_id) {
                continue;
            }
            let slot = match command.scope {
                CommandScope::Global => &mut matched.global,
                CommandScope::Surface if owner.is_some() => &mut matched.surface,
                CommandScope::Surface => continue,
            };
            if slot.is_none() && tasty_key_match::matches_any_binding(&command.keys, key, mods) {
                *slot = Some((command.plugin_id.clone(), command.command_id.clone()));
            }
        }
        let host = tasty_key_match::matches_any_binding(&self.host, key, mods);
        let address = address && self.claims_for_address(key, mods);
        if host || address {
            matched.actions = crate::shortcuts::captured::HostCommands::capture(
                if address {
                    &self.address_keybindings
                } else {
                    &self.keybindings
                },
                Default::default(),
                self.categories_enabled,
                key,
                mods,
            );
        }
        if host {
            matched.host = matched.actions.levels;
        }
        if address {
            matched.host = matched.host.with(KeyLevel::Surface);
        }
        (matched.host != PathLevels::empty()
            || matched.surface.is_some()
            || matched.global.is_some())
        .then_some(matched)
    }

    /// 엔진 기본 키까지 포함해 편집 바인딩에 걸리는지. 입력을 막은 동안 페이지로 보내지 않을 키다.
    pub fn matches_edit_binding(&self, key: &Key, mods: ModifiersState) -> bool {
        self.edit
            .iter()
            .any(|(_, combos)| tasty_key_match::matches_any_binding(combos, key, mods))
    }

    /// native 명령으로 실행할 편집 액션. 엔진이 같은 편집으로 처리하는 키는 None이다.
    pub fn edit_action(&self, key: &Key, mods: ModifiersState) -> Option<WebViewEditAction> {
        self.edit.iter().find_map(|(action, combos)| {
            (tasty_key_match::matches_any_binding(combos, key, mods)
                && !action.is_engine_default(key, mods))
            .then_some(*action)
        })
    }

    /// 주소 띠가 있는 html 페이지에서만 가져갈 조합인지.
    pub fn claims_for_address(&self, key: &Key, mods: ModifiersState) -> bool {
        tasty_key_match::matches_any_binding(&self.address, key, mods)
    }
}

/// native 콜백에서 동기 판정·포커스 관측을 전달하는 계약.
/// 구현과 callback은 같은 GUI 스레드에서 사용하며 Send/Sync를 요구하지 않는다.
pub trait WebViewKeySink {
    #[cfg(any(target_os = "macos", windows, test))]
    fn defer_edit(
        &self,
        surface_id: u32,
        action: WebViewEditAction,
        key: Key,
        mods: ModifiersState,
        document: Rc<std::cell::Cell<u64>>,
    ) -> u64;

    /// true이면 backend가 페이지 전달을 막는다. 큐 등록과 실제 액션 성공은 별개다.
    /// key는 레이아웃 문자, physical은 위치이며 알 수 없으면 Unidentified다. backend는 결과를 키에 짝짓기 위해
    /// [`Self::forward_key`]를 쓰고, 이 함수는 판정만 보는 시험에 쓴다.
    #[cfg(test)]
    fn capture_key(
        &self,
        surface_id: u32,
        key: Key,
        physical: PhysicalKey,
        mods: ModifiersState,
    ) -> bool {
        self.forward_key(surface_id, key, physical, mods).is_some()
    }

    /// [`Self::capture_key`]와 같고, 가져갔으면 host 큐 이벤트의 일련번호([`WebViewKeyEvent::id`])를 돌려준다.
    /// 처리 결과를 그 키에 짝지을 때 쓴다.
    fn forward_key(
        &self,
        surface_id: u32,
        key: Key,
        physical: PhysicalKey,
        mods: ModifiersState,
    ) -> Option<u64>;

    /// 사용자 편집 바인딩이면 그 액션을 돌려준다. backend는 키를 받은 WebView에 즉시 실행하고
    /// 페이지 전달을 막는다. 큐를 거치지 않으므로 닫히거나 교체된 WebView에는 실행되지 않는다.
    /// Windows 명령은 같은 WebView에 비동기로 전달된다. Linux는 키를 WebKit 입력 큐에 넘기고 web process 확장이
    /// 그 키를 입력 순서대로 받았다고 알린 뒤 실행한다. 그 사이 포커스·문서가 바뀌었거나 host 모달이 열렸거나
    /// 그 surface 가 키 쥘 곳이 아니게 되었거나 WebView를 버렸으면 실행하지 않는다. Copy·Cut은 그 시점에 범위 선택이 없으면 실행하지 않고 키를
    /// 막지 않으므로, 그 키는 엔진 기본 동작과 페이지 keydown으로 간다.
    fn edit_action(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> Option<WebViewEditAction>;

    /// host 모달이 열렸거나 키를 받은 surface 가 창의 키 쥘 곳이 아닌 동안 페이지에 보내지도 실행하지도 않을 편집
    /// 키인지. true이면 backend는 아무것도 실행하지 않고 페이지 전달을 막는다. [`Self::edit_action`]보다 먼저 묻는다.
    fn blocks_edit_key(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> bool;

    /// 자동 반복 key-down을 페이지·엔진에 보내지 않을지. 첫 누름이 막혔거나(입력 차단), 편집 명령으로
    /// 실행됐거나, host가 가져갔을 조합이면 true다. 반복에서는 아무것도 실행하거나 큐에 넣지 않는다.
    /// false이면 반복을 엔진·페이지에 그대로 둔다. Linux GDK press에는 repeat 표시가 없어 쓰지 않는다.
    /// Windows·macOS backend는 그 view 에서 그 물리 키의 열린 누름(그 자리의 판정이나 host 결과)이 있으면 그
    /// 결정을 먼저 따르고(`PressBook::native_open`, `key_hold`), 열린 누름이 없거나 그 사본이 없을 때만 이 판정을 쓴다.
    #[cfg(any(windows, target_os = "macos", test))]
    fn consumes_repeat(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> bool;

    /// 페이지 입구가 그 누름(`press`)의 사건을 일련번호 `id` 로 host 에 넘겼다(`PressBook::forward_bound`). `first` 는
    /// 그 누름의 첫 down 이다. Linux GTK 입구가 [`Self::forward_key`] 뒤에 부른다.
    #[cfg(any(target_os = "linux", test))]
    fn forward_bound(
        &self,
        id: u64,
        surface_id: u32,
        press: Option<super::press_book::PressId>,
        first: bool,
    );

    /// 페이지 입구가 결과를 기다리던 일련번호 `id` 의 사본을 상한에 밀려 버렸다(`PressBook::copy_evicted`). 첫 down
    /// 사본이면 그 누름을 버리고, host 는 그 번호를 처리하지 않는다.
    fn copy_evicted(&self, id: u64);

    /// Windows·macOS: 반복 표시 없는 key-down 을 그 자리에서 정했다(`pass` = 페이지로 넘김). 그 view 에서 그 물리 키의
    /// 새 누름이다(`PressBook::native_decided`).
    #[cfg(any(windows, target_os = "macos", test))]
    fn native_decided(&self, surface_id: u32, key: u64, pass: bool) -> super::press_book::PressId;

    /// Windows·macOS: 반복 표시 없는 key-down 을 host 가 일련번호 `id` 로 가져갔다. 결과를 기다리는 새 누름이다
    /// (`PressBook::native_forwarded`).
    #[cfg(any(windows, target_os = "macos", test))]
    fn native_forwarded(&self, id: u64, surface_id: u32, key: u64) -> super::press_book::PressId;

    /// Windows·macOS: 그 view 에서 그 물리 키의 열린 누름과 결정(`PressBook::native_open`). 반복 표시 있는 key-down 은
    /// 이 누름의 반복이다.
    #[cfg(any(windows, target_os = "macos", test))]
    fn native_open(
        &self,
        surface_id: u32,
        key: u64,
    ) -> Option<(super::press_book::PressId, super::press_book::Decision)>;

    /// Windows·macOS: 그 view 에서 그 물리 키의 key-up. 열린 누름을 닫고 그 누름과 결정을 돌려준다
    /// (`PressBook::native_released`).
    #[cfg(any(windows, target_os = "macos", test))]
    fn native_released(
        &self,
        surface_id: u32,
        key: u64,
    ) -> Option<(super::press_book::PressId, super::press_book::Decision)>;

    /// 그 WebView 의 실제 버튼 누름을 알린다(Linux `button-press-event`, macOS `mouseDown:`, Windows 버튼 메시지).
    /// 실제 모델 선택 변경은 host가 판단한다.
    fn note_press(&self, surface_id: u32);
    /// Native pointer position relative to this WebView, in platform units.
    fn context_menu(&self, surface_id: u32, x: f64, y: f64);

    /// 누름 없는 포커스 획득(Windows controller `GotFocus`, macOS `becomeFirstResponder`)을 알린다. Linux 는 누름만 알린다.
    #[cfg(any(windows, target_os = "macos", test))]
    fn note_focus(&self, surface_id: u32);

    /// Linux 편집 키 응답의 재검사(L1). 받을 때 판정을 통과한 편집 키는 확장이 입력 순서대로 받았다고 답할 때, 창
    /// 전체가 막혔거나(OS 모달, 게시된 결과표의 창 전체 차단) 그 surface 경로를 덮개가 덮었을 때만 버린다. 키 쥘 곳이
    /// 다른 페이지로 옮겨 간 것만으로는 버리지 않는다(그 키는 이미 그 페이지의 입력 순서에 들었다). 그 페이지의
    /// 포커스 이탈·숨김·문서 교체는 응답 쪽 수명 검사(`EditGuard::bump`)가 버린다.
    #[cfg(any(target_os = "linux", test))]
    fn edit_reply_blocked(&self, surface_id: u32) -> bool;

    /// Linux X11: 그 WebView 가 받은 키 사건(X `keycode`, 누름이면 `press`)의 행선. 키를 받은 surface 가 다음 키가
    /// 볼 키 쥘 곳(대기 알림까지 적용한 값)이 아니거나 OS 모달이 열렸으면 창으로 보낸다. 눌린 키의 반복·뗌은 누름
    /// 결정을 따른다(`PressBook::gtk_key`). 판정은 그 사건이 열린 누름의 결정을 따랐는지와 그 누름을 담는다.
    #[cfg(any(target_os = "linux", test))]
    fn stray_decision(&self, surface_id: u32, keycode: u16, press: bool) -> super::StrayDecision;

    /// [`Self::stray_decision`] 의 행선만.
    #[cfg(test)]
    fn stray_route(&self, surface_id: u32, keycode: u16, press: bool) -> super::StrayRoute {
        self.stray_decision(surface_id, keycode, press).route
    }

    /// 창으로 보내야 했던 새 누름을 보내지 못했다. 그 누름의 반복·뗌은 버린다.
    #[cfg(any(target_os = "linux", test))]
    fn note_stray_dropped(&self, press: super::press_book::PressId);

    /// 창으로 보낼 엇나간 키 사건의 송신 결과가 나왔다(`PressBook::send_settled`). 송신을 기다리던 닫힌 누름의 기록을
    /// 운반 참조가 없으면 지운다.
    #[cfg(target_os = "linux")]
    fn stray_settled(&self, press: super::press_book::PressId);

    /// 엇나간 키를 창으로 다시 보내려고 운반 번호를 예약한다(`PressBook::reserve_carry`). 그 누름을 버렸거나 번호를 다
    /// 썼으면 None 이고 보내지 않는다.
    #[cfg(target_os = "linux")]
    fn reserve_carry(&self, press: Option<super::press_book::PressId>) -> Option<u32>;

    /// 예약한 운반 번호의 송신 결과(`PressBook::carry_sent`).
    #[cfg(target_os = "linux")]
    fn carry_sent(&self, number: u32, press: Option<super::press_book::PressId>, sent: bool);

    /// 엇나간 키를 보내려고 그 surface 의 WebView 에서 X focus 를 부모 창으로 돌렸다.
    #[cfg(any(target_os = "linux", test))]
    fn note_focus_returned(&self, surface_id: u32);
}

/// native 누름 알림의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressKind {
    /// 그 WebView 의 실제 버튼 누름([`WebViewKeySink::note_press`]).
    Click,
    /// 누름 없는 포커스 획득([`WebViewKeySink::note_focus`]).
    #[cfg(any(windows, target_os = "macos", test))]
    Focus,
}

/// 다리가 도착 순서대로 쌓는 native 입력 한 건. host 가 그 순서로 소비한다(`webview_keys::consume_native_inputs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeInput {
    /// 그 surface 의 누름 또는 포커스 획득.
    Press { surface_id: u32, kind: PressKind },
    /// host 가 그 자리에서 가져간 조합([`WebViewKeySink::forward_key`]).
    Forwarded(Box<WebViewKeyEvent>),
}

impl From<WebViewKeyEvent> for NativeInput {
    fn from(event: WebViewKeyEvent) -> Self {
        Self::Forwarded(Box::new(event))
    }
}

/// 창의 WebView들이 Rc로 공유한다. RefCell 상태는 GUI 스레드에서만 접근해야 한다.
#[derive(Debug, Default)]
pub struct WebViewKeyBridge {
    menu: std::cell::Cell<Option<(u32, f64, f64)>>,
    last_menu: std::cell::Cell<Option<std::time::Instant>>,
    #[cfg(target_os = "macos")]
    pub(crate) input_order: super::macos::input_order::WindowInputOrder,
    policy: RefCell<HostShortcutPolicy>,
    /// 주소 띠가 있는 html surface. 주소창 포커스 조합은 이 페이지에서만 가져간다.
    address_surfaces: RefCell<std::collections::HashSet<u32>>,
    /// plugin이 소유한 WebView surface와 그 plugin ID. 없는 surface는 plugin surface가 아니다.
    surface_owners: RefCell<std::collections::HashMap<u32, String>>,
    /// 다음에 가져갈 키의 일련번호.
    next_key_id: std::cell::Cell<u64>,
    /// native 입력의 도착 순서 대기열([`NativeInput`]).
    inputs: RefCell<std::collections::VecDeque<NativeInput>>,
    /// host 가 이 대기열을 소비하는 중이다(`begin_consuming`). 그동안 꺼낸 항목은 아직 처리 중이다.
    consuming: std::cell::Cell<bool>,
    /// host 모달이 열려 있다. 모달을 열고 닫을 때 바로 바꾼다.
    modal_open: std::cell::Cell<bool>,
    /// 창의 키 쥘 곳(`key_focus::webview_key_holder_of`). 게시 자리(`key_release::publish_key_holder`)에서 바꾼다.
    key_holder: std::cell::Cell<Option<u32>>,
    /// 게시 시점 상태에서 누름 알림 한 건의 결과(`press_forecast`). 키 쥘 곳과 함께 게시한다.
    forecast: RefCell<super::PressForecast>,
    /// 프레임 동기화가 이 surface 에 OS 키 포커스를 주는 호출 중이다(`begin_give`). 그동안 온 같은 surface 의 포커스
    /// 획득 알림은 그 호출의 반향이라 대기열에 넣지 않는다.
    #[cfg(any(windows, target_os = "macos", test))]
    give_in_progress: std::cell::Cell<Option<u32>>,
    /// 창 단위 누름 장부(`press_book`): Linux X11 엇나간 키, 세 OS 의 host 가 가져간 키.
    book: RefCell<super::press_book::PressBook>,
    /// 엇나간 키를 창으로 보내려고 X focus 를 부모 창으로 돌린 surface. 다음 프레임 동기화가 회수 기록에 옮긴다
    /// (`take_focus_returned`).
    #[cfg(any(target_os = "linux", test))]
    focus_returned: RefCell<Vec<u32>>,
    /// 창으로 다시 보낸 키가 눌려 있어 OS 키 포커스 주기를 미뤘다(`hold_give`).
    #[cfg(any(target_os = "linux", test))]
    give_held: std::cell::Cell<bool>,
}

impl WebViewKeyBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_policy(&self, policy: HostShortcutPolicy) {
        *self.policy.borrow_mut() = policy;
    }

    /// 주소 띠가 있는 html surface 목록을 바꾼다.
    pub fn set_address_surfaces(&self, surfaces: std::collections::HashSet<u32>) {
        *self.address_surfaces.borrow_mut() = surfaces;
    }

    /// WebView surface를 소유한 plugin 목록을 바꾼다.
    pub fn set_surface_owners(&self, owners: std::collections::HashMap<u32, String>) {
        *self.surface_owners.borrow_mut() = owners;
    }

    /// 시험용: 대기열의 전달 키만 꺼낸다. 다른 입력은 순서대로 남긴다.
    #[cfg(test)]
    pub fn take_pending(&self) -> Vec<WebViewKeyEvent> {
        let mut q = self.inputs.borrow_mut();
        let mut taken = Vec::new();
        q.retain(|input| match input {
            NativeInput::Forwarded(ev) => {
                taken.push((**ev).clone());
                false
            }
            _ => true,
        });
        taken
    }

    /// 소비하지 않은 native 입력이 있거나 소비 중인지.
    pub fn has_focus_requests(&self) -> bool {
        self.consuming.get() || !self.inputs.borrow().is_empty()
    }

    /// 시험용: 대기열에 아직 소비하지 않은 누름 알림이 있는지.
    #[cfg(test)]
    pub fn has_pending_press(&self) -> bool {
        (self.inputs.borrow().iter()).any(|input| matches!(input, NativeInput::Press { .. }))
    }

    /// 대기열에 남은 누름 알림을 도착 순서대로 `forecast` 로 적용할 때 키 쥘 곳이 되는 surface
    /// (`press_forecast::holders_along`). 그 surface 의 OS 키 포커스 회수는 알림을 적용할 때까지 보류한다
    /// (`key_release::release_after_native_focus_notices`).
    pub fn pending_holders(
        &self,
        forecast: &super::PressForecast,
    ) -> std::collections::BTreeSet<u32> {
        super::press_forecast::holders_along(forecast, self.inputs.borrow().iter())
    }

    /// 시험용: 대기열의 native 입력을 도착 순서대로 모두 꺼낸다.
    #[cfg(test)]
    pub fn take_inputs(&self) -> Vec<NativeInput> {
        self.inputs.borrow_mut().drain(..).collect()
    }

    /// host 가 이 대기열 소비를 시작한다. 이미 소비 중이면(소비 안에서 돈 native 콜백이 다시 부름) false 이고, 그
    /// 호출은 아무것도 꺼내지 않는다. 남은 항목과 새로 온 항목은 바깥 소비가 도착 순서대로 이어서 처리한다.
    pub fn begin_consuming(&self) -> bool {
        !self.consuming.replace(true)
    }

    /// 소비 중인 대기열의 다음 입력을 꺼낸다. 남은 항목은 대기열에 그대로 보인다.
    #[cfg(any(target_os = "macos", windows, test))]
    pub(crate) fn front_edit(&self) -> Option<(u32, super::edit_probe::Probe)> {
        let queue = self.inputs.borrow();
        let NativeInput::Forwarded(event) = queue.front()? else {
            return None;
        };
        Some((event.surface_id, event.commands.edit.clone()?))
    }

    pub fn pop_input(&self) -> Option<NativeInput> {
        self.inputs.borrow_mut().pop_front()
    }

    /// 소비를 마친다.
    pub fn end_consuming(&self) {
        self.consuming.set(false);
    }

    /// 그 surface 의 native view 가 사라졌다(지움, 또는 같은 surface 로 다시 만들기 전 지움). 그 view 가 낸 대기열
    /// 항목(누름 알림·전달 키)을 모두 지운다. 그 view 가 붙잡은 원래 키는 view 와 함께 사라지므로, 지운 항목의
    /// 결과는 어느 view 에도 가지 않는다. 같은 surface 의 새 view 는 빈 자리에서 시작한다.
    /// 누름 장부는 그 view 가 넘긴 번호의 참조(대기열에서 지운 것과 꺼내 처리 중인 것)를 지우고, Windows·macOS 는 그
    /// view 의 열린 누름을 닫는다(`PressBook::view_retired`, 결정은 그대로).
    pub fn retire_view(&self, surface_id: u32) {
        #[cfg(target_os = "macos")]
        self.input_order.retire(surface_id);
        // 지운 view 의 붙잡은 키는 view 와 함께 사라지므로 끝낼 키 목록이 필요 없다.
        let _ = self.drain_surface(surface_id);
        self.book.borrow_mut().view_retired(surface_id);
    }

    /// 그 surface 의 view 가 다른 문서로 바뀌었다(view 는 남는다, 유지한 HTTP 세션의 새 문서). 옛 문서에서 낸 대기열
    /// 항목(누름 알림·전달 키)을 모두 지우고, 지운 전달 키의 ID 를 돌려준다. 호출자는 그 키를 페이지로 다시 넣지 않고
    /// 끝낸다(`finish_forwarded_key(id, false)`). 누름 장부에는 그 결과를 먼저 적는다(`PressBook::forward_settled`,
    /// 처리됨): Windows·macOS 는 결과를 기다리던 누름이 처리된 누름이 되어 뒤 반복을 받지 않고, Linux 는 결정이 그대로다.
    /// 이 호출 뒤에 같은 surface 가 낸 항목은 새 문서의 것이다.
    pub fn retire_page(&self, surface_id: u32) -> Vec<u64> {
        #[cfg(target_os = "macos")]
        self.input_order.retire(surface_id);
        let retired = self.drain_surface(surface_id);
        let mut book = self.book.borrow_mut();
        for &key in &retired {
            book.forward_settled(key, false);
        }
        retired
    }

    /// 그 surface 가 낸 대기열 항목을 지우고 지운 전달 키의 ID 를 돌려준다.
    pub(crate) fn take_menu(&self) -> Option<(u32, f64, f64)> {
        self.menu.take().filter(|_| !self.modal_open.get())
    }
    fn drain_surface(&self, surface_id: u32) -> Vec<u64> {
        if self.menu.get().is_some_and(|(id, _, _)| id == surface_id) {
            self.menu.set(None);
        }
        let mut retired = Vec::new();
        self.inputs.borrow_mut().retain(|input| {
            let (sid, key) = match input {
                NativeInput::Press { surface_id, .. } => (*surface_id, None),
                NativeInput::Forwarded(ev) => (ev.surface_id, Some(ev.id)),
            };
            if sid != surface_id {
                return true;
            }
            retired.extend(key);
            false
        });
        retired
    }

    /// 대기열 앞의 누름 알림만 꺼낸다. 첫 키 뒤의 입력은 남긴다(키는 host 단축키 처리가 있는 소비만 판정한다).
    /// 소비 중이면(꺼낸 항목이 아직 처리 중) 아무것도 꺼내지 않는다.
    pub fn take_leading_presses(&self) -> Vec<(u32, PressKind)> {
        if self.consuming.get() {
            return Vec::new();
        }
        let mut q = self.inputs.borrow_mut();
        let mut presses = Vec::new();
        while let Some(&NativeInput::Press { surface_id, kind }) = q.front() {
            q.pop_front();
            presses.push((surface_id, kind));
        }
        presses
    }

    /// host 가 일련번호 `id` 의 키를 처리했다(`pass` = Tasty 가 처리하지 않아 페이지로 넘김). 그 키를 넘긴 WebView 에
    /// 결과를 알리기 전에 누름 장부에 적는다(`PressBook::forward_settled`). WebView 가 이미 사라졌어도 부른다.
    pub fn forward_settled(&self, id: u64, pass: bool) {
        self.book.borrow_mut().forward_settled(id, pass);
    }

    /// 일련번호 `id` 의 키를 처리하지 않고 끝낼지(`PressBook::forward_blocked`): 사본 상한으로 그 사건이나 그 누름을
    /// 버렸다. 소비자는 처리 콜백을 부르지 않고 [`Self::forward_discarded`] 와 WebView 의 사본 지우기를 부른다.
    pub fn forward_blocked(&self, id: u64) -> bool {
        self.book.borrow().forward_blocked(id)
    }

    /// 막힌 일련번호 `id` 를 처리 없이 끝냈다(`PressBook::forward_discarded`).
    pub fn forward_discarded(&self, id: u64) {
        #[cfg(target_os = "macos")]
        self.input_order.discard(id);
        self.book.borrow_mut().forward_discarded(id);
    }

    /// 시험용: 누름 장부.
    #[cfg(test)]
    pub(crate) fn book(&self) -> std::cell::Ref<'_, super::press_book::PressBook> {
        self.book.borrow()
    }

    /// 다음 키 일련번호를 꺼낸다.
    fn next_id(&self) -> u64 {
        let id = self.next_key_id.get();
        self.next_key_id.set(id.wrapping_add(1));
        id
    }

    /// 누름 알림을 대기열 끝에 넣는다. 바로 앞 입력과 같으면 넣지 않는다.
    fn push_press(&self, surface_id: u32, kind: PressKind) {
        let press = NativeInput::Press { surface_id, kind };
        let mut q = self.inputs.borrow_mut();
        if q.back() != Some(&press) {
            q.push_back(press);
        }
    }

    /// 프레임 동기화가 그 surface 에 OS 키 포커스를 주는 호출을 시작한다. `end_give` 까지 같은 surface 의 포커스
    /// 획득 알림(`note_focus`)을 넣지 않는다. 다른 surface 의 알림과 누름·전달 키는 그대로 넣는다.
    #[cfg(any(windows, target_os = "macos", test))]
    pub fn begin_give(&self, surface_id: u32) {
        self.give_in_progress.set(Some(surface_id));
    }

    /// OS 키 포커스를 주는 호출을 마친다.
    #[cfg(any(windows, target_os = "macos", test))]
    pub fn end_give(&self) {
        self.give_in_progress.set(None);
    }

    pub fn set_modal_open(&self, open: bool) {
        self.modal_open.set(open);
        #[cfg(target_os = "macos")]
        if open {
            self.input_order.cancel();
        }
    }

    pub fn set_key_holder(&self, holder: Option<u32>) {
        self.key_holder.set(holder);
    }

    /// 창 키 경로에 처음 도착한 키 사건(X `keycode`, 누름이면 `press`, 출처 `origin`)을 누름 장부에 귀속한다
    /// (`PressBook::window_key`). 실제 뗌은 그 키의 열린 누름을 닫고, 운반 사건은 그 번호의 누름에 귀속하며, 외부
    /// 합성·출처 불명은 장부를 바꾸지 않는다. 돌려준 값은 그 사건의 효과(버린 누름의 사건이면 삼킴)와, 미룬 OS 키
    /// 포커스 주기를 이제 판정할 수 있는지(`hold_ended`)다. 키를 받은 페이지 창이 뗌을 창으로 보냈으면 누름은 이미
    /// 닫혔고 운반한 뗌이 여기 온다(오지 않으면 펌프의 `hold_ended` 확인이 끝낸다).
    #[cfg(any(target_os = "linux", test))]
    pub fn window_key(
        &self,
        keycode: u16,
        press: bool,
        origin: super::press_book::WindowOrigin,
    ) -> (super::press_book::WindowKey, bool) {
        let effect = self.book.borrow_mut().window_key(keycode, press, origin);
        (effect, self.hold_ended())
    }

    /// 창으로 다시 보낸 키가 눌려 있어 OS 키 포커스 주기를 미뤘다. 미룸이 끝나면(`hold_ended`) 다시 판정한다.
    #[cfg(any(target_os = "linux", test))]
    pub fn hold_give(&self) {
        self.give_held.set(true);
    }

    /// OS 키 포커스 주기를 미루고 있는지(`hold_give`).
    #[cfg(any(target_os = "linux", test))]
    pub fn give_is_held(&self) -> bool {
        self.give_held.get()
    }

    /// 미룬 주기를 이제 판정할 수 있는지: 미뤘고 창으로 보낸 키가 더 눌려 있지 않다(그 키의 뗌·창 소유 상실로 누름이
    /// 닫혔든, 서버 키 상태가 뗀 것으로 보인 뒤 시작한 GTK 펌프가 끝났든). 참이면 미룸을 끝내고, 호출자가 다음 동기화를 예약한다.
    #[cfg(any(target_os = "linux", test))]
    pub fn hold_ended(&self) -> bool {
        !self.book.borrow().holds_window_key() && self.give_held.replace(false)
    }

    /// 창으로 보낸 열린 누름에 X 서버의 키 상태 표본을 표시한다(`PressBook::sample`). `None` 은 조회 실패이고, 그
    /// 누름을 모두 표시하고, 그 뒤 시작한 GTK 펌프가 끝날 때까지 미룬다.
    #[cfg(any(target_os = "linux", test))]
    pub fn settle_window_keys(&self, map: Option<crate::webview::KeyMap>) {
        self.book.borrow_mut().sample(map.as_ref());
    }

    /// 창으로 다시 보낸 열린 누름 가운데 눌린 것으로 세는 것이 있는지(`PressBook::holds_window_key`). 물리 눌림을
    /// 묻지 않고 장부로 센다: 표본 표시가 없는 누름, 그리고 표시한 뒤 시작한 GTK 펌프가 아직 끝나지 않은 누름.
    #[cfg(any(target_os = "linux", test))]
    pub fn window_key_held(&self) -> bool {
        self.book.borrow().holds_window_key()
    }

    /// 표본 표시가 있는 창 누름이 그 뒤 시작할 GTK 펌프를 기다리는지(`PressBook::awaits_gtk_pump`). 그러면 펌프가
    /// 시작할 때 GDK 연결을 서버와 맞춘다.
    #[cfg(target_os = "linux")]
    pub fn awaits_gtk_pump(&self) -> bool {
        self.book.borrow().awaits_gtk_pump()
    }

    /// GTK 펌프(서버와 맞춘 GDK 대기 사건을 모두 처리하는 한 번)를 시작한다(`PressBook::begin_gtk_pump`).
    #[cfg(any(target_os = "linux", test))]
    pub fn begin_gtk_pump(&self) {
        self.book.borrow_mut().begin_gtk_pump();
    }

    /// 시작한 GTK 펌프가 끝났다(`PressBook::end_gtk_pump`).
    #[cfg(any(target_os = "linux", test))]
    pub fn end_gtk_pump(&self) {
        self.book.borrow_mut().end_gtk_pump();
    }

    /// 창이 OS 키 소유를 잃었다(창 소유 표본 `NotOwned`). 열린 누름을 모두 닫는다. 미룬 주기는 `hold_ended` 가 끝낸다.
    #[cfg(any(target_os = "linux", test))]
    pub fn clear_stray_keys(&self) {
        self.book.borrow_mut().owner_lost();
    }

    /// 창의 마지막 WebView 가 사라졌다. 키 상태를 물을 곳도 폴링도 없어 열린 누름을 모두 닫는다
    /// (`PressBook::owner_lost`). 그 뒤 창 키 사건은 창 키 경로로 간다.
    #[cfg(any(target_os = "linux", test))]
    pub fn webviews_gone(&self) {
        self.book.borrow_mut().owner_lost();
    }

    /// GTK 펌프 앞: 표본을 기다리는 열린 누름이 있으면 X 서버의 키 상태(`key_map`, `None` 은 조회 실패)를 한 번
    /// 표시한다(`PressBook::sample`). 보내지 못한 누름은 이 표본으로 끝난다.
    #[cfg(any(target_os = "linux", test))]
    pub fn sample_before_pump(&self, key_map: impl FnOnce() -> Option<crate::webview::KeyMap>) {
        if self.book.borrow().needs_sample() {
            let map = key_map();
            self.book.borrow_mut().sample(map.as_ref());
        }
    }

    /// 누름 장부에 남은 기록 수(`PressBook::records`).
    #[cfg(test)]
    pub(crate) fn stray_records(&self) -> usize {
        self.book.borrow().records()
    }

    /// 엇나간 키 장부가 폴링을 이어 가야 하는지(`PressBook::wakes`).
    #[cfg(any(target_os = "linux", test))]
    pub fn stray_wakes(&self) -> bool {
        self.book.borrow().wakes()
    }

    /// 엇나간 키를 보내려고 X focus 를 부모 창으로 돌린 surface 들을 꺼낸다.
    #[cfg(any(target_os = "linux", test))]
    pub fn take_focus_returned(&self) -> Vec<u32> {
        std::mem::take(&mut *self.focus_returned.borrow_mut())
    }

    /// 게시한 키 쥘 곳(`set_key_holder`).
    #[cfg(any(windows, target_os = "macos", test))]
    pub(crate) fn key_holder(&self) -> Option<u32> {
        self.key_holder.get()
    }

    /// 누름 알림 결과표를 게시한다(`key_release::publish_key_holder`).
    pub fn set_press_forecast(&self, forecast: super::PressForecast) {
        *self.forecast.borrow_mut() = forecast;
    }

    /// 다음 키가 볼 키 쥘 곳: 게시값에서 출발해 대기열에 남은 누름 알림을 도착 순서대로 결과표로 적용한 값
    /// (`press_forecast::holder_after_notices`).
    /// TODO: S6c 입력 순서 경계 설계가 대체할 임시 장치.
    pub(crate) fn holder_after_pending(&self) -> Option<u32> {
        super::press_forecast::holder_after_notices(
            &self.forecast.borrow(),
            self.key_holder.get(),
            self.inputs.borrow().iter(),
        )
    }

    /// OS 모달은 바로 막고, 그 밖에는 키를 받은 surface 가 대기 알림까지 적용한 키 쥘 곳(`holder_after_pending`)일
    /// 때만 연다.
    fn input_blocked(&self, surface_id: u32) -> bool {
        self.modal_open.get() || self.holder_after_pending() != Some(surface_id)
    }

    /// host가 가져갈 조합인지만 판정한다. 큐는 바꾸지 않는다.
    fn captured_commands(
        &self,
        surface_id: u32,
        key: &Key,
        mods: ModifiersState,
    ) -> Option<ReceivedCommands> {
        let policy = self.policy.borrow();
        let owners = self.surface_owners.borrow();
        policy.capture(
            key,
            mods,
            owners.get(&surface_id).map(String::as_str),
            self.address_surfaces.borrow().contains(&surface_id),
        )
    }
}

/// [`route_key_down`]의 판정.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyDownRoute {
    /// 페이지·엔진에 그대로 보낸다.
    Pass,
    /// 입력 차단·편집 명령·반복 판정으로 소비했다. 결과를 기다리지 않는다.
    Consumed,
    /// host 큐에 일련번호로 넣었다. backend는 키를 소비하고 원래 이벤트를 그 번호로 붙잡는다.
    Forwarded(u64),
}

#[cfg(any(windows, test))]
impl KeyDownRoute {
    /// backend가 페이지 전달을 막을지.
    pub(crate) fn consumed(self) -> bool {
        self != Self::Pass
    }
}

/// key-down 하나를 사용자 바인딩으로 판정한다. 소비했으면 backend는 페이지·엔진에 보내지 않는다.
/// 자동 반복은 다시 실행하지 않는다. 첫 누름을 가져간 기록이 있는 반복은 backend가 그 기록을 먼저 따르고, 이 함수는
/// 기록이 없을 때의 판정이다. 편집 명령도 실행 가능 여부를 판정할 때까지 그 WebView에 보관한다.
/// 소비하지 않을 때는 sink 상태를 바꾸지 않으므로, 같은 키를 두 경로가 차례로 판정해도 한 번만 실행된다.
/// Windows의 메시지 훅과 `AcceleratorKeyPressed`가 이 순서를 함께 쓴다.
#[cfg(any(windows, test))]
pub(crate) fn route_key_down(
    sink: &dyn WebViewKeySink,
    surface_id: u32,
    key: Key,
    physical: PhysicalKey,
    mods: ModifiersState,
    repeat: bool,
    run_edit: impl FnOnce(WebViewEditAction, Key) -> KeyDownRoute,
) -> KeyDownRoute {
    if repeat {
        return if sink.consumes_repeat(surface_id, &key, &physical, mods) {
            KeyDownRoute::Consumed
        } else {
            KeyDownRoute::Pass
        };
    }
    if sink.blocks_edit_key(surface_id, &key, &physical, mods) {
        return KeyDownRoute::Consumed;
    }
    if let Some(action) = sink.edit_action(surface_id, &key, &physical, mods) {
        return run_edit(action, key);
    }
    match sink.forward_key(surface_id, key, physical, mods) {
        Some(id) => KeyDownRoute::Forwarded(id),
        None => KeyDownRoute::Pass,
    }
}

impl WebViewKeyBridge {
    /// 페이지가 연 메뉴 요청이 다음 프레임을 기다리는가. 요청은 남긴다.
    pub(crate) fn has_menu(&self) -> bool {
        self.menu.get().is_some()
    }
}

impl WebViewKeySink for WebViewKeyBridge {
    fn context_menu(&self, surface_id: u32, x: f64, y: f64) {
        if self.modal_open.get()
            || self.menu.get().is_some()
            || !x.is_finite()
            || !y.is_finite()
            || x < 0.0
            || y < 0.0
            || self
                .last_menu
                .get()
                .is_some_and(|last| last.elapsed() < std::time::Duration::from_millis(500))
        {
            return;
        }
        self.menu.set(Some((surface_id, x, y)));
        self.last_menu.set(Some(std::time::Instant::now()));
        self.push_press(surface_id, PressKind::Click);
    }
    #[cfg(any(target_os = "macos", windows, test))]
    fn defer_edit(
        &self,
        surface_id: u32,
        action: WebViewEditAction,
        key: Key,
        mods: ModifiersState,
        document: Rc<std::cell::Cell<u64>>,
    ) -> u64 {
        let id = self.next_id();
        let commands = ReceivedCommands {
            edit: Some(super::edit_probe::Probe::new(action, document)),
            ..Default::default()
        };
        self.inputs.borrow_mut().push_back(
            WebViewKeyEvent {
                id,
                surface_id,
                key,
                mods,
                commands,
            }
            .into(),
        );
        id
    }

    /// 정책이 선택한 키만 큐에 넣는다. 실행 시점이나 최종 동작 성공을 여기서 보장하지 않는다.
    fn forward_key(
        &self,
        surface_id: u32,
        key: Key,
        physical: PhysicalKey,
        mods: ModifiersState,
    ) -> Option<u64> {
        let key = shortcut_lookup_key(key, &physical, mods);
        let commands = self.captured_commands(surface_id, &key, mods)?;
        let id = self.next_id();
        // 누름 알림과 같은 대기열에 도착 순서대로 넣는다. 그 앞 누름의 전이 뒤에 처리된다.
        self.inputs
            .borrow_mut()
            .push_back(NativeInput::from(WebViewKeyEvent {
                id,
                surface_id,
                key,
                mods,
                commands,
            }));
        Some(id)
    }

    fn edit_action(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> Option<WebViewEditAction> {
        if self.input_blocked(surface_id) {
            return None;
        }
        let key = shortcut_lookup_key(key.clone(), physical, mods);
        self.policy.borrow().edit_action(&key, mods)
    }

    fn blocks_edit_key(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> bool {
        if !self.input_blocked(surface_id) {
            return false;
        }
        let key = shortcut_lookup_key(key.clone(), physical, mods);
        self.policy.borrow().matches_edit_binding(&key, mods)
            || WebViewEditAction::ALL
                .into_iter()
                .any(|a| a.is_engine_key(&key, mods))
            || is_engine_extra_edit_key(&key, mods)
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn consumes_repeat(
        &self,
        surface_id: u32,
        key: &Key,
        physical: &PhysicalKey,
        mods: ModifiersState,
    ) -> bool {
        if self.blocks_edit_key(surface_id, key, physical, mods)
            || self.edit_action(surface_id, key, physical, mods).is_some()
        {
            return true;
        }
        let key = shortcut_lookup_key(key.clone(), physical, mods);
        self.captured_commands(surface_id, &key, mods).is_some()
    }

    fn note_press(&self, surface_id: u32) {
        self.push_press(surface_id, PressKind::Click);
    }

    #[cfg(any(target_os = "linux", test))]
    fn forward_bound(
        &self,
        id: u64,
        surface_id: u32,
        press: Option<super::press_book::PressId>,
        first: bool,
    ) {
        (self.book.borrow_mut()).forward_bound(id, surface_id, press, first);
    }

    fn copy_evicted(&self, id: u64) {
        self.book.borrow_mut().copy_evicted(id);
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn native_decided(&self, surface_id: u32, key: u64, pass: bool) -> super::press_book::PressId {
        self.book.borrow_mut().native_decided(surface_id, key, pass)
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn native_forwarded(&self, id: u64, surface_id: u32, key: u64) -> super::press_book::PressId {
        self.book.borrow_mut().native_forwarded(id, surface_id, key)
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn native_open(
        &self,
        surface_id: u32,
        key: u64,
    ) -> Option<(super::press_book::PressId, super::press_book::Decision)> {
        self.book.borrow().native_open(surface_id, key)
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn native_released(
        &self,
        surface_id: u32,
        key: u64,
    ) -> Option<(super::press_book::PressId, super::press_book::Decision)> {
        self.book.borrow_mut().native_released(surface_id, key)
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn note_focus(&self, surface_id: u32) {
        if self.give_in_progress.get() == Some(surface_id) {
            return;
        }
        self.push_press(surface_id, PressKind::Focus);
    }

    #[cfg(any(target_os = "linux", test))]
    fn edit_reply_blocked(&self, surface_id: u32) -> bool {
        let forecast = self.forecast.borrow();
        self.modal_open.get() || forecast.window_blocked || forecast.covered.contains(&surface_id)
    }

    #[cfg(any(target_os = "linux", test))]
    fn stray_decision(&self, surface_id: u32, keycode: u16, press: bool) -> super::StrayDecision {
        let routes_to_page = !self.input_blocked(surface_id);
        self.book
            .borrow_mut()
            .gtk_key(surface_id, keycode, press, routes_to_page)
    }

    #[cfg(any(target_os = "linux", test))]
    fn note_stray_dropped(&self, press: super::press_book::PressId) {
        self.book.borrow_mut().drop_press(press);
    }

    #[cfg(target_os = "linux")]
    fn stray_settled(&self, press: super::press_book::PressId) {
        self.book.borrow_mut().send_settled(press);
    }

    #[cfg(target_os = "linux")]
    fn reserve_carry(&self, press: Option<super::press_book::PressId>) -> Option<u32> {
        self.book.borrow().reserve_carry(press)
    }

    #[cfg(target_os = "linux")]
    fn carry_sent(&self, number: u32, press: Option<super::press_book::PressId>, sent: bool) {
        self.book.borrow_mut().carry_sent(number, press, sent);
    }

    #[cfg(any(target_os = "linux", test))]
    fn note_focus_returned(&self, surface_id: u32) {
        self.focus_returned.borrow_mut().push(surface_id);
    }
}

#[cfg(test)]
#[path = "tests/forward_press_tests.rs"]
mod forward_press_tests;

#[cfg(test)]
#[path = "tests/native_order_tests.rs"]
mod native_order_tests;

#[cfg(test)]
#[path = "tests/notice_holder_tests.rs"]
mod notice_holder_tests;

#[cfg(test)]
#[path = "tests/stale_press_tests.rs"]
mod stale_press_tests;

#[cfg(test)]
#[path = "tests/webviews_gone_tests.rs"]
mod webviews_gone_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{KeyCode, NamedKey, NativeKeyCode};

    #[test]
    fn pending_native_edits_preserve_order_and_retire_with_the_page() {
        let bridge = WebViewKeyBridge::new();
        let first = bridge.defer_edit(
            7,
            WebViewEditAction::Cut,
            ch("x"),
            ModifiersState::CONTROL,
            Rc::default(),
        );
        let second = bridge.defer_edit(
            8,
            WebViewEditAction::Copy,
            ch("c"),
            ModifiersState::CONTROL,
            Rc::default(),
        );
        let (surface, probe) = bridge.front_edit().unwrap();
        assert_eq!(surface, 7);
        assert!(probe.waiting(|_| {}));
        assert_eq!(bridge.retire_page(7), vec![first]);
        probe.reply("run");
        assert_eq!(bridge.front_edit().unwrap().0, 8);
        assert!(
            matches!(bridge.pop_input(), Some(NativeInput::Forwarded(event)) if event.id == second && event.commands.edit.as_ref().unwrap().decision().is_none())
        );
        assert!(bridge.front_edit().is_none());
    }

    pub(super) fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    pub(super) fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn global(keys: Vec<String>) -> Vec<WebViewCommandBinding> {
        vec![WebViewCommandBinding {
            plugin_id: "test".into(),
            command_id: "global".into(),
            scope: CommandScope::Global,
            keys,
        }]
    }

    fn policy(host: &[&str], page_reserved: &[&str], plugin: &[&str]) -> HostShortcutPolicy {
        HostShortcutPolicy::new(ShortcutSources {
            host: strings(host),
            page_reserved: strings(page_reserved),
            commands: global(strings(plugin)),
            address: Vec::new(),
            refresh: Vec::new(),
            edit: Vec::new(),
        })
    }

    pub(super) fn unknown_physical() -> PhysicalKey {
        PhysicalKey::Unidentified(NativeKeyCode::Unidentified)
    }

    fn reorder_modifiers(combo: &str) -> String {
        let parts: Vec<&str> = combo.split('+').collect();
        if parts.len() < 3 {
            return combo.to_string();
        }
        let key = parts[parts.len() - 1];
        let mut mods: Vec<&str> = parts[..parts.len() - 1].to_vec();
        mods.reverse();
        format!("{}+{}", mods.join("+"), key)
    }

    pub(super) fn alt_mod() -> ModifiersState {
        if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::ALT
        }
    }

    /// 공통 정책·큐 동작을 확인한다. OS의 실제 포커스 전달까지 검사하지는 않는다.
    #[test]
    fn capture_key_consumes_host_shortcut_and_passes_the_rest() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(policy(&["alt+d"], &[], &[]));

        assert!(bridge.capture_key(7, ch("d"), unknown_physical(), alt_mod()));

        assert!(!bridge.capture_key(7, ch("d"), unknown_physical(), ModifiersState::empty()));
        assert!(!bridge.capture_key(7, ch("D"), unknown_physical(), ModifiersState::SHIFT));
        assert!(!bridge.capture_key(7, ch("e"), unknown_physical(), alt_mod()));
        assert!(!bridge.capture_key(
            7,
            Key::Named(NamedKey::Escape),
            unknown_physical(),
            ModifiersState::empty()
        ));

        let pending = bridge.take_pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].surface_id, 7);
        assert!(bridge.take_pending().is_empty());
    }

    #[test]
    fn a_bridge_without_a_policy_claims_nothing() {
        let bridge = WebViewKeyBridge::new();
        assert!(!bridge.capture_key(1, ch("d"), unknown_physical(), alt_mod()));
        assert!(bridge.take_pending().is_empty());
    }

    #[test]
    fn set_policy_replaces_the_previous_policy() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(policy(&["alt+d"], &[], &[]));
        bridge.set_policy(policy(&["alt+e"], &[], &[]));
        assert!(!bridge.capture_key(1, ch("d"), unknown_physical(), alt_mod()));
        assert!(bridge.capture_key(1, ch("e"), unknown_physical(), alt_mod()));
    }

    /// 수식키 유무와 관계없이 바인딩을 가져가고(Tasty 단축키 우선) 같은 문자열은 하나만 둔다.
    #[test]
    fn host_combos_keep_modifierless_bindings_and_are_deduplicated() {
        let p = policy(
            &["alt+d", "f2", "shift+g", "alt+d", "ctrl+shift+k"],
            &[],
            &[],
        );
        assert_eq!(p.combos(), ["alt+d", "f2", "shift+g", "ctrl+shift+k"]);
    }

    #[test]
    fn plugin_command_bindings_join_the_policy() {
        let mods = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert!(
            !policy(&[], &[], &[]).claims(&ch("h"), mods),
            "sanity: 빈 정책은 ctrl+shift+h 를 안 가져간다"
        );

        let p = policy(&[], &[], &["ctrl+shift+h", "f"]);
        assert!(
            p.claims(&ch("h"), mods),
            "plugin 콤보가 정책에 없다: {:?}",
            p.combos()
        );
        assert!(p.claims(&ch("f"), ModifiersState::empty()));
    }

    #[test]
    fn plugin_binding_cannot_take_a_page_reserved_combo() {
        let reserved = ["ctrl+f", "ctrl+alt+f"];
        let mut variants: Vec<String> = Vec::new();
        for combo in reserved {
            variants.push(combo.to_string());
            variants.push(combo.to_ascii_uppercase());
            variants.push(reorder_modifiers(combo));
        }
        // 표기 변형이 원문과 달라야 문자열 비교와 의미 비교를 구분할 수 있다.
        assert!(
            variants.iter().any(|v| !reserved.contains(&v.as_str())),
            "sanity: 표기 변형이 원본과 다른 문자열이어야 한다: {variants:?}"
        );

        let p = HostShortcutPolicy::new(ShortcutSources {
            host: Vec::new(),
            page_reserved: strings(&reserved),
            commands: global(variants.clone()),
            address: Vec::new(),
            refresh: Vec::new(),
            edit: Vec::new(),
        });
        assert!(
            p.combos().is_empty(),
            "page-reserved combo (표기 변형 포함) must stay with the page: {:?}",
            p.combos()
        );

        let p = HostShortcutPolicy::new(ShortcutSources {
            host: Vec::new(),
            page_reserved: strings(&reserved),
            commands: global(strings(&["ctrl+shift+h"])),
            address: Vec::new(),
            refresh: Vec::new(),
            edit: Vec::new(),
        });
        assert_eq!(p.combos(), ["ctrl+shift+h"]);
    }

    /// host 목록은 호출자가 예약 액션을 제외하므로 여기서 예약 필터를 다시 적용하지 않는다.
    #[test]
    fn the_reserved_filter_applies_to_plugin_combos_only() {
        let p = policy(&["ctrl+f"], &["ctrl+f"], &[]);
        assert_eq!(p.combos(), ["ctrl+f"]);
    }

    #[test]
    fn non_latin_layout_matches_through_the_physical_fallback() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(policy(&[], &[], &["ctrl+shift+h"]));

        let mods = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert!(!bridge.capture_key(3, ch("Р"), unknown_physical(), mods));
        assert!(bridge.capture_key(3, ch("Р"), PhysicalKey::Code(KeyCode::KeyH), mods));

        let pending = bridge.take_pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].key, ch("h"));
    }

    #[test]
    fn physical_fallback_only_applies_with_modifiers() {
        let key = shortcut_lookup_key(
            ch("Р"),
            &PhysicalKey::Code(KeyCode::KeyH),
            ModifiersState::SHIFT,
        );
        assert_eq!(key, ch("Р"));
        let key = shortcut_lookup_key(
            ch("Р"),
            &PhysicalKey::Code(KeyCode::KeyH),
            ModifiersState::CONTROL,
        );
        assert_eq!(key, ch("h"));
    }

    fn edit_policy(edit: &[(WebViewEditAction, &[&str])]) -> HostShortcutPolicy {
        HostShortcutPolicy::new(ShortcutSources {
            edit: edit.iter().map(|(a, c)| (*a, strings(c))).collect(),
            ..Default::default()
        })
    }

    /// 복사·잘라내기·붙여넣기·전체 선택 바인딩은 엔진 기본 키여도 Tasty 명령이 된다. Windows의 실행 취소·다시 실행
    /// 엔진 키만 엔진에 남긴다.
    #[test]
    fn bound_edit_keys_become_native_commands_except_windows_undo_keys() {
        let p = edit_policy(&[
            (
                WebViewEditAction::Copy,
                &["ctrl+c", "alt+c", "ctrl+shift+c", "ctrl+insert"],
            ),
            (WebViewEditAction::Cut, &["ctrl+x", "shift+delete"]),
            (WebViewEditAction::Paste, &["ctrl+v", "shift+insert"]),
            (WebViewEditAction::SelectAll, &["ctrl+a", "ctrl+alt+a"]),
            (WebViewEditAction::Undo, &["ctrl+z", "alt+u"]),
            (WebViewEditAction::Redo, &["ctrl+shift+z", "ctrl+y"]),
        ]);
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let ctrl = ModifiersState::CONTROL;
        let shift = ModifiersState::SHIFT;
        let insert = Key::Named(NamedKey::Insert);
        let delete = Key::Named(NamedKey::Delete);
        let engine = |key: &str, mods| p.edit_action(&ch(key), mods);
        assert_eq!(engine("c", ctrl_shift), Some(WebViewEditAction::Copy));
        assert_eq!(engine("c", alt_mod()), Some(WebViewEditAction::Copy));
        assert_eq!(
            engine("a", ModifiersState::CONTROL | alt_mod()),
            Some(WebViewEditAction::SelectAll)
        );
        // 엔진도 처리하는 키지만 Tasty 동작이 있으므로 Tasty가 실행한다.
        assert_eq!(engine("c", ctrl), Some(WebViewEditAction::Copy));
        assert_eq!(p.edit_action(&insert, ctrl), Some(WebViewEditAction::Copy));
        assert_eq!(engine("x", ctrl), Some(WebViewEditAction::Cut));
        assert_eq!(p.edit_action(&delete, shift), Some(WebViewEditAction::Cut));
        assert_eq!(engine("v", ctrl), Some(WebViewEditAction::Paste));
        assert_eq!(
            p.edit_action(&insert, shift),
            Some(WebViewEditAction::Paste)
        );
        assert_eq!(engine("a", ctrl), Some(WebViewEditAction::SelectAll));
        if cfg!(windows) {
            assert_eq!(
                engine("z", ctrl),
                None,
                "WebView2 는 Ctrl+Z 를 실행 취소하고 웹 앱이 그 keydown 을 받는다"
            );
            assert_eq!(engine("z", ctrl_shift), None);
            assert_eq!(
                engine("y", ctrl),
                None,
                "WebView2 는 Ctrl+Y 를 다시 실행한다"
            );
        } else {
            // WebKitGTK 임베딩과 WKWebView 는 Ctrl/Cmd+Z 를 스스로 실행하지 않는다.
            assert_eq!(engine("z", ctrl), Some(WebViewEditAction::Undo));
            assert_eq!(engine("z", ctrl_shift), Some(WebViewEditAction::Redo));
            assert_eq!(engine("y", ctrl), Some(WebViewEditAction::Redo));
        }
        assert_eq!(engine("u", alt_mod()), Some(WebViewEditAction::Undo));
        assert_eq!(engine("v", alt_mod()), None);
    }

    /// 빈 목록은 편집 명령을 만들지 않고 키는 페이지·host 판정으로 간다.
    #[test]
    fn an_empty_edit_binding_produces_no_command() {
        let p = edit_policy(&[(WebViewEditAction::Paste, &[])]);
        assert_eq!(p.edit_action(&ch("v"), alt_mod()), None);
        let bridge = WebViewKeyBridge::new();
        bridge.set_key_holder(Some(1));
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Cut, &["alt+x"])]));
        assert_eq!(
            bridge.edit_action(1, &ch("x"), &unknown_physical(), alt_mod()),
            Some(WebViewEditAction::Cut)
        );
        assert!(
            bridge.take_pending().is_empty(),
            "편집 키는 host 큐에 넣지 않는다"
        );
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Cut, &[])]));
        assert_eq!(
            bridge.edit_action(1, &ch("x"), &unknown_physical(), alt_mod()),
            None,
            "바인딩 변경이 즉시 반영된다"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn command_edit_keys_match_only_standard_modifiers() {
        for (action, key) in [
            (WebViewEditAction::Paste, "v"),
            (WebViewEditAction::Copy, "c"),
            (WebViewEditAction::SelectAll, "a"),
            (WebViewEditAction::Cut, "x"),
            (WebViewEditAction::Undo, "z"),
        ] {
            assert!(action.is_engine_key(&ch(key), ModifiersState::SUPER));
            assert!(!action.is_engine_key(&ch(key), ModifiersState::CONTROL));
        }
        assert!(
            WebViewEditAction::Redo
                .is_engine_key(&ch("z"), ModifiersState::SUPER | ModifiersState::SHIFT)
        );
    }

    /// 모달이 열렸거나 키를 받은 surface 가 키 쥘 곳이 아닌 동안(키 쥘 곳 없음 또는 다른 surface) 편집 키는 엔진 기본
    /// 키까지 실행·전달 없이 소비되고, 풀리면 돌아온다.
    #[test]
    fn edit_keys_are_swallowed_while_host_input_is_blocked() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_key_holder(Some(1));
        bridge.set_policy(edit_policy(&[(
            WebViewEditAction::Paste,
            &["ctrl+v", "alt+v"],
        )]));
        let phys = unknown_physical();
        let ctrl = ModifiersState::CONTROL;
        assert!(!bridge.blocks_edit_key(1, &ch("v"), &phys, alt_mod()));
        assert_eq!(
            bridge.edit_action(1, &ch("v"), &phys, alt_mod()),
            Some(WebViewEditAction::Paste)
        );
        for (modal, holder) in [(true, Some(1)), (false, None), (false, Some(2))] {
            bridge.set_modal_open(modal);
            bridge.set_key_holder(holder);
            assert!(bridge.blocks_edit_key(1, &ch("v"), &phys, alt_mod()));
            assert!(
                bridge.blocks_edit_key(1, &ch("v"), &phys, ctrl),
                "엔진 기본 키도 막는다"
            );
            assert_eq!(bridge.edit_action(1, &ch("v"), &phys, alt_mod()), None);
            assert!(
                !bridge.blocks_edit_key(1, &ch("q"), &phys, alt_mod()),
                "편집이 아닌 키는 기존 판정으로 간다"
            );
            let extra: &[(Key, ModifiersState, bool)] = &[
                (
                    ch("v"),
                    ModifiersState::CONTROL | ModifiersState::SHIFT,
                    !cfg!(target_os = "macos"),
                ),
                (
                    Key::Named(winit::keyboard::NamedKey::Backspace),
                    ModifiersState::ALT,
                    cfg!(windows),
                ),
                (
                    Key::Named(winit::keyboard::NamedKey::Backspace),
                    ModifiersState::ALT | ModifiersState::SHIFT,
                    cfg!(windows),
                ),
                (ch("/"), ModifiersState::CONTROL, cfg!(target_os = "linux")),
            ];
            for (key, mods, held) in extra {
                assert_eq!(
                    bridge.blocks_edit_key(1, key, &phys, *mods),
                    *held,
                    "엔진 키 표의 편집 키 {key:?} {mods:?}"
                );
            }
            let shift_insert = Key::Named(winit::keyboard::NamedKey::Insert);
            assert_eq!(
                bridge.blocks_edit_key(1, &shift_insert, &phys, ModifiersState::SHIFT),
                !cfg!(target_os = "macos"),
                "바인딩에 없는 엔진 편집 키도 막는다"
            );
        }
        bridge.set_modal_open(false);
        bridge.set_key_holder(Some(1));
        assert!(!bridge.blocks_edit_key(1, &ch("v"), &phys, ctrl));
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert!(
            !bridge.blocks_edit_key(1, &ch("v"), &phys, ctrl_shift),
            "막지 않는 동안에는 바인딩에 없는 엔진 키를 엔진에 그대로 둔다"
        );
        assert_eq!(bridge.edit_action(1, &ch("v"), &phys, ctrl_shift), None);
        assert_eq!(
            bridge.edit_action(1, &ch("v"), &phys, alt_mod()),
            Some(WebViewEditAction::Paste)
        );
    }

    /// 반복은 첫 누름과 같은 판정으로 막되 아무것도 실행하거나 큐에 넣지 않는다.
    /// 엔진에 그대로 두는 키와 가져가지 않는 키의 반복은 엔진·페이지로 간다.
    #[test]
    fn repeats_follow_the_first_press_decision_without_running_anything() {
        let bridge = WebViewKeyBridge::new();
        let mut policy_sources = ShortcutSources {
            host: vec!["ctrl+r".into()],
            ..Default::default()
        };
        policy_sources.edit = vec![
            (
                WebViewEditAction::Copy,
                vec!["alt+c".into(), "ctrl+c".into()],
            ),
            (WebViewEditAction::Paste, vec!["ctrl+v".into()]),
        ];
        bridge.set_policy(HostShortcutPolicy::new(policy_sources));
        bridge.set_key_holder(Some(1));
        let phys = unknown_physical();
        let ctrl = ModifiersState::CONTROL;
        assert!(
            bridge.consumes_repeat(1, &ch("r"), &phys, ctrl),
            "host 조합 반복"
        );
        assert!(
            bridge.consumes_repeat(1, &ch("c"), &phys, alt_mod()),
            "편집 바인딩 반복"
        );
        assert!(
            bridge.take_pending().is_empty(),
            "반복은 host 큐에 넣지 않는다"
        );
        assert!(!bridge.consumes_repeat(1, &ch("q"), &phys, alt_mod()));
        // 바인딩된 Ctrl+V·Ctrl+C는 Tasty가 실행하므로 반복도 막는다.
        assert!(bridge.consumes_repeat(1, &ch("v"), &phys, ctrl));
        assert!(bridge.consumes_repeat(1, &ch("c"), &phys, ctrl));
        // 바인딩에 없는 엔진 키의 반복은 엔진으로 간다.
        assert!(!bridge.consumes_repeat(1, &ch("z"), &phys, ctrl));
        bridge.set_modal_open(true);
        assert_eq!(
            bridge.consumes_repeat(1, &ch("z"), &phys, ctrl),
            !cfg!(target_os = "macos"),
            "입력을 막은 동안에는 바인딩에 없는 엔진 키 반복도 막는다"
        );
        assert!(!bridge.consumes_repeat(1, &ch("q"), &phys, alt_mod()));
        bridge.set_modal_open(false);
        assert!(!bridge.consumes_repeat(1, &ch("z"), &phys, ctrl));
        assert_eq!(
            bridge.consumes_repeat(2, &ch("z"), &phys, ctrl),
            !cfg!(target_os = "macos"),
            "첫 누름 기록이 없는 반복은 surface 별로 판정한다: 키 쥘 곳이 아닌 surface 는 막는다"
        );
    }

    /// T-FWD-3: 키 쥘 곳이 아닌 surface 의 WebView 편집 키는 실행하지 않고 페이지로도 보내지 않는다.
    #[test]
    fn the_edit_bridge_blocks_a_webview_that_is_not_the_holder() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Paste, &["alt+v"])]));
        bridge.set_key_holder(Some(1));
        let phys = unknown_physical();
        assert!(bridge.blocks_edit_key(2, &ch("v"), &phys, alt_mod()));
        assert_eq!(bridge.edit_action(2, &ch("v"), &phys, alt_mod()), None);
    }

    /// T-FWD-9: 키 쥘 곳 surface 의 WebView 편집 키는 그 WebView 에서 실행한다(T-FWD-3 의 대조).
    #[test]
    fn the_edit_bridge_allows_the_holder_webview() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Paste, &["alt+v"])]));
        bridge.set_key_holder(Some(1));
        let phys = unknown_physical();
        assert!(!bridge.blocks_edit_key(1, &ch("v"), &phys, alt_mod()));
        assert_eq!(
            bridge.edit_action(1, &ch("v"), &phys, alt_mod()),
            Some(WebViewEditAction::Paste)
        );
    }

    /// 좌우 두 pane(surface 11·12)의 창 상태. 포커스는 왼쪽 11 이다.
    pub(super) fn two_surfaces() -> (
        crate::state::MainViewState,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let mut events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::PaneSplit {
                target: 1,
                pane: 2,
                split: tasty_core::SplitSpec {
                    direction: tasty_model::SplitDirection::Vertical,
                    ratio: tasty_core::Ratio::from_f32(0.5),
                    placement: tasty_core::Placement::After,
                },
            },
        ];
        for (id, pane) in [(11, 1), (12, 2)] {
            events.push(E::TabCreated {
                id,
                pane,
                index: 0,
                name: "page".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
        let (mut state, mut session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        {
            let engine = session.borrow_mut();
            state.focus_surface_by_id(engine.core, 11);
            assert_eq!(state.focused_surface_id(&engine.read()), Some(11));
        }
        (state, session)
    }

    /// T-FWD-8: Given A(11)가 키 쥘 곳으로 게시됐다, When B(12)의 native 클릭 알림을 알림 소비 전이
    /// (`webview_keys::consume_native_focus_requests`)가 소비하면, Then 다음 프레임 게시 전에도 B 편집 키는 B 에서
    /// 처리되고 A 편집 키는 막힌다.
    #[test]
    fn right_after_a_native_click_the_clicked_page_takes_its_edit_key() {
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Paste, &["alt+v"])]));
        bridge.set_key_holder(Some(11));
        bridge.note_press(12);
        assert!(
            crate::app::webview::webview_keys::consume_native_focus_requests(
                &mut state,
                engine.core,
                &bridge,
                &|_| true
            )
        );
        let phys = unknown_physical();
        assert!(!bridge.blocks_edit_key(12, &ch("v"), &phys, alt_mod()));
        assert!(bridge.blocks_edit_key(11, &ch("v"), &phys, alt_mod()));
    }

    /// 결정 r3 연속 알림: Given A(11) 범위에 붙은 검색 바가 포커스를 가진다, When 한 번의 소비에 [B(12) 누름, A(11)
    /// 포커스 획득]이 함께 들면, Then 알림마다 전이를 적용해 B 누름에서 검색 바의 포커스가 풀리고 마지막 노드는 A
    /// 본문이다. 대조: A 포커스 획득 하나만이면 검색 바 포커스는 남는다.
    #[test]
    fn consecutive_native_presses_apply_the_press_transition_one_by_one() {
        use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
        use crate::adapters::ui::popup::PopupScope;
        use crate::state::focusing::focus_node::FocusNode;
        let presses = |order: &[(u32, bool)]| {
            let (mut state, mut session) = two_surfaces();
            let engine = session.borrow_mut();
            let bar = state
                .popups
                .open_request(
                    &crate::intent::OpenRequest::new(SEARCH_BAR_POPUP_ID, PopupScope::Surface(11))
                        .focused(),
                    true,
                )
                .expect("검색 바가 열린다");
            state.normalize_focus(engine.core);
            assert_eq!(
                state.focus_node(engine.core),
                FocusNode::Popup(
                    crate::adapters::ui::popup::key_input::focus::PopupNode::Host(bar)
                )
            );
            let bridge = paste_bridge(11);
            for &(sid, click) in order {
                if click {
                    bridge.note_press(sid);
                } else {
                    bridge.note_focus(sid);
                }
            }
            crate::app::webview::webview_keys::consume_native_focus_requests(
                &mut state,
                engine.core,
                &bridge,
                &|_| true,
            );
            (state.popups.focus(), state.focus_node(engine.core))
        };
        let (kept, _) = presses(&[(11, false)]);
        assert!(
            kept.is_some(),
            "대조: 같은 surface 의 포커스 획득은 검색 바 포커스를 지킨다"
        );
        let (focus, node) = presses(&[(12, true), (11, false)]);
        assert_eq!(focus, None, "B 누름이 경로 밖 검색 바의 포커스를 푼다");
        assert_eq!(node, FocusNode::Surface(Some(11)));
    }

    /// X5: Given A(11) 주소 띠가 키보드 포커스를 가진다, When B(12) 본문의 native 버튼 누름을 소비하면, Then 주소 띠
    /// 소유를 놓고 노드는 B 이며 B 가 키 쥘 곳으로 게시돼 B 편집 키가 열린다. 대조: 누름 없는 포커스 획득(GotFocus·
    /// becomeFirstResponder)은 주소 띠를 놓지 않는다.
    #[test]
    fn a_native_page_press_releases_the_address_band_of_another_page() {
        use crate::state::focusing::focus_node::FocusNode;
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        state.html_address.set_focused_for_test(11);
        assert_eq!(state.focus_node(engine.core), FocusNode::HtmlAddress(11));
        let bridge = paste_bridge(11);
        bridge.note_focus(12);
        crate::app::webview::webview_keys::consume_native_focus_requests(
            &mut state,
            engine.core,
            &bridge,
            &|_| true,
        );
        assert_eq!(
            state.focus_node(engine.core),
            FocusNode::HtmlAddress(11),
            "대조: 포커스 획득은 주소 띠를 놓지 않는다"
        );
        bridge.note_press(12);
        crate::app::webview::webview_keys::consume_native_focus_requests(
            &mut state,
            engine.core,
            &bridge,
            &|_| true,
        );
        assert_eq!(state.focus_node(engine.core), FocusNode::Surface(Some(12)));
        assert_eq!(state.html_address.focused_surface(), None);
        let phys = unknown_physical();
        assert!(!bridge.blocks_edit_key(12, &ch("v"), &phys, alt_mod()));
        assert!(bridge.blocks_edit_key(11, &ch("v"), &phys, alt_mod()));
    }

    /// 덮음이 이긴다: Given A(11) 주소 띠 편집 중 B(12) 범위를 덮는 host 팝업이 열려 있다, When B 본문 누름을 소비하면,
    /// Then 정규화가 덮개를 포커스 노드로 둬 B 는 키 쥘 곳이 아니고 B 편집 키는 막힌다.
    #[test]
    fn a_cover_over_the_pressed_page_wins_the_press_transition() {
        use crate::adapters::ui::popup::{PopupScope, PopupState};
        use crate::state::focusing::focus_node::FocusNode;
        const COVER: crate::adapters::ui::popup::PopupId = "native_press_cover";
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        state.popups.register(PopupState::new(
            COVER,
            "cover".to_string(),
            egui::vec2(120.0, 60.0),
            PopupScope::Surface(12),
        ));
        let mut request = crate::intent::OpenRequest::new(COVER, PopupScope::Surface(12));
        request.covers_scope = Some(true);
        let cover = state
            .popups
            .open_request(&request, false)
            .expect("덮개가 열린다");
        state.html_address.set_focused_for_test(11);
        let bridge = paste_bridge(11);
        bridge.note_press(12);
        crate::app::webview::webview_keys::consume_native_focus_requests(
            &mut state,
            engine.core,
            &bridge,
            &|_| true,
        );
        assert_eq!(
            state.focus_node(engine.core),
            FocusNode::Popup(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(cover))
        );
        let phys = unknown_physical();
        assert!(bridge.blocks_edit_key(12, &ch("v"), &phys, alt_mod()));
    }

    /// X6: native 본문 누름은 창 누름과 같은 본문 누름 전이를 받는다.
    /// 장면 1: 같은 surface B(12)의 비덮음 팝업(검색 바)이 포커스일 때 B 본문 누름은 팝업 포커스를 놓아 노드가 B 다.
    /// 장면 2: A(11) 주소 띠 편집 중 B 본문 누름은 주소 띠를 놓고 선택을 B 로 옮긴다.
    /// 장면 3: 창 전체 덮개가 포커스 노드인 채 늦게 온 B 본문 누름은 덮개가 가진다. 노드는 덮개이고 밑 선택은 A 다.
    #[test]
    fn a_native_body_press_uses_the_window_press_transition() {
        use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
        use crate::adapters::ui::popup::key_input::focus::PopupNode;
        use crate::adapters::ui::popup::{PopupScope, PopupState};
        use crate::state::focusing::focus_node::FocusNode;
        fn press(state: &mut crate::state::MainViewState, core: &crate::core::CoreState, sid: u32) {
            let bridge = paste_bridge(11);
            bridge.note_press(sid);
            crate::app::webview::webview_keys::consume_native_focus_requests(
                state,
                core,
                &bridge,
                &|_| true,
            );
        }
        // 장면 1
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        state.focus_surface_by_id(engine.core, 12);
        state
            .popups
            .open_request(
                &crate::intent::OpenRequest::new(SEARCH_BAR_POPUP_ID, PopupScope::Surface(12))
                    .focused(),
                true,
            )
            .expect("검색 바가 열린다");
        state.normalize_focus(engine.core);
        assert!(matches!(state.focus_node(engine.core), FocusNode::Popup(_)));
        press(&mut state, engine.core, 12);
        assert_eq!(
            state.focus_node(engine.core),
            FocusNode::Surface(Some(12)),
            "장면 1: 같은 surface 본문 누름이 검색 바 포커스를 놓지 않았다"
        );
        assert_eq!(
            state.html_address.focused_surface(),
            None,
            "장면 1: 주소 띠는 그대로다"
        );
        // 장면 2
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        state.html_address.set_focused_for_test(11);
        press(&mut state, engine.core, 12);
        assert_eq!(state.focus_node(engine.core), FocusNode::Surface(Some(12)));
        assert_eq!(state.html_address.focused_surface(), None);
        // 장면 3
        const COVER: crate::adapters::ui::popup::PopupId = "native_press_window_cover";
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        state.popups.register(PopupState::new(
            COVER,
            "cover".to_string(),
            egui::vec2(120.0, 60.0),
            PopupScope::Window,
        ));
        let mut request = crate::intent::OpenRequest::new(COVER, PopupScope::Window).focused();
        request.covers_scope = Some(true);
        let cover = state
            .popups
            .open_request(&request, true)
            .expect("덮개가 열린다");
        state.normalize_focus(engine.core);
        assert_eq!(
            state.focus_node(engine.core),
            FocusNode::Popup(PopupNode::Host(cover))
        );
        press(&mut state, engine.core, 12);
        assert_eq!(
            state.focus_node(engine.core),
            FocusNode::Popup(PopupNode::Host(cover))
        );
        assert_eq!(
            state.focused_surface_id(&engine.read()),
            Some(11),
            "밑 선택은 그대로다"
        );
    }

    /// GTK 대기열 대역의 사건: native 페이지 누름(`connect_button_press_event` 의 알림)과 편집 키(키 신호의 다리 판정).
    #[derive(Clone, Copy)]
    enum NativeEvent {
        Click(u32),
        EditKey(u32),
    }

    /// 호스트 루프의 GTK 펌프(`App::pump_gtk_events`)와 같은 순서(`system_tray::pump_events_each`, 이벤트마다 알림 소비
    /// `consume_native_focus_requests`)로 대역 대기열을 비운다. 편집 키마다 (surface, 막힘)을 돌려준다.
    fn pump(
        state: &mut crate::state::MainViewState,
        core: &crate::core::CoreState,
        bridge: &WebViewKeyBridge,
        events: &[NativeEvent],
    ) -> Vec<(u32, bool)> {
        let queue = std::cell::RefCell::new(std::collections::VecDeque::from(events.to_vec()));
        let mut judged = Vec::new();
        let phys = unknown_physical();
        crate::system_tray::pump_events_each(
            || !queue.borrow().is_empty(),
            || match queue.borrow_mut().pop_front() {
                Some(NativeEvent::Click(sid)) => bridge.note_press(sid),
                Some(NativeEvent::EditKey(sid)) => {
                    judged.push((sid, bridge.blocks_edit_key(sid, &ch("v"), &phys, alt_mod())));
                }
                None => {}
            },
            || {
                crate::app::webview::webview_keys::consume_native_focus_requests(
                    state,
                    core,
                    bridge,
                    &|_| true,
                );
            },
        );
        judged
    }

    fn paste_bridge(holder: u32) -> WebViewKeyBridge {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(edit_policy(&[(WebViewEditAction::Paste, &["alt+v"])]));
        bridge.set_key_holder(Some(holder));
        bridge
    }

    /// T-FWD-8c: Given A(11)가 키 쥘 곳이다, When 한 번의 GTK 펌프(트레이 메뉴 펌프·halt 펌프·WebView 펌프가 같은
    /// 함수다)에 [B(12) 누름, B 편집 키, A 편집 키]가 함께 들면, Then 누름 알림이 이벤트 사이에 소비돼 B 편집 키는 B 에서
    /// 처리되고 A 편집 키는 막히며 포커스는 B 로 옮겨 있다.
    #[test]
    fn one_pump_with_a_click_and_an_edit_key_hands_the_key_to_the_clicked_page() {
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        let bridge = paste_bridge(11);
        let judged = pump(
            &mut state,
            engine.core,
            &bridge,
            &[
                NativeEvent::Click(12),
                NativeEvent::EditKey(12),
                NativeEvent::EditKey(11),
            ],
        );
        assert_eq!(judged, [(12, false), (11, true)]);
        assert_eq!(state.focused_surface_id(&engine.read()), Some(12));
        assert!(!bridge.has_focus_requests(), "알림을 모두 소비했다");
    }

    /// 대조(이전과 같은 처리): 누름 없는 펌프는 키 쥘 곳을 바꾸지 않아 A 편집 키는 A 에서 처리되고 B 편집 키는 막히며,
    /// 포커스는 A 에 남는다.
    #[test]
    fn a_pump_without_a_click_keeps_the_published_holder() {
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        let bridge = paste_bridge(11);
        let judged = pump(
            &mut state,
            engine.core,
            &bridge,
            &[NativeEvent::EditKey(11), NativeEvent::EditKey(12)],
        );
        assert_eq!(judged, [(11, false), (12, true)]);
        assert_eq!(state.focused_surface_id(&engine.read()), Some(11));
    }

    /// 누름 알림은 도착 순서대로 쌓이고, 바로 앞과 같은 알림(같은 surface·종류)만 합친다. 누름과 포커스 획득은 따로
    /// 남는다.
    #[test]
    fn focus_requests_dedupe_consecutive() {
        let bridge = WebViewKeyBridge::new();
        bridge.note_press(3);
        bridge.note_press(3);
        bridge.note_focus(3);
        bridge.note_press(5);
        let press = |surface_id, kind| NativeInput::Press { surface_id, kind };
        assert_eq!(
            bridge.take_inputs(),
            vec![
                press(3, PressKind::Click),
                press(3, PressKind::Focus),
                press(5, PressKind::Click),
            ]
        );
        assert!(bridge.take_inputs().is_empty());
    }

    /// 새로고침은 수식키와 관계없이 가져가고, 페이지 예약 조합과 같으면 페이지에 남긴다.
    #[test]
    fn refresh_claims_function_keys_but_yields_to_page_reserved_combos() {
        let p = HostShortcutPolicy::new(ShortcutSources {
            host: Vec::new(),
            page_reserved: strings(&["ctrl+c", "f3"]),
            commands: global(Vec::new()),
            address: Vec::new(),
            refresh: strings(&["f5", "r", "CTRL+C", "F3", "ctrl+alt+r"]),
            edit: Vec::new(),
        });
        assert_eq!(p.combos(), ["f5", "r", "ctrl+alt+r"]);
    }

    /// Windows 메시지 훅이 소비한 key-down은 Dispatch되지 않아 accelerator가 다시 오지 않는다.
    /// 훅이 통과시킨 키는 accelerator가 한 번 더 판정해도 실행·큐 등록이 생기지 않는다.
    /// 훅을 지나지 않은 키(중첩 메시지 루프)는 accelerator 판정 하나로 같은 결과를 낸다.
    #[test]
    fn judging_a_key_down_twice_never_runs_a_binding_twice() {
        let bridge = WebViewKeyBridge::new();
        bridge.set_policy(HostShortcutPolicy::new(ShortcutSources {
            host: strings(&["ctrl+j"]),
            edit: vec![(WebViewEditAction::SelectAll, strings(&["q"]))],
            ..Default::default()
        }));
        bridge.set_key_holder(Some(7));
        let phys = unknown_physical();
        let ctrl = ModifiersState::CONTROL;
        let mut edits = Vec::new();
        let judge = |key: &str, mods: ModifiersState, repeat: bool, edits: &mut Vec<_>| {
            route_key_down(&bridge, 7, ch(key), phys, mods, repeat, |a, _| {
                edits.push(a);
                KeyDownRoute::Consumed
            })
            .consumed()
        };

        // 훅 경로: 소비하면 끝이다(accelerator가 오지 않는다).
        assert!(judge("j", ctrl, false, &mut edits));
        assert!(judge("q", ModifiersState::empty(), false, &mut edits));
        assert_eq!(edits, vec![WebViewEditAction::SelectAll]);
        assert_eq!(bridge.take_pending().len(), 1);

        // 훅이 통과시킨 키를 accelerator가 다시 판정해도 아무것도 생기지 않는다.
        for _ in 0..2 {
            assert!(!judge("k", ctrl, false, &mut edits));
            assert!(!judge("z", ModifiersState::empty(), false, &mut edits));
        }
        assert_eq!(edits.len(), 1);
        assert!(bridge.take_pending().is_empty());

        // 중첩 루프: 훅 없이 accelerator 판정만 와도 한 번 실행된다. 반복은 다시 실행하지 않는다.
        assert!(judge("j", ctrl, false, &mut edits));
        assert!(judge("j", ctrl, true, &mut edits));
        assert_eq!(bridge.take_pending().len(), 1);
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    #[test]
    fn retired_views_and_rapid_repeats_cannot_redirect_a_menu() {
        let bridge = WebViewKeyBridge::new();
        bridge.context_menu(1, f64::NAN, 2.0);
        assert!(bridge.take_menu().is_none());
        bridge.context_menu(2, 5.0, 7.0);
        bridge.context_menu(3, 8.0, 8.0);
        assert_eq!(bridge.take_menu(), Some((2, 5.0, 7.0)));
        bridge.context_menu(3, 8.0, 8.0);
        assert!(bridge.take_menu().is_none());
        let fresh = WebViewKeyBridge::new();
        fresh.context_menu(4, 1.0, 1.0);
        fresh.retire_view(4);
        assert!(fresh.take_menu().is_none());
    }
}
