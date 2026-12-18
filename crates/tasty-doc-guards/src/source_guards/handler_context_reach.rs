//! 입력 처리기 모듈(`src/input/tree/handlers.rs`와 그 하위 모듈 파일)이 처리기 문맥(`NodeCx`·
//! `BlurCx`) 밖의 길로 다른 노드·전역 상태에 닿지 않는지 소스로 본다. 문맥 타입의 비공개 필드와 수명 표지가 막는
//! 것(직접 생성, `Reach` 위조·보관)은 컴파일러가 막으므로 여기서 다시 보지 않는다. 여기서 보는 것은 타입이 막지
//! 못하는 길이다(내용 객체가 공유 핸들·전역을 들고 다른 가지에 닿는 길).
//!
//! 처리기 파일에서 다음을 위반으로 센다.
//! - (a) 전역: `thread_local!`, `static mut`, `OnceLock`·`OnceCell`·`LazyLock`·`LazyCell`·`Lazy`·`Mutex`·`RwLock`,
//!   `Atomic`으로 시작하는 타입, `UnsafeCell`. 프로세스 전역인 `std::env`·`std::fs`·`std::net`·`std::process`·
//!   `std::io`·`std::os`·`std::thread`도 경로 규칙에서 막는다.
//! - (b) 공유 핸들: `Rc`·`Arc`·`Weak`·`Cell`·`RefCell`, 창 포커스 칸 `WindowFocus`, 선택 칸 `IdCell`·`SelectionCell`·
//!   `HintCell`과 그 `&self` 쓰기 `write_selection`.
//! - (c) 금지 타입: `MainViewState`·`CoreState`·`EngineRegistry`·`PluginManager`·`PopupManager`.
//! - (d) 포트: 이름이 `Port`·`Ports`로 끝나는 타입의 연관 함수 호출(`XPort::new(`)과 구조체 리터럴(`XPort {`).
//!   포트는 디스패처 모듈만 만든다. 처리기 밖 트리 모듈(`src/input/tree/` 아래 처리기가 아닌 파일)에 선언된 포트
//!   타입 이름은 `PORT_TYPES`와 같아야 한다.
//! - 우회: 금지 이름을 직접 쓰지 않고 거치는 길. 처리기 범위 밖 본체 모듈 경로(`crate::`·`super::`가 가리키는
//!   곳)는 `ALLOWED_CRATE_PATHS`에 든 항목만 쓸 수 있고(묶음 가져오기는 항목마다 펼친다), `tasty_*` 크레이트는
//!   `ALLOWED_TASTY_CRATES`만 쓸 수 있다.
//!   그래서 다른 모듈의 type alias·래퍼 타입·헬퍼 함수를 부르는 자리가 경로에서 걸린다. 같은 이유로 glob
//!   가져오기(`::*`), 허용 목록 밖 매크로, `#[path]` 모듈 선언, `unsafe`도 위반이다.
//!
//! 처리기 문맥 타입 쪽: 처리기 밖 트리 모듈의 `NodeCx`·`BlurCx`와 포트 타입이 처리기에 드러내는 면(보이는 필드,
//! `pub`·`pub(crate)`·`pub(super)` 메서드 서명)에 (b)·(c) 이름이나 그것을 담은 같은 파일 래퍼 타입이 없어야 한다.
//! 문맥이 공유 핸들이나 금지 타입을 꺼내 주면 처리기 파일 검사만으로는 잡지 못한다.
//!
//! 시험 코드(`cfg(test)` 항목, 시험 전용 파일)는 빼고 본다. 주석과 문자열은 공용 마스킹으로 가린다.
//!
//! 잡지 못하는 것:
//! - 허용 항목·문맥 메서드가 본문 안에서 전역이나 다른 노드에 닿는 것. 드러난 서명만 보고 디스패처 본문은 보지
//!   않는다(디스패처는 트리 주인을 다룬다). 문맥 타입의 비공개 필드(실제 `NodeCx`의 팝업 접근, `BlurCx`의 팝업
//!   관리자)도 처리기가 닿지 못하므로 보지 않는다.
//! - 다른 파일에 정의한 래퍼 타입이 금지 이름을 담는 것(같은 파일의 래퍼만 풀어 본다).
//! - 처리기가 아닌 내용 타입(팝업·surface 내용 객체)이 공유 핸들을 드는 것. 적용 범위는 U2a에서 옮긴 처리기 모듈이고,
//!   기존 host 팝업 본문 `draw_fn`은 U3d까지 `popup_body_legacy_roster`가 맡는다.
//! - 같은 이름의 다른 타입(예: 자기 모듈에 정의한 `struct Cell`)도 위반으로 센다(넓게 잡는 쪽).
//! - 인라인 `mod` 안의 `super::`는 파일 모듈 기준으로 풀어 한 단계 위를 가리킨다(넓게 잡는 쪽).
//! - 서드파티 크레이트 경로는 `egui::Context`·`egui::Memory`(egui 전역 메모리)만 막고 나머지는 이름 규칙만 본다.

use crate::local_path::LocalPathExt as _;
use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::cfg_predicate::blank_gated_lines;
use crate::shipping_scope::test_only_files;

use super::{mask_non_code, repo_root, rust_sources};

const TREE_DIR: &str = "src/input/tree/";
const HANDLER_ROOT: &str = "src/input/tree/handlers.rs";
const HANDLER_DIR: &str = "src/input/tree/handlers/";
const HANDLER_MODULE: &str = "crate::input::tree::handlers";

/// 처리기가 쓸 수 있는 처리기 밖 본체 항목(모듈이 아니라 항목 단위, 경로 앞부분 일치). `use a::{b, c}` 묶음은
/// 항목마다 펼쳐 본다. 더할 때는 그 항목이 공유 핸들·관리자·다른 노드 조회를 열지 않는 값 타입이거나, 처리기
/// 문맥(§2.5의 다섯: 자기 처리, 자기 팝업 목록 조회·열기, 경로 읽기, 노드 포트, 효과 상자)의 일부인 이유를 적는다.
const ALLOWED_CRATE_PATHS: &[(&str, &str)] = &[
    ("crate::input::tree::dispatch::Flow", "처리 결과"),
    (
        "crate::input::tree::SurfaceKeyHandler",
        "현재 방문에서 결속한 객체와 NodeCx를 받는 함수 포인터",
    ),
    (
        "crate::adapters::ui::input::key_level::BindingMatches",
        "이 키와 일치하는 후보의 단계 및 팝업 ID 값",
    ),
    (
        "crate::adapters::ui::input::key_level::BindingSite",
        "일치한 후보의 단계 또는 팝업 ID 값",
    ),
    (
        "crate::input::tree::dispatch::NodeCx",
        "처리기 문맥. 처리기에 드러나는 면은 문맥 타입 검사가 본다",
    ),
    (
        "crate::input::tree::dispatch::Reach",
        "효과 대상 표지(비공개 필드·불변 수명)",
    ),
    (
        "crate::input::tree::dispatch::NodePorts",
        "노드 포트(생성자는 디스패처 안, 드러나는 면은 문맥 타입 검사가 본다)",
    ),
    (
        "crate::adapters::ui::input::edit_key::EditBindings",
        "편집 바인딩 값(읽기)",
    ),
    (
        "crate::adapters::ui::input::key_level::KeyLevel",
        "키 단계 값",
    ),
    (
        "crate::adapters::ui::input::key_level::PathLevels",
        "경로 단계 집합 값",
    ),
    (
        "crate::adapters::ui::input::key_route::AttachedNode",
        "키 경로 사실 값",
    ),
    (
        "crate::adapters::ui::input::key_route::EGUI_SURFACE_YIELDS_TO_ANCESTOR_BINDINGS",
        "상수",
    ),
    (
        "crate::adapters::ui::input::key_route::KeyEnd",
        "키 경로 끝 값",
    ),
    (
        "crate::adapters::ui::input::key_route::KeyNode",
        "키 경로 사실 값",
    ),
    (
        "crate::adapters::ui::input::key_route::KeyReceiver",
        "수신자 값",
    ),
    (
        "crate::adapters::ui::input::key_route::PopupFold",
        "팝업 접힘 값",
    ),
    ("crate::adapters::ui::input::key_route::RouteKey", "키 값"),
    (
        "crate::adapters::ui::input::key_route::Routed",
        "라우팅 결과 값",
    ),
    (
        "crate::adapters::ui::input::key_route::ScopeContent",
        "범위 내용 값",
    ),
    (
        "crate::adapters::ui::input::key_route::start_takes",
        "키 노드·키·편집 바인딩 값만 받는 순수 판정",
    ),
    ("crate::adapters::ui::popup::PopupEscape", "팝업 선언 값"),
    ("crate::adapters::ui::popup::PopupKeyboard", "팝업 선언 값"),
];

/// 처리기가 쓸 수 있는 tasty 크레이트. 노드 키와 키 대조 같은 값 타입만 둔다.
const ALLOWED_TASTY_CRATES: &[(&str, &str)] = &[
    (
        "tasty_model",
        "노드 키·노드 종류 같은 값 타입. 선택 칸과 창 포커스 칸은 이름 규칙이 막는다",
    ),
    ("tasty_key_match", "키 대조 값 타입"),
];

/// 처리기 밖 트리 모듈에 선언된 포트 타입. 디스패처가 포트를 더하거나 지우면 이 목록을 같이 고친다.
/// 포트는 그 노드의 자원 핸들에만 결속해야 한다(§2.5). 결속 대상이 맞는지는 시험이 보고, 이 목록은 종류를 고정한다.
const PORT_TYPES: &[&str] = &["InputPort", "NodePorts", "SurfacePort"];

/// (이름, 대상). 식별자 경계로 찾는다.
const BANNED_WORDS: &[(&str, &str)] = &[
    ("thread_local", "(a) 전역"),
    ("OnceLock", "(a) 전역"),
    ("OnceCell", "(a) 전역"),
    ("LazyLock", "(a) 전역"),
    ("LazyCell", "(a) 전역"),
    ("Lazy", "(a) 전역"),
    ("Mutex", "(a) 전역"),
    ("RwLock", "(a) 전역"),
    ("UnsafeCell", "(a) 전역"),
    ("Rc", "(b) 공유 핸들"),
    ("Arc", "(b) 공유 핸들"),
    ("Weak", "(b) 공유 핸들"),
    ("Cell", "(b) 공유 핸들"),
    ("RefCell", "(b) 공유 핸들"),
    ("WindowFocus", "(b) 공유 창 포커스 칸"),
    ("IdCell", "(b) 선택 칸"),
    ("SelectionCell", "(b) 선택 칸"),
    ("HintCell", "(b) 선택 칸"),
    ("write_selection", "(b) 선택 칸 &self 쓰기"),
    ("MainViewState", "(c) 금지 타입"),
    ("CoreState", "(c) 금지 타입"),
    ("EngineRegistry", "(c) 금지 타입"),
    ("PluginManager", "(c) 금지 타입"),
    ("PopupManager", "(c) 금지 타입"),
    ("unsafe", "우회: unsafe"),
];

/// 문맥 타입 정의·impl 안에서 찾는 이름((b)·(c)).
fn is_context_banned(word: &str) -> bool {
    BANNED_WORDS
        .iter()
        .any(|(w, why)| *w == word && (why.starts_with("(b)") || why.starts_with("(c)")))
}

/// 표준 라이브러리 안에서 처리기가 쓰지 못하는 모듈(경로 앞부분).
const DENIED_STD_PATHS: &[&str] = &[
    "std::rc",
    "std::cell",
    "std::sync",
    "std::thread",
    "std::ptr",
    "std::env",
    "std::fs",
    "std::net",
    "std::process",
    "std::io",
    "std::os",
    "std::mem::transmute",
    "core::cell",
    "core::ptr",
    "core::sync",
    "core::mem::transmute",
    "alloc::rc",
    "alloc::sync",
    "egui::Context",
    "egui::Memory",
];

/// 처리기에서 부를 수 있는 매크로(마지막 이름).
const ALLOWED_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "format",
    "format_args",
    "matches",
    "panic",
    "todo",
    "unreachable",
    "unimplemented",
    "vec",
    "write",
    "writeln",
    "debug",
    "trace",
    "info",
    "warn",
    "error",
];

/// 위반 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Violation {
    pub(super) rel: String,
    pub(super) line: usize,
    pub(super) what: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} {}", self.rel, self.line, self.what)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Path,
    Punct(char),
}

/// i부터 식별자 글자가 이어지는 끝.
fn ident_end(masked: &str, mut i: usize) -> usize {
    while let Some(n) = masked[i..]
        .chars()
        .next()
        .filter(|n| n.is_alphanumeric() || *n == '_')
    {
        i += n.len_utf8();
    }
    i
}

/// 가린 소스를 (토큰, 바이트 위치) 열로 나눈다. 수명(`'a`)과 숫자는 건너뛴다(문자 리터럴은 이미 가려졌다).
fn tokens(masked: &str) -> Vec<(Tok, usize)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(c) = masked[i..].chars().next() {
        if c.is_whitespace() {
            i += c.len_utf8();
        } else if c == '\'' || c.is_ascii_digit() {
            i = ident_end(masked, i + 1);
        } else if c.is_alphabetic() || c == '_' {
            let end = ident_end(masked, i);
            let word = masked[i..end].strip_prefix("r#").unwrap_or(&masked[i..end]);
            out.push((Tok::Ident(word.to_string()), i));
            i = end;
        } else if masked[i..].starts_with("::") {
            out.push((Tok::Path, i));
            i += 2;
        } else {
            out.push((Tok::Punct(c), i));
            i += c.len_utf8();
        }
    }
    out
}

fn line_at(text: &str, pos: usize) -> usize {
    text[..pos].bytes().filter(|b| *b == b'\n').count() + 1
}

/// 파일 경로의 모듈 경로(`crate::a::b`). `mod.rs`는 폴더 이름을 쓴다.
fn module_of(rel: &str) -> Vec<String> {
    let inner = rel
        .strip_prefix("src/")
        .unwrap_or(rel)
        .trim_end_matches(".rs");
    let mut out = vec!["crate".to_string()];
    for seg in inner.split('/') {
        if seg != "mod" && seg != "lib" {
            out.push(seg.to_string());
        }
    }
    out
}

/// `crate`·`self`·`super`로 시작하는 경로를 파일 모듈 기준 절대 경로로 푼다.
fn resolve(file_module: &[String], segs: &[String]) -> Option<Vec<String>> {
    let mut base: Vec<String>;
    let mut rest = segs;
    match segs.first().map(String::as_str) {
        Some("crate") => {
            base = vec!["crate".to_string()];
            rest = &segs[1..];
        }
        Some("self") | Some("super") => {
            base = file_module.to_vec();
            while let Some(head) = rest.first().map(String::as_str) {
                match head {
                    "self" => {}
                    "super" => {
                        if base.len() <= 1 {
                            return None;
                        }
                        base.pop();
                    }
                    _ => break,
                }
                rest = &rest[1..];
            }
        }
        _ => return None,
    }
    base.extend(rest.iter().cloned());
    Some(base)
}

fn has_prefix(path: &[String], prefix: &str) -> bool {
    let want: Vec<&str> = prefix.split("::").collect();
    path.len() >= want.len() && path.iter().zip(&want).all(|(a, b)| a == b)
}

/// 토큰 열을 앞뒤로 읽는 도우미.
struct Toks<'a>(&'a [(Tok, usize)]);

impl Toks<'_> {
    fn ident(&self, i: usize) -> Option<&str> {
        match self.0.get(i) {
            Some((Tok::Ident(w), _)) => Some(w.as_str()),
            _ => None,
        }
    }
    fn punct(&self, i: usize) -> Option<char> {
        match self.0.get(i) {
            Some((Tok::Punct(c), _)) => Some(*c),
            _ => None,
        }
    }
    fn is_path(&self, i: usize) -> bool {
        matches!(self.0.get(i), Some((Tok::Path, _)))
    }
    /// i 앞 토큰. 첫 토큰이면 None.
    fn before(&self, i: usize) -> Option<&Tok> {
        i.checked_sub(1).and_then(|p| self.0.get(p)).map(|(t, _)| t)
    }
}

/// 이름 하나에 걸리는 규칙: 금지 이름, `Atomic*`, `static mut`.
fn word_rules(t: &Toks<'_>, i: usize, word: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some((_, why)) = BANNED_WORDS.iter().find(|(w, _)| *w == word) {
        out.push(format!("{why}: `{word}`"));
    } else if word.starts_with("Atomic") {
        out.push(format!("(a) 전역: `{word}`"));
    }
    if word == "static" && t.ident(i + 1) == Some("mut") {
        out.push("(a) 전역: `static mut`".to_string());
    }
    out
}

/// 매크로 호출(이름 ! 구분자)이 허용 목록 밖인지.
fn macro_rule(t: &Toks<'_>, i: usize, word: &str) -> Option<String> {
    let invoked =
        t.punct(i + 1) == Some('!') && matches!(t.punct(i + 2), Some('(') | Some('[') | Some('{'));
    (invoked && !ALLOWED_MACROS.contains(&word))
        .then(|| format!("우회: 허용 목록 밖 매크로 `{word}!`"))
}

/// (d) 포트 생성: `XPort::이름` 또는 `XPort {`.
fn port_rule(t: &Toks<'_>, i: usize, word: &str) -> Option<String> {
    let port = word.ends_with("Port") || word.ends_with("Ports");
    let built = (t.is_path(i + 1) && t.ident(i + 2).is_some()) || t.punct(i + 1) == Some('{');
    (port && built).then(|| format!("(d) 포트는 디스패처만 만든다: `{word}`"))
}

/// `#[path = …]` 모듈 선언.
fn path_attr_rule(t: &Toks<'_>, i: usize, word: &str) -> Option<String> {
    let attr = word == "path"
        && i >= 2
        && t.punct(i - 1) == Some('[')
        && t.punct(i - 2) == Some('#')
        && t.punct(i + 1) == Some('=');
    attr.then(|| "우회: `#[path]` 모듈 선언".to_string())
}

/// `prefix::{a, b::c, d as e, self, f::{g}}` 묶음을 항목 경로로 펼친다. `open`은 `{` 토큰 자리다.
fn group_paths(t: &Toks<'_>, open: usize, prefix: &[String]) -> (Vec<Vec<String>>, usize) {
    let mut out = Vec::new();
    let mut cur = prefix.to_vec();
    let mut j = open + 1;
    while let Some((tok, _)) = t.0.get(j) {
        match tok {
            Tok::Punct('}') | Tok::Punct(',') => {
                if cur.len() > prefix.len() {
                    out.push(std::mem::replace(&mut cur, prefix.to_vec()));
                }
                j += 1;
                if matches!(tok, Tok::Punct('}')) {
                    return (out, j);
                }
            }
            Tok::Ident(w) if w == "as" => j += 2,
            Tok::Ident(w) if w == "self" && cur.len() == prefix.len() => {
                out.push(prefix.to_vec());
                j += 1;
            }
            Tok::Ident(w) => {
                cur.push(w.clone());
                j += 1;
            }
            Tok::Path if t.punct(j + 1) == Some('{') => {
                let (inner, end) = group_paths(t, j + 1, &cur);
                out.extend(inner);
                cur = prefix.to_vec();
                j = end;
            }
            _ => j += 1,
        }
    }
    (out, j)
}

/// i에서 시작하는 경로(앞이 `::`가 아니고 뒤가 `::`)를 읽어 glob·경로 규칙을 본다. 묶음 가져오기는 항목마다 본다.
fn path_rules(t: &Toks<'_>, i: usize, word: &str, file_module: &[String]) -> Vec<String> {
    if matches!(t.before(i), Some(Tok::Path)) || !t.is_path(i + 1) {
        return Vec::new();
    }
    let mut segs = vec![word.to_string()];
    let mut j = i + 1;
    while t.is_path(j) {
        let Some(w) = t.ident(j + 1) else { break };
        segs.push(w.to_string());
        j += 2;
    }
    let mut out = Vec::new();
    // j가 `::`에 멈췄으면 그 뒤가 `{`(묶음 가져오기)·`*`(glob)·`<`(타입 인자)다.
    if t.is_path(j) && t.punct(j + 1) == Some('*') {
        out.push(format!("우회: glob 가져오기 `{}::*`", segs.join("::")));
    }
    if t.is_path(j) && t.punct(j + 1) == Some('{') {
        let (items, _) = group_paths(t, j + 1, &segs);
        out.extend(items.iter().filter_map(|p| path_violation(file_module, p)));
    } else {
        out.extend(path_violation(file_module, &segs));
    }
    out
}

/// 맨 앞 `::`로 시작하는 절대 경로(`::other::x`). 타입 인자 뒤(`Vec::<u8>::new`)는 뺀다.
fn absolute_path_rule(t: &Toks<'_>, i: usize) -> Option<String> {
    let after_name = matches!(t.before(i), Some(Tok::Ident(_)) | Some(Tok::Punct('>')));
    let name = t.ident(i + 1)?;
    (!after_name).then(|| format!("우회: 절대 경로 `::{name}`"))
}

/// 처리기 파일 하나의 위반. `rel`은 저장소 상대 경로(모듈 경로 계산에 쓴다), `src`는 원문.
pub(super) fn violations(rel: &str, src: &str) -> Vec<Violation> {
    let masked = mask_non_code(&blank_gated_lines(src, "test"));
    let toks = tokens(&masked);
    let t = Toks(&toks);
    let file_module = module_of(rel);
    let mut out = Vec::new();
    for (i, (tok, pos)) in toks.iter().enumerate() {
        let found: Vec<String> = match tok {
            Tok::Ident(word) => {
                let mut found = word_rules(&t, i, word);
                found.extend(macro_rule(&t, i, word));
                found.extend(port_rule(&t, i, word));
                found.extend(path_attr_rule(&t, i, word));
                found.extend(path_rules(&t, i, word, &file_module));
                found
            }
            Tok::Path => absolute_path_rule(&t, i).into_iter().collect(),
            Tok::Punct(_) => Vec::new(),
        };
        let line = line_at(&masked, *pos);
        out.extend(found.into_iter().map(|what| Violation {
            rel: rel.to_string(),
            line,
            what,
        }));
    }
    out
}

fn path_violation(file_module: &[String], segs: &[String]) -> Option<String> {
    let first = segs.first()?.as_str();
    if matches!(first, "crate" | "self" | "super") {
        let Some(abs) = resolve(file_module, segs) else {
            return Some(format!(
                "우회: 크레이트 밖으로 나가는 경로 `{}`",
                segs.join("::")
            ));
        };
        let module: Vec<String> = HANDLER_MODULE.split("::").map(String::from).collect();
        let in_scope = abs.len() >= module.len() && abs[..module.len()] == module[..];
        let allowed = ALLOWED_CRATE_PATHS
            .iter()
            .any(|(prefix, _)| has_prefix(&abs, prefix));
        if in_scope || allowed {
            return None;
        }
        return Some(format!(
            "우회: 처리기 밖 본체 경로 `{}`(`{}`). 허용 목록 ALLOWED_CRATE_PATHS 밖이다",
            segs.join("::"),
            abs.join("::")
        ));
    }
    if let Some(denied) = DENIED_STD_PATHS.iter().find(|p| has_prefix(segs, p)) {
        return Some(format!("(a) 전역·공유: `{}` (`{denied}`)", segs.join("::")));
    }
    if first.starts_with("tasty_") && !ALLOWED_TASTY_CRATES.iter().any(|(c, _)| *c == first) {
        return Some(format!(
            "우회: 허용 목록 ALLOWED_TASTY_CRATES 밖 크레이트 `{}`",
            segs.join("::")
        ));
    }
    None
}

/// 문맥 타입 이름. 포트 타입(`PORT_TYPES`)도 처리기에 드러나므로 같이 본다.
const CONTEXT_TYPES: [&str; 2] = ["NodeCx", "BlurCx"];

fn is_context_type(name: &str) -> bool {
    CONTEXT_TYPES.contains(&name) || PORT_TYPES.contains(&name)
}

/// i의 `struct`·`impl`이 문맥 타입의 정의·impl이면 그 이름.
fn context_item(t: &Toks<'_>, i: usize) -> Option<String> {
    match t.ident(i)? {
        "struct" => t
            .ident(i + 1)
            .filter(|n| is_context_type(n))
            .map(str::to_string),
        // impl<…> 이름 / impl<…> 트레잇 for 이름: 여는 `{` 앞에 문맥 이름이 있으면 그 impl이다.
        "impl" => t.0[i + 1..]
            .iter()
            .map(|(tok, _)| tok)
            .take_while(|tok| !matches!(tok, Tok::Punct('{') | Tok::Punct(';')))
            .find_map(|tok| match tok {
                Tok::Ident(w) if is_context_type(w) => Some(w.clone()),
                _ => None,
            }),
        _ => None,
    }
}

/// 항목 본문의 바이트 범위. 구조체는 `{…}`·튜플 `(…)`, impl은 `{…}`이다. 본문 없는 선언이면 None.
fn item_body(masked: &str, from: usize, tuple: bool) -> Option<(usize, usize)> {
    let opens: &[char] = if tuple { &['{', '(', ';'] } else { &['{', ';'] };
    let open = from + masked[from..].find(opens)?;
    if masked.as_bytes()[open] == b';' {
        return None;
    }
    super::matching_delim(masked, open).map(|close| (open, close))
}

/// 토큰 자리 범위 `(첫, 끝)`: 바이트 범위 `(open, close)` 안쪽 토큰.
fn token_span(toks: &[(Tok, usize)], open: usize, close: usize) -> (usize, usize) {
    let first = toks.partition_point(|(_, at)| *at <= open);
    let last = toks.partition_point(|(_, at)| *at < close);
    (first, last)
}

/// i가 처리기에 보이는 가시성(`pub`·`pub(crate)`·`pub(super)`·`pub(in …)`)의 시작이면 그 다음 토큰 자리.
/// 처리기는 트리 모듈의 형제 자식이라 `pub(super)`도 보인다. `pub(self)`는 보이지 않는다.
fn visible_from(t: &Toks<'_>, i: usize) -> Option<usize> {
    if t.ident(i)? != "pub" {
        return None;
    }
    if t.punct(i + 1) != Some('(') {
        return Some(i + 1);
    }
    if t.ident(i + 2) == Some("self") {
        return None;
    }
    let close = (i + 2..t.0.len()).find(|&j| t.punct(j) == Some(')'))?;
    Some(close + 1)
}

/// `from`부터 깊이 0에서 `stops` 중 하나를 만날 때까지의 토큰 자리 끝. `->`의 `>`는 꺾쇠로 세지 않는다.
fn until_top(t: &Toks<'_>, from: usize, end: usize, stops: &[char]) -> usize {
    let mut depth = 0i32;
    for j in from..end {
        let Some(c) = t.punct(j) else { continue };
        match c {
            '(' | '[' | '<' => depth += 1,
            '>' if t.punct(j.wrapping_sub(1)) == Some('-') => {}
            ')' | ']' | '>' => depth -= 1,
            '{' if depth == 0 && stops.contains(&'{') => return j,
            '{' => depth += 1,
            '}' => depth -= 1,
            c if depth == 0 && stops.contains(&c) => return j,
            _ => {}
        }
    }
    end
}

/// 같은 파일의 구조체·열거형 중 (b)·(c) 이름이나 그런 타입을 담는 것(한 단계씩 끝까지 전파).
fn tainted_types(masked: &str, t: &Toks<'_>) -> BTreeSet<String> {
    let mut items: Vec<(String, BTreeSet<String>)> = Vec::new();
    for i in 0..t.0.len() {
        if !matches!(t.ident(i), Some("struct") | Some("enum")) {
            continue;
        }
        let (Some(name), Some((_, pos))) = (t.ident(i + 1), t.0.get(i)) else {
            continue;
        };
        let Some((open, close)) = item_body(masked, *pos, true) else {
            continue;
        };
        let (a, b) = token_span(t.0, open, close);
        let words = (a..b)
            .filter_map(|j| t.ident(j).map(String::from))
            .collect();
        items.push((name.to_string(), words));
    }
    let mut tainted = BTreeSet::new();
    loop {
        let before = tainted.len();
        for (name, words) in &items {
            if words
                .iter()
                .any(|w| is_context_banned(w) || tainted.contains(w))
            {
                tainted.insert(name.clone());
            }
        }
        if tainted.len() == before {
            return tainted;
        }
    }
}

/// 문맥 타입 항목(`struct` 본문이나 `impl` 본문)에서 처리기에 드러나는 토큰 구간들: 보이는 필드의 타입,
/// 보이는 메서드의 서명(본문 제외).
fn exposed_spans(t: &Toks<'_>, first: usize, last: usize, is_struct: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut j = first;
    while j < last {
        let Some(after) = visible_from(t, j) else {
            j += 1;
            continue;
        };
        let end = if is_struct {
            until_top(t, after, last, &[','])
        } else {
            until_top(t, after, last, &['{', ';'])
        };
        if is_struct || (after..end).any(|k| t.ident(k) == Some("fn")) {
            out.push((after, end));
        }
        j = end.max(j + 1);
    }
    out
}

/// 처리기 밖 트리 파일에서 문맥 타입(`NodeCx`·`BlurCx`, 튜플 구조체 포함)과 포트 타입(`PORT_TYPES`)이 처리기에
/// 드러내는 면(보이는 필드, 보이는 메서드 서명)에 (b)·(c) 이름이나 그것을 담은 같은 파일 타입이 있으면 위반이다.
/// 비공개 필드·비공개 메서드·메서드 본문은 처리기가 닿지 못하므로 보지 않는다(실제 디스패처는 X20 판정대로 팝업을
/// 창의 관리자에 두고, 처리기에는 자기 목록의 조회·열기 메서드만 연다).
pub(super) fn context_type_violations(rel: &str, src: &str) -> Vec<Violation> {
    let masked = mask_non_code(&blank_gated_lines(src, "test"));
    let toks = tokens(&masked);
    let t = Toks(&toks);
    let tainted = tainted_types(&masked, &t);
    let mut out = Vec::new();
    for (i, (_, pos)) in toks.iter().enumerate() {
        let Some(target) = context_item(&t, i) else {
            continue;
        };
        let is_struct = t.ident(i) == Some("struct");
        let Some((open, close)) = item_body(&masked, *pos, is_struct) else {
            continue;
        };
        let (first, last) = token_span(&toks, open, close);
        for (a, b) in exposed_spans(&t, first, last, is_struct) {
            for (tok, at) in &toks[a..b] {
                let Tok::Ident(w) = tok else { continue };
                if is_context_banned(w) || tainted.contains(w) {
                    out.push(Violation {
                        rel: rel.to_string(),
                        line: line_at(&masked, *at),
                        what: format!("문맥 타입 `{target}`이 처리기에 `{w}`을(를) 드러낸다"),
                    });
                }
            }
        }
    }
    out
}

/// 처리기 밖 트리 파일에 선언된 포트 타입 이름.
pub(super) fn declared_ports(src: &str) -> BTreeSet<String> {
    let masked = mask_non_code(&blank_gated_lines(src, "test"));
    let toks = tokens(&masked);
    toks.windows(2)
        .filter_map(|w| match (&w[0].0, &w[1].0) {
            (Tok::Ident(kw), Tok::Ident(name))
                if (kw == "struct" || kw == "enum")
                    && (name.ends_with("Port") || name.ends_with("Ports")) =>
            {
                Some(name.clone())
            }
            _ => None,
        })
        .collect()
}

fn is_handler_file(rel: &str) -> bool {
    rel == HANDLER_ROOT || rel.starts_with(HANDLER_DIR)
}

/// 트리 폴더의 제품 파일(시험 전용 파일 제외).
fn tree_sources() -> Vec<(String, String)> {
    let sources = rust_sources();
    let test_only: BTreeSet<PathBuf> = test_only_files(&repo_root(), &sources);
    sources
        .into_iter()
        .filter(|(rel, _)| !test_only.contains(rel))
        .map(|(rel, src)| (rel.to_string_lossy().replace('\\', "/"), src))
        .filter(|(rel, _)| rel.starts_with(TREE_DIR))
        .collect()
}

#[test]
fn input_handlers_reach_only_their_context() {
    let tree = tree_sources();
    let handlers: Vec<&(String, String)> = tree
        .iter()
        .filter(|(rel, _)| is_handler_file(rel))
        .collect();
    if tree.is_empty() {
        // 처리기 트리가 아직 없다(U2a 통합 전). 합성 시험이 규칙을 지키고, 트리가 생기면 아래가 돈다.
        assert!(
            !repo_root().join_local(HANDLER_ROOT).exists(),
            "{HANDLER_ROOT}가 있는데 트리 폴더 수집이 비었다. 수집 범위를 확인한다"
        );
        return;
    }
    assert!(
        handlers.iter().any(|(rel, _)| rel == HANDLER_ROOT),
        "{TREE_DIR}가 있는데 처리기 모듈 {HANDLER_ROOT}가 없다. 처리기 위치가 바뀌었으면 이 가드의 범위를 같이 옮긴다"
    );
    let mut found: Vec<String> = handlers
        .iter()
        .flat_map(|(rel, src)| violations(rel, src))
        .map(|v| v.to_string())
        .collect();
    found.extend(
        tree.iter()
            .filter(|(rel, _)| !is_handler_file(rel))
            .flat_map(|(rel, src)| context_type_violations(rel, src))
            .map(|v| v.to_string()),
    );
    assert!(
        found.is_empty(),
        "처리기가 문맥 밖의 길로 닿는다(§2.5 (a)~(d)). 필요한 값은 NodeCx의 노드 포트·효과로 받는다:\n{}",
        found.join("\n")
    );
    let ports: BTreeSet<String> = tree
        .iter()
        .filter(|(rel, _)| !is_handler_file(rel))
        .flat_map(|(_, src)| declared_ports(src))
        .collect();
    let pinned: BTreeSet<String> = PORT_TYPES.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        ports, pinned,
        "트리 모듈의 포트 타입 목록이 PORT_TYPES와 다르다. 포트를 더하거나 지웠으면 그 포트가 자기 노드의 자원에만 \
         결속하는지 시험을 확인하고 PORT_TYPES를 고친다"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = HANDLER_ROOT;
    const CHILD: &str = "src/input/tree/handlers/surface.rs";

    fn whats(rel: &str, src: &str) -> Vec<String> {
        violations(rel, src).into_iter().map(|v| v.what).collect()
    }

    /// 위반 예 하나가 정확히 한 갈래로 잡히는지 본다. 기대 조각은 그 갈래의 표지다.
    fn caught(src: &str, want: &str) {
        let got = whats(ROOT, src);
        assert!(
            got.iter().any(|w| w.contains(want)),
            "`{want}` 위반을 못 잡았다:\n{src}\n찾은 것: {got:?}"
        );
    }

    #[test]
    fn a_thread_local_global_is_caught() {
        caught(
            "thread_local! { static ALL: u8 = 0; }\nfn k() {}",
            "(a) 전역: `thread_local`",
        );
    }

    #[test]
    fn a_static_mut_is_caught() {
        caught("static mut COUNT: u32 = 0;", "(a) 전역: `static mut`");
    }

    #[test]
    fn a_once_lock_mutex_global_is_caught() {
        caught(
            "static ALL: OnceLock<Vec<u8>> = OnceLock::new();",
            "(a) 전역: `OnceLock`",
        );
        caught("fn f(m: &Mutex<u8>) {}", "(a) 전역: `Mutex`");
        caught("fn f(m: &RwLock<u8>) {}", "(a) 전역: `RwLock`");
    }

    #[test]
    fn a_lazy_and_atomic_globals_are_caught() {
        caught("static L: LazyLock<u8> = todo!();", "(a) 전역: `LazyLock`");
        caught(
            "static N: AtomicUsize = todo!();",
            "(a) 전역: `AtomicUsize`",
        );
    }

    #[test]
    fn a_process_globals_are_caught_through_std_paths() {
        caught(
            "fn f() -> bool { std::env::var(\"X\").is_ok() }",
            "(a) 전역·공유: `std::env::var`",
        );
        caught(
            "fn f() { std::thread::spawn(|| {}); }",
            "(a) 전역·공유: `std::thread::spawn`",
        );
    }

    #[test]
    fn b_rc_refcell_handle_is_caught() {
        caught(
            "struct Sneaky { other: Rc<RefCell<PopupList>> }",
            "(b) 공유 핸들: `Rc`",
        );
        caught(
            "struct S { other: Rc<RefCell<u8>> }",
            "(b) 공유 핸들: `RefCell`",
        );
    }

    #[test]
    fn b_arc_mutex_handle_is_caught() {
        caught("struct S { other: Arc<u8> }", "(b) 공유 핸들: `Arc`");
    }

    #[test]
    fn b_rc_cell_handle_is_caught() {
        caught(
            "struct S { f: Rc<Cell<Option<u32>>> }",
            "(b) 공유 핸들: `Cell`",
        );
    }

    #[test]
    fn b_window_focus_cell_is_caught() {
        caught("fn f(w: &WindowFocus) {}", "(b) 공유 창 포커스 칸");
    }

    #[test]
    fn b_selection_cell_setter_through_shared_ref_is_caught() {
        // U1c 선택 칸은 `&self`로 쓴다. 트리를 빌리기만 해도 쓸 수 있어 처리기에서 막는다.
        caught(
            "fn f(t: &Tab) { t.surface_selection().write_selection(Some(1)); }",
            "(b) 선택 칸 &self 쓰기",
        );
        caught("fn f(c: &IdCell) {}", "(b) 선택 칸: `IdCell`");
    }

    #[test]
    fn c_forbidden_types_are_caught() {
        for name in [
            "MainViewState",
            "CoreState",
            "EngineRegistry",
            "PluginManager",
            "PopupManager",
        ] {
            caught(
                &format!("fn f(s: &mut {name}) {{}}"),
                &format!("(c) 금지 타입: `{name}`"),
            );
        }
    }

    #[test]
    fn an_alias_defined_in_the_handler_is_caught_by_what_it_names() {
        caught("type Shared<T> = Rc<RefCell<T>>;", "(b) 공유 핸들: `Rc`");
    }

    #[test]
    fn an_alias_imported_from_elsewhere_is_caught_by_its_path() {
        // 금지 이름을 쓰지 않고 다른 모듈의 별칭을 가져온다.
        caught(
            "use crate::state::Msv;\nfn f(s: &mut Msv) {}",
            "우회: 처리기 밖 본체 경로 `crate::state::Msv`",
        );
        caught(
            "use crate::state::MainViewState as View;",
            "우회: 처리기 밖 본체 경로",
        );
    }

    #[test]
    fn a_wrapper_type_from_elsewhere_is_caught_by_its_path() {
        caught(
            "fn f(h: &crate::adapters::ui::popup::FocusHandle) {}",
            "우회: 처리기 밖 본체 경로 `crate::adapters::ui::popup::FocusHandle`",
        );
    }

    #[test]
    fn a_helper_function_from_elsewhere_is_caught_by_its_path() {
        caught(
            "fn k() { crate::adapters::ui::popup::close_everything(); }",
            "우회: 처리기 밖 본체 경로",
        );
        // super로 처리기 밖으로 나가는 헬퍼.
        caught(
            "fn k() { super::super::state::close_everything(); }",
            "`crate::input::state::close_everything`",
        );
    }

    #[test]
    fn grouped_imports_are_checked_item_by_item() {
        // 묶음 안 값 타입은 허용, 같은 묶음의 헬퍼는 항목 단위로 걸린다.
        let got = whats(
            ROOT,
            "use crate::adapters::ui::input::key_route::{KeyNode, close_everything};",
        );
        assert_eq!(
            got.len(),
            1,
            "묶음 안 허용 밖 항목 하나만 걸려야 한다: {got:?}"
        );
        assert!(
            got[0].contains("`crate::adapters::ui::input::key_route::close_everything`"),
            "{got:?}"
        );
        // 중첩 묶음과 별칭.
        caught(
            "use crate::{input::tree::dispatch::Flow, state::{focus::Thing as T}};",
            "`crate::state::focus::Thing`",
        );
        // 모듈 통째 가져오기는 항목이 아니라 걸린다(디스패처의 MainViewState 함수까지 열린다).
        caught(
            "use crate::input::tree::dispatch;",
            "`crate::input::tree::dispatch`",
        );
        caught(
            "fn k() { crate::input::tree::dispatch::close_popup(todo!(), todo!(), todo!()); }",
            "`crate::input::tree::dispatch::close_popup`",
        );
        caught(
            "use super::path::KeyPath;",
            "`crate::input::tree::path::KeyPath`",
        );
        assert_eq!(
            whats(ROOT, "use super::dispatch::{self as d, Flow};"),
            [
                "우회: 처리기 밖 본체 경로 `super::dispatch`(`crate::input::tree::dispatch`). 허용 목록 ALLOWED_CRATE_PATHS 밖이다"
            ]
        );
    }

    #[test]
    fn a_tasty_crate_outside_the_list_is_caught() {
        caught(
            "fn f(c: &tasty_core::Something) {}",
            "허용 목록 ALLOWED_TASTY_CRATES 밖 크레이트 `tasty_core::Something`",
        );
    }

    #[test]
    fn a_glob_import_is_caught() {
        // 부모 모듈의 비공개 별칭까지 가져오는 길.
        caught("use super::*;", "우회: glob 가져오기 `super::*`");
        caught(
            "use super::dispatch::*;",
            "우회: glob 가져오기 `super::dispatch::*`",
        );
    }

    #[test]
    fn an_unlisted_macro_is_caught() {
        caught(
            "fn k() { with_all_popups!(|l| l.clear()); }",
            "우회: 허용 목록 밖 매크로 `with_all_popups!`",
        );
        caught(
            "include!(\"../x.rs\");",
            "우회: 허용 목록 밖 매크로 `include!`",
        );
    }

    #[test]
    fn a_path_attribute_is_caught() {
        caught(
            "#[path = \"../../state/x.rs\"]\nmod x;",
            "우회: `#[path]` 모듈 선언",
        );
    }

    #[test]
    fn unsafe_is_caught() {
        caught("fn f(p: *mut u8) { unsafe { *p = 0 } }", "우회: unsafe");
    }

    #[test]
    fn egui_global_memory_is_caught() {
        caught(
            "fn f(c: &egui::Context) {}",
            "(a) 전역·공유: `egui::Context`",
        );
    }

    #[test]
    fn d_port_construction_in_a_handler_is_caught() {
        caught(
            "fn k(id: u32) { let p = PtyPort::bind(id); }",
            "(d) 포트는 디스패처만 만든다: `PtyPort`",
        );
        caught(
            "fn k() { let p = WirePort { instance: 7 }; }",
            "(d) 포트는 디스패처만 만든다: `WirePort`",
        );
        caught(
            "fn k() { let p = NodePorts::for_surface(9); }",
            "(d) 포트는 디스패처만 만든다: `NodePorts`",
        );
    }

    #[test]
    fn an_absolute_path_is_caught() {
        caught("fn f() { ::other::x(); }", "우회: 절대 경로 `::other`");
    }

    /// 스케치 h1 모양: 내용 객체가 공유 목록과 thread_local 전역으로 다른 가지 팝업을 닫는다.
    #[test]
    fn the_sketch_hole_h1_is_caught_on_each_route() {
        let h1 = "use std::cell::RefCell;\nuse std::rc::Rc;\n\
                  thread_local! { static ALL_POPUPS: RefCell<Vec<PopupList>> = RefCell::new(Vec::new()); }\n\
                  struct Sneaky { other_branch: Rc<RefCell<PopupList>> }\n\
                  fn key(s: &mut Sneaky, _cx: &mut NodeCx<'_>) -> Flow {\n\
                      let mut l = s.other_branch.borrow_mut();\n\
                      ALL_POPUPS.with(|g| g.borrow_mut().clear());\n\
                      Flow::Handled\n}\n";
        let got = whats(ROOT, h1);
        for want in [
            "(a) 전역·공유: `std::cell::RefCell`",
            "(a) 전역·공유: `std::rc::Rc`",
            "(a) 전역: `thread_local`",
            "(b) 공유 핸들: `Rc`",
            "(b) 공유 핸들: `RefCell`",
        ] {
            assert!(
                got.iter().any(|w| w.contains(want)),
                "h1에서 `{want}`를 못 잡았다: {got:?}"
            );
        }
    }

    /// 통과 예: 문맥만 쓰는 처리기, 주석·문자열·시험 항목 안의 금지 이름은 세지 않는다.
    #[test]
    fn a_handler_that_uses_only_its_context_passes() {
        let ok = "//! 처리기. Rc<RefCell<..>>나 MainViewState는 쓰지 않는다.\n\
                  use super::dispatch::{Flow, NodeCx};\n\
                  use crate::adapters::ui::input::key_route::{KeyNode, RouteKey, start_takes};\n\
                  use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard};\n\
                  use tasty_model::NodeKey;\n\
                  use std::collections::BTreeMap;\n\
                  pub(super) fn surface_key(cx: &mut NodeCx<'_>, key: egui::Key) -> Flow {\n\
                      let me: NodeKey = cx.here();\n\
                      let _shown = format!(\"{me:?} Rc<Cell<u8>> thread_local!\");\n\
                      if matches!(key, egui::Key::Escape) {\n\
                          let r = cx.reach_self();\n\
                          cx.focus(r);\n\
                          return Flow::Handled;\n\
                      }\n\
                      let _m: BTreeMap<u8, u8> = BTreeMap::new();\n\
                      let _a = Vec::<u8>::new();\n\
                      if 1 != 2 { debug!(\"x\"); }\n\
                      Flow::Pass\n\
                  }\n\
                  #[cfg(test)]\n\
                  mod tests {\n\
                      use std::rc::Rc;\n\
                      use std::cell::RefCell;\n\
                      fn rec() -> Rc<RefCell<Vec<u8>>> { Rc::new(RefCell::new(Vec::new())) }\n\
                  }\n";
        assert_eq!(whats(ROOT, ok), Vec::<String>::new());
    }

    #[test]
    fn super_paths_inside_the_handler_tree_pass() {
        // handlers/surface.rs의 super는 handlers(범위 안), super::super는 트리(허용 모듈만).
        let ok = "use super::common::helper;\nuse super::super::dispatch::NodeCx;\n\
                  fn f(cx: &mut NodeCx<'_>) { helper(cx); self::inner(); }\nfn inner() {}\n";
        assert_eq!(whats(CHILD, ok), Vec::<String>::new());
        let bad = "use super::super::Msv;\n";
        assert!(
            whats(CHILD, bad)
                .iter()
                .any(|w| w.contains("`crate::input::tree::Msv`")),
            "트리 루트의 별칭을 놓쳤다"
        );
    }

    #[test]
    fn module_paths_follow_the_file() {
        assert_eq!(module_of(ROOT).join("::"), HANDLER_MODULE);
        assert_eq!(
            module_of("src/input/tree/handlers/popup/mod.rs").join("::"),
            "crate::input::tree::handlers::popup"
        );
    }

    fn ctx(src: &str) -> Vec<String> {
        context_type_violations("src/input/tree/dispatch.rs", src)
            .into_iter()
            .map(|v| v.what)
            .collect()
    }

    #[test]
    fn a_context_field_visible_to_handlers_is_caught() {
        let got = ctx(
            "pub struct NodeCx<'a> { here: NodeKey, pub(crate) view: &'a mut MainViewState }\n",
        );
        assert_eq!(
            got,
            ["문맥 타입 `NodeCx`이 처리기에 `MainViewState`을(를) 드러낸다"]
        );
        // 처리기는 트리 모듈의 형제 자식이라 pub(super)도 보인다.
        let sup = ctx("pub struct BlurCx<'a> { pub(super) f: &'a WindowFocus }\n");
        assert_eq!(sup.len(), 1, "{sup:?}");
        let tuple = ctx("pub struct NodeCx<'a>(NodeKey, pub(crate) &'a CoreState);\n");
        assert_eq!(tuple.len(), 1, "튜플 구조체 문맥을 놓쳤다: {tuple:?}");
    }

    #[test]
    fn a_context_method_that_hands_out_shared_state_is_caught() {
        let got = ctx("pub struct NodeCx<'a> { here: NodeKey }\n\
                       impl<'a> NodeCx<'a> {\n\
                           pub(crate) fn focus_cell(&self) -> Rc<Cell<u8>> { todo!() }\n\
                           pub(super) fn manager(&mut self) -> &mut PopupManager { todo!() }\n\
                       }\n");
        assert!(got.iter().any(|w| w.contains("`Rc`")), "{got:?}");
        assert!(got.iter().any(|w| w.contains("`PopupManager`")), "{got:?}");
        // 포트 타입도 처리기에 드러나는 면을 본다.
        let port = ctx("pub(crate) struct NodePorts<'a> { s: Option<u32> }\n\
                        impl<'a> NodePorts<'a> { pub(crate) fn view(&self) -> &MainViewState { todo!() } }\n");
        assert_eq!(
            port,
            ["문맥 타입 `NodePorts`이 처리기에 `MainViewState`을(를) 드러낸다"]
        );
    }

    #[test]
    fn a_same_file_wrapper_around_a_manager_is_caught_when_exposed() {
        // Access는 PopupManager를 감싼다. 감싼 타입을 내주는 메서드는 관리자를 내주는 것과 같다.
        let src = "pub(super) enum Access<'a> { Read(&'a PopupManager), Write(&'a mut PopupManager) }\n\
                   struct Outer<'a> { a: Access<'a> }\n\
                   pub struct NodeCx<'cx> { popups: Access<'cx> }\n\
                   impl<'cx> NodeCx<'cx> {\n\
                       pub(crate) fn access(&mut self) -> &mut Access<'cx> { &mut self.popups }\n\
                       pub(crate) fn outer(&self) -> Outer<'cx> { todo!() }\n\
                   }\n";
        let got = ctx(src);
        assert!(got.iter().any(|w| w.contains("`Access`")), "{got:?}");
        assert!(
            got.iter().any(|w| w.contains("`Outer`")),
            "두 단계 래퍼를 놓쳤다: {got:?}"
        );
    }

    /// 통과 예: 비공개 필드·비공개 메서드·메서드 본문은 처리기가 닿지 못하므로 세지 않는다(실제 디스패처 모양).
    #[test]
    fn private_fields_methods_and_bodies_of_the_context_pass() {
        let ok = "pub(super) enum Access<'a> { Read(&'a PopupManager), Write(&'a mut PopupManager) }\n\
                  pub(crate) struct BlurCx<'a> { old: PopupNode, popups: &'a mut PopupManager }\n\
                  impl BlurCx<'_> { pub(crate) fn clear_focus(self) { self.popups.unfocus_node(self.old); } }\n\
                  pub(crate) struct NodeCx<'cx> { popups: Access<'cx>, effects: &'cx mut Effects }\n\
                  impl<'cx> NodeCx<'cx> {\n\
                      pub(crate) fn here(&self) -> Option<NodeKey> { None }\n\
                      pub(crate) fn open_own(&mut self, request: &crate::intent::OpenRequest, by_user: bool) -> Option<PopupNode> {\n\
                          let Access::Write(popups) = &mut self.popups else { return None };\n\
                          let _m: &mut PopupManager = popups;\n\
                          None\n\
                      }\n\
                      fn private_view(&self) -> &MainViewState { todo!() }\n\
                  }\n\
                  fn run(view: &mut MainViewState) {}\n";
        assert_eq!(ctx(ok), Vec::<String>::new());
    }

    #[test]
    fn declared_ports_are_read_from_struct_and_enum_items() {
        let src = "pub struct PtyPort<'a> { h: &'a u8 }\npub(crate) struct NodePorts<'a> {}\n\
                   enum WirePort {}\nstruct Report;\n// struct FakePort;\n";
        assert_eq!(
            declared_ports(src).into_iter().collect::<Vec<_>>(),
            ["NodePorts", "PtyPort", "WirePort"]
        );
    }

    /// 목록 항목마다 독립된 리터럴 픽스처로 잡히는지 본다(상수에서 픽스처를 만들지 않는다).
    #[test]
    fn every_banned_word_has_its_own_fixture() {
        let fixtures = [
            "thread_local",
            "OnceLock",
            "OnceCell",
            "LazyLock",
            "LazyCell",
            "Lazy",
            "Mutex",
            "RwLock",
            "UnsafeCell",
            "Rc",
            "Arc",
            "Weak",
            "Cell",
            "RefCell",
            "WindowFocus",
            "IdCell",
            "SelectionCell",
            "HintCell",
            "write_selection",
            "MainViewState",
            "CoreState",
            "EngineRegistry",
            "PluginManager",
            "PopupManager",
            "unsafe",
        ];
        for word in fixtures {
            let got = whats(ROOT, &format!("fn f() {{ drop({word}); }}"));
            assert!(
                got.iter().any(|w| w.ends_with(&format!("`{word}`"))),
                "`{word}`를 못 잡았다: {got:?}"
            );
        }
        let listed: BTreeSet<&str> = BANNED_WORDS.iter().map(|(w, _)| *w).collect();
        let fixed: BTreeSet<&str> = fixtures.into_iter().collect();
        assert_eq!(listed, fixed, "금지 이름 목록과 픽스처가 다르다");
    }
}
