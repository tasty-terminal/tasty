//! vi-style 키보드 복사 모드 — `Ctrl+Shift+Space` 진입, hjkl/wbe 이동, v/V/Ctrl+v
//! visual, y yank, / ? 검색, n/N 매치 이동, count prefix 지원.
//!
//! mode 가 활성일 때 keyboard 핸들러가 `handle_vi_key` 로 키를 가로채 PTY 송신을
//! 차단한다. mouse drag 가 시작되면 자동 종료된다 (mouse.rs).

mod motion;

use motion::{WordJump, row_chars, word_jump};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use tasty_selection::{SelectionMode, SelectionPoint, TextSelection};

/// vi-mode 의 visual 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViCopyVisual {
    None,
    Char,
    Line,
    Block,
}

/// 검색 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDir {
    Forward,
    Backward,
}

/// `/` 또는 `?` 입력 시 활성화되는 mini-prompt + 직전 검색의 방향.
#[derive(Debug, Clone)]
pub struct ViCopySearch {
    pub direction: SearchDir,
    /// mini-prompt 가 활성일 때 입력 중 buffer. None 이면 mini-prompt 종료 상태.
    pub buffer: Option<String>,
}

/// double-key 시퀀스 대기 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingOp {
    /// 첫 'g' 입력 후 두 번째 'g' 대기.
    G,
    /// `"` 입력 후 register character 대기.
    DoubleQuote,
    /// `q` 입력 후 register character 대기 (recording 시작).
    Q,
    /// `@` 입력 후 register character 대기 (recording replay).
    At,
}

/// winit Key의 수명과 독립적으로 보관하는 매크로 키.
#[derive(Debug, Clone)]
pub struct MacroKey {
    pub repr: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

impl MacroKey {
    fn from_winit(key: &Key, modifiers: ModifiersState) -> Option<Self> {
        let repr = match key.as_ref() {
            Key::Character(s) => s.to_string(),
            Key::Named(n) => named_key_repr(&n)?.to_string(),
            _ => return None,
        };
        Some(Self {
            repr,
            ctrl: modifiers.control_key(),
            shift: modifiers.shift_key(),
            alt: modifiers.alt_key(),
            logo: modifiers.super_key(),
        })
    }

    fn to_winit(&self) -> (Key, ModifiersState) {
        let key = match repr_to_named_key(&self.repr) {
            Some(n) => Key::Named(n),
            None => Key::Character(self.repr.clone().into()),
        };
        let mut modifiers = ModifiersState::empty();
        if self.ctrl {
            modifiers |= ModifiersState::CONTROL;
        }
        if self.shift {
            modifiers |= ModifiersState::SHIFT;
        }
        if self.alt {
            modifiers |= ModifiersState::ALT;
        }
        if self.logo {
            modifiers |= ModifiersState::SUPER;
        }
        (key, modifiers)
    }
}

fn named_key_repr(n: &NamedKey) -> Option<&'static str> {
    match n {
        NamedKey::Escape => Some("Escape"),
        NamedKey::Enter => Some("Enter"),
        NamedKey::Backspace => Some("Backspace"),
        _ => None,
    }
}

fn repr_to_named_key(repr: &str) -> Option<NamedKey> {
    match repr {
        "Escape" => Some(NamedKey::Escape),
        "Enter" => Some(NamedKey::Enter),
        "Backspace" => Some(NamedKey::Backspace),
        _ => None,
    }
}

/// 진행 중인 매크로 녹화 상태.
#[derive(Debug, Clone)]
pub struct MacroRecording {
    pub register: char,
    pub keys: Vec<MacroKey>,
}

/// 매크로 재생의 재귀 깊이 제한.
pub const MAX_REPLAY_DEPTH: u8 = 16;

/// vi copy mode state.
#[derive(Debug, Clone)]
pub struct ViCopyMode {
    pub surface_id: u32,
    pub cursor: SelectionPoint,
    pub visual: ViCopyVisual,
    pub anchor: Option<SelectionPoint>,
    /// count prefix 누적 buffer ("3", "12" 등). take_count() 시 1 이상 정수로 변환.
    pub count_buf: String,
    pub search: Option<ViCopySearch>,
    /// `gg` 등 double-key 시퀀스 대기 상태. 다음 키가 일치하면 동작, 아니면 취소.
    pub pending_op: Option<PendingOp>,
    /// 다음 yank 가 사용할 register (`+` clipboard, `*` primary, `"` 무명).
    /// `"` prefix 로 명시적으로 설정되며, yank 후 자동 초기화.
    pub active_register: Option<char>,
    /// 진행 중인 매크로 녹화. `q{reg}` 로 시작, `q` 로 중단 + `registers` 에 저장.
    pub recording: Option<MacroRecording>,
    /// 녹화 완료된 매크로 저장소 — `@{reg}` replay 시 lookup.
    pub registers: std::collections::HashMap<char, Vec<MacroKey>>,
    /// 현재 replay 재귀 깊이. `MAX_REPLAY_DEPTH` 도달 시 추가 replay 중단.
    pub replay_depth: u8,
}

impl ViCopyMode {
    /// 진입 시 cursor 는 현재 화면 첫 행 (display row 0) 의 0 col 로.
    pub fn enter(surface_id: u32, terminal: &tasty_terminal::TerminalReadView<'_>) -> Self {
        let absolute_row = terminal.viewport().top_row;
        Self {
            surface_id,
            cursor: SelectionPoint {
                epoch: terminal.cut().epoch,
                col: 0,
                absolute_row,
            },
            visual: ViCopyVisual::None,
            anchor: None,
            count_buf: String::new(),
            search: None,
            pending_op: None,
            active_register: None,
            recording: None,
            registers: std::collections::HashMap::new(),
            replay_depth: 0,
        }
    }

    /// 누적된 count 를 소비하여 반환. 비어 있거나 0 이면 1.
    /// 6자리 cap (max 999_999) 으로 overflow 차단.
    pub fn take_count(&mut self) -> usize {
        let buf = std::mem::take(&mut self.count_buf);
        if buf.is_empty() {
            return 1;
        }
        let trimmed = if buf.len() > 6 {
            &buf[buf.len() - 6..]
        } else {
            &buf[..]
        };
        trimmed.parse::<usize>().unwrap_or(1).max(1)
    }

    /// visual mode 가 활성이면 anchor↔cursor 기반 TextSelection 반환.
    /// None 인 경우 1-cell highlight (anchor==cursor) 를 반환하여 cursor 시각화에 사용.
    pub fn live_selection(&self) -> TextSelection {
        let (anchor, mode) = match self.visual {
            ViCopyVisual::None => (self.cursor, SelectionMode::Normal),
            ViCopyVisual::Char => (self.anchor.unwrap_or(self.cursor), SelectionMode::Normal),
            ViCopyVisual::Line => (self.anchor.unwrap_or(self.cursor), SelectionMode::Line),
            ViCopyVisual::Block => (self.anchor.unwrap_or(self.cursor), SelectionMode::Block),
        };
        TextSelection {
            anchor,
            cursor: self.cursor,
            mode,
            surface_id: self.surface_id,
            dragging: false,
        }
    }

    /// visual 중인지 (선택 활성).
    pub fn has_visual(&self) -> bool {
        self.visual != ViCopyVisual::None
    }
}

/// 이동 키 처리 결과. handler 가 후속 처리 (viewport 정렬, count 소비).
#[derive(Debug)]
pub enum ViKeyOutcome {
    /// 키 무시.
    NotHandled,
    /// 키 소비 + 추가 작업 없음 (count_buf 누적 등).
    Consumed,
    /// 키 소비 + cursor 이동. 호출자가 viewport 정렬 수행.
    Moved,
    /// y / Enter 등 결과 액션. 호출자가 yank/clipboard 처리.
    Yank,
    /// mode 종료.
    Exit,
    /// 검색 실행: mini-prompt 가 commit 됨. 호출자가 query 로 검색.
    SearchCommit {
        query: String,
        /// commit 시점의 검색 방향 — 현재 호출자는 query 만 쓰지만 액션의 완전한
        /// 의미를 위해 함께 담는다(`SearchNext`/`SearchPrev` 와 짝).
        #[allow(dead_code)]
        // reason: variant 필드 — 액션 의미 완전성 위해 보존, 현재 미read
        direction: SearchDir,
    },
    /// search next/prev (n / N).
    SearchNext,
    SearchPrev,
    /// `"` 뒤에 알 수 없는 register character → toast 안내, 해당 키 소비.
    InvalidRegister,
    /// 매크로 녹화 시작 / 중단 → toast 안내.
    MacroRecordToggle,
    /// 매크로 replay 실패 (빈 register / depth 초과) → toast 안내.
    MacroReplayFailed,
}

/// 복사 모드의 커서·선택·검색·매크로 상태를 갱신한다. PTY에는 보내지 않는다.
/// 녹화 시작·중단 키와 재생 중인 키는 녹화에 포함하지 않는다.
pub fn handle_vi_key(
    vi: &mut ViCopyMode,
    terminal: &tasty_terminal::TerminalReadView<'_>,
    key: &Key,
    modifiers: ModifiersState,
) -> ViKeyOutcome {
    if vi.cursor.epoch != terminal.cut().epoch {
        return ViKeyOutcome::Exit;
    }
    vi.cursor.absolute_row = vi
        .cursor
        .absolute_row
        .clamp(terminal.first_row(), terminal.end_row().saturating_sub(1));
    let outcome = handle_vi_key_inner(vi, terminal, key, modifiers);
    // 녹화 중이고, 녹화 시작/중단 토글 자체가 아니며, replay 중이 아니면 키를 buffer 에 push.
    let should_record = vi.recording.is_some()
        && vi.replay_depth == 0
        && !matches!(outcome, ViKeyOutcome::MacroRecordToggle);
    if should_record
        && let Some(mk) = MacroKey::from_winit(key, modifiers)
        && let Some(rec) = vi.recording.as_mut()
    {
        rec.keys.push(mk);
    }
    outcome
}

fn handle_vi_key_inner(
    vi: &mut ViCopyMode,
    terminal: &tasty_terminal::TerminalReadView<'_>,
    key: &Key,
    modifiers: ModifiersState,
) -> ViKeyOutcome {
    // 1) mini-prompt 가 열린 경우: 검색 buffer 입력에 우선 라우팅.
    if let Some(search) = vi.search.as_mut()
        && let Some(buf) = search.buffer.as_mut()
    {
        match key.as_ref() {
            Key::Named(NamedKey::Escape) => {
                vi.search = None;
                return ViKeyOutcome::Consumed;
            }
            Key::Named(NamedKey::Enter) => {
                if buf.is_empty() {
                    vi.search = None;
                    return ViKeyOutcome::Consumed;
                }
                let query = std::mem::take(buf);
                let direction = search.direction;
                search.buffer = None;
                return ViKeyOutcome::SearchCommit { query, direction };
            }
            Key::Named(NamedKey::Backspace) => {
                buf.pop();
                return ViKeyOutcome::Consumed;
            }
            _ => {
                if let Key::Character(s) = key {
                    // 인쇄 가능한 ASCII / 유니코드 누적.
                    for ch in s.chars() {
                        if !ch.is_control() {
                            buf.push(ch);
                        }
                    }
                    return ViKeyOutcome::Consumed;
                }
                return ViKeyOutcome::Consumed;
            }
        }
    }

    // 첫 g에서 count를 이미 소비했다. 다음 키가 g가 아니면 대기를 취소하고 정상 처리한다.
    if let Some(op) = vi.pending_op.take() {
        match op {
            PendingOp::G => {
                if matches!(key.as_ref(), Key::Character(s) if s == "g") {
                    vi.cursor.absolute_row = terminal.first_row();
                    vi.cursor.col = 0;
                    vi.count_buf.clear();
                    return ViKeyOutcome::Moved;
                }
                // 그 외: pending 만 취소하고 정상 처리 계속.
            }
            PendingOp::DoubleQuote => {
                if let Key::Character(s) = key
                    && let Some(ch) = s.chars().next()
                    && matches!(ch, '+' | '*' | '"')
                {
                    vi.active_register = Some(ch);
                    return ViKeyOutcome::Consumed;
                }
                return ViKeyOutcome::InvalidRegister;
            }
            PendingOp::Q => {
                // q 단독 + 다음 키가 register character 면 recording 시작.
                // 그 외 키 (특히 Esc / 문자 키) 면 vim 비표준 호환 동작 = 기존 `q` exit.
                if let Key::Character(s) = key
                    && let Some(reg) = s.chars().next()
                    && reg.is_ascii_alphanumeric()
                {
                    vi.recording = Some(MacroRecording {
                        register: reg,
                        keys: Vec::new(),
                    });
                    return ViKeyOutcome::MacroRecordToggle;
                }
                return ViKeyOutcome::Exit;
            }
            PendingOp::At => {
                if let Key::Character(s) = key
                    && let Some(reg) = s.chars().next()
                {
                    if vi.replay_depth >= MAX_REPLAY_DEPTH {
                        return ViKeyOutcome::MacroReplayFailed;
                    }
                    let Some(keys) = vi.registers.get(&reg).cloned() else {
                        return ViKeyOutcome::MacroReplayFailed;
                    };
                    vi.replay_depth += 1;
                    for mk in &keys {
                        let (k, m) = mk.to_winit();
                        let _ = handle_vi_key(vi, terminal, &k, m); // replay outcome 무시 — 호스트 효과는 outer wrapper 가 마지막 outcome 으로 한 번만 처리.
                    }
                    vi.replay_depth -= 1;
                    // replay 종료 후 count_buf 가 누수되지 않게 정리 (재진입 격리).
                    vi.count_buf.clear();
                    return ViKeyOutcome::Moved;
                }
                return ViKeyOutcome::Consumed;
            }
        }
    }

    let cols = terminal.cols();
    let scrollback_len = terminal.screen_start();
    let rows = terminal.rows();
    let max_row = scrollback_len + rows.saturating_sub(1);

    let ctrl = modifiers.control_key();

    // 2) Ctrl+v → block visual.
    if ctrl
        && let Key::Character(c) = key
        && c.eq_ignore_ascii_case("v")
    {
        if vi.visual == ViCopyVisual::Block {
            vi.visual = ViCopyVisual::None;
            vi.anchor = None;
        } else {
            vi.visual = ViCopyVisual::Block;
            vi.anchor = Some(vi.cursor);
        }
        vi.count_buf.clear();
        return ViKeyOutcome::Moved;
    }

    // 3) 일반 키.
    match key.as_ref() {
        Key::Named(NamedKey::Escape) => {
            // vim 일치: 녹화 중 Esc 는 녹화를 조용히 저장 후 정상 Esc 동작.
            if let Some(rec) = vi.recording.take() {
                vi.registers.insert(rec.register, rec.keys);
            }
            if vi.has_visual() {
                vi.visual = ViCopyVisual::None;
                vi.anchor = None;
                vi.count_buf.clear();
                return ViKeyOutcome::Moved;
            }
            ViKeyOutcome::Exit
        }
        Key::Character(s) => {
            let ch = match s.chars().next() {
                Some(c) => c,
                None => return ViKeyOutcome::NotHandled,
            };
            // count prefix: '0' 단독은 line start, 그 외 digit 은 누적.
            if ch.is_ascii_digit() {
                if ch == '0' && vi.count_buf.is_empty() {
                    vi.cursor.col = 0;
                    return ViKeyOutcome::Moved;
                }
                vi.count_buf.push(ch);
                return ViKeyOutcome::Consumed;
            }
            let count = vi.take_count();
            match ch {
                'h' => {
                    vi.cursor.col = vi.cursor.col.saturating_sub(count);
                    ViKeyOutcome::Moved
                }
                'l' => {
                    vi.cursor.col = (vi.cursor.col + count).min(cols.saturating_sub(1));
                    ViKeyOutcome::Moved
                }
                'j' => {
                    vi.cursor.absolute_row = (vi.cursor.absolute_row + count).min(max_row);
                    ViKeyOutcome::Moved
                }
                'k' => {
                    vi.cursor.absolute_row = vi
                        .cursor
                        .absolute_row
                        .saturating_sub(count)
                        .max(terminal.first_row());
                    ViKeyOutcome::Moved
                }
                'g' => {
                    // 첫 'g' → pending 세팅. 두 번째 'g' 가 와야 top 이동 (top-level pending 분기에서 처리).
                    vi.pending_op = Some(PendingOp::G);
                    ViKeyOutcome::Consumed
                }
                'G' => {
                    vi.cursor.absolute_row = max_row;
                    vi.cursor.col = 0;
                    ViKeyOutcome::Moved
                }
                'H' => {
                    // viewport top.
                    let scroll_offset = terminal.scroll_offset();
                    vi.cursor.absolute_row = scrollback_len.saturating_sub(scroll_offset);
                    ViKeyOutcome::Moved
                }
                'M' => {
                    let scroll_offset = terminal.scroll_offset();
                    let top = scrollback_len.saturating_sub(scroll_offset);
                    vi.cursor.absolute_row = (top + rows / 2).min(max_row);
                    ViKeyOutcome::Moved
                }
                'L' => {
                    let scroll_offset = terminal.scroll_offset();
                    let top = scrollback_len.saturating_sub(scroll_offset);
                    vi.cursor.absolute_row = (top + rows.saturating_sub(1)).min(max_row);
                    ViKeyOutcome::Moved
                }
                '$' => {
                    vi.cursor.col = cols.saturating_sub(1);
                    ViKeyOutcome::Moved
                }
                '^' => {
                    // 현재 행의 첫 non-whitespace col. 전부 공백이거나 빈 행이면 col=0.
                    let row = row_chars(terminal, vi.cursor.absolute_row);
                    let first_non_ws = row
                        .iter()
                        .find(|(_, ch)| !ch.is_whitespace())
                        .map(|(c, _)| *c)
                        .unwrap_or(0);
                    vi.cursor.col = first_non_ws;
                    ViKeyOutcome::Moved
                }
                'w' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::NextStart, count);
                    ViKeyOutcome::Moved
                }
                'b' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::PrevStart, count);
                    ViKeyOutcome::Moved
                }
                'e' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::NextEnd, count);
                    ViKeyOutcome::Moved
                }
                'W' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::NextStartBig, count);
                    ViKeyOutcome::Moved
                }
                'B' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::PrevStartBig, count);
                    ViKeyOutcome::Moved
                }
                'E' => {
                    vi.cursor = word_jump(terminal, vi.cursor, WordJump::NextEndBig, count);
                    ViKeyOutcome::Moved
                }
                'v' => {
                    if vi.visual == ViCopyVisual::Char {
                        vi.visual = ViCopyVisual::None;
                        vi.anchor = None;
                    } else {
                        vi.visual = ViCopyVisual::Char;
                        vi.anchor = Some(vi.cursor);
                    }
                    ViKeyOutcome::Moved
                }
                'V' => {
                    if vi.visual == ViCopyVisual::Line {
                        vi.visual = ViCopyVisual::None;
                        vi.anchor = None;
                    } else {
                        vi.visual = ViCopyVisual::Line;
                        vi.anchor = Some(vi.cursor);
                    }
                    ViKeyOutcome::Moved
                }
                'y' => ViKeyOutcome::Yank,
                '"' => {
                    vi.pending_op = Some(PendingOp::DoubleQuote);
                    ViKeyOutcome::Consumed
                }
                'q' => {
                    if vi.recording.is_some() {
                        // 녹화 중 → 중단 + register 에 저장. 종료 키 (`q`) 자체는 buffer
                        // 에 포함되지 않음 (outer wrapper 가 MacroRecordToggle 을 보고 skip).
                        let rec = vi.recording.take().expect("recording is Some");
                        vi.registers.insert(rec.register, rec.keys);
                        ViKeyOutcome::MacroRecordToggle
                    } else {
                        // 녹화 안 함 → register character 대기 (PendingOp::Q).
                        vi.pending_op = Some(PendingOp::Q);
                        ViKeyOutcome::Consumed
                    }
                }
                '@' => {
                    vi.pending_op = Some(PendingOp::At);
                    ViKeyOutcome::Consumed
                }
                '/' => {
                    vi.search = Some(ViCopySearch {
                        direction: SearchDir::Forward,
                        buffer: Some(String::new()),
                    });
                    ViKeyOutcome::Moved
                }
                '?' => {
                    vi.search = Some(ViCopySearch {
                        direction: SearchDir::Backward,
                        buffer: Some(String::new()),
                    });
                    ViKeyOutcome::Moved
                }
                'n' => ViKeyOutcome::SearchNext,
                'N' => ViKeyOutcome::SearchPrev,
                _ => ViKeyOutcome::NotHandled,
            }
        }
        _ => ViKeyOutcome::NotHandled,
    }
}

#[cfg(test)]
mod tests;
