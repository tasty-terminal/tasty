//! attach 초기 화면을 VT 바이트로 만들어 mirror의 feed_bytes에 전달한다.
//! 이후 변화는 raw PTY 출력으로 보낸다. 현재 화면·커서·주요 모드만 포함하며
//! 스크롤백은 포함하지 않는다. 색·굵기·dim·italic·밑줄 모양·밑줄 색·blink·reverse·invisible·
//! strikethrough·overline을 칸과 현재 펜에 기록한다. vertical_align과 하이퍼링크는 기록하지 않는다.

use termwiz::cell::{CellAttributes, Intensity, Underline};
use termwiz::color::ColorAttribute;
use termwiz::surface::Surface as TwSurface;

use crate::TerminalState;

impl TerminalState {
    /// 현재 화면을 mirror가 feed_bytes로 읽을 VT 바이트로 직렬화한다.
    pub fn snapshot_as_vt(&self) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();

        // 모드 복원 — mirror 가 동일 모드를 갖도록 화면 내용보다 먼저 emit.
        // 재동기화는 같은 mirror 에 snapshot 을 다시 넣으므로 꺼진 모드도 명시적으로 끈다.
        // 켜진 것만 보내면 끊긴 사이 원본이 끈 마우스 트래킹이 mirror 에 남아 셸에 보고가 찍힌다.
        // alt-screen 이면 alternate surface 로 전환(이후 self.surface() 가 그 surface).
        // 끌 때는 1047 을 쓴다. 1049 끄기는 저장 커서를 소비하므로, 이미 primary 인 mirror 에
        // 보내면 원본과 같이 남아 있던 저장 커서를 mirror 에서만 지운다. 1047 이 지키는 것은 화면과
        // 이미 같은 저장 커서까지다. 원본만 1049l 을 받아 mirror 에만 남은 저장 커서는 지우지 못한다.
        out.extend_from_slice(if self.is_alternate_screen() {
            b"\x1b[?1049h"
        } else {
            b"\x1b[?1047l"
        });
        // 마우스 비트는 켜는 것을 먼저 보낸다. 끄는 것이 먼저면 실효 트래킹이 None 을 거쳐
        // mirror 만 캡처 안내를 다시 준비한다.
        let tracking = self.mouse_tracking;
        let mouse = [
            (1000, tracking.click),
            (1002, tracking.cell_motion),
            (1003, tracking.any_event),
        ];
        let mouse_on = mouse.iter().filter(|(_, on)| *on);
        let mouse_off = mouse.iter().filter(|(_, on)| !*on);
        let before = [
            (1, self.application_cursor_keys()),
            (2004, self.bracketed_paste()),
        ];
        let after = [(1006, self.sgr_mouse()), (1004, self.focus_tracking())];
        for &(code, on) in before.iter().chain(mouse_on).chain(mouse_off).chain(&after) {
            let suffix = if on { 'h' } else { 'l' };
            out.extend_from_slice(format!("\x1b[?{code}{suffix}").as_bytes());
        }

        // SGR 초기화를 먼저 한다. 같은 mirror에 다시 넣으면 앞 snapshot이 복원한 펜의 배경으로
        // 소거되기 때문이다.
        out.extend_from_slice(b"\x1b[0m\x1b[2J\x1b[H");

        let surface: &TwSurface = self.surface();
        let lines = surface.screen_lines();
        // 직전에 emit 한 SGR 문자열(중복 emit 방지). 시작은 reset 상태.
        // SGR 상태는 행을 넘어도 유지되므로(파서가 상태 보존) 루프 밖에서 추적한다.
        let mut prev_sgr = String::from("\x1b[0m");

        for (row, line) in lines.iter().enumerate() {
            // 행마다 절대 위치로 이동(1-based). `\r\n` 은 한 행을 가득 채울 때
            // auto-wrap 으로 다음 행이 밀리므로 절대 커서 주소를 쓴다.
            out.extend_from_slice(format!("\x1b[{};1H", row + 1).as_bytes());
            let mut expected_col = 0usize;
            for cell in line.visible_cells() {
                let idx = cell.cell_index();
                // visible_cells 사이의 빈 칸(중간 gap)은 기본 속성 공백으로 패딩.
                if idx > expected_col {
                    if prev_sgr != "\x1b[0m" {
                        out.extend_from_slice(b"\x1b[0m");
                        prev_sgr = String::from("\x1b[0m");
                    }
                    out.resize(out.len() + (idx - expected_col), b' ');
                }
                let sgr = sgr_for(cell.attrs());
                if sgr != prev_sgr {
                    out.extend_from_slice(sgr.as_bytes());
                    prev_sgr = sgr;
                }
                out.extend_from_slice(cell.str().as_bytes());
                let w = cell
                    .str()
                    .chars()
                    .next()
                    .and_then(unicode_width::UnicodeWidthChar::width)
                    .unwrap_or(1)
                    .max(1);
                expected_col = idx + w;
            }
        }

        // 뒤이어 SGR 없이 오는 출력이 원본과 같은 속성을 갖도록 펜과 커서 위치(1-based)를 복원한다.
        out.extend_from_slice(sgr_for(&self.current_pen).as_bytes());
        let (cx, cy) = surface.cursor_position();
        out.extend_from_slice(format!("\x1b[{};{}H", cy + 1, cx + 1).as_bytes());
        out.extend_from_slice(if self.cursor_visible() {
            b"\x1b[?25h"
        } else {
            b"\x1b[?25l"
        });

        out
    }
}

/// 셀 속성을 reset으로 시작하는 SGR로 변환한다. 호출자가 같은 문자열의 반복을 생략한다.
fn sgr_for(attrs: &CellAttributes) -> String {
    let mut codes: Vec<String> = vec!["0".to_string()];

    match attrs.intensity() {
        Intensity::Normal => {}
        Intensity::Bold => codes.push("1".to_string()),
        Intensity::Half => codes.push("2".to_string()),
    }
    if attrs.italic() {
        codes.push("3".to_string());
    }
    match attrs.underline() {
        Underline::None => {}
        Underline::Single => codes.push("4".to_string()),
        Underline::Double => codes.push("21".to_string()),
        Underline::Curly => codes.push("4:3".to_string()),
        Underline::Dotted => codes.push("4:4".to_string()),
        Underline::Dashed => codes.push("4:5".to_string()),
    }
    push_underline_color(&mut codes, &attrs.underline_color());
    match attrs.blink() {
        termwiz::cell::Blink::None => {}
        termwiz::cell::Blink::Slow => codes.push("5".to_string()),
        termwiz::cell::Blink::Rapid => codes.push("6".to_string()),
    }
    if attrs.reverse() {
        codes.push("7".to_string());
    }
    if attrs.invisible() {
        codes.push("8".to_string());
    }
    if attrs.strikethrough() {
        codes.push("9".to_string());
    }
    if attrs.overline() {
        codes.push("53".to_string());
    }

    push_color(&mut codes, &attrs.foreground(), false);
    push_color(&mut codes, &attrs.background(), true);

    format!("\x1b[{}m", codes.join(";"))
}

/// 밑줄 색을 콜론 형식으로 push. 58을 모르는 파서가 `;` 형식의 뒤 숫자를 깜빡임(5)이나 취소선(9) 같은
/// 별도 코드로 읽지 않게 한다.
fn push_underline_color(codes: &mut Vec<String>, color: &ColorAttribute) {
    match color {
        ColorAttribute::Default => {}
        ColorAttribute::PaletteIndex(idx) => codes.push(format!("58:5:{idx}")),
        ColorAttribute::TrueColorWithPaletteFallback(srgba, _)
        | ColorAttribute::TrueColorWithDefaultFallback(srgba) => {
            let r = (srgba.0 * 255.0).round() as u8;
            let g = (srgba.1 * 255.0).round() as u8;
            let b = (srgba.2 * 255.0).round() as u8;
            codes.push(format!("58:2::{r}:{g}:{b}"));
        }
    }
}

/// 색 속성을 SGR 코드로 push. `background=true` 면 배경(40/48/100 계열), 아니면 전경.
fn push_color(codes: &mut Vec<String>, color: &ColorAttribute, background: bool) {
    match color {
        // Default 는 reset(`0`)이 이미 처리.
        ColorAttribute::Default => {}
        ColorAttribute::PaletteIndex(idx) => {
            let idx = *idx;
            if idx < 8 {
                let base = if background { 40 } else { 30 };
                codes.push((base + idx as u16).to_string());
            } else if idx < 16 {
                // bright 8..15 → 90/100 계열.
                let base = if background { 100 } else { 90 };
                codes.push((base + (idx as u16 - 8)).to_string());
            } else {
                let lead = if background { 48 } else { 38 };
                codes.push(format!("{lead};5;{idx}"));
            }
        }
        ColorAttribute::TrueColorWithPaletteFallback(srgba, _)
        | ColorAttribute::TrueColorWithDefaultFallback(srgba) => {
            let r = (srgba.0 * 255.0).round() as u8;
            let g = (srgba.1 * 255.0).round() as u8;
            let b = (srgba.2 * 255.0).round() as u8;
            let lead = if background { 48 } else { 38 };
            codes.push(format!("{lead};2;{r};{g};{b}"));
        }
    }
}
