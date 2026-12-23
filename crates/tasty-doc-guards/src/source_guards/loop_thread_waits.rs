//! 메인 루프 스레드에서 도는 폴더에 끝나는 시간을 정할 수 없는 호출이 늘지 않는지 본다. 규칙은
//! `docs/dev-guide/main-loop-waits.md`에 있다.
//!
//! 폴더마다 막히는 호출 꼴([`WAITS`])이 있는 줄을 세어 상한과 비교한다. 0인 폴더는 0으로 고정한다. 나머지는
//! worker 안의 정당한 호출과 아직 옮기지 않은 호출이 섞여 있어 지금 수를 상한으로 둔다. 상한에 걸리면 그 일을
//! worker로 옮긴다. worker 안에서만 도는 호출이면 그 폴더 밖의 worker 모듈로 옮기거나 이유를 적고 상한을 올린다.
//!
//! 주석·문자열과 시험 코드는 세지 않는다. 다음은 잡지 못한다.
//! - 다른 폴더의 함수를 불러 막히는 것. 그 함수의 첫머리에 `tasty_utils::loop_thread::assert_may_wait`를 둔다.
//! - 목록에 없는 꼴, 다른 이름으로 들여온 함수, 잠금 대기.
//! - 줄어든 만큼 생긴 여유 안의 증가.

use std::collections::BTreeMap;

use crate::cfg_predicate::blank_gated_lines;
use crate::shipping_scope::test_only_files;

use super::{mask_non_code, repo_root, rust_sources};

/// 막히는 호출 꼴. 이름으로 시작하면 식별자 경계에서만 찾는다. `Command::status`는 이름이 흔해 넣지 않는다.
/// 명령을 만드는 `Command::new(`가 대신 걸린다.
const WAITS: &[&str] = &[
    // 다른 스레드와 채널
    ".join()",
    ".recv()",
    ".recv_timeout(",
    "block_on(",
    "sleep(",
    // 외부 프로그램
    "Command::new(",
    ".output()",
    ".wait(",
    "open_uri(",
    // 접속
    "TcpStream::connect",
    // 파일
    "fs::",
    "read_dir_entries(",
    "File::open(",
    "File::create(",
    "OpenOptions::new(",
    // 경로 확인. `tasty_utils::path_probe`로 묻는다.
    ".exists()",
    ".is_dir()",
    ".is_file()",
    ".metadata()",
    ".symlink_metadata()",
    ".canonicalize()",
];

struct Folder {
    path: &'static str,
    /// 수집이 무너진 것을 잡는 하한. 파일이 조금 줄어도 고치지 않게 넉넉히 둔다.
    min_files: usize,
    /// 걸리는 줄의 상한.
    limit: usize,
}

const FOLDERS: &[Folder] = &[
    Folder {
        path: "src/app/dispatch/",
        min_files: 15,
        limit: 0,
    },
    Folder {
        path: "src/app/ticks/",
        min_files: 6,
        limit: 0,
    },
    Folder {
        path: "src/app/requests_in/",
        min_files: 15,
        limit: 2,
    },
    Folder {
        path: "src/view/",
        min_files: 80,
        limit: 3,
    },
    Folder {
        path: "src/adapters/ui/",
        min_files: 150,
        limit: 15,
    },
    Folder {
        path: "src/adapters/ipc/handler/",
        min_files: 70,
        limit: 2,
    },
];

/// 줄이 `pattern`을 쓰는가. 이름이 겹치는 다른 함수(`handle_open_uri(`)와 정의(`fn open_uri(`)는 세지 않는다.
/// `fs::` 뒤의 타입 이름(`fs::File`, `fs::MetadataExt`)도 세지 않는다. 파일을 여는 호출은 따로 찾는다.
fn uses(line: &str, pattern: &str) -> bool {
    line.match_indices(pattern).any(|(at, _)| {
        let before = &line[..at];
        let after = &line[at + pattern.len()..];
        if pattern == "fs::" && after.starts_with(|c: char| c.is_uppercase()) {
            return false;
        }
        pattern.starts_with('.')
            || !(before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                || before.trim_end().ends_with("fn"))
    })
}

/// 시험 코드와 주석·문자열을 뺀 소스에서 막히는 호출이 있는 줄.
fn waiting_lines(src: &str) -> Vec<(usize, String)> {
    mask_non_code(&blank_gated_lines(src, "test"))
        .lines()
        .enumerate()
        .filter(|(_, line)| WAITS.iter().any(|pattern| uses(line, pattern)))
        .map(|(n, line)| (n + 1, line.trim().to_owned()))
        .collect()
}

/// 시험 전용 파일을 뺀 제품 소스.
fn product_sources() -> Vec<(String, String)> {
    let sources = rust_sources();
    let test_only = test_only_files(&repo_root(), &sources);
    sources
        .into_iter()
        .filter(|(rel, _)| !test_only.contains(rel))
        .map(|(rel, src)| (rel.to_string_lossy().replace('\\', "/"), src))
        .collect()
}

#[test]
fn each_waiting_call_is_found_and_look_alikes_are_not() {
    for line in [
        "handle.join();",
        "let x = rx.recv()?;",
        "    .recv_timeout(LIMIT)",
        "rt.block_on(future)",
        "tasty_utils::time::sleep(d)",
        "std::process::Command::new(program)",
        "    .output()",
        "child.wait()",
        "crate::terminal_link::open_uri(&uri)",
        "TcpStream::connect_timeout(&at, limit)",
        "std::fs::read(path)",
        "fs::metadata(path)",
        "crate::core::fs_list::read_dir_entries(path)",
        "File::open(path)",
        "File::create(path)",
        "OpenOptions::new().append(true)",
        "if path.exists() {",
        "let folder = path.is_dir();",
    ] {
        assert_eq!(waiting_lines(line).len(), 1, "{line}");
    }
    for line in [
        "parts.join(\"/\")",
        "registry.status()",
        "use std::os::unix::fs::MetadataExt;",
        "fn volume(file: &std::fs::File) -> u32 {",
        "rx.try_recv()",
        "tasty_utils::path_probe::is_dir(&path)",
        "self.handle_open_uri(modal, uri)",
        "pub(crate) fn open_uri(uri: &str) -> bool {",
        "// std::fs::read(path)",
        "let text = \"std::fs::read(path)\";",
        "#[cfg(test)]\nfn read() { std::fs::read(path); }",
    ] {
        assert!(waiting_lines(line).is_empty(), "{line}");
    }
}

#[test]
fn folders_on_the_loop_thread_do_not_gain_waiting_calls() {
    let sources = product_sources();
    let mut failures = Vec::new();
    for folder in FOLDERS {
        let mut files = 0usize;
        let mut found = BTreeMap::new();
        for (rel, src) in sources
            .iter()
            .filter(|(rel, _)| rel.starts_with(folder.path))
        {
            files += 1;
            let lines = waiting_lines(src);
            if !lines.is_empty() {
                found.insert(rel.as_str(), lines);
            }
        }
        let count: usize = found.values().map(Vec::len).sum();
        assert!(
            files >= folder.min_files,
            "`{}`에서 파일을 {files}개만 찾았다(하한 {}). 폴더를 옮겼으면 이 검사를 따라 고친다.",
            folder.path,
            folder.min_files
        );
        if folder.limit > 0 && count == 0 {
            failures.push(format!(
                "`{}`가 0이 됐다. 상한을 0으로 고정한다.",
                folder.path
            ));
        }
        if count > folder.limit {
            let list: Vec<_> = found
                .iter()
                .flat_map(|(rel, lines)| {
                    lines
                        .iter()
                        .map(move |(n, line)| format!("  {rel}:{n}  {line}"))
                })
                .collect();
            failures.push(format!(
                "`{}`에 막히는 호출이 있는 줄이 {count}개다(상한 {}):\n{}",
                folder.path,
                folder.limit,
                list.join("\n")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n메인 루프에서 기다리지 않게 worker로 옮긴다. docs/dev-guide/main-loop-waits.md를 본다.",
        failures.join("\n")
    );
}

/// OS 기본 프로그램 열기는 worker를 거치는 문 하나로만 부른다.
#[test]
fn the_os_opener_is_only_called_by_its_worker() {
    const WORKER: &str = "src/app/files/os_open.rs";
    const OPENER: &str = "src/adapters/ui/terminal_link.rs";
    let mut found = BTreeMap::new();
    for (rel, src) in product_sources() {
        for line in mask_non_code(&blank_gated_lines(&src, "test")).lines() {
            for name in ["terminal_link::open_uri", "open_uri(", "webbrowser::open"] {
                if uses(line, name) {
                    found.entry(rel.clone()).or_insert_with(Vec::new).push(name);
                }
            }
        }
    }
    let expected = BTreeMap::from([
        (OPENER.to_owned(), vec!["webbrowser::open"]),
        (WORKER.to_owned(), vec!["terminal_link::open_uri"]),
    ]);
    assert_eq!(
        found, expected,
        "링크와 파일은 `{WORKER}`의 요청으로 연다. OS 열기는 외부 프로그램을 시간 제한 없이 기다린다."
    );
}
