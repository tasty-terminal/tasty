//! host 팝업 본문이 키 입력 문(`body_keys::with_body_keys`) 안에서만 그려지는지 확인한다. 문은 이번 프레임 키
//! 주인이 아닌 본문을 그리는 동안 키·글자·붙여넣기·복사·잘라내기·IME 사건과 눌린 키 상태(`keys_down`)를 egui
//! 입력에서 뺀다. `events` 와 원래 사건 목록 `raw.events` 둘 다에서 뺀다. 그래서 본문이 egui 입력을 직접
//! 읽든(`key_pressed`·`key_down`·`consume_key`·`events`·`raw.events`) 위젯 키 포커스로 읽든 키 주인 플래그를
//! 따른다. 수식키 상태(`modifiers`)는 가리지 않는다.
//!
//! 규칙의 구조를 세 가지로 본다.
//! 1. 본문 호출 자리는 하나다. draw.rs 에서 본문 콜백 `content_fn` 이 나오는 곳은 매개변수 선언, `draw` 에서
//!    `draw_routed` 로 넘기는 곳, 문 클로저 안의 호출 하나뿐이다. 문 클로저는 본문 호출 하나만 담는다. 문의 키 플래그는
//!    이번 프레임 키 주인 값에서 나온다.
//! 2. 팝업 정의의 본문(`PopupDef::draw_fn`)은 팝업 층이 `draw_routed` 의 둘째 인자로 넘기는 본문 콜백 클로저
//!    리터럴 안에서만 부른다.
//! 3. egui 키 입력을 직접 읽는 파일은 아래 목록 중 하나다. 팝업 본문(문 안에서만 그려진다), 문·키 주인 버튼, 팝업
//!    밖(이유와 함께), 공용 위젯(부른 쪽의 문을 따른다)으로 나눈다. 새 파일이 키를 읽으면 분류를 정해야 통과한다.
//!    보는 범위는 폴더 뿌리 넷(`src/adapters/ui`, `crates/tasty-ui-widgets/src`, `crates/tasty-egui-theme/src`,
//!    `src/view/file_chooser`)과 `FILES` 의 파일이다. 폴더 뿌리는 하한을 둔 순회로 모아, 뿌리가 없거나 비면 실패한다.
//!    `crates/tasty-egui-theme/src` 는 팝오버 도우미가 키를 읽어 공용 위젯과 같게 본다.
//! 4. 팝업 층 파일이 키를 읽는 공용 위젯 파일의 자유 함수(줄 머리 `pub fn`)를 부르는 (호출자 파일, 위젯 파일) 짝은
//!    아래 목록과 같다. 공용 위젯은 3의 분류를 면제받으므로, 팝업 층에서 키를 읽는 위젯을 새로 부르면 이 목록에서
//!    걸린다. 목록의 짝이 사라져도 실패한다.
//!
//! 시험 코드는 빼고 본다. 이름이 `*_tests.rs`·`tests.rs`이거나 `/tests/`·`virtual_tests/` 아래인 파일, 그리고 단독 줄
//! `#[cfg(test)]` 뒤 첫 코드 줄에서 중괄호가 열리는 항목(`mod`·한 줄 시그니처 `fn`·`impl`)이다(공유 파서
//! `cfg_predicate::blank_gated_lines`). 첫 줄에 `{`가 없는 여러 줄 시그니처의 시험 함수는 첫 줄만 빠지므로 그 안의
//! 키 읽기는 제품 키 읽기로 센다(넓게 잡는 쪽).
//!
//! 키 읽기와 `draw_fn` 은 줄바꿈·공백으로 나눠 쓴 형태(`key_pressed\n(`, `Event::\nKey`, `def\n.draw_fn`)도 같은
//! 형태로 맞춘 뒤 본다(`joined`). 키 읽기 메서드를 값으로 담는 경로(`egui::InputState::num_presses`)도 읽기로 본다.
//! 정의 본문은 부르는 자리뿐 아니라 꺼내 쓰는 자리(`let f = def.draw_fn;`, 전달, 구조 분해. 이름을 바꾼
//! `PopupDef { draw_fn: body, .. }` 패턴 포함. 중첩 구조체·튜플·튜플 구조체 패턴, 뒤에 매개변수가 더 있는 클로저
//! 매개변수, match 갈래 가드 앞 패턴, for 패턴도 바깥 패턴까지 거슬러 올라가 잡는다)도 팝업 층 하나에만 있어야
//! 한다. 구조체 리터럴 뒤에 같은 깊이의 `|` 가 이어지는 식(`f(PopupDef { draw_fn: g }, |x| x)`)은 클로저 매개변수
//! 패턴으로 보아 걸린다(놓치는 쪽이 아니라 더 잡는 쪽이다).
//!
//! 잡지 못하는 것:
//! - 본문 모듈의 함수를 팝업 밖에서 이름으로 직접 부르는 경로(3의 목록은 파일 단위다).
//! - 위젯이 팝업 밖에서 키를 읽는 것.
//! - egui 입력이 아닌 경로(창 상태에 쌓아 둔 키 등)로 키를 읽는 것.
//! - 매크로가 만든 키 읽기. 매크로 인자 안의 가드 없는 패턴(`matches!(d, PopupDef { draw_fn: b, .. })`).
//! - `use` 별칭으로 이름을 바꾼 사건 이름(`use egui::Event::Key as K` 등).
//! - 키 읽기를 다른 이름의 함수로 감싸 부르는 것(감싼 함수가 든 파일은 3에서 잡힌다).
//! - 본문 콜백 클로저 안에서 정의 본문을 부르기 전에 다른 일을 하는 것(호출 자리만 본다).
//! - 4에서: 위젯의 메서드 호출(`SearchableSelect::show`, `Input::new()` 사슬 등), 위젯 함수를 다른 이름으로 다시
//!   내보내 부르는 경로, 위젯 크레이트 안의 키 읽기, 위젯이 받은 클로저 안의 키 읽기.

use crate::local_path::LocalPathExt as _;
use std::collections::BTreeSet;

use crate::floored_walk::{CountedOn, Descend, Floor, Walked, walk_with_floor};

use super::{matching_delim, repo_root, strip_comments};

const HOME: &str = "src/adapters/ui/popup/draw.rs";
const FRAME: &str = "src/adapters/ui/popup/frame.rs";

fn read(rel: &str) -> String {
    let path = repo_root().join_local(rel);
    strip_comments(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
            .replace("\r\n", "\n"),
    )
}

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// `(`·`::`·`.` 앞뒤 공백(줄바꿈 포함)을 지운다. 낱말 사이 공백은 남겨 낱말 경계 판정이 그대로다.
fn joined(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while at < chars.len() {
        if !chars[at].is_whitespace() {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let end = (at..chars.len())
            .find(|&i| !chars[i].is_whitespace())
            .unwrap_or(chars.len());
        let prev = out.chars().next_back();
        let next = chars.get(end).copied();
        if !(matches!(prev, Some(':' | '.')) || matches!(next, Some('(' | ':' | '.'))) {
            out.extend(&chars[at..end]);
        }
        at = end;
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `word` 가 단어로 나오는 위치마다 그 뒤 꼬리(공백 제거).
fn word_tails(src: &str, word: &str) -> Vec<String> {
    src.match_indices(word)
        .filter(|(at, _)| {
            let before = src[..*at].chars().next_back();
            let after = src[at + word.len()..].chars().next();
            !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
        })
        .map(|(at, _)| squeeze(&src[at..(at + 160).min(src.len())]))
        .collect()
}

/// 문 클로저 안의 본문 호출. 문 표현식 전체를 공백 없이 비교한다.
const GATED_CALLS: [&str; 2] = [
    "with_body_keys(ctx,takes_keys,||{content_fn(&mutcx,ui)})",
    "with_body_keys(ctx,takes_keys,||content_fn(&mutcx,ui))",
];

#[test]
fn the_popup_body_is_called_once_inside_the_key_gate() {
    let src = read(HOME);
    let flat = squeeze(&src);
    let mut gated = 0;
    for tail in word_tails(&src, "content_fn") {
        if tail.starts_with("content_fn:&mutdynFnMut(") || tail.starts_with("content_fn,draw_ctx,")
        {
            continue;
        }
        assert!(
            tail.starts_with("content_fn(&mutcx,ui)"),
            "{HOME} 에서 본문 콜백을 문 밖에서 쓴다(별칭·전달·다른 호출): {tail}"
        );
        gated += 1;
    }
    assert_eq!(
        gated, 1,
        "{HOME} 의 본문 호출은 하나여야 한다. 둘 이상이면 문을 거치지 않는 갈래가 생긴다"
    );
    assert!(
        GATED_CALLS.iter().any(|c| flat.matches(c).count() == 1),
        "{HOME} 의 본문 호출이 문 클로저 하나 안에 있지 않다(문 클로저는 본문 호출만 담는다)"
    );
    assert_eq!(
        flat.matches("with_body_keys(").count(),
        1,
        "{HOME} 의 키 입력 문은 본문 호출 자리 하나다"
    );
    // 문의 키 플래그는 이번 프레임 키 주인 하나와, 주인이 없는 몫이면 그 몫의 안내 출발점에서 나온다.
    for fact in [
        "letframe_keys=self.take_frame_keys();",
        "letkeys_at_start:Option<PopupInstanceId>=frame_keys.host;",
        "letframe_has_key_owner=frame_keys.held();",
        "focused:super::frame_keys::receives_frame_keys(keys_at_start,popup.instance,),",
        "letpass_notice=self.pass_notice();",
        "letunowned_keys=|instance|pass_notice.is_none_or(|notice|notice==instance);",
        "lettakes_keys=cx.focused||(!frame_has_key_owner&&!popup.arrange.takes_focus&&unowned_keys(popup.instance));",
    ] {
        assert_eq!(
            flat.matches(fact).count(),
            1,
            "{HOME} 의 키 플래그가 이번 프레임 키 주인 값에서 나오지 않는다: `{fact}`"
        );
    }
}

#[test]
fn popup_definition_bodies_run_only_inside_the_body_callback() {
    let frame = read(FRAME);
    let call = "(def.draw_fn)(ui, state, engine, cx)";
    assert_eq!(
        frame.matches(call).count(),
        1,
        "{FRAME} 의 팝업 본문 호출 `{call}` 이 하나가 아니다"
    );
    let at = frame.find(call).expect("본문 호출");
    // 본문 호출은 draw_routed 의 둘째 인자인 클로저 리터럴의 본문 안에 있다. 인자를 만드는 블록(`{ 호출; 콜백 }`)이나
    // 다른 인자 안의 호출은 콜백 밖이다.
    let routed = frame
        .find("popups.draw_routed(")
        .expect("팝업 층의 draw_routed 호출");
    let args = routed + "popups.draw_routed(".len();
    let head = "ctx,&mut|cx,ui|{";
    let mut seen = String::new();
    let mut body_open = None;
    for (i, c) in frame[args..].char_indices() {
        if c.is_whitespace() {
            continue;
        }
        seen.push(c);
        if !head.starts_with(&seen) {
            break;
        }
        if seen == head {
            body_open = Some(args + i);
            break;
        }
    }
    let body_open = body_open.unwrap_or_else(|| {
        panic!(
            "{FRAME} 의 draw_routed 둘째 인자가 본문 콜백 클로저 `&mut |cx, ui| {{ … }}` 가 아니다"
        )
    });
    let body_close = matching_delim(&frame, body_open).expect("본문 콜백 끝");
    assert!(
        body_open < at && at < body_close,
        "{FRAME} 의 팝업 본문 호출이 draw_routed 에 넘기는 본문 콜백 클로저 안에 있지 않다"
    );

    // 팝업 정의 본문은 다른 곳에서 부르거나 꺼내 쓰지 않는다. `draw_fn` 낱말은 필드 선언·초기화(`draw_fn:`)로만
    // 나온다. 팝업 층에서는 위 호출 하나만 읽는다. 전체화면 무대는 별도 정의(`FullscreenStageDef::draw_fn`)다.
    let mut reads_elsewhere = Vec::new();
    for (rel, text) in crate::source_text::rust_sources(&repo_root(), &["src"]) {
        let rel = rel.to_string_lossy().into_owned();
        if rel == "src/adapters/ui/fullscreen.rs" || rel.starts_with("src/source_guards/") {
            continue;
        }
        let code = joined(&crate::source_text::mask_non_code_aligned(text.as_str()));
        let uses = draw_fn_uses(&code);
        let allowed = usize::from(rel == FRAME);
        if uses.len() != allowed {
            reads_elsewhere.push(format!("{rel}: {uses:?}"));
        }
    }
    assert!(
        reads_elsewhere.is_empty(),
        "팝업 층의 본문 호출 하나 밖에서 정의 본문(`draw_fn`)을 읽는다(호출·별칭·전달·구조 분해): {reads_elsewhere:?}"
    );
}

/// `draw_fn` 낱말이 필드 선언·초기화(`draw_fn:`)가 아닌 자리. 이름을 바꾼 구조 분해(`PopupDef { draw_fn: body, .. }`
/// 패턴)는 읽는 자리로 센다. 각 자리의 앞뒤 몇 글자.
fn draw_fn_uses(code: &str) -> Vec<String> {
    code.match_indices("draw_fn")
        .filter(|(at, _)| {
            let before = code[..*at].chars().next_back();
            let after = &code[at + "draw_fn".len()..];
            if before.is_some_and(is_ident) || after.chars().next().is_some_and(is_ident) {
                return false;
            }
            let rest = after.trim_start();
            let field = rest.starts_with(':') && !rest.starts_with("::");
            !field || in_pattern(code, *at)
        })
        .map(|(at, _)| {
            let start = code[..at].char_indices().rev().nth(8).map_or(0, |(i, _)| i);
            let end = code[at..]
                .char_indices()
                .nth(16)
                .map_or(code.len(), |(i, _)| at + i);
            code[start..end].to_string()
        })
        .collect()
}

/// `at` 을 담은 가장 안쪽 `{ … }` 가 패턴(구조 분해)의 일부인지. 그 묶음부터 바깥 괄호 묶음으로 거슬러 올라가며 닫는
/// 괄호 뒤를 본다.
/// - `=`(let·if let·match 갈래 `=>`), `:`(매개변수 타입), `|`(클로저 매개변수 끝·갈래 대안), `if`(match 갈래 가드),
///   `in`(for 패턴)이면 패턴이다.
/// - 닫는 `)`·`]`·`}` 면 바깥 묶음으로 올라간다(중첩 구조체·튜플·튜플 구조체·배열 패턴).
/// - `,` 면 같은 깊이에서 뒤를 훑어 `|` 가 바깥 묶음 끝·`;` 보다 먼저 나오면 클로저 매개변수로 본다. 아니면 바깥
///   묶음으로 올라간다(뒤에 다른 요소·필드가 이어지는 패턴).
/// - 그 밖(`;`·`.`·`?`·낱말·끝)이면 식이다. 구조체 리터럴·필드 선언 뒤에는 이 갈래가 온다.
fn in_pattern(code: &str, at: usize) -> bool {
    let mut depth = 0usize;
    let mut open = None;
    for (i, c) in code[..at].char_indices().rev() {
        match c {
            '}' => depth += 1,
            '{' if depth == 0 => {
                open = Some(i);
                break;
            }
            '{' => depth -= 1,
            _ => {}
        }
    }
    let Some(mut open) = open else {
        return false;
    };
    loop {
        let Some(close) = matching_delim(code, open) else {
            return false;
        };
        let rest = code[close + 1..].trim_start();
        if (rest.starts_with('=') && !rest.starts_with("=="))
            || (rest.starts_with(':') && !rest.starts_with("::"))
            || (rest.starts_with('|') && !rest.starts_with("||"))
            || (rest.starts_with("if") && !rest[2..].chars().next().is_some_and(is_ident))
            || (rest.starts_with("in") && !rest[2..].chars().next().is_some_and(is_ident))
        {
            return true;
        }
        if rest.starts_with(',') {
            if closure_params_end_follows(code, code.len() - rest.len() + 1) {
                return true;
            }
        } else if !rest.starts_with([')', ']', '}']) {
            return false;
        }
        let Some(outer) = enclosing_open(code, open) else {
            return false;
        };
        open = outer;
    }
}

/// `from` 부터 같은 괄호 깊이를 훑어 `|`(클로저 매개변수 끝)가 바깥 묶음의 닫는 괄호나 `;` 보다 먼저 나오는지.
fn closure_params_end_follows(code: &str, from: usize) -> bool {
    let mut i = from;
    while let Some(c) = code[i..].chars().next() {
        match c {
            '(' | '[' | '{' => match matching_delim(code, i) {
                Some(end) => i = end + 1,
                None => return false,
            },
            ')' | ']' | '}' | ';' => return false,
            '|' => return !code[i + 1..].starts_with('|'),
            _ => i += c.len_utf8(),
        }
    }
    false
}

/// `pos` 를 담은 가장 안쪽 괄호 묶음(`(`·`[`·`{`)의 여는 자리.
fn enclosing_open(code: &str, pos: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in code[..pos].char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth == 0 => return Some(i),
            '(' | '[' | '{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 팝업 정의의 본문 모듈. 문 안에서만 그려진다.
const POPUP_BODIES: &[&str] = &[];

/// 문 자체와 관리자가 넘긴 통로로만 키를 읽는 키 통로 모듈.
const GATE_AND_OWNER_BUTTONS: &[&str] = &[
    "src/adapters/ui/popup/body_keys.rs",
    "src/adapters/ui/popup/keys.rs",
];

/// 팝업 본문이 아닌 곳. 그 화면의 입력 규칙을 따른다.
const OUTSIDE_POPUPS: &[(&str, &str)] = &[
    (
        "src/adapters/ui/surface/html_address/files.rs",
        "HTML 주소 띠의 폴더 파일 메뉴다. 해당 버튼의 egui 메뉴가 열린 동안에만 닫기·이동·선택 키를 읽는다",
    ),
    (
        "src/adapters/ui/banner.rs",
        "창 배너의 더보기 버튼이 받은 Enter·Space 활성화 횟수를 센다",
    ),
    (
        "src/adapters/ui/surface/explorer.rs",
        "explorer surface 의 바로 찾기",
    ),
    (
        "src/adapters/ui/popup/frame_keys.rs",
        "창의 입력 끊기가 egui 입력 큐에 키 사건이 실렸는지 센다(본문이 아니다)",
    ),
    (
        "src/adapters/ui/popup/window_input_test_support.rs",
        "시험 지원: 창처럼 패스 시작의 Escape 눌림 상태를 읽는다",
    ),
    (
        "src/adapters/ui/menu_test_support.rs",
        "시험 지원: 창 입구에 온 키를 egui 사건으로 만든다",
    ),
    ("src/adapters/ui/preset.rs", "프리셋 편집 창의 단축키 판정"),
    ("src/adapters/ui/preset/toolbar.rs", "프리셋 편집 창"),
    (
        "src/adapters/ui/preset/surface_settings.rs",
        "프리셋 편집 창",
    ),
    (
        "crates/tasty-sidebar/src/bars_editor/menu.rs",
        "설정 창 Appearance › Bars·Toolbars 의 열린 메뉴(창 안 패널)가 Up·Down·Enter·Space·Escape·Tab 을 읽는다",
    ),
    (
        "crates/tasty-sidebar/src/bars_editor/row.rs",
        "설정 창 Appearance › Bars 위젯 행의 고정 길이 입력칸이 Enter 를 읽는다",
    ),
];

/// 공용 위젯. 팝업 본문 안에서 그리면 그 본문의 문을 따르고, surface·창에서 그리면 그쪽 입력 규칙을 따른다. 테마
/// 크레이트의 팝오버 도우미(`popup_below_widget_unfocused`)도 같다.
const SHARED_WIDGETS: [&str; 2] = [
    "crates/tasty-ui-widgets/src/",
    "crates/tasty-egui-theme/src/",
];

fn is_shared_widget(rel: &str) -> bool {
    SHARED_WIDGETS.iter().any(|dir| rel.starts_with(dir))
}

const KEY_READS: [&str; 16] = [
    "key_pressed(",
    "key_released(",
    "key_down(",
    "consume_key(",
    "count_and_consume_key(",
    "consume_shortcut(",
    "num_presses(",
    "Event::Key",
    "Event::Text(",
    "Event::Paste(",
    "Event::Copy",
    "Event::Cut",
    "Event::Ime(",
    "keys_down",
    "consume_binding_egui(",
    "any_binding_pressed_egui(",
];

/// 코드(문자열·주석을 가린 뒤)가 egui 키 입력을 직접 읽는지. 키 읽기 메서드를 값으로 담는 경로
/// (`let read = egui::InputState::num_presses;`)도 읽기로 본다. 메서드 값은 언제나 경로(`::이름`)로 쓴다.
fn reads_keys(code: &str) -> bool {
    let code = joined(&shipped(code));
    KEY_READS.iter().any(|r| {
        reads(&code, r)
            || r.strip_suffix('(')
                .is_some_and(|name| path_ends_with(&code, name))
    })
}

/// `read` 가 낱말로 나오는지. `Event::Key` 가 `WindowEvent::KeyboardInput` 에 걸리지 않게 앞뒤를 본다. 앞 글자가
/// 낱말 글자면 다른 이름의 꼬리라 보지 않는다(`count_and_consume_key(` 는 따로 둔다).
fn reads(code: &str, read: &str) -> bool {
    code.match_indices(read).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + read.len()..].chars().next();
        !before.is_some_and(is_ident)
            && (read.ends_with('(') || !after.is_some_and(is_ident))
            && !is_channel_call(code, at, read)
    })
}

/// 팝업 키 통로(`PopupKeys`)의 `consume_key(` 호출인지. 앞이 `keys.` 이고 그 앞이 낱말 글자가 아니다
/// (`cx.keys.consume_key(`·`keys.consume_key(`). 통로는 이번 프레임 키 주인에게만, 선언 소비 집합 안의 누름만
/// 주므로 egui 입력을 직접 읽는 것이 아니다.
fn is_channel_call(code: &str, at: usize, read: &str) -> bool {
    read == "consume_key("
        && code[..at]
            .strip_suffix("keys.")
            .is_some_and(|rest| !rest.chars().next_back().is_some_and(is_ident))
}

/// 경로가 `::name` 으로 끝나는 자리가 있는지(뒤에 낱말 글자가 이어지지 않는다).
fn path_ends_with(code: &str, name: &str) -> bool {
    let path = format!("::{name}");
    code.match_indices(&path)
        .any(|(at, _)| !code[at + path.len()..].chars().next().is_some_and(is_ident))
}

/// 시험 조건부 항목(`#[cfg(test)]`)을 비운 본문(공유 파서). 줄 번호는 그대로다.
fn shipped(code: &str) -> String {
    crate::cfg_predicate::blank_gated_lines(code, "test")
}

/// 폴더 뿌리와 하한. 측정은 develop에서 닿는 lane 기점 `fbdbca1914`의 `git ls-tree` `.rs` 수다. 그 뒤 lane 커밋이
/// `src/adapters/ui`에 popup 키 파일 셋을 더해 시험 트리에서는 277개를 모은다.
const ROOTS: [(&str, Floor); 5] = [
    (
        "src/adapters/ui",
        Floor {
            min: 250,
            measured: 274,
            measured_on: "2026-11-21",
            counted_on: CountedOn::Tree("fbdbca1914"),
            why_this_gap: "UI 어댑터 파일은 기능 이동·통합으로 수십 개씩 줄 수 있어 약 1할의 여유를 둔다. 뿌리 경로가 틀리거나 비면 0이라 이 하한에서 걸린다.",
        },
    ),
    (
        "crates/tasty-ui-widgets/src",
        Floor {
            min: 120,
            measured: 137,
            measured_on: "2026-11-21",
            counted_on: CountedOn::Tree("fbdbca1914"),
            why_this_gap: "공용 위젯 파일은 위젯 통합으로 줄 수 있어 약 1할의 여유를 둔다. 뿌리 경로가 틀리거나 비면 0이라 이 하한에서 걸린다.",
        },
    ),
    (
        "crates/tasty-sidebar/src",
        Floor {
            min: 8,
            measured: 11,
            measured_on: "2026-12-09",
            counted_on: CountedOn::Tree(
                "0e817ff9fb 의 src/adapters/ui/sidebar 아래 view·widgets 파일 8개에 crate로 옮기며 더한 lib·keycap·loading 3개",
            ),
            why_this_gap: "사이드바 뷰 파일은 레일 제거와 위젯 통합으로 몇 개 줄 수 있어 셋의 여유를 둔다. 뿌리 경로가 틀리거나 비면 0이라 이 하한에서 걸린다.",
        },
    ),
    (
        "crates/tasty-egui-theme/src",
        Floor {
            min: 2,
            measured: 2,
            measured_on: "2026-11-27",
            counted_on: CountedOn::Tree("49a2911ad5"),
            why_this_gap: "파일이 lib.rs와 overlay_edge.rs 둘뿐이라(그 뒤 lane 커밋이 unfocused_popup.rs 를 더해 시험 트리에서는 셋) 여유 없이 둘로 둔다. 뿌리 경로가 틀리거나 비면 이 하한에서 걸린다.",
        },
    ),
    (
        "src/view/file_chooser",
        Floor {
            min: 2,
            measured: 2,
            measured_on: "2026-11-21",
            counted_on: CountedOn::Tree("fbdbca1914"),
            why_this_gap: "파일이 window.rs와 folder_tests.rs 둘뿐이고 지금 분류할 제품 키 읽기가 없어, 하한이 없으면 뿌리가 틀리거나 비어도 양방향 대조가 통과한다. 그래서 여유 없이 둘로 둔다.",
        },
    ),
];

/// 폴더 뿌리 대신 하나씩 읽는 파일. 그 폴더의 다른 파일은 이 가드의 범위가 아니다.
const FILES: [&str; 5] = [
    "crates/tasty-tutorial/src/topics.rs",
    "src/plugin_bridge/popup_render.rs",
    "src/plugin_bridge/popup_render/plugin_keys.rs",
    "src/view/file_chooser.rs",
    "src/view/settings/ui.rs",
];

/// 본문을 가린 뒤 판정하는 함수(파일, 함수 이름, 이유). 모든 시험이 가린 본문을 본다.
const KEY_READ_FNS: [(&str, &str, &str); 2] = [
    (
        "src/plugin_bridge/popup_render.rs",
        "collect_mesh_popup_input",
        "plugin mesh 팝업 입력을 직렬화하는 경계다. 키 주인일 때(has_key_focus) 키·글자·IME·편집 사건을 plugin 에 넘긴다",
    ),
    (
        "src/plugin_bridge/popup_render/plugin_keys.rs",
        "pass_keys",
        "plugin 키 결속(PluginKeyBindings)이 읽는 이 패스 키 사건 목록이다. 결속 판정과 그리지 않는 인스턴스의 뗌 전송이 이 한 목록을 읽는다",
    ),
];

/// `code` 에서 `fn name` 본문(`{ … }`)의 줄바꿈 아닌 글자를 공백으로 가린다. 줄 번호는 그대로다.
fn blank_fn_body(code: &str, rel: &str, name: &str) -> String {
    let sig = format!("fn {name}(");
    let at = code
        .find(&sig)
        .unwrap_or_else(|| panic!("{rel} 에 fn {name} 이 없다. KEY_READ_FNS 를 고친다"));
    let params = at + sig.len() - 1;
    let close = matching_delim(code, params).unwrap_or_else(|| panic!("{rel}::{name} 매개변수"));
    let open = close
        + code[close..]
            .find('{')
            .unwrap_or_else(|| panic!("{rel}::{name} 본문"));
    let end = matching_delim(code, open).unwrap_or_else(|| panic!("{rel}::{name} 본문 끝"));
    code.char_indices()
        .map(|(i, c)| {
            if i > open && i < end && c != '\n' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn is_test_file(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or_default();
    name.ends_with("_tests.rs")
        || name == "tests.rs"
        || rel.contains("/tests/")
        || rel.contains("virtual_tests/")
}

fn source_text(path: &std::path::Path, rel: &str) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n")
}

/// 가드가 보는 제품 파일(저장소 상대 경로 `/` 구분)과 문자열·주석을 가린 본문.
fn scanned_sources() -> Vec<(String, String)> {
    let root = repo_root();
    let mut out = Vec::new();
    for (dir, floor) in &ROOTS {
        let walked = walk_with_floor(
            &root.join_local(dir),
            &root,
            floor,
            Descend::Everything,
            &|w: &Walked| w.rel.ends_with(".rs"),
        )
        .unwrap_or_else(|why| panic!("{why}"));
        for w in walked {
            let text = source_text(&w.path, &w.rel);
            out.push((w.rel, text));
        }
    }
    for rel in FILES {
        let text = source_text(&root.join_local(rel), rel);
        out.push((rel.to_string(), text));
    }
    out.into_iter()
        .filter(|(rel, _)| !is_test_file(rel))
        .map(|(rel, text)| {
            let masked = crate::source_text::mask_non_code_aligned(&text);
            let masked = KEY_READ_FNS
                .iter()
                .filter(|(file, _, _)| *file == rel)
                .fold(masked, |code, (_, name, _)| {
                    blank_fn_body(&code, &rel, name)
                });
            (rel, masked)
        })
        .collect()
}

#[test]
fn every_direct_key_read_is_classified() {
    // 문자열·주석 안의 괄호와 낱말은 가린 본문을 본다.
    let found: BTreeSet<String> = scanned_sources()
        .into_iter()
        .filter(|(_, code)| reads_keys(code))
        .map(|(rel, _)| rel)
        .collect();

    let listed: BTreeSet<String> = POPUP_BODIES
        .iter()
        .chain(GATE_AND_OWNER_BUTTONS)
        .copied()
        .chain(OUTSIDE_POPUPS.iter().map(|(f, _)| *f))
        .map(str::to_string)
        .collect();
    let unclassified: Vec<&String> = found
        .iter()
        .filter(|f| !listed.contains(*f) && !is_shared_widget(f))
        .collect();
    assert!(
        unclassified.is_empty(),
        "egui 키 입력을 직접 읽는 새 파일이다. 팝업 본문이면 문 안에서만 그려지는지 확인하고 POPUP_BODIES 에, 아니면 이유와 함께 OUTSIDE_POPUPS 에 넣는다: {unclassified:?}"
    );
    let stale: Vec<&String> = listed.iter().filter(|f| !found.contains(*f)).collect();
    assert!(
        stale.is_empty(),
        "목록의 파일이 더는 키를 직접 읽지 않는다. 목록에서 뺀다: {stale:?}"
    );
}

/// 키 읽기 판정이 각 형태와 나눠 쓴 형태를 잡고, 다른 이름의 꼬리와 낱말 사이 공백에는 걸리지 않는다.
#[test]
fn the_key_read_scan_catches_each_form() {
    for code in [
        "i.consume_shortcut(&s)",
        "i.count_and_consume_key(m, k)",
        "i.num_presses(k)",
        "matches!(e, egui::Event::Copy)",
        "matches!(e, egui::Event::Cut)",
        "i.key_pressed\n    (k)",
        "i\n    .consume_key(m, k)",
        "egui::Event::\n    Key { .. }",
        "egui::Event ::Paste(p)",
        "let read = egui::InputState::num_presses;",
        "let down = egui::InputState::key_down;",
        "i.keys_down.contains(&k)",
        "tasty_key_match::consume_binding_egui(&b, i, s)",
        "any_binding_pressed_egui\n    (&b, i, s)",
        "#[cfg(test)]\nfn helper(\n    i: &InputState,\n) -> bool {\n    i.key_pressed(k)\n}",
    ] {
        assert!(reads_keys(code), "잡지 못했다: {code}");
    }
    for code in [
        "WindowEvent::KeyboardInput { .. }",
        "my_key_pressed(k)",
        "let key_pressed = 1;",
        "return key_pressed_count",
        "my_consume_binding_egui(&b)",
        "#[cfg(test)]\nmod t {\n    fn f(i: &InputState) -> bool { i.key_pressed(k) }\n}",
        "#[cfg(test)]\nfn f(i: &InputState) -> bool {\n    i.key_pressed(k)\n}",
        "cx.keys.consume_key(m, k)",
        "keys\n    .consume_key(m, k)",
    ] {
        assert!(!reads_keys(code), "키 읽기가 아닌데 걸렸다: {code}");
    }
    assert_eq!(draw_fn_uses("PopupDef { draw_fn: f, keys }").len(), 0);
    assert_eq!(
        draw_fn_uses("let d = PopupDef { draw_fn: f, keys };").len(),
        0
    );
    assert_eq!(draw_fn_uses("defs.push(PopupDef { draw_fn: f });").len(), 0);
    assert_eq!(
        draw_fn_uses("vec![PopupDef { draw_fn: f }, other]").len(),
        0
    );
    assert_eq!(draw_fn_uses("pub draw_fn: DrawFn,").len(), 0);
    assert_eq!(
        draw_fn_uses(
            "match def { E::A(PopupDef { draw_fn: b, .. }, _) | E::B(PopupDef { draw_fn: b, .. }) => b }"
        )
        .len(),
        2,
        "갈래 대안의 두 패턴"
    );
    for code in [
        "let w = Wrapper { def: PopupDef { draw_fn: f }, x };",
        "let w = Pair(PopupDef { draw_fn: f }, y);",
        "if on { PopupDef { draw_fn: f } } else { other }",
        "defs.iter().map(|d| PopupDef { draw_fn: d.f }).collect()",
        "match k { K::A => PopupDef { draw_fn: f }, K::B => g }",
    ] {
        assert_eq!(draw_fn_uses(code).len(), 0, "리터럴인데 걸렸다: {code}");
    }
    for code in [
        "let f = def.draw_fn;",
        "let f = def\n    .draw_fn;",
        "let PopupDef { draw_fn, .. } = def;",
        "let PopupDef { draw_fn: body, .. } = def;",
        "if let Some(PopupDef { draw_fn: body, .. }) = def {",
        "match def { PopupDef { draw_fn: body, .. } => body }",
        "|PopupDef { draw_fn: body, .. }| body",
        "let (PopupDef { draw_fn: b, .. }, x) = pair;",
        "let [PopupDef { draw_fn: b, .. }, _] = defs;",
        "let Some((PopupDef { draw_fn: b, .. }, _)) = found else { return };",
        "let Pair(PopupDef { draw_fn: b, .. }, y) = pair;",
        "let Wrapper { def: PopupDef { draw_fn: b, .. } } = w;",
        "let Wrapper { def: PopupDef { draw_fn: b, .. }, x } = w;",
        "|PopupDef { draw_fn: b, .. }, x| b",
        "for PopupDef { draw_fn: b, .. } in defs {",
        "for (PopupDef { draw_fn: b, .. }, n) in defs.zip(0..) {",
        "match def { PopupDef { draw_fn: body, .. } if enabled => body, _ => fallback }",
        "(def.draw_fn)(ui)",
        "run(def.draw_fn)",
    ] {
        assert_eq!(draw_fn_uses(code).len(), 1, "잡지 못했다: {code}");
    }
}

/// 키를 직접 읽지 않는 팝업 본문 파일. 키를 읽는 위젯을 부르는 호출자로만 본다.
const POPUP_BODIES_WITHOUT_KEY_READS: &[&str] = &[
    "src/adapters/ui/dialog.rs",
    "src/adapters/ui/info_modal.rs",
    "src/adapters/ui/mouse_capture_menu.rs",
    "src/adapters/ui/popup/approval.rs",
    "src/adapters/ui/popup/command_palette.rs",
    "src/adapters/ui/popup/confirm_close_remote.rs",
    "src/adapters/ui/popup/confirm_delete_category.rs",
    "src/adapters/ui/popup/confirm_force_detach_workspace.rs",
    "src/adapters/ui/popup/convert.rs",
    "src/adapters/ui/popup/workflow_list.rs",
    "src/adapters/ui/popup/file_handler_picker.rs",
    "src/adapters/ui/popup/file_picker.rs",
    "src/adapters/ui/popup/file_picker/folder.rs",
    "src/adapters/ui/popup/port_scanner.rs",
    "src/adapters/ui/popup/preset_apply.rs",
    "src/adapters/ui/popup/remote_attach.rs",
    "src/adapters/ui/popup/remote_attach/nav.rs",
    "src/adapters/ui/popup/remote_tool.rs",
    "src/adapters/ui/popup/script_confirm.rs",
    "src/adapters/ui/popup/transfer.rs",
    "src/adapters/ui/restore_notice.rs",
    "src/adapters/ui/search_bar.rs",
    "src/adapters/ui/tools_menu.rs",
    "src/adapters/ui/tutorial/topic_popup.rs",
];

/// 팝업 층 파일이 불러도 되는, 키를 읽는 공용 위젯 파일 짝(부른 쪽, 위젯, 이유). 이 밖의 짝은 없다.
const WIDGET_CALLS: &[(&str, &str, &str)] = &[
    (
        "src/adapters/ui/dialog.rs",
        "crates/tasty-ui-widgets/src/explorer_name_edit.rs",
        "이름만 같은 짝이다. dialog.rs 는 자기 파일의 explorer_name_error 를 부르고 이 위젯의 공개 함수는 부르지 않는다",
    ),
    (
        "src/adapters/ui/popup/workflow_list.rs",
        "crates/tasty-ui-widgets/src/multi_select.rs",
        "다중 선택 드롭다운이 열린 동안 자기 Esc 로 목록을 닫는다",
    ),
    (
        "src/adapters/ui/restore_notice.rs",
        "crates/tasty-ui-widgets/src/restore_notice.rs",
        "복원 안내(keyboard None)는 카드 안쪽 포커스로 Esc 를 읽는다",
    ),
    (
        "src/adapters/ui/popup/port_scanner.rs",
        "crates/tasty-egui-theme/src/unfocused_popup.rs",
        "열 선택기가 열린 동안 자기 Esc 로 닫고 포커스를 Columns 버튼으로 돌린다. 본문 문 안에서 그려 키 주인이 아니면 Esc 가 입력에서 빠진다",
    ),
];

/// 팝업 층 파일 가운데 키를 읽어도 되는 파일. 키 통로 자체, 창의 입력 끊기, 시험 지원이다.
const KEY_READ_FILES: [&str; 4] = [
    "src/adapters/ui/popup/body_keys.rs",
    "src/adapters/ui/popup/keys.rs",
    "src/adapters/ui/popup/frame_keys.rs",
    "src/adapters/ui/popup/window_input_test_support.rs",
];

/// 파일의 직접 키 읽기 자리 `파일:줄:형태`. 읽기가 없으면 비어 있고, 줄을 넘어 나눠 쓴 형태만 있으면 줄 대신 `?`다.
fn key_read_sites(rel: &str, code: &str) -> Vec<String> {
    if !reads_keys(code) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (n, line) in shipped(code).lines().enumerate() {
        let line = joined(line);
        for r in KEY_READS {
            if reads(&line, r)
                || r.strip_suffix('(')
                    .is_some_and(|name| path_ends_with(&line, name))
            {
                out.push(format!("{rel}:{}:{r}", n + 1));
            }
        }
    }
    if out.is_empty() {
        out.push(format!("{rel}:?:여러 줄에 나눠 쓴 키 읽기"));
    }
    out
}

/// 팝업 층 파일(`is_popup_layer`)의 출하 줄은 egui 키 입력을 직접 읽지 않는다. 키 통로 파일(`KEY_READ_FILES`)과 가린
/// 함수 본문(`KEY_READ_FNS`)만 예외다.
#[test]
fn popup_layer_reads_no_keys_directly() {
    let violations: Vec<String> = scanned_sources()
        .into_iter()
        .filter(|(rel, _)| is_popup_layer(rel) && !KEY_READ_FILES.contains(&rel.as_str()))
        .flat_map(|(rel, code)| key_read_sites(&rel, &code))
        .collect();
    assert!(
        violations.is_empty(),
        "팝업 층이 egui 키 입력을 직접 읽는다. 본문 키 통로(cx.keys)로 읽는다: {violations:?}"
    );
    for file in KEY_READ_FILES {
        assert!(
            is_popup_layer(file),
            "{file} 은 팝업 층 파일이 아니다. 목록에서 뺀다"
        );
    }
}

fn is_popup_layer(rel: &str) -> bool {
    rel == "crates/tasty-ui-widgets/src/file_picker.rs"
        || rel.starts_with("crates/tasty-ui-widgets/src/file_picker/")
        || rel.starts_with("src/adapters/ui/popup/")
        || POPUP_BODIES.contains(&rel)
        || POPUP_BODIES_WITHOUT_KEY_READS.contains(&rel)
        || FILES.contains(&rel)
        || rel.starts_with("src/view/file_chooser/")
}

/// 줄 머리 `pub fn 이름`의 이름들(자유 함수).
fn free_fns(code: &str) -> Vec<String> {
    code.lines()
        .filter_map(|line| line.strip_prefix("pub fn "))
        .map(|rest| {
            rest.chars()
                .take_while(|c| is_ident(*c))
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// 낱말 경계 뒤 `name` 과 `(`(사이 공백 허용)가 나오는지.
fn calls(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let rest = code[at + name.len()..].trim_start();
        !before.is_some_and(is_ident)
            && !code[at + name.len()..].chars().next().is_some_and(is_ident)
            && rest.starts_with('(')
    })
}

/// 팝업 층 파일이 부르는 공용 위젯은 키를 읽지 않는다. 예외는 `WIDGET_CALLS` 의 짝뿐이다.
#[test]
fn a_popup_layer_calls_no_key_reading_widget() {
    let sources = scanned_sources();
    let widgets: Vec<(String, Vec<String>)> = sources
        .iter()
        .filter(|(rel, code)| is_shared_widget(rel) && reads_keys(code))
        .map(|(rel, code)| (rel.clone(), free_fns(&shipped(code))))
        .collect();
    let found: BTreeSet<(String, String)> = sources
        .iter()
        .filter(|(rel, _)| is_popup_layer(rel))
        .flat_map(|(caller, code)| {
            let code = shipped(code);
            widgets
                .iter()
                .filter(|(_, names)| names.iter().any(|n| calls(&code, n)))
                .map(|(widget, _)| (caller.clone(), widget.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    let pinned: BTreeSet<(String, String)> = WIDGET_CALLS
        .iter()
        .map(|(c, w, _)| (c.to_string(), w.to_string()))
        .collect();
    let new: Vec<_> = found.difference(&pinned).collect();
    assert!(
        new.is_empty(),
        "팝업 층 파일이 키를 읽는 공용 위젯을 부른다. 위젯의 키 읽기를 부른 쪽 키 통로로 옮긴다: {new:?}"
    );
    let gone: Vec<_> = pinned.difference(&found).collect();
    assert!(
        gone.is_empty(),
        "WIDGET_CALLS 의 짝이 더는 없다. 목록에서 뺀다: {gone:?}"
    );
}
