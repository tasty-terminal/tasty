//! 사용자에게 보이는 하드코딩 문자열을 찾는다. 번역 정책과 예외는 docs/dev-guide/i18n.md에 있다.
//! 자동 실행 경로는 docs/dev-guide/ci-gates.md에 있다.
//!
//! 호출 형태와 문자 패턴을 검사하므로 모든 사용자 문구를 찾는 것은 아니다.
//! - W: egui 위젯 인자에서 연속 영문자 두 개 또는 CJK를 찾는다.
//! - H: hint_text는 예시 식별자를 허용하고 문장 형태(공백과 네 글자 이상 영단어)·CJK를 찾는다.
//!   색을 정하는 헬퍼 `tasty_egui_theme::hint_text(theme, ..)`는 같은 줄의 두 번째 인자를 본다.
//! - N/F/E: 네이티브 메뉴, unwrap_or 폴백, 출력 매크로에서 문장·대문자 시작 영단어·CJK를 찾는다.
//!   소문자 한 단어는 식별자일 수 있어 허용하지만 실제 화면에 표시한다면 번역해야 한다.
//! - P: PushNotification의 title 리터럴을 찾는다.
//! - P2: 알림·승인 요청을 만드는 함수와 그 함수가 부르는 같은 파일 함수에서 `format!` 첫 인자의 CJK를 찾는다
//!   (범위와 못 잡는 것은 `find_notice_format_literals`).
//! - C: tasty-cli의 clap 도움말 주석과 about/help 속성에서 CJK를 찾는다. 영어 도움말은 허용한다.
//!
//! 키 이름·언어 이름·폰트 예시·단위·제품명 등은 허용 토큰으로 둔다.
//! 구조 출력·갤러리·데모·시뮬레이터·debug 경로 등은 아래 경로 목록으로 제외한다.
//! tracing 로그는 대상 호출에 없으며 테스트 아이템과 주석 줄도 제외한다.
//! 알려진 미수정 문구는 PENDING_FIX_LITERALS에 고칠 방법과 함께 기록하고, 사라지면 항목을 지운다.

use tasty_doc_guards::cfg_predicate as cfg_span;
use tasty_doc_guards::local_path::LocalPathExt as _;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 스캔에서 통째로 제외하는 경로 접두 — (접두, 이유).
const ALLOWLIST_PATH_PREFIXES: &[(&str, &str)] = &[
    (
        "crates/tasty-gallery/",
        "갤러리는 영어 예시를 표시하는 카탈로그다(i18n.md 공용 위젯 절).",
    ),
    ("crates/tasty-tui-simulator/", "테스트용 TUI 시뮬레이터"),
    (
        "crates/tasty-doc-guards/src/source_guards/",
        "tasty-doc-guards의 lib.rs에서 cfg(test)로 선언한 테스트 전용 모듈이다.",
    ),
    (
        "src/source_guards/",
        "src/lib.rs에서 cfg(test)로 선언한 테스트 전용 모듈이다. 이 검사는 다른 파일의 모듈 선언을 따라가지 못하므로 경로로 제외한다.",
    ),
    (
        "crates/tasty-cli/src/format.rs",
        "tasty list 구조 출력의 고정 토큰 — 기계 파싱 대상 (i18n.md 예외, t() 미사용이 컨벤션)",
    ),
    (
        "crates/tasty-platform/src/crash_report.rs",
        "panic hook — 번역 테이블이 없을 수 있고 crash 문구는 리포트 대조용으로 고정",
    ),
    (
        "crates/tasty-cli/src/help.rs",
        "clap 도움말 보강 출력 — clap 의 영어 about 텍스트와 한 화면에 섞여 나오므로 같은 언어(i18n.md clap 예외)",
    ),
    (
        "src/boot/single_instance/launch_log.rs",
        "launch.log 진단 줄과 그 stderr 사본이다. 내부 진단 로그와 같은 자리이며 사용자 표면이 아니다(i18n.md 예외). release stderr tracing은 warn 이상만 보여 eprint를 쓰므로 .githooks/pre-commit C.11도 같은 파일을 면제한다.",
    ),
    (
        "crates/tasty-doc-guards/src/bin/",
        "개발자용 검사 도구의 진단이다. 의존성이 없는 크레이트이므로 번역 테이블을 추가하지 않는다(docs/dev-guide/guard-verification.md). 바이너리 경로만 제외한다.",
    ),
];

/// 리터럴 그대로 허용하는 토큰 — 번역하면 의미가 변하는 고유명사·식별자(i18n.md).
const LITERAL_TOKEN_ALLOWLIST: &[&str] = &[
    // EmptySurface::type_name의 기존 IPC type 식별자. 번역 대상 표시 문구가 아니다.
    "Empty",
    // Windows 점프 목록이 tasty.exe에 넘기는 CLI 하위 명령.
    "new window",
    // 수식키 · 키 이름
    "Ctrl",
    "Alt",
    "Shift",
    "Cmd",
    "Command",
    "Option",
    "Super",
    "Meta",
    "Win",
    "Fn",
    "Esc",
    "Escape",
    "Enter",
    "Return",
    "Tab",
    "Space",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    // 폰트 프리뷰 · 언어 이름
    "AaBbCcDdEeFfGg",
    "English",
    "한국어",
    "日本語",
    "简体中文",
    // 단위
    "KiB",
    "MiB",
    "GiB",
    "KB",
    "MB",
    "GB",
    "ms",
    "px",
    "fps",
    "Hz",
    // 제품명
    "Tasty",
    // 프로토콜 토큰 — Windows webview 가 원격 차단에 돌려주는 HTTP 403 reason phrase
    "Blocked",
    // Windows 클립보드 형식 이름. RegisterClipboardFormatW 에 넘기는 식별자다(Explorer 와 같아야 한다).
    "Preferred DropEffect",
];

/// 알려진 잔존 위반 — (파일, 리터럴, 고칠 방법). 여기 있는 동안은 실패로 치지 않되,
/// 사라지면(=고쳐지면) 항목을 지우라고 fail 한다. 새 위반을 여기 넣어 덮지 않는다.
const PENDING_FIX_LITERALS: &[(&str, &str, &str)] = &[
    (
        "src/adapters/ipc/handler/observe/telemetry/session.rs",
        "(시작 없음)",
        "IPC 응답 텍스트에 한국어 하드코딩 — t() 또는 언어 중립 토큰",
    ),
    (
        "src/adapters/ipc/handler/observe/telemetry/session.rs",
        "(끝 없음)",
        "IPC 응답 텍스트에 한국어 하드코딩 — t() 또는 언어 중립 토큰",
    ),
];

/// CLI 도움말의 /// 줄을 루트별로 센다. 한 루트의 수집 실패가 다른 결과에 가려지지 않아야 한다.
/// 2026-09-07 cfg 제외 전 측정: commands/ 1456줄, commands.rs 0줄, lib.rs 81줄.
/// None은 줄 하한이 없다는 뜻이며, 모든 루트에는 별도로 파일 존재 검사를 적용한다.
/// 실제 도움말이 줄었다면 cfg 제외 전후를 다시 측정해 해당 하한을 검토한다.
const CLAP_DOC_ROOTS: &[(&str, Option<usize>)] = &[
    ("crates/tasty-cli/src/commands", Some(800)),
    ("crates/tasty-cli/src/commands.rs", None),
    ("crates/tasty-cli/src/lib.rs", Some(40)),
];

const PRUNE_DIRS: &[&str] = &["target", "dist", ".worktree", ".git", "node_modules"];

/// 로컬 경로를 문서 인용으로 오인하지 않도록 순회용 이름을 조립한다.
const LOCAL_HEAD: &str = "claude";
const LOCAL_TAIL: &str = "-workspace";

fn is_pruned(name: &str) -> bool {
    PRUNE_DIRS.contains(&name)
        || name
            .strip_prefix('.')
            .is_some_and(|rest| rest == LOCAL_HEAD || rest == format!("{LOCAL_HEAD}{LOCAL_TAIL}"))
}

/// 단일 인자 위젯 호출 — 뒤에 오는 리터럴에 엄격 판정(W).
const WIDGET_CALLS: &[&str] = &[
    "ui.label(",
    "ui.button(",
    "ui.heading(",
    "ui.small(",
    "ui.strong(",
    "ui.weak(",
    "ui.monospace(",
    "ui.code(",
    "ui.small_button(",
    "ui.link(",
    "RichText::new(",
    "Button::new(",
    "Label::new(",
    "CollapsingHeader::new(",
    ".on_hover_text(",
    ".on_disabled_hover_text(",
];

/// OS 네이티브 호출 — 뒤에 오는 리터럴에 식별자 허용 판정(N).
const NATIVE_CALLS: &[&str] = &[
    "NSString::from_str(",
    "MenuItem::new(",
    "MenuItem::submenu(",
    ".with_tooltip(",
    "w!(",
];

/// 폴백 호출 — (F).
const FALLBACK_CALLS: &[&str] = &["unwrap_or(", "unwrap_or_else(|| ", "unwrap_or_else(|_| "];

/// pre-commit C.11이 검사 패턴을 실제 호출로 오인하지 않도록 조립한다.
const PRINT_CALLS: &[&str] = &[
    concat!("println", "!("),
    concat!("eprintln", "!("),
    concat!("print", "!("),
    concat!("eprint", "!("),
];

fn root() -> PathBuf {
    tasty_doc_guards::repo_root()
}

fn rel_of(file: &Path) -> String {
    file.strip_prefix(root())
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 스캔 대상 — `src/**/*.rs` + `crates/*/src/**/*.rs`. 테스트 파일·debug 디렉토리·
/// build 스크립트·allowlist 접두는 제외.
fn is_scan_target(rel: &str) -> bool {
    if !rel.ends_with(".rs") || rel.ends_with("/build.rs") || rel == "build.rs" {
        return false;
    }
    let in_crate_src = rel
        .strip_prefix("crates/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, after)| after.starts_with("src/"));
    if !(rel.starts_with("src/") || in_crate_src) {
        return false;
    }
    if rel.contains("/tests/") || rel.ends_with("/tests.rs") || rel.ends_with("_tests.rs") {
        return false;
    }
    if rel.contains("/debug/") {
        return false; // 사용자 입력 재현 등 debug 전용 표면 (docs/principles/control-and-data.md)
    }
    !ALLOWLIST_PATH_PREFIXES
        .iter()
        .any(|(prefix, _)| rel.starts_with(prefix))
}

fn gather(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if is_scan_target(&rel_of(path)) {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // 이름이 다른 CARGO_TARGET_DIR도 캐시 표식으로 제외한다.
            if is_pruned(name) || tasty_doc_guards::is_build_cache_dir(&p) {
                continue;
            }
        }
        gather(&p, out);
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF   // Hangul Jamo
        | 0x3040..=0x30FF // Hiragana · Katakana
        | 0x3130..=0x318F // Hangul Compatibility Jamo
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7A3 // Hangul Syllables
    )
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(is_cjk)
}

/// 영문자 두 개가 연속으로 나오는가 — 단어 하나라도 사용자 문구로 본다.
fn has_word(s: &str) -> bool {
    s.as_bytes()
        .windows(2)
        .any(|w| w[0].is_ascii_alphabetic() && w[1].is_ascii_alphabetic())
}

/// 뒤에 붙는 문장부호(`…` / `:` / `.` / `!` / `?`)를 뗀 본문.
fn strip_trailing_punct(s: &str) -> &str {
    s.trim().trim_end_matches(['…', '.', ':', '!', '?', ' '])
}

/// 대문자로 시작하고 나머지가 소문자인 세 글자 이상의 영단어 하나(`Quit` / `Shell`).
fn is_capitalized_word(s: &str) -> bool {
    let s = strip_trailing_punct(s);
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && s.len() >= 3
        && chars.all(|c| c.is_ascii_lowercase())
}

/// 문장 형태 — 공백으로 나뉜 단어 중 네 글자 이상의 순수 영단어가 있다.
fn looks_like_sentence(s: &str) -> bool {
    s.contains(' ')
        && s.split_whitespace().any(|w| {
            let w = strip_trailing_punct(w).trim_end_matches(',');
            w.len() >= 4 && w.chars().all(|c| c.is_ascii_alphabetic())
        })
}

fn is_token_allowlisted(s: &str) -> bool {
    LITERAL_TOKEN_ALLOWLIST.contains(&s.trim())
}

/// W — 위젯 인자: 단어·CJK 면 위반.
fn strict_violation(lit: &str) -> bool {
    !is_token_allowlisted(lit) && (has_cjk(lit) || has_word(lit))
}

/// H — placeholder: 문장·CJK 만 위반.
fn hint_violation(lit: &str) -> bool {
    has_cjk(lit) || looks_like_sentence(lit)
}

/// N / F / E — 식별자는 허용, 대문자 영단어·문장·CJK 는 위반.
fn prose_violation(lit: &str) -> bool {
    !is_token_allowlisted(lit)
        && (has_cjk(lit) || looks_like_sentence(lit) || is_capitalized_word(lit))
}

/// `after` 가 (공백·`&` 뒤에) 문자열 리터럴로 시작하면 그 내용을 돌려준다.
fn leading_literal(after: &str) -> Option<&str> {
    let rest = after.trim_start().trim_start_matches('&').trim_start();
    let body = rest.strip_prefix('"')?;
    let mut prev_backslash = false;
    for (i, c) in body.char_indices() {
        if c == '"' && !prev_backslash {
            return Some(&body[..i]);
        }
        prev_backslash = c == '\\' && !prev_backslash;
    }
    None
}

/// 플레이스홀더 색 헬퍼의 글자 인자(최상위 첫 쉼표 뒤)가 리터럴이면 H 규칙으로 판정한다.
/// 호출이 여러 줄에 걸쳐도 놓치지 않게 파일 전체를 주석·리터럴을 가린 사본에서 괄호 짝으로 읽고,
/// 같은 바이트 위치의 리터럴은 주석만 가린 사본에서 꺼낸다. 둘째 인자 앞의 주석은 공백이 되고
/// 주석 안의 따옴표는 리터럴로 읽히지 않는다. `skipped[i]` 가 참인 줄(테스트 영역)에서 시작한
/// 호출은 건너뛴다. 돌려주는 줄 번호는 리터럴이 있는 줄이다.
fn find_hint_helper_calls(contents: &str, skipped: &[bool]) -> Vec<(usize, String)> {
    const HELPER: &str = "tasty_egui_theme::hint_text(";
    let code = tasty_doc_guards::source_text::mask_non_code_aligned(contents);
    let literals = tasty_doc_guards::source_text::mask_comments_aligned(contents);
    let line_of = |at: usize| code[..at].matches('\n').count();
    let mut out = Vec::new();
    for (pos, _) in code.match_indices(HELPER) {
        if skipped.get(line_of(pos)).copied().unwrap_or(false) {
            continue;
        }
        let open = pos + HELPER.len();
        let Some(comma) = top_level_comma(&code[open..]) else {
            continue;
        };
        let arg = open + comma + 1;
        if let Some(lit) = leading_literal(&literals[arg..])
            && hint_violation(lit)
        {
            let lit_at = arg + literals[arg..].find('"').unwrap_or(0);
            out.push((line_of(lit_at) + 1, format!("hint_text {lit:?}")));
        }
    }
    out
}

/// 여는 괄호 바로 뒤부터 짝이 되는 닫는 괄호 전까지에서 깊이 0의 첫 쉼표 위치.
fn top_level_comma(code: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in code.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            ',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// `line` 에서 `call` 뒤에 리터럴이 오는 자리를 전부 찾아 `judge` 로 판정한다.
fn find_calls(line: &str, calls: &[&str], judge: fn(&str) -> bool, out: &mut Vec<String>) {
    for call in calls {
        let mut from = 0;
        while let Some(pos) = line[from..].find(call) {
            let start = from + pos;
            from = start + call.len();
            // `w!(` 가 `anyhow!(` 의, `println!(` 이 `eprintln!(` 의 접미로 걸리지 않게 —
            // 패턴이 식별자 문자로 시작하면 바로 앞 글자는 식별자 문자가 아니어야 한다.
            let starts_with_ident = call
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            let preceded_by_ident = line[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if starts_with_ident && preceded_by_ident {
                continue;
            }
            if let Some(lit) = leading_literal(&line[from..])
                && judge(lit)
            {
                out.push(format!(
                    "{} {lit:?}",
                    call.trim_end_matches('(').trim_end_matches('!')
                ));
            }
        }
    }
}

/// P — `PushNotification {` 이후 몇 줄 안의 `title: "…"`.
fn find_notification_title(lines: &[&str], idx: usize) -> Option<String> {
    if !lines[idx].contains("PushNotification") || !lines[idx].contains('{') {
        return None;
    }
    for line in lines.iter().skip(idx).take(8) {
        let trimmed = line.trim_start();
        if let Some(after) = trimmed.strip_prefix("title:") {
            if let Some(lit) = leading_literal(after)
                && strict_violation(lit)
            {
                return Some(format!("PushNotification title {lit:?}"));
            }
            return None;
        }
        if trimmed.starts_with('}') {
            return None;
        }
    }
    None
}

/// P2 — 알림·승인 요청을 만드는 함수가 문구를 `format!`으로 조립하면 첫 인자 리터럴의 CJK를 찾는다.
/// 범위는 `PushNotification {` / `ApprovalRequest {` 생성식이 든 함수의 시작부터 그 생성식 끝까지와,
/// 그 범위가 이름으로 부르는 같은 파일 함수의 본문이다. 구조체 패턴은 생성식이 아니다. 제품 함수 안의
/// 테스트 영역(`#[cfg(test)]` 문·블록)에 든 호출과 `format!` 은 범위에 넣지 않는다.
/// 돌려주는 것은 (보고, 범위로 잡힌 함수 수)이고, 판독할 수 없는 match 는 보고 한 줄로 알린다.
/// 못 잡는 것: 다른 파일에서 만든 문자열, 두 단계 이상 건너 부르는 함수의 문자열, 영어 하드코딩(판정은
/// CJK만), 클로저·함수 인자 자리의 구조체 패턴(생성식으로 본다).
fn find_notice_format_literals(contents: &str) -> (Vec<(usize, String)>, usize) {
    let src = tasty_doc_guards::match_arms::Source::new(contents);
    let literals = tasty_doc_guards::source_text::mask_comments_aligned(contents);
    let tests = test_item_spans(&src.code, &literals);
    let in_test = |pos: usize| tests.iter().any(|r| r.contains(&pos));
    let fns: Vec<FnSpan> = fn_spans(&src.code)
        .into_iter()
        .filter(|f| !in_test(f.open))
        .collect();
    let mut out = Vec::new();
    let mut scopes: Vec<std::ops::Range<usize>> = Vec::new();
    let mut scoped_fns = BTreeSet::new();
    for at in notice_constructions(&src, &fns, &in_test, &mut out) {
        let Some(base) = enclosing(&fns, at) else {
            continue;
        };
        let Some(end) = struct_literal_end(&src.code, at) else {
            continue;
        };
        scoped_fns.insert(base.open);
        let scope = base.open..end;
        for callee in called_fns(&src.code, &scope, &fns, &in_test) {
            scoped_fns.insert(callee.open);
            scopes.push(callee.open..callee.close);
        }
        scopes.push(scope);
    }
    let mut starts = BTreeSet::new();
    for scope in &scopes {
        for lit in format_first_literals(&src.code, &literals, scope, &in_test) {
            let text = &contents[lit.clone()];
            if has_cjk(text) && starts.insert(lit.start) {
                out.push((src.line_of(lit.start), format!("notice format! {text:?}")));
            }
        }
    }
    (out, scoped_fns.len())
}

/// 본문이 있는 fn 하나 — 본문 `{` 와 짝 `}` 의 바이트 위치.
struct FnSpan {
    open: usize,
    close: usize,
    name: String,
}

const NOTICE_STRUCTS: &[&str] = &["PushNotification", "ApprovalRequest"];

/// P2 범위로 잡히는 함수 수의 하한. 판독이 죽어 0이 되는 것을 막는다.
/// 실제로 줄었다면 생성식 자리를 대조해 하한을 고친다.
const MIN_NOTICE_FNS: usize = 12;

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `code` 에서 낱말 `word` 가 나오는 자리(앞뒤가 식별자 글자가 아닌 곳).
fn word_positions(code: &str, word: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = at.checked_sub(1).map(|i| bytes[i]);
            let after = bytes.get(at + word.len()).copied();
            !before.is_some_and(is_ident_byte) && !after.is_some_and(is_ident_byte)
        })
        .collect()
}

/// `(`·`[`·`{` 하나와 짝이 되는 닫는 구분자의 위치. 마스킹 사본에서만 부른다.
fn matching_delim(code: &str, open: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `from` 뒤에서 괄호·대괄호 밖의 첫 `{` 블록. `;` 가 먼저 오면 `(None, ;위치)`.
fn item_block_after(code: &str, from: usize) -> (Option<(usize, usize)>, Option<usize>) {
    let bytes = code.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => return (matching_delim(code, i).map(|end| (i, end)), None),
            b'(' | b'[' => match matching_delim(code, i) {
                Some(end) => i = end + 1,
                None => return (None, None),
            },
            b';' => return (None, Some(i)),
            _ => i += 1,
        }
    }
    (None, None)
}

fn fn_spans(code: &str) -> Vec<FnSpan> {
    let mut out = Vec::new();
    for kw in word_positions(code, "fn") {
        let rest = &code[kw + 2..];
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue; // `fn(u32) -> u32` 같은 타입 자리.
        }
        if let (Some((open, close)), _) = item_block_after(code, kw + 2) {
            out.push(FnSpan { open, close, name });
        }
    }
    out
}

/// 위치를 품은 가장 안쪽 fn.
fn enclosing(fns: &[FnSpan], pos: usize) -> Option<&FnSpan> {
    fns.iter()
        .filter(|f| f.open < pos && pos < f.close)
        .min_by_key(|f| f.close - f.open)
}

/// 테스트 영역 — `test` 를 함의하는 `#[cfg(..)]` 속성(여러 줄 포함)이나 `#[test]` 가 붙은 항목 전체.
/// 항목 끝은 속성 뒤 괄호 밖의 첫 `{` 블록 끝, 없이 `;` 가 먼저 오면 그 `;` 다.
/// 파일 머리의 `#![cfg(test)]` 는 파일 전체다.
fn test_item_spans(code: &str, literals: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for (at, _) in code.match_indices("#[").chain(code.match_indices("#![")) {
        let open = at + code[at..].find('[').unwrap_or(0);
        let Some(close) = matching_delim(code, open) else {
            continue;
        };
        if !attribute_means_test(&literals[open + 1..close]) {
            continue;
        }
        if code[at..].starts_with("#![") {
            out.push(0..code.len());
            continue;
        }
        let end = match item_block_after(code, close + 1) {
            (Some((_, end)), _) => end,
            (None, Some(semi)) => semi,
            (None, None) => continue,
        };
        out.push(at..end + 1);
    }
    out
}

fn attribute_means_test(attr: &str) -> bool {
    let attr = attr.trim();
    if attr == "test" {
        return true;
    }
    attr.strip_prefix("cfg")
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|pred| cfg_span::implies(pred, "test"))
}

/// 생성식 후보 — 낱말 뒤 공백 다음이 `{` 이고, 테스트 영역과 패턴 구간 밖인 자리.
/// 후보를 품은 match 블록을 읽지 못하면 그 자리를 보고 줄로 남긴다(조용히 빠지지 않게).
fn notice_constructions(
    src: &tasty_doc_guards::match_arms::Source<'_>,
    fns: &[FnSpan],
    in_test: &dyn Fn(usize) -> bool,
    out: &mut Vec<(usize, String)>,
) -> Vec<usize> {
    let code = src.code.as_str();
    let mut found = Vec::new();
    for name in NOTICE_STRUCTS {
        for at in word_positions(code, name) {
            let after = code[at + name.len()..].trim_start();
            if !after.starts_with('{') || in_test(at) {
                continue;
            }
            let Some(f) = enclosing(fns, at) else {
                continue;
            };
            match in_pattern(src, f, at) {
                Ok(true) => {}
                Ok(false) => found.push(at),
                Err(e) => out.push((src.line_of(at), format!("{name} 판독 실패: {e}"))),
            }
        }
    }
    found
}

/// `at` 이 fn 본문 안의 패턴 구간(match 팔 패턴, `let` 패턴, `matches!` 인자)에 드는가.
fn in_pattern(
    src: &tasty_doc_guards::match_arms::Source<'_>,
    f: &FnSpan,
    at: usize,
) -> Result<bool, String> {
    let code = src.code.as_str();
    for block in src.match_blocks(f.open..f.close + 1)? {
        if block.contains(&at)
            && src
                .match_arms(block)?
                .iter()
                .any(|arm| arm.pattern.contains(&at))
        {
            return Ok(true);
        }
    }
    let in_let = word_positions(&code[..f.close], "let")
        .into_iter()
        .filter(|&kw| kw > f.open)
        .any(|kw| (kw..let_pattern_end(code, kw + 3)).contains(&at));
    let in_matches = code[f.open..f.close]
        .match_indices("matches!(")
        .filter_map(|(rel, _)| {
            let open = f.open + rel + "matches!".len();
            matching_delim(code, open).map(|close| open..close)
        })
        .any(|r| r.contains(&at));
    Ok(in_let || in_matches)
}

/// `let` 뒤 괄호 밖의 첫 단독 `=`(또는 `;`)의 위치. `==`·`=>`·`<=`·`>=`·`!=` 는 건너뛴다.
fn let_pattern_end(code: &str, from: usize) -> usize {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate().skip(from) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return i,
            b'=' if depth == 0 => {
                let prev = bytes.get(i.wrapping_sub(1)).copied();
                let next = bytes.get(i + 1).copied();
                let compound = matches!(prev, Some(b'=' | b'<' | b'>' | b'!'));
                if !compound && !matches!(next, Some(b'=' | b'>')) {
                    return i;
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

/// 생성식 `Name {` 의 닫는 `}` 위치.
fn struct_literal_end(code: &str, at: usize) -> Option<usize> {
    let open = at + code[at..].find('{')?;
    matching_delim(code, open)
}

/// 범위 안에서 `이름(`·`Self::이름(`·`self.이름(` 으로 부르는 같은 파일 fn(같은 이름의 정의 모두).
/// 테스트 영역 안의 호출은 세지 않는다.
fn called_fns<'a>(
    code: &str,
    scope: &std::ops::Range<usize>,
    fns: &'a [FnSpan],
    in_test: &dyn Fn(usize) -> bool,
) -> Vec<&'a FnSpan> {
    let names: BTreeSet<&str> = fns.iter().map(|f| f.name.as_str()).collect();
    let mut called = BTreeSet::new();
    for name in names {
        for at in word_positions(&code[..scope.end], name) {
            if at < scope.start || in_test(at) || !code[at + name.len()..].starts_with('(') {
                continue;
            }
            let before = &code[..at];
            let qualified_ok = if before.ends_with("::") {
                before.ends_with("Self::")
            } else if before.ends_with('.') {
                before.ends_with("self.")
            } else {
                !before.trim_end().ends_with("fn")
            };
            if qualified_ok {
                called.insert(name);
            }
        }
    }
    fns.iter()
        .filter(|f| called.contains(f.name.as_str()))
        .collect()
}

/// 범위 안, 테스트 영역 밖 `format!(` 의 첫 인자가 문자열 리터럴이면 그 리터럴 내용의 바이트 구간(따옴표 안쪽).
/// 시작은 주석만 가린 사본에서 공백을 건너뛴 첫 바이트이고, 끝은 같은 사본에서 이스케이프와
/// raw `#` 개수를 따라 읽은 닫는 따옴표다.
fn format_first_literals(
    code: &str,
    literals: &str,
    scope: &std::ops::Range<usize>,
    in_test: &dyn Fn(usize) -> bool,
) -> Vec<std::ops::Range<usize>> {
    word_positions(&code[..scope.end], "format")
        .into_iter()
        .filter(|&at| at >= scope.start && !in_test(at) && code[at..].starts_with("format!("))
        .filter_map(|at| {
            let arg = at + "format!(".len();
            let start = arg + (literals[arg..].len() - literals[arg..].trim_start().len());
            string_literal_body(literals, start)
        })
        .collect()
}

/// `start` 에서 시작하는 일반·raw 문자열 리터럴의 내용 구간.
fn string_literal_body(text: &str, start: usize) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    if bytes.get(start) == Some(&b'"') {
        let mut i = start + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => return Some(start + 1..i),
                _ => i += 1,
            }
        }
        return None;
    }
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let hashes = bytes[start + 1..]
        .iter()
        .take_while(|&&b| b == b'#')
        .count();
    let open = start + 1 + hashes;
    if bytes.get(open) != Some(&b'"') {
        return None;
    }
    let closer = format!("\"{}", "#".repeat(hashes));
    let end = open + 1 + text[open + 1..].find(&closer)?;
    Some(open + 1..end)
}

/// 테스트 아이템 본문만 건너뛰어 테스트 모듈 뒤의 제품 코드도 검사한다.
#[derive(Default)]
struct TestRegion {
    skipping: bool,
    depth: i32,
    opened: bool,
}

impl TestRegion {
    /// 이 줄이 테스트 영역이면 true.
    fn skip(&mut self, line: &str) -> bool {
        let trimmed = line.trim_start();
        if !self.skipping {
            if trimmed.starts_with("#[cfg(test)]") || trimmed.starts_with("#[test]") {
                self.skipping = true;
                self.depth = 0;
                self.opened = false;
                return true;
            }
            return false;
        }
        let (opens, closes) = brace_counts(line);
        if opens > 0 {
            self.opened = true;
        }
        self.depth += opens - closes;
        if self.opened {
            if self.depth <= 0 {
                self.skipping = false; // 본문 끝 — 이 줄까지 테스트 영역
            }
        } else if trimmed.ends_with(';') {
            self.skipping = false; // `#[cfg(test)] mod tests;` / `use …;` 한 줄 아이템
        }
        true
    }
}

/// 일반 문자열·중괄호 문자 리터럴·줄 주석 밖의 중괄호를 센다.
/// raw string을 별도로 해석하지 않아 테스트 범위를 잘못 판단할 수 있다.
fn brace_counts(line: &str) -> (i32, i32) {
    let mut opens = 0;
    let mut closes = 0;
    let mut in_str = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '\'' => {
                // 문자 리터럴 `'{'` / `'}'` — 라이프타임 `'a` 는 뒤에 중괄호가 오지 않아 무해.
                if let Some(&next) = chars.peek()
                    && (next == '{' || next == '}')
                {
                    chars.next();
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'/') => break,
            '{' => opens += 1,
            '}' => closes += 1,
            _ => {}
        }
    }
    (opens, closes)
}

/// 한 파일의 위반 목록 — (1-base 줄, 설명).
fn scan_file(contents: &str) -> Vec<(usize, String)> {
    scan_file_with_scopes(contents).0
}

/// 위반 목록과 P2 범위로 잡힌 함수 수.
fn scan_file_with_scopes(contents: &str) -> (Vec<(usize, String)>, usize) {
    let lines: Vec<&str> = contents.lines().collect();
    let mut found = Vec::new();
    let mut tests = TestRegion::default();
    let mut skipped = vec![false; lines.len()];
    for (idx, line) in lines.iter().enumerate() {
        if tests.skip(line) {
            skipped[idx] = true;
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let mut hits = Vec::new();
        find_calls(line, WIDGET_CALLS, strict_violation, &mut hits);
        find_calls(line, &[".hint_text("], hint_violation, &mut hits);
        find_calls(line, NATIVE_CALLS, prose_violation, &mut hits);
        find_calls(line, FALLBACK_CALLS, prose_violation, &mut hits);
        find_calls(line, PRINT_CALLS, prose_violation, &mut hits);
        if let Some(hit) = find_notification_title(&lines, idx) {
            hits.push(hit);
        }
        for hit in hits {
            found.push((idx + 1, hit));
        }
    }
    found.extend(find_hint_helper_calls(contents, &skipped));
    let (notice_hits, notice_fns) = find_notice_format_literals(contents);
    found.extend(notice_hits);
    found.sort();
    (found, notice_fns)
}

/// `hit` 가 PENDING 항목이면 그 (파일, 리터럴) 을 돌려준다.
fn pending_entry_of(rel: &str, hit: &str) -> Option<(&'static str, &'static str)> {
    PENDING_FIX_LITERALS
        .iter()
        .find(|(file, lit, _)| *file == rel && hit.ends_with(&format!("{lit:?}")))
        .map(|(file, lit, _)| (*file, *lit))
}

#[test]
fn no_hardcoded_user_facing_strings() {
    let mut files = Vec::new();
    gather(&root(), &mut files);
    files.sort();
    assert!(
        !files.is_empty(),
        "no source files scanned — path layout changed?"
    );

    let mut violations = Vec::new();
    let mut pending_seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut notice_fns = 0usize;
    for file in &files {
        let Ok(contents) = std::fs::read_to_string(file) else {
            continue;
        };
        let rel = rel_of(file);
        let (hits, scoped) = scan_file_with_scopes(&contents);
        notice_fns += scoped;
        for (line_no, hit) in hits {
            if let Some(entry) = pending_entry_of(&rel, &hit) {
                pending_seen.insert(entry);
                continue;
            }
            violations.push(format!("  {rel}:{line_no}: {hit}"));
        }
    }
    eprintln!(
        "scanned {} files, P2 notice-building functions {notice_fns}",
        files.len()
    );
    assert!(
        notice_fns >= MIN_NOTICE_FNS,
        "P2 범위로 잡힌 함수가 {notice_fns}개뿐이다(하한 {MIN_NOTICE_FNS}). 생성식·함수 판독이 죽지 않았는지 확인한다."
    );
    assert!(
        violations.is_empty(),
        "user-facing string literals must go through t() (docs/dev-guide/i18n.md). Move each to \
         lang/{{en,ko,ja,zh-Hans}}.toml, or if it is a fixed identifier register it in \
         LITERAL_TOKEN_ALLOWLIST / ALLOWLIST_PATH_PREFIXES with a reason \
         (docs/dev-guide/i18n.md 강제 테스트):\n{}",
        violations.join("\n")
    );
    let stale: Vec<String> = PENDING_FIX_LITERALS
        .iter()
        .filter(|(file, lit, _)| !pending_seen.contains(&(*file, *lit)))
        .map(|(file, lit, fix)| format!("  {file} {lit:?} ({fix})"))
        .collect();
    assert!(
        stale.is_empty(),
        "PENDING_FIX_LITERALS entries no longer occur — remove them:\n{}",
        stale.join("\n")
    );
}

fn gather_all_rs(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path.extension().is_some_and(|e| e == "rs") {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        gather_all_rs(&entry.path(), out);
    }
}

/// C — `///` 도움말 줄, 또는 `about = "…"` / `help = "…"` 리터럴에 CJK.
fn clap_doc_violation(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if let Some(doc) = trimmed.strip_prefix("///") {
        if has_cjk(doc) {
            return Some(format!("/// {}", doc.trim()));
        }
        return None;
    }
    for attr in ["about = ", "help = ", "long_about = ", "long_help = "] {
        if let Some(pos) = line.find(attr)
            && let Some(lit) = leading_literal(&line[pos + attr.len()..])
            && has_cjk(lit)
        {
            return Some(format!("{attr}{lit:?}"));
        }
    }
    None
}

#[test]
fn clap_help_text_is_english_only() {
    let mut violations = Vec::new();
    for (rel, min_doc_lines) in CLAP_DOC_ROOTS {
        let mut files = Vec::new();
        gather_all_rs(&root().join_local(rel), &mut files);
        files.sort();
        // 도움말 줄이 원래 없는 루트도 파일 수집 실패는 확인해야 한다.
        assert!(
            !files.is_empty(),
            "clap 도움말 루트 `{rel}`에서 Rust 파일을 찾지 못했다. CLAP_DOC_ROOTS의 경로와 수집을 확인한다."
        );

        let mut scanned_doc_lines = 0usize;
        for file in &files {
            let Ok(contents) = std::fs::read_to_string(file) else {
                continue;
            };
            let file_rel = rel_of(file);
            let src: Vec<&str> = contents.lines().collect();
            // doc 주석은 다음 아이템에 속하므로 test 속성 앞의 주석도 제외한다.
            let gated = cfg_span::cfg_gated_lines(&src, "test");
            for (idx, line) in src.iter().enumerate() {
                if gated[idx] {
                    continue;
                }
                if line.trim_start().starts_with("///") {
                    scanned_doc_lines += 1;
                }
                if let Some(hit) = clap_doc_violation(line) {
                    violations.push(format!("  {file_rel}:{}: {hit}", idx + 1));
                }
            }
        }

        if let Some(min) = min_doc_lines {
            assert!(
                scanned_doc_lines >= *min,
                "`{rel}`의 clap 도움말 후보가 {scanned_doc_lines}줄뿐이다(하한 {min}). cfg 제외 전의 /// 줄 수와 비교해 수집·제외 범위를 확인한다. 도움말이 실제로 줄었다면 해당 루트의 하한과 측정 근거를 함께 갱신한다."
            );
        }
    }

    assert!(
        violations.is_empty(),
        "clap help text must be English only — `///` doc comments and about/help literals \
         surface verbatim in `--help` (docs/dev-guide/i18n.md, cli-structure.md 도움말 문구). \
         `#[cfg(test)]` 아래는 바이너리에 안 들어가므로 여기 안 걸린다. \
         Move Korean/Japanese background notes to `//` comments or docs/:\n{}",
        violations.join("\n")
    );
}

/// 색 헬퍼로 감싼 hint 의 문장 리터럴도 감싸지 않은 hint 와 같이 잡는다.
#[test]
fn a_sentence_inside_the_hint_color_helper_is_reported() {
    let wrapped = ".hint_text(tasty_egui_theme::hint_text(th, \"Enter a host name\"))";
    assert_eq!(scan_file(wrapped).len(), 1, "헬퍼 안의 문장을 놓쳤다");
    let example = ".hint_text(tasty_egui_theme::hint_text(th, \"10.0.4.12\"))";
    assert!(scan_file(example).is_empty(), "기술 예시는 허용한다");
    let bare = ".hint_text(\"Enter a host name\")";
    assert_eq!(scan_file(bare).len(), 1);
}

/// 헬퍼 호출을 여러 줄로 나눠 써도 같은 판정을 한다. 보고 줄은 리터럴이 있는 줄이다.
#[test]
fn a_sentence_inside_a_multi_line_hint_color_helper_is_reported() {
    let wrapped = "let e = TextEdit::singleline(v)\n    .hint_text(tasty_egui_theme::hint_text(\n        th,\n        \"Enter a host name\",\n    ));";
    assert_eq!(
        scan_file(wrapped),
        vec![(4, "hint_text \"Enter a host name\"".to_owned())],
        "여러 줄 헬퍼 안의 문장을 놓쳤다"
    );
    let example = ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    \"10.0.4.12\",\n))";
    assert!(scan_file(example).is_empty(), "기술 예시는 허용한다");
    // 첫 인자 안의 쉼표는 인자 구분이 아니다.
    let nested =
        ".hint_text(tasty_egui_theme::hint_text(\n    pick(a, b),\n    \"Enter a host name\",\n))";
    assert_eq!(scan_file(nested).len(), 1, "첫 인자의 쉼표에서 잘못 끊었다");
    let translated =
        ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    t(\"remote.host_hint\"),\n))";
    assert!(scan_file(translated).is_empty(), "번역 호출은 허용한다");
    // 주석과 테스트 영역 안의 호출은 보지 않는다.
    let commented = "// .hint_text(tasty_egui_theme::hint_text(\n//     th,\n//     \"Enter a host name\",\n// ))";
    assert!(scan_file(commented).is_empty());
    let in_test = "#[cfg(test)]\nmod tests {\n    fn f() {\n        x.hint_text(tasty_egui_theme::hint_text(\n            th,\n            \"Enter a host name\",\n        ));\n    }\n}";
    assert!(scan_file(in_test).is_empty());
}

/// 둘째 인자 앞에 주석이 있어도 그 뒤의 리터럴을 판정하고, 주석 안의 따옴표는 리터럴로 보지 않는다.
#[test]
fn a_comment_before_the_hint_helper_text_does_not_hide_it() {
    let line_comment = ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    // 입력 안내\n    \"Enter a host name\",\n))";
    assert_eq!(
        scan_file(line_comment),
        vec![(4, "hint_text \"Enter a host name\"".to_owned())],
        "줄 주석 뒤의 문장을 놓쳤다"
    );
    let block_comment = ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    /* 입력 안내 */ \"Enter a host name\",\n))";
    assert_eq!(
        scan_file(block_comment),
        vec![(3, "hint_text \"Enter a host name\"".to_owned())],
        "블록 주석 뒤의 문장을 놓쳤다"
    );
    // 주석 안의 가짜 문자열은 보고하지 않고, 실제 인자(번역 호출)는 통과한다.
    let fake_in_comment = ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    /* \"Enter a host name\" */ t(\"remote.host_hint\"),\n))";
    assert!(
        scan_file(fake_in_comment).is_empty(),
        "주석 안의 문자열을 보고했다"
    );
    let fake_line = ".hint_text(tasty_egui_theme::hint_text(\n    th,\n    // \"Enter a host name\"\n    t(\"remote.host_hint\"),\n))";
    assert!(
        scan_file(fake_line).is_empty(),
        "줄 주석 안의 문자열을 보고했다"
    );
}

/// 예외 경로의 존재만 확인한다. 해당 예외가 아직 필요한지는 별도 검토해야 한다.
#[test]
fn allowlist_path_prefixes_point_at_paths_that_exist() {
    let root = tasty_doc_guards::repo_root();
    let missing = tasty_doc_guards::missing_referents(
        &root,
        ALLOWLIST_PATH_PREFIXES.iter().map(|(rel, _)| *rel),
    );
    assert!(
        missing.is_empty(),
        "면제가 없는 경로를 가리킨다 — 옮겼으면 항목도 옮기고, 사라졌으면 항목을 지워라: {missing:?}"
    );
}

/// P2 시험의 보고만 고른다(줄 번호, 리터럴 내용).
fn notice_hits(src: &str) -> Vec<(usize, String)> {
    scan_file(src)
        .into_iter()
        .filter(|(_, hit)| hit.starts_with("notice format!") || hit.contains("판독 실패"))
        .collect()
}

/// 고치기 전 이상 탐지 알림 모양: 여러 줄 `format!` 제목을 축약 필드로 넘긴다.
#[test]
fn a_korean_notification_title_built_with_format_is_reported() {
    let src = "fn fire(out: &mut Out) {\n    let title = format!(\n        \"이상 탐지: {} ({})\",\n        kind,\n        subject\n    );\n    out.push(DomainIntent::PushNotification {\n        title,\n        body,\n    });\n}\n";
    assert_eq!(
        notice_hits(src),
        vec![(3, "notice format! \"이상 탐지: {} ({})\"".to_owned())]
    );
    // 고치기 전 cap notify 모양: 한 줄 format!.
    let one_line = "fn fire_notify() {\n    let title = format!(\"Cap '{}' 임계 도달\", m);\n    out.push(PushNotification { title, body });\n}\n";
    assert_eq!(notice_hits(one_line).len(), 1);
    // 이름 붙인 필드에 다른 변수로 넘겨도 같은 함수 안이면 잡는다.
    let named = "fn f() {\n    let heading = format!(\"알림 {}\", x);\n    out.push(PushNotification { title: heading, body });\n}\n";
    assert_eq!(notice_hits(named).len(), 1);
}

/// 승인 요청 본문의 CJK가 `\` 줄 이음 둘째 줄에만 있어도 리터럴 끝까지 읽는다. 보고 줄은 리터럴 시작 줄이다.
#[test]
fn a_continued_approval_body_is_read_to_the_closing_quote() {
    let src = "fn ask() {\n    let body = format!(\n        \"agent={} value={} (cap={}). \\\n         승인하면 해제하세요.\",\n        a, v, c,\n    );\n    let req = ApprovalRequest { title, body: Some(body) };\n}\n";
    assert_eq!(notice_hits(src).len(), 1, "{:?}", scan_file(src));
    assert_eq!(notice_hits(src)[0].0, 3);
    let escaped = "fn ask() {\n    let body = format!(\"say \\\"ok\\\" 그리고 {}\", x);\n    let req = ApprovalRequest { body };\n}\n";
    assert_eq!(notice_hits(escaped).len(), 1, "이스케이프 뒤 CJK를 놓쳤다");
    let raw = "fn ask() {\n    let body = format!(r##\"a \"# b 승인 {}\"##, x);\n    let req = ApprovalRequest { body };\n}\n";
    assert_eq!(notice_hits(raw).len(), 1, "raw 리터럴 안쪽 \"#에서 끊었다");
}

/// 번역 호출로 만든 제목과 기계 필드만 있는 본문은 보고하지 않는다.
#[test]
fn translated_titles_and_machine_fields_are_not_reported() {
    let src = "fn fire_notify() {\n    let title = t_args(\"telemetry_notice.cap_title\", &[m]);\n    let body = format!(\"agent={} metric={} value={} ≥ threshold={} (window={:?}, cap={})\", a, m, v, t, w, c);\n    out.push(PushNotification { title, body });\n}\n";
    assert!(notice_hits(src).is_empty(), "{:?}", notice_hits(src));
}

/// 기준 구조체가 없고 기준 함수가 부르지도 않는 함수, 테스트 영역, 주석은 범위 밖이다.
#[test]
fn other_functions_tests_and_comments_are_out_of_scope() {
    let other = "fn log_line() -> String {\n    format!(\"내부 진단 {}\", x)\n}\nfn fire() {\n    out.push(PushNotification { title, body });\n}\n";
    assert!(notice_hits(other).is_empty());
    let in_test = "#[cfg(test)]\nmod tests {\n    fn fire() {\n        let title = format!(\"한글 {}\", x);\n        out.push(PushNotification { title });\n    }\n}\n";
    assert!(notice_hits(in_test).is_empty());
    let test_fn = "#[test]\nfn fire() {\n    let title = format!(\"한글 {}\", x);\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(test_fn).is_empty());
    let commented = "fn fire() {\n    // let title = format!(\"한글 {}\", x);\n    /* format!(\"한글\") */\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(commented).is_empty());
}

/// 기준 함수가 같은 파일의 문구 함수를 부르면 그 함수 본문도 본다.
#[test]
fn a_text_function_called_by_the_notice_builder_is_scanned() {
    let src = "fn notice_text(a: &A) -> (String, String) {\n    (format!(\"이상 탐지: {}\", a.kind), body(a))\n}\nfn fire(a: &A) {\n    let (title, body) = notice_text(a);\n    out.push(PushNotification { title, body });\n}\n";
    assert_eq!(
        notice_hits(src),
        vec![(2, "notice format! \"이상 탐지: {}\"".to_owned())]
    );
    let via_self = "impl X {\n    fn text(&self) -> String {\n        format!(\"한글 {}\", 1)\n    }\n    fn fire(&self) {\n        let title = self.text();\n        out.push(PushNotification { title });\n    }\n}\n";
    assert_eq!(notice_hits(via_self).len(), 1);
    // 다른 값의 같은 이름 메서드는 같은 파일 함수 호출이 아니다.
    let method = "fn text() -> String {\n    format!(\"한글 {}\", 1)\n}\nfn fire(o: &O) {\n    let title = o.text();\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(method).is_empty());
}

/// 문자열 안 중괄호, 주석 안 생성식·format!, 첫 인자 앞 주석의 따옴표는 판정을 흔들지 않는다.
#[test]
fn masked_text_does_not_shift_the_scopes() {
    let src = "fn other() {\n    let s = \"PushNotification { }\";\n    // PushNotification {\n    let t = format!(\"한글 {{ {}\", 1);\n}\nfn fire() {\n    let title = format!(\n        /* \"영어\" 한글 */ \"ok {}\",\n        x,\n    );\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(src).is_empty(), "{:?}", notice_hits(src));
    let raw_first = "fn fire() {\n    let title = format!(r#\"한글 \"따옴표\" {}\"#, x);\n    out.push(PushNotification { title });\n}\n";
    assert_eq!(notice_hits(raw_first).len(), 1);
}

/// 구조체 패턴(match 팔, 중첩 패턴과 guard, if let)은 생성식이 아니다.
#[test]
fn struct_patterns_are_not_constructions() {
    let arm = "fn apply(i: Intent) {\n    let note = format!(\"한글 {}\", 1);\n    match i {\n        DomainIntent::PushNotification { title, .. } => show(title),\n        _ => {}\n    }\n}\n";
    assert!(notice_hits(arm).is_empty(), "{:?}", notice_hits(arm));
    let nested = "fn apply(i: Intent) {\n    let note = format!(\"한글 {}\", 1);\n    match i {\n        Intent::Domain(DomainIntent::PushNotification { source, .. }) if source == \"x\" => {}\n        _ => {}\n    }\n}\n";
    assert!(notice_hits(nested).is_empty(), "{:?}", notice_hits(nested));
    let if_let = "fn apply(i: Intent) {\n    let note = format!(\"한글 {}\", 1);\n    if let Intent::Domain(DomainIntent::PushNotification { .. }) = i {\n        go();\n    }\n}\n";
    assert!(notice_hits(if_let).is_empty(), "{:?}", notice_hits(if_let));
    let in_matches = "fn apply(i: &Intent) -> bool {\n    let note = format!(\"한글 {}\", 1);\n    matches!(i, DomainIntent::PushNotification { .. })\n}\n";
    assert!(notice_hits(in_matches).is_empty());
}

/// `test` 를 함의하는 cfg 술어, 여러 줄 속성, 첫 줄에 `{` 가 없는 항목도 테스트 영역이다.
#[test]
fn every_test_gated_item_is_out_of_scope() {
    let all = "#[cfg(all(test, feature = \"gui\"))]\nmod tests {\n    fn fire() {\n        let title = format!(\"한글 {}\", x);\n        out.push(PushNotification { title });\n    }\n}\n";
    assert!(notice_hits(all).is_empty());
    let multi_line_sig = "#[cfg(test)]\nfn fire(\n    a: u8,\n) {\n    let title = format!(\"한글 {}\", a);\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(multi_line_sig).is_empty());
    let multi_line_attr = "#[cfg(all(\n    test,\n    feature = \"gui\"\n))]\nfn fire() {\n    let title = format!(\"한글 {}\", 1);\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(multi_line_attr).is_empty());
    // 테스트 영역 뒤의 제품 코드는 다시 검사한다.
    let after = "#[cfg(test)]\nmod tests;\nfn fire() {\n    let title = format!(\"한글 {}\", 1);\n    out.push(PushNotification { title });\n}\n";
    assert_eq!(notice_hits(after).len(), 1);
    // not(test) 는 제품 코드다.
    let not_test = "#[cfg(not(test))]\nfn fire() {\n    let title = format!(\"한글 {}\", 1);\n    out.push(PushNotification { title });\n}\n";
    assert_eq!(notice_hits(not_test).len(), 1);
}

/// 제품 함수 안의 `#[cfg(test)]` 문·블록에 든 `format!` 과 호출은 범위 밖이고, 그 밖의 줄은 그대로 본다.
#[test]
fn test_gated_statements_inside_a_product_function_are_out_of_scope() {
    let stmt = "fn fire() {\n    #[cfg(test)]\n    let probe = format!(\"한글 {}\", 1);\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(stmt).is_empty(), "{:?}", notice_hits(stmt));
    let block = "fn fire() {\n    #[cfg(test)]\n    {\n        eprintln!(\"{}\", format!(\"한글 {}\", 1));\n    }\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(block).is_empty(), "{:?}", notice_hits(block));
    let macro_stmt = "fn fire() {\n    #[cfg(test)]\n    panic!(\"{}\", format!(\"한글 {}\", 1));\n    out.push(PushNotification { title });\n}\n";
    assert!(
        notice_hits(macro_stmt).is_empty(),
        "{:?}",
        notice_hits(macro_stmt)
    );
    let call = "fn probe_text() -> String {\n    format!(\"한글 {}\", 1)\n}\nfn fire() {\n    #[cfg(test)]\n    let _probe = probe_text();\n    out.push(PushNotification { title });\n}\n";
    assert!(notice_hits(call).is_empty(), "{:?}", notice_hits(call));
    let mixed = "fn fire() {\n    #[cfg(test)]\n    let probe = format!(\"시험 {}\", 1);\n    let title = format!(\"한글 {}\", 2);\n    out.push(PushNotification { title });\n}\n";
    assert_eq!(
        notice_hits(mixed),
        vec![(4, "notice format! \"한글 {}\"".to_owned())]
    );
}

/// 한 함수에 생성식이 둘이어도 같은 리터럴은 한 번만 보고한다.
#[test]
fn one_literal_is_reported_once() {
    let src = "fn fire() {\n    let title = format!(\"한글 {}\", 1);\n    out.push(PushNotification { title: title.clone() });\n    out.push(PushNotification { title });\n}\n";
    assert_eq!(notice_hits(src).len(), 1);
}
