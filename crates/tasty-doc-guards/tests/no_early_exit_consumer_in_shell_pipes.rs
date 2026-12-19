//! 셸 파이프의 오른쪽에 입력을 다 읽기 전에 끝나는 명령이 있는지 확인한다.
//! 앞 명령이 SIGPIPE로 종료되면 pipefail 아래에서 파이프라인이 실패할 수 있다.
//! set -e로 스크립트가 중단되거나 if/|| 조건의 결과가 달라질 수 있다.
//!
//! head, grep 계열의 -q/-m, q를 포함한 sed, exit를 포함한 awk를 검사한다.
//! sed/awk와 옵션 검사는 문자열에 의존하므로 실제 실행을 완전히 해석하지는 않는다.
//! 큰따옴표 안의 `$(…)`는 셸이 실행하므로 그 안의 파이프도 검사한다. 백틱 명령치환은 검사하지 않는다.
//! 출력을 변수로 모두 받은 뒤 히어스트링으로 전달하거나 파일을 직접 읽도록 고친다.
//!
//! 터미널에서 직접 입력한 명령은 검사하지 않는다. 조기 종료 검사는 pipefail 유무와
//! 무관하게 실행하며, 조건문 파이프의 pipefail 표기는 아래 별도 검사에서 확인한다.
//! 자동 실행 경로는 docs/dev-guide/ci-gates.md에 있다.

// 이유: 테스트의 값 무시를 제품 코드의 lint 목록에서 제외한다.
#![allow(clippy::let_underscore_must_use)]
use std::path::{Path, PathBuf};
use tasty_doc_guards::local_path::LocalPathExt as _;

fn repo_root() -> PathBuf {
    tasty_doc_guards::repo_root()
}

const SKIP_DIRS: &[&str] = &["target", ".git", "_site", "node_modules"];

/// 셸 스크립트 수집 실패를 찾는 하한이다. 전체 수집의 완전성을 보장하지는 않는다.
/// 2026-09-07 측정 23개에서 여러 도구 스크립트를 함께 정리할 여유 8개를 뒀다.
const SHELL_SCRIPT_SCAN_FLOOR: usize = 15;

/// 2026-09-07 워크플로 11개에서 3개의 감소를 허용한 수집 하한이다.
const WORKFLOW_SCAN_FLOOR: usize = 8;

/// Justfile과 워크플로를 합친 수집 하한. 2026-09-06 측정 12개에서 여유 3개를 뒀다.
/// 워크플로를 디스크에서 다시 센 값과 비교하는 검사도 있으나, 두 결과가 함께 비면 통과하므로
/// 그 비교만으로 이 하한을 대신할 수 없다.
const SHELL_CARRIER_SCAN_FLOOR: usize = 9;

fn scan_is_credible(found: usize) -> bool {
    found >= SHELL_SCRIPT_SCAN_FLOOR
}

/// 줄이 끝날 때 아직 닫히지 않은 셸 문맥. 비어 있거나 맨 위가 `Substitution`이면 명령을 읽는 자리다.
#[derive(Clone, Copy)]
enum Open {
    Single,
    Double,
    /// 큰따옴표 안에서 열린 `$(`. 값은 아직 닫히지 않은 괄호 수다.
    Substitution(usize),
}

/// 셸 한 줄을 읽은 결과.
#[derive(Clone, Default)]
struct ShellLine<'a> {
    /// 줄이 시작할 때 앞줄에서 이어진 문맥.
    open: Vec<Open>,
    /// 주석을 뺀 글자.
    code: &'a str,
    /// 줄 끝의 `|`가 문자열이 아니라 명령의 파이프다.
    ends_in_pipe: bool,
    /// 이 줄에서 연 heredoc의 종료 낱말과, 종료 줄 앞의 탭을 무시하는지(`<<-`).
    heredocs: Vec<(&'a str, bool)>,
    /// 앞줄의 문맥을 버리고 이 줄만 따로 읽었다.
    alone: bool,
}

impl<'a> ShellLine<'a> {
    /// 앞뒤 줄과 문맥을 잇지 않고 읽는다.
    fn alone(line: &'a str) -> Self {
        ShellLine {
            ends_in_pipe: false,
            alone: true,
            ..read_line(line, &mut Vec::new()).0
        }
    }
}

/// 한 줄을 읽는 동안 큰따옴표 안 `$(…)`의 본문에서 낱말 `case`를 만났는가.
#[derive(Clone, Copy, PartialEq)]
enum CaseWord {
    Absent,
    Seen,
    /// 만난 뒤에 그 `$(…)`를 담은 문자열이 `)"`로 닫혔다.
    Closed,
}

fn has_substitution(open: &[Open]) -> bool {
    open.iter()
        .any(|open| matches!(open, Open::Substitution(_)))
}

/// `at`에서 낱말 `case`가 시작하는가. 명령 자리인지는 보지 않는다.
fn is_case_word(bytes: &[u8], at: usize) -> bool {
    let edge =
        |b: Option<&u8>| b.is_none_or(|b| b.is_ascii_whitespace() || b";&|()<>`'\"\\".contains(b));
    bytes[at..].starts_with(b"case")
        && edge(at.checked_sub(1).map(|i| &bytes[i]))
        && edge(bytes.get(at + 4))
}

/// `<<` 뒤의 종료 낱말. here-string(`<<<`)과 자리옮김 연산(`1 << 2`)은 아니다.
fn heredoc_word(after: &str) -> Option<(&str, bool)> {
    let (rest, tabs) = match after.strip_prefix('-') {
        Some(rest) => (rest, true),
        None => (after, false),
    };
    let rest = rest.trim_start().trim_start_matches(['\'', '"', '\\']);
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(rest.len());
    let word = &rest[..end];
    word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        .then_some((word, tabs))
}

/// 앞줄에서 이어진 문맥 `open`으로 한 줄을 읽고, 줄이 끝난 뒤의 문맥을 `open`에 남긴다.
fn read_line<'a>(line: &'a str, open: &mut Vec<Open>) -> (ShellLine<'a>, CaseWord) {
    let bytes = line.as_bytes();
    let start = open.clone();
    let mut heredocs = Vec::new();
    let mut last_pipe = None;
    let mut case = CaseWord::Absent;
    let mut end = bytes.len();
    let mut i = 0;
    while i < bytes.len() {
        if is_case_word(bytes, i) && has_substitution(open) {
            case = CaseWord::Seen;
        }
        match (open.last().copied(), bytes[i]) {
            (Some(Open::Single), b'\'') | (Some(Open::Double), b'"') => {
                open.pop();
                let closes = bytes[i] == b'"' && i > 0 && bytes[i - 1] == b')';
                if closes && case == CaseWord::Seen && !has_substitution(open) {
                    case = CaseWord::Closed;
                }
            }
            (Some(Open::Single), _) => {}
            (_, b'\\') => i += 1,
            (Some(Open::Double), b'$') if bytes.get(i + 1) == Some(&b'(') => {
                open.push(Open::Substitution(1));
                i += 1;
            }
            (Some(Open::Double), _) => {}
            (_, b'\'') => open.push(Open::Single),
            (_, b'"') => open.push(Open::Double),
            // 낱말 중간의 `#` 은 주석이 아니다(`${x#y}` · `a#b`).
            (_, b'#') if i == 0 || bytes[i - 1].is_ascii_whitespace() => {
                end = i;
                break;
            }
            (_, b'|') => last_pipe = Some(i),
            (_, b'<') if line[i..].starts_with("<<<") => i += 2,
            (_, b'<') if line[i..].starts_with("<<") => {
                heredocs.extend(heredoc_word(&line[i + 2..]));
                i += 1;
            }
            (Some(Open::Substitution(depth)), b'(') => {
                open.pop();
                open.push(Open::Substitution(depth + 1));
            }
            (Some(Open::Substitution(depth)), b')') => {
                open.pop();
                if depth > 1 {
                    open.push(Open::Substitution(depth - 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    let code = &line[..end];
    let tail = code.trim_end().trim_end_matches('\\').trim_end();
    let line = ShellLine {
        open: start,
        code,
        ends_in_pipe: last_pipe.is_some_and(|at| at + 1 == tail.len()),
        heredocs,
        alone: false,
    };
    (line, case)
}

/// 따옴표와 큰따옴표 안 `$(…)`의 문맥을 줄 너머로 이어 읽는다. heredoc 본문은 명령이 아니므로 줄마다 새로 읽고
/// 문맥에 넣지 않는다. 파일 끝까지 닫히지 않는 따옴표는 잘못 읽은 것으로 보고, 연 줄의 다음 줄부터 새로 읽는다.
///
/// `case`의 가지 무늬 `x)`는 괄호 수로 명령치환의 끝과 구별할 수 없다. 여러 줄에 걸친 `"$(…)"`의 본문에 낱말 `case`가
/// 나오면 그 줄부터 `)"`로 시작하는 줄 앞까지 줄마다 따로 읽는다.
fn shell_lines(text: &str) -> Vec<ShellLine<'_>> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<ShellLine<'_>> = Vec::with_capacity(lines.len());
    let mut open = Vec::new();
    let mut opened_at = 0usize;
    let mut alone = false;
    let mut dropped_context = false;
    loop {
        let at = out.len();
        if at == lines.len() {
            if open.is_empty() {
                return out;
            }
            open.clear();
            out.truncate(opened_at + 1);
            continue;
        }
        if open.is_empty() {
            opened_at = at;
        }
        // 문맥을 버린 뒤 문맥 없이 만난 `)"`는 따로 읽은 줄들을 둘러싼 명령치환과 문자열의 끝이다. 버린 적이 없으면
        // 큰따옴표 밖의 `$(`를 닫고 새 문자열을 여는 글자다.
        let closes =
            dropped_context && open.is_empty() && lines[at].trim_start().starts_with(")\"");
        if closes {
            open = vec![Open::Double, Open::Substitution(1)];
            alone = false;
        }
        if alone {
            out.push(ShellLine::alone(lines[at]));
            continue;
        }
        let in_substitution = !closes && has_substitution(&open);
        let (line, case) = read_line(lines[at], &mut open);
        // 앞줄에서 열렸거나 다음 줄로 이어지는 명령치환이면 여러 줄에 걸쳐 있다. 가지 무늬의 괄호에서 명령치환이 닫힌
        // 것으로 읽혔으면 문자열만 열린 채 남는다.
        let spans_lines = in_substitution
            || has_substitution(&open)
            || (case == CaseWord::Seen && !open.is_empty());
        if case != CaseWord::Absent && spans_lines {
            open.clear();
            alone = true;
            dropped_context = true;
            out.push(if closes {
                line
            } else {
                ShellLine::alone(lines[at])
            });
            continue;
        }
        let heredocs = line.heredocs.clone();
        out.push(line);
        for (word, tabs) in heredocs {
            let body = out.len();
            let close = lines[body..].iter().position(|l| {
                let l = if tabs { l.trim_start_matches('\t') } else { l };
                l == word
            });
            // 종료 줄이 없으면 heredoc 이 아닌 것을 잘못 읽었다.
            for line in &lines[body..close.map_or(body, |n| body + n + 1)] {
                out.push(ShellLine {
                    ends_in_pipe: false,
                    ..read_line(line, &mut Vec::new()).0
                });
            }
        }
    }
}

/// 이어진 줄을 합친 명령 하나.
struct LogicalLine {
    /// 시작한 줄 번호.
    start: usize,
    /// 시작할 때 앞줄에서 이어진 문맥.
    open: Vec<Open>,
    cmd: String,
}

impl LogicalLine {
    /// 앞줄에서 열린 따옴표와 `$(`를 앞에 되살린 명령. 따옴표 밖에서 시작하는 판정 함수가 문자열 안의 `|`와
    /// 문자열이 닫힌 뒤의 `|`를 가르게 한다.
    fn in_context(&self) -> String {
        let mut out = String::new();
        for open in &self.open {
            match open {
                Open::Single => out.push('\''),
                Open::Double => out.push('"'),
                Open::Substitution(depth) => {
                    out.push('$');
                    out.extend(std::iter::repeat_n('(', *depth));
                }
            }
        }
        out + &self.cmd
    }

    fn starts_in_string(&self) -> bool {
        matches!(self.open.last(), Some(Open::Single | Open::Double))
    }
}

/// 줄 끝의 역슬래시나 파이프는 다음 줄과 이어진 명령으로 읽는다. 명령의 파이프 뒤에 오는 빈 줄과 주석 줄은
/// 셸처럼 건너뛴다.
fn logical_lines(text: &str) -> Vec<LogicalLine> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut start = 0usize;
    let mut open = Vec::new();
    let mut after_pipe = false;
    for (idx, line) in shell_lines(text).into_iter().enumerate() {
        let code = line.code.trim_end();
        if code.trim().is_empty() && (buf.is_empty() || after_pipe) {
            continue;
        }
        if buf.is_empty() {
            start = idx + 1;
            open = line.open;
        } else {
            buf.push(' ');
            if line.alone {
                open.clear();
            }
        }
        let continues = code.ends_with('\\') || code.ends_with('|');
        after_pipe = line.ends_in_pipe;
        buf.push_str(code.trim_end_matches('\\'));
        if !continues {
            out.push(LogicalLine {
                start,
                open: std::mem::take(&mut open),
                cmd: std::mem::take(&mut buf),
            });
        }
    }
    if !buf.is_empty() {
        out.push(LogicalLine {
            start,
            open,
            cmd: buf,
        });
    }
    out
}

/// `from`에서 시작하는 `$(` 본문이 끝나는 자리(닫는 괄호의 위치). 본문은 새 따옴표 문맥이라 그 안의
/// 큰따옴표가 바깥 문자열을 닫지 않는다. 닫는 괄호가 없으면 줄 끝이다.
fn substitution_end(bytes: &[u8], from: usize) -> usize {
    let (mut single, mut double) = (false, false);
    let mut depth = 1usize;
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !single => i += 1,
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'$' if double && bytes.get(i + 1) == Some(&b'(') => {
                i = substitution_end(bytes, i + 2);
            }
            b'(' if !single && !double => depth += 1,
            b')' if !single && !double => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// 큰따옴표 안에 있는 `$(…)`의 본문. 작은따옴표 안의 글자는 실행되지 않으므로 세지 않는다.
fn quoted_substitutions(cmd: &str) -> Vec<&str> {
    let bytes = cmd.as_bytes();
    let (mut single, mut double) = (false, false);
    let mut bodies = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !single => i += 1,
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'$' if double && bytes.get(i + 1) == Some(&b'(') => {
                let end = substitution_end(bytes, i + 2);
                bodies.push(&cmd[i + 2..end]);
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    bodies
}

/// 논리 명령을 **따옴표 밖의 단일 `|`** 로 자른다. `||` 는 파이프가 아니다. 큰따옴표 안의 `$(…)`는
/// 통째로 건너뛴다.
fn pipe_segments(cmd: &str) -> Vec<&str> {
    let bytes = cmd.as_bytes();
    let (mut single, mut double) = (false, false);
    let mut segs = Vec::new();
    let mut from = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !single => i += 1,
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'$' if double && bytes.get(i + 1) == Some(&b'(') => {
                i = substitution_end(bytes, i + 2);
            }
            b'|' if !single && !double => {
                if bytes.get(i + 1) == Some(&b'|') {
                    i += 1; // `||` — 파이프가 아니다
                } else {
                    segs.push(&cmd[from..i]);
                    from = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    segs.push(&cmd[from..]);
    segs
}

/// 이 세그먼트가 **입력을 다 읽기 전에 끝날 수 있는 소비자**인가.
fn is_early_exit_consumer(segment: &str) -> bool {
    let words: Vec<&str> = segment.split_whitespace().collect();
    // 앞의 환경변수 대입(`LC_ALL=C grep …`)을 건너뛰고 명령 이름을 찾는다.
    let Some(pos) = words
        .iter()
        .position(|w| !w.contains('=') || w.starts_with('-'))
    else {
        return false;
    };
    let name = words[pos].rsplit('/').next().unwrap_or(words[pos]);
    let rest = &words[pos + 1..];
    match name {
        "head" => true,
        "grep" | "egrep" | "fgrep" | "rg" => rest.iter().any(|w| {
            w.starts_with('-') && !w.starts_with("--") && (w.contains('q') || w.contains('m'))
        }),
        // 문자열 포함 여부를 쓰는 근사 판정이다.
        "sed" => rest.iter().any(|w| w.contains('q')),
        "awk" | "gawk" | "mawk" => rest.iter().any(|w| w.contains("exit")),
        _ => false,
    }
}

/// 이 명령이나 큰따옴표 안의 명령치환이 조기에 끝나는 소비자로 파이프하는가.
fn pipes_into_early_exit(cmd: &str) -> bool {
    // 첫 명령은 입력을 받는 쪽이 아니므로 제외한다.
    pipe_segments(cmd)
        .iter()
        .skip(1)
        .any(|s| is_early_exit_consumer(s))
        || quoted_substitutions(cmd)
            .into_iter()
            .any(pipes_into_early_exit)
}

/// 한 파일의 위반 자리 — (줄 번호, 논리 명령).
fn violations(text: &str) -> Vec<(usize, String)> {
    logical_lines(text)
        .into_iter()
        .filter(|line| pipes_into_early_exit(&line.in_context()))
        .map(|line| (line.start, line.cmd))
        .collect()
}

/// 파일 전체 크기와 무관하게 shebang을 검사하도록 앞부분만 읽는다.
const SHEBANG_WINDOW: usize = 256;

/// 읽은 앞부분의 첫 줄만 UTF-8로 해석한다. 파일 뒤쪽의 인코딩은 확인하지 않는다.
fn has_shell_shebang(path: &Path) -> bool {
    use std::io::Read;

    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; SHEBANG_WINDOW];
    let Ok(n) = file.read(&mut head) else {
        return false;
    };
    let head = &head[..n];
    if !head.starts_with(b"#!") {
        return false;
    }
    let line_end = head.iter().position(|b| *b == b'\n').unwrap_or(head.len());
    let Ok(first) = std::str::from_utf8(&head[..line_end]) else {
        return false;
    };
    first.contains("bash") || first.contains("sh")
}

fn collect_shell_scripts(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        panic!("디렉토리를 읽지 못했다: {}", dir.display());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            // 이름이 다른 빌드 디렉터리도 캐시 표식으로 제외한다.
            if SKIP_DIRS.contains(&name.as_ref())
                || (name.starts_with('.') && name != ".githooks")
                || tasty_doc_guards::is_build_cache_dir(&path)
            {
                continue;
            }
            collect_shell_scripts(&path, out);
        } else {
            // 확장자가 없는 훅도 포함하려고 shebang으로 고른다.
            if has_shell_shebang(&path) {
                out.push(path);
            }
        }
    }
}

// Justfile 레시피와 워크플로 run은 파일 첫 줄의 shebang 검사로 찾을 수 없어 따로 수집한다.

/// run의 한 줄 값과 들여쓴 블록을 추출한다. YAML 전체 문법을 해석하지는 않는다.
fn workflow_run_blocks(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        let body_after_key = trimmed
            .strip_prefix("- ")
            .unwrap_or(trimmed)
            .strip_prefix("run:")
            .map(str::trim);
        let Some(rest) = body_after_key else {
            i += 1;
            continue;
        };
        // 대시가 아닌 run 키의 들여쓰기를 기준으로 삼아 다음 env 키를 본문에 넣지 않는다.
        let key_indent = line.find("run:").unwrap_or(line.len() - trimmed.len());
        if rest.starts_with('|') || rest.starts_with('>') {
            let mut body = Vec::new();
            let mut base: Option<usize> = None;
            let mut j = i + 1;
            while j < lines.len() {
                let l = lines[j];
                if l.trim().is_empty() {
                    body.push(String::new());
                    j += 1;
                    continue;
                }
                let ind = l.len() - l.trim_start().len();
                if ind <= key_indent {
                    break;
                }
                let base = *base.get_or_insert(ind);
                body.push(l.chars().skip(base).collect());
                j += 1;
            }
            out.push((i + 2, body.join("\n")));
            i = j;
        } else {
            if !rest.is_empty() {
                out.push((i + 1, rest.to_string()));
            }
            i += 1;
        }
    }
    out
}

fn shell_carriers(root: &Path) -> Vec<(String, Vec<(usize, String)>)> {
    let mut out: Vec<(String, Vec<(usize, String)>)> = Vec::new();

    // Justfile 전체를 셸로 읽으므로 레시피 밖의 문장도 검사될 수 있다.
    if let Ok(text) = std::fs::read_to_string(root.join_local("Justfile")) {
        out.push(("Justfile".to_string(), violations(&text)));
    }

    let wf_dir = root.join_local(".github").join_local("workflows");
    let mut wf_files: Vec<PathBuf> = std::fs::read_dir(&wf_dir)
        .unwrap_or_else(|e| panic!("워크플로 디렉토리를 못 읽었다: {} ({e})", wf_dir.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    wf_files.sort();
    assert!(
        wf_files.len() >= WORKFLOW_SCAN_FLOOR,
        "워크플로를 {}개만 찾았다(하한 {WORKFLOW_SCAN_FLOOR}). .github/workflows의 yml/yaml 파일 수와 확장자 필터를 확인한다. 실제 파일이 줄었다면 측정 근거와 함께 하한을 갱신한다.",
        wf_files.len()
    );
    for path in wf_files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let rel = format!(
            ".github/workflows/{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let mut hits = Vec::new();
        for (start, body) in workflow_run_blocks(&text) {
            for (line, cmd) in violations(&body) {
                hits.push((start + line - 1, cmd));
            }
        }
        out.push((rel, hits));
    }
    out
}

#[test]
fn no_shell_script_pipes_into_an_early_exit_consumer() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_shell_scripts(&root, &mut files);
    assert!(
        scan_is_credible(files.len()),
        "셸 스크립트를 {}개만 찾았다(하한 {SHELL_SCRIPT_SCAN_FLOOR}). 경로와 shebang 판정을 확인한다. 확장자 기준 목록과는 source 전용 파일·확장자 없는 훅 등의 차이가 있으므로 파일별로 대조한다.",
        files.len()
    );

    let mut hits = Vec::new();
    for file in &files {
        let rel = file.strip_prefix(&root).unwrap_or(file);
        let rel = rel.to_string_lossy().replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (line, cmd) in violations(&text) {
            hits.push(format!("{rel}:{line}  {}", cmd.trim()));
        }
    }

    assert!(
        hits.is_empty(),
        "파이프 오른쪽 명령이 입력을 다 읽기 전에 끝나면 앞 명령이 SIGPIPE로 종료될 수 있다. pipefail이 켜져 있으면 원하는 결과를 찾고도 파이프라인은 실패한다. 출력을 변수로 모두 받은 뒤 히어스트링으로 넘기거나 파일을 직접 읽도록 고친다:\n  {}",
        hits.join("\n  ")
    );
}

#[test]
fn the_forbidden_consumers_are_caught_on_the_right_of_a_pipe() {
    for cmd in [
        "producer | head -5",
        "producer | grep -q PAT",
        "producer | grep -qx PAT",
        "producer | grep -Eq PAT",
        "producer | grep -m1 PAT",
        "producer | sed -n '1p;q'",
        "producer | awk '/x/{print;exit}'",
        "a | b | head -1",
        "producer | LC_ALL=C grep -q PAT",
    ] {
        assert_eq!(violations(cmd).len(), 1, "못 잡았다: {cmd}");
    }
}

#[test]
fn consumers_that_must_read_everything_are_not_flagged() {
    for cmd in [
        "producer | tail -6",
        "producer | wc -l",
        "producer | sort -u",
        "producer | cat",
        "producer | grep -c PAT",
        "producer | grep -oE '[0-9]+'",
        "producer | awk '{print $1}'",
        "producer | awk 'NR==1{print $1}'",
        "producer | sed 's/a/b/'",
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
}

#[test]
fn a_producer_side_early_exit_is_not_a_violation() {
    assert!(violations("grep -m1 PAT FILE | sed 's/a/b/'").is_empty());
    assert!(violations("head -1 FILE | tr -d ' '").is_empty());
    assert!(violations("grep -q PAT FILE").is_empty());
    assert!(violations("head -40 <<<\"$body\"").is_empty());
}

#[test]
fn a_logical_or_is_not_a_pipe() {
    assert!(violations("cmd || head -1 FILE").is_empty());
    assert!(violations("grep -q PAT FILE || echo missing").is_empty());
    assert_eq!(violations("producer | grep -q PAT || exit 1").len(), 1);
}

#[test]
fn a_pipe_split_across_lines_is_still_one_command() {
    assert_eq!(violations("producer \\\n  | head -5").len(), 1);
    assert_eq!(violations("producer |\n  grep -q PAT").len(), 1);
    assert_eq!(
        violations("if [[ -n \"$x\" ]] &&\n  producer |\n  grep -q PAT; then").len(),
        1
    );
}

#[test]
fn a_comment_is_not_code() {
    assert!(violations("# `tar -tzf ... | grep -q ...` 는 레이스가 난다").is_empty());
    assert!(violations("producer | tail -1  # 예전엔 | head -1 이었다").is_empty());
    assert_eq!(violations("producer | head -1  # 고쳐야 한다").len(), 1);
    assert_eq!(violations("echo \"${x#pre}\" | grep -q PAT").len(), 1);
}

#[test]
fn a_pipe_inside_quotes_is_not_a_pipe() {
    assert!(violations("echo \"a | head -1\"").is_empty());
    assert!(violations("grep -E 'a|b' FILE | tail -1").is_empty());
    assert!(violations("awk -F'|' '{print $1}' FILE | sort").is_empty());
}

#[test]
fn a_pipe_in_a_quoted_command_substitution_is_a_pipe() {
    for cmd in [
        r#"left="$(find . -name x | head -5)""#,
        r#"bad "leaked: $(grep '^LEAK ' "$dir/calls" | head -3)""#,
        r#"echo "a $(outer "$(producer | grep -q PAT)") b""#,
        r#"v=$(outer "$(producer | head -1)")"#,
        "x=\"$(producer |\n  head -1)\"",
    ] {
        assert_eq!(violations(cmd).len(), 1, "못 잡았다: {cmd}");
    }
}

#[test]
fn a_comment_line_after_a_pipe_does_not_end_the_command() {
    for cmd in [
        "value=\"$(producer |\n  # keep the first line\n  head -1)\"",
        "producer |\n  # keep the first line\n\n  head -1",
    ] {
        let hits = violations(cmd);
        assert_eq!(hits.len(), 1, "못 잡았다: {cmd}");
        assert_eq!(hits[0].0, 1, "명령이 시작한 줄이 아니다: {cmd}");
    }
    for cmd in [
        "value=\"$(producer |\n  # keep the last line\n  tail -1)\"",
        "value=\"$(producer)\"\n# keep the first line\nhead -1 FILE",
        "producer | tail -1\n# keep the first line\nhead -1 FILE",
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
}

#[test]
fn a_hash_line_inside_a_string_does_not_hide_the_next_pipe() {
    for (cmd, line) in [
        ("value=\"literal |\n# text\"\nproducer | head -1", 3),
        ("value='literal |\n# text'\nproducer | head -1", 3),
        (
            "value=\"$(producer | tail -1) |\n# text\"\nproducer | head -1",
            3,
        ),
        (
            "value=\"$(producer | # keep the first line\n  head -1)\"",
            1,
        ),
        (
            "value=\"$(producer |\n  outer \"a # b\" | # it's the first line\n  head -1)\"",
            1,
        ),
        // heredoc 본문의 따옴표는 그 뒤 줄의 문맥을 바꾸지 않는다.
        (
            "cat <<EOF\nit's text\nEOF\nproducer | # keep the first line\n  head -1",
            4,
        ),
        // 끝까지 닫히지 않는 따옴표는 잘못 읽은 것으로 보고 다음 줄부터 새로 읽는다.
        ("odd it's\nproducer | # keep\n  head -1", 2),
    ] {
        let hits = violations(cmd);
        assert_eq!(hits.len(), 1, "못 잡았다: {cmd}");
        assert_eq!(hits[0].0, line, "명령이 시작한 줄이 아니다: {cmd}");
    }
    for cmd in [
        "value=\"literal |\n# text\"\nproducer | tail -1",
        "value=\"$(producer | # keep the last line\n  tail -1)\"",
        "value=\"$(producer) # | head -1\"",
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
}

#[test]
fn a_pipe_inside_a_string_opened_on_an_earlier_line_is_not_a_pipe() {
    for cmd in [
        "value=\"usage\n# producer | head -1\n\"",
        "value='usage\n# producer | head -1\n'",
        "value=\"usage\nproducer | head -1\n\"",
        "value='usage\nproducer | head -1\n'",
        "value=\"$(producer\n) | head -1\"",
        "value=\"$(awk '\nproducer | head -1\n' FILE)\"",
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
    assert!(deciding_pipelines("echo \"usage\nif producer | grep x; then\n\"").is_empty());
}

#[test]
fn a_command_after_or_inside_a_string_opened_on_an_earlier_line_is_read() {
    for (cmd, line) in [
        ("value=\"$(\n  producer | head -1\n)\"", 2),
        (
            "value=\"$(\n  outer \"$(\n    producer | head -1\n  )\"\n)\"",
            3,
        ),
        ("value=\"$( (\n  producer | head -1\n) )\"", 2),
        ("value=\"usage\n$(producer | head -1)\n\"", 2),
        ("printf '%s' \"first\nsecond\" | head -1", 2),
        ("printf '%s' 'first\nsecond' | head -1", 2),
        ("value=\"usage\n# text\"; producer | head -1", 2),
        ("value=\"usage\n\"\nproducer | head -1", 3),
    ] {
        let hits = violations(cmd);
        assert_eq!(hits.len(), 1, "못 잡았다: {cmd}");
        assert_eq!(hits[0].0, line, "명령이 시작한 줄이 아니다: {cmd}");
    }
    assert_eq!(
        deciding_pipelines("value=\"$(\nif producer | grep x; then\n  echo y\nfi)\"").len(),
        1
    );
}

/// 여러 줄 `"$(…)"` 안의 `case`. 괄호 수로 명령치환의 끝을 정하면 가지 무늬 `x)`에서 문맥이 어긋난다.
#[test]
fn a_case_in_a_multiline_command_substitution_does_not_hide_a_pipe() {
    for (cmd, line) in [
        // 가지와 같은 줄, 다음 줄의 파이프.
        (
            "value=\"$(\n  case \"$kind\" in\n    a) producer | head -1 ;;\n  esac\n)\"",
            3,
        ),
        (
            "value=\"$(\n  case x in\n    x)\n      printf '%s\\n' one two | head -1\n      ;;\n  esac\n)\"",
            4,
        ),
        // 무늬의 여러 형태.
        (
            "value=\"$(\n  case x in\n    case) one ;;\n    a | b) two ;;\n    *) producer | head -1 ;;\n  esac\n)\"",
            5,
        ),
        (
            "value=\"$(\n  case x in\n    (a) one ;;\n    (case | b) producer | head -1 ;;\n  esac\n)\"",
            4,
        ),
        // 명령치환을 연 줄의 case.
        (
            "value=\"$(case x in\n    a) producer | head -1 ;;\n  esac\n)\"",
            2,
        ),
        (
            "value=\"$(case x in a) echo \"one\" ;;\n    b) producer | head -1 ;;\n  esac\n)\"",
            2,
        ),
        // case 와 같은 줄에서 여러 줄 문자열을 여는 가지.
        (
            "value=\"$(\n  case x in a) echo \"one\ntwo\" ;;\n    b) producer | head -1 ;;\n  esac\n)\"",
            4,
        ),
        // 함수 본문의 case.
        (
            "value=\"$(\n  f() { case \"$1\" in\n    a) producer | head -1 ;;\n  esac; }\n  f a\n)\"",
            3,
        ),
        (
            "value=\"$(\n  function f { case \"$1\" in\n    a) producer | head -1 ;;\n  esac; }\n  f a\n)\"",
            3,
        ),
        // 이름이 esac 인 파일로 쓰는 가지 뒤.
        (
            "value=\"$(\n  case x in\n    x) echo >| esac ;;\n    y) printf '%s\\n' one two | head -1 ;;\n  esac\n)\"",
            4,
        ),
        // 겹친 case.
        (
            "value=\"$(\n  case x in\n    a) case y in\n      b) one ;;\n      esac ;;\n    c) producer | head -1 ;;\n  esac\n)\"",
            6,
        ),
        // 앞줄에서 이어진 case 와 다음 줄로 이어지는 case.
        (
            "value=\"$(\n  one &&\\\n  case x in \\\n    a) producer | head -1 ;;\n  esac\n)\"",
            2,
        ),
        // esac 뒤.
        (
            "value=\"$(\n  case x in\n    a) one ;;\n  esac | head -1\n)\"",
            4,
        ),
        (
            "value=\"$(\n  case x in\n    a) one ;;\n  esac\n  producer | head -1\n)\"",
            5,
        ),
        // 가지 안에서 열고 닫은 명령치환의 뒤.
        (
            "value=\"$(\n  case x in\n    a) y=\"$(\n      one\n    )\"\n    producer | head -1 ;;\n  esac\n)\"",
            6,
        ),
    ] {
        let hits = violations(cmd);
        assert_eq!(hits.len(), 1, "못 잡았다: {cmd}");
        assert_eq!(hits[0].0, line, "명령이 시작한 줄이 아니다: {cmd}");
    }
}

/// `)"`로 시작하는 줄에서 문자열이 닫히고, 그 뒤는 다시 문맥을 이어 읽는다.
#[test]
fn reading_resumes_after_a_command_substitution_with_a_case() {
    for body in [
        "  case x in\n    a) one ;;\n  esac",
        "  case x in\n    a) y=\"$(\n      one\n    )\" ;;\n  esac",
    ] {
        for indent in ["", "  "] {
            let head = format!("value=\"$(\n{body}\n{indent})\"");
            let closing_line = head.lines().count();
            for (rest, line) in [
                (" | head -1", Some(0)),
                ("; producer | head -1", Some(0)),
                ("\nproducer | head -1", Some(1)),
                ("\necho \"a\nb\" | head -1", Some(2)),
                ("\necho \"a\n  | head -1\"", None),
                ("\necho 'a\n# b\n  | head -1'", None),
            ] {
                let cmd = format!("{head}{rest}");
                let lines: Vec<usize> = violations(&cmd).into_iter().map(|hit| hit.0).collect();
                let expected: Vec<usize> = line.map(|n| closing_line + n).into_iter().collect();
                assert_eq!(lines, expected, "{cmd}");
            }
        }
    }
}

/// 큰따옴표 밖의 `$(`를 닫는 `)"`는 새 문자열을 연다. 앞에서 문맥을 버린 적이 없으면 보통 줄로 읽는다.
#[test]
fn a_line_that_closes_an_unquoted_command_substitution_opens_a_string() {
    for (cmd, line) in [
        ("printf '%s\\n' $(\n  producer\n)\"$ext\" | head -1", 3),
        (
            "dir=\"${DIR:-\"$(\n  pwd\n)\"}\"; printf '%s\\n' \"$dir\" | head -1",
            3,
        ),
        (
            "name=$(\n  make_name\n)\"$ext\"\nprintf '%s\\n' \"$name\" | head -1\necho \"it's ready\"\n# don't stop",
            4,
        ),
        (
            "value=$(\n  printf '%s' x\n)\"a\nb\"\nproducer | head -1; echo \"c\nd\"",
            5,
        ),
    ] {
        let lines: Vec<usize> = violations(cmd).into_iter().map(|hit| hit.0).collect();
        assert_eq!(lines, [line], "{cmd}");
    }
}

/// 한 줄에서 닫힌 명령치환의 `case`는 같은 줄에서 새로 연 문자열의 문맥을 버리지 않는다.
#[test]
fn a_string_opened_after_a_one_line_command_substitution_with_a_case_is_joined() {
    for substitution in ["$(case x in x) : ;; esac)", "$(echo case)"] {
        let caught = format!("value=\"{substitution}\"; echo \"a\nb\" | head -1");
        let lines: Vec<usize> = violations(&caught).into_iter().map(|hit| hit.0).collect();
        assert_eq!(lines, [2], "{caught}");
        let text = format!("value=\"{substitution}\"; echo \"a\n  | head -1\"");
        assert!(violations(&text).is_empty(), "오탐: {text}");
    }
}

/// 한 줄에 다 쓴 명령치환은 따로 읽지 않는다. 선택 무늬의 `|`를 파이프로 잡지 않고, 뒤 줄의 문맥도 그대로 잇는다.
#[test]
fn a_case_in_a_one_line_command_substitution_changes_nothing() {
    for cmd in [
        "value=\"$(case x in x) : ;; a | head ) : ;; esac)\"",
        "value=\"$(case x in x) : ;; esac)\"\necho \"a\n  | head -1\"",
        "value=\"$(echo case)\"\necho \"a\n  | head -1\"",
        // 주석과 다른 낱말의 일부는 낱말 case 가 아니다.
        "value=\"$(\n  one # case\n  echo lower-case showcase\n  echo \"a\n  | head -1\"\n)\"",
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
}

#[test]
fn text_around_a_quoted_command_substitution_is_not_a_pipe() {
    for cmd in [
        r#"echo "$(producer) | head -1""#,
        r#"echo "\$(producer | head -1)""#,
        r#"echo '"$(producer | head -1)"'"#,
        r#"echo "$(producer | tail -1)" "a | head -1""#,
        r#"echo "$(head -1 FILE)""#,
        r#"echo "$(producer || head -1 FILE)""#,
    ] {
        assert!(violations(cmd).is_empty(), "오탐: {cmd}");
    }
    // 값만 구하는 명령치환의 파이프는 조건의 종료 코드를 정하지 않는다.
    assert!(deciding_pipelines("if [ \"$(grep \"x\" f | wc -l)\" = 1 ]; then\n").is_empty());
}

#[test]
fn the_scan_refuses_to_report_zero_from_an_empty_input() {
    assert!(violations("").is_empty());
    assert!(logical_lines("").is_empty());
    assert!(!scan_is_credible(0));
    assert!(!scan_is_credible(SHELL_SCRIPT_SCAN_FLOOR - 1));
    assert!(scan_is_credible(SHELL_SCRIPT_SCAN_FLOOR));
}

#[test]
fn no_shell_carrier_pipes_into_an_early_exit_consumer() {
    let root = repo_root();
    let carriers = shell_carriers(&root);
    assert!(
        carriers.len() >= SHELL_CARRIER_SCAN_FLOOR,
        "셸을 담은 파일을 {}개만 찾았다(하한 {SHELL_CARRIER_SCAN_FLOOR}). Justfile과 모든 yml/yaml 워크플로가 포함돼야 한다. Justfile 읽기 실패와 워크플로 수집을 확인한다. 디스크 수와의 비교도 함께 비면 통과하므로 이 하한을 대신하지 않는다.",
        carriers.len()
    );

    let hits: Vec<String> = carriers
        .iter()
        .flat_map(|(name, found)| {
            found
                .iter()
                .map(move |(line, cmd)| format!("{name}:{line}  {}", cmd.trim()))
        })
        .collect();

    assert!(
        hits.is_empty(),
        "Justfile 또는 워크플로의 파이프 오른쪽에 조기 종료 명령이 있다. 파일을 직접 읽거나 출력을 변수로 모두 받은 뒤 히어스트링으로 넘긴다:\n  {}",
        hits.join("\n  ")
    );
}

#[test]
fn a_workflow_run_block_is_extracted_as_shell() {
    let yaml = "\
jobs:
  a:
    steps:
      - name: x
        run: |
          set -e
          v=$(producer | head -1)
      - name: y
        run: echo ok
";
    let blocks = workflow_run_blocks(yaml);
    assert_eq!(blocks.len(), 2, "블록 두 개를 못 뽑았다: {blocks:?}");
    assert!(blocks[0].1.starts_with("set -e\n"), "{:?}", blocks[0].1);
    assert_eq!(blocks[1].1, "echo ok");
    let hit = &violations(&blocks[0].1)[0];
    assert_eq!(blocks[0].0 + hit.0 - 1, 7, "줄 번호가 어긋난다");
}

#[test]
fn a_workflow_key_that_merely_ends_in_run_is_not_a_run_block() {
    let yaml = "\
jobs:
  a:
    steps:
      - with:
          dry-run: producer | head -1
        run: echo ok
";
    let blocks = workflow_run_blocks(yaml);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_eq!(blocks[0].1, "echo ok");
}

#[test]
fn a_workflow_block_ends_at_the_next_key() {
    let yaml = "\
jobs:
  a:
    steps:
      - run: |
          echo one
        env:
          X: producer | head -1
";
    let blocks = workflow_run_blocks(yaml);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].1.trim(), "echo one");
    assert!(violations(&blocks[0].1).is_empty());
}

#[test]
fn a_build_dir_is_recognised_by_its_tag_not_its_name() {
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("build-dir-tag");
    let dir = scratch.path().to_path_buf();
    std::fs::create_dir_all(&dir).expect("임시 디렉토리");

    assert!(
        !tasty_doc_guards::is_build_cache_dir(&dir),
        "표식이 없으면 빌드 캐시가 아니다"
    );

    std::fs::write(
        dir.join_local("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .expect("표식 쓰기");
    assert!(
        tasty_doc_guards::is_build_cache_dir(&dir),
        "표식이 있으면 이름과 무관하게 빌드 캐시다"
    );
}

#[test]
fn the_carrier_set_covers_the_justfile_and_every_workflow() {
    let root = repo_root();
    let carriers = shell_carriers(&root);
    let names: Vec<&str> = carriers.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"Justfile"), "Justfile 이 빠졌다: {names:?}");
    let on_disk = std::fs::read_dir(root.join_local(".github").join_local("workflows"))
        .expect("워크플로 디렉토리")
        .flatten()
        .filter(|e| {
            let p = e.path();
            p.extension().is_some_and(|x| x == "yml" || x == "yaml")
        })
        .count();
    assert_eq!(
        names.iter().filter(|n| n.starts_with(".github/")).count(),
        on_disk,
        "워크플로 수집이 디스크와 어긋난다: {names:?}"
    );
}

// pipefail을 쓰지 않으면 앞 명령이 실패해도 파이프라인은 마지막 명령의 종료코드를 낸다.
// 아래 검사는 shebang으로 수집한 스크립트에서 if/elif/while/until로 시작하는 파이프를 찾는다.
// Justfile과 워크플로 run 블록은 이 검사에 포함하지 않는다.
// 대입 후 $? 확인, &&/|| 뒤의 종료코드 판정은 놓친다. PIPESTATUS 직접 확인도 대상이 아니다.
// 조건 안의 명령치환으로 값만 구하는 파이프는 종료코드를 쓰지 않아도 검출될 수 있다.

/// 주석을 제외한 논리 명령에 pipefail이라는 문자열이 있는지만 확인한다.
/// 실제로 옵션을 켰는지, 뒤에서 껐는지, 어느 분기에서 적용되는지는 알지 못한다.
fn declares_pipefail(text: &str) -> bool {
    logical_lines(text)
        .iter()
        .any(|line| line.cmd.contains("pipefail"))
}

/// if/elif/while/until로 시작하고 파이프가 포함된 논리 줄을 찾는다.
fn deciding_pipelines(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for line in logical_lines(text) {
        let head = line.cmd.trim_start();
        let decides = ["if ", "elif ", "while ", "until "]
            .iter()
            .any(|kw| head.starts_with(kw));
        if decides && !line.starts_in_string() && pipe_segments(&line.cmd).len() > 1 {
            out.push((line.start, line.cmd));
        }
    }
    out
}

#[test]
fn a_pipeline_whose_status_decides_lives_in_a_script_that_declares_pipefail() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_shell_scripts(&root, &mut files);
    assert!(
        scan_is_credible(files.len()),
        "셸 스크립트를 {}개만 찾았다(하한 {SHELL_SCRIPT_SCAN_FLOOR}). 경로와 shebang 수집을 확인한다.",
        files.len()
    );

    let mut hits = Vec::new();
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        if declares_pipefail(&text) {
            continue;
        }
        let rel = file.strip_prefix(&root).unwrap_or(file);
        let rel = rel.to_string_lossy().replace('\\', "/");
        for (line, cmd) in deciding_pipelines(&text) {
            hits.push(format!("{rel}:{line}  {}", cmd.trim()));
        }
    }

    assert!(
        hits.is_empty(),
        "조건문의 파이프라인이 있는 스크립트에서 pipefail을 찾지 못했다. 앞 명령의 실패가 마지막 명령의 성공으로 가려질 수 있다. set -o pipefail을 적용하거나 명령 출력을 파일로 받고 종료코드를 직접 확인한다. 조건 안에서 값만 구하는 명령치환인지도 검토한다:\n  {}",
        hits.join("\n  ")
    );
}

#[test]
fn a_comment_explaining_pipefail_is_not_a_declaration() {
    assert!(!declares_pipefail(
        "#!/bin/bash\n# pipefail 이 없으면 샌다\nset -e\n"
    ));
    assert!(declares_pipefail("#!/bin/bash\nset -e -o pipefail\n"));
    assert!(declares_pipefail("#!/bin/bash\nset -euo pipefail\n"));
}

#[test]
fn a_pipeline_outside_a_condition_is_not_a_decision() {
    assert!(deciding_pipelines("files=$(git ls-files | wc -l)\n").is_empty());
    assert_eq!(
        deciding_pipelines("if ! cargo check 2>&1 | tail -5; then\n").len(),
        1
    );
    assert_eq!(deciding_pipelines("while read f | grep x; do\n").len(), 1);
}

#[test]
fn a_condition_without_a_pipe_is_not_flagged() {
    assert!(deciding_pipelines("if ! cargo check; then\n").is_empty());
    assert!(deciding_pipelines("if cargo check || true; then\n").is_empty());
}
