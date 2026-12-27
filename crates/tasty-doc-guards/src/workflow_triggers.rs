//! 워크플로의 push 트리거와 경로 필터, 자동 실행 대상으로 분류한 잡을 읽는다.
//! 주석의 키 이름을 실제 설정으로 세지 않도록 블록과 들여쓰기를 구분한다.
//! 실제 push에서 무엇이 실행됐는지는 판단하지 않는다. 실행 기록 확인은 docs/dev-guide/ci-gates.md를 따른다.

/// 한 워크플로의 `push:` 트리거 모양.
#[derive(Debug, PartialEq, Eq)]
pub struct PushTrigger {
    /// `on:` 블록에 `push:` 가 있는가.
    pub present: bool,
    /// 그 `push:` 아래에 `paths:` 나 `paths-ignore:` 가 붙었는가.
    pub path_filtered: bool,
    /// 태그 조건만 있고 브랜치 조건은 없는가. 참이면 브랜치 push에서는 돌지 않고 태그 push에서만 돈다.
    pub tags_only: bool,
}

/// 줄 첫 토큰이거나 공백 뒤인 #부터 주석으로 처리한다. 따옴표 안의 #는 별도로 해석하지 않는 단순 판독이다.
fn strip_yaml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let bytes = line.as_bytes();
        let mut cut = line.len();
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
                cut = i;
                break;
            }
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

/// 최상위 on 블록부터 다음 최상위 키 직전까지 읽는다.
/// on: [push] 같은 인라인 표기는 지원하지 않는다. 이 경우 None을 판독 실패로 처리해야 한다.
fn on_block(text: &str) -> Option<Vec<&str>> {
    let mut lines = text.lines();
    // on 선언 다음 줄부터 읽는다. 선언이 없으면 None이다.
    lines.by_ref().find(|l| {
        let t = l.trim_end();
        t == "on:" || t == "\"on\":" || t == "'on':"
    })?;
    let mut block = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        // 다음 최상위 키에서 끝난다.
        if !line.starts_with(' ') && !line.starts_with('\t') {
            break;
        }
        block.push(line);
    }
    Some(block)
}

/// 한 줄의 들여쓰기 폭(공백 수).
fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// push의 존재·경로 필터·태그 전용 여부를 읽는다. None은 지원하지 않는 on 표기이며 필터 없음과 다르다.
pub fn push_trigger(text: &str) -> Option<PushTrigger> {
    let stripped = strip_yaml_comments(text);
    let block = on_block(&stripped)?;
    let Some(at) = block
        .iter()
        .position(|l| indent(l) == 2 && l.trim_end().trim_start() == "push:")
    else {
        return Some(PushTrigger {
            present: false,
            path_filtered: false,
            tags_only: false,
        });
    };
    let mut path_filtered = false;
    let mut has_tags = false;
    let mut has_branches = false;
    for line in &block[at + 1..] {
        // 다음 트리거(같은 깊이)에서 끝난다.
        if indent(line) <= 2 {
            break;
        }
        let key = line.trim_start();
        if key.starts_with("paths:") || key.starts_with("paths-ignore:") {
            path_filtered = true;
        }
        if key.starts_with("tags:") || key.starts_with("tags-ignore:") {
            has_tags = true;
        }
        if key.starts_with("branches:") || key.starts_with("branches-ignore:") {
            has_branches = true;
        }
    }
    Some(PushTrigger {
        present: true,
        path_filtered,
        tags_only: has_tags && !has_branches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_mentioning_a_filter_is_not_a_filter() {
        let yaml = "\
# crossplatform-check.yml 은 paths-ignore: docs/** 뒤에 있다.
on:
  push:
    branches: [main]
  pull_request:
    branches: [main]

jobs:
  x:
";
        assert_eq!(
            push_trigger(yaml),
            Some(PushTrigger {
                present: true,
                path_filtered: false,
                tags_only: false
            })
        );
    }

    #[test]
    fn a_real_filter_under_push_is_seen() {
        let yaml = "\
on:
  push:
    branches: [main]
    paths-ignore:
      - 'docs/**'
  pull_request:
    branches: [main]
";
        assert!(push_trigger(yaml).unwrap().path_filtered);
    }

    #[test]
    fn a_filter_on_another_trigger_does_not_leak_into_push() {
        let yaml = "\
on:
  push:
    branches: [main]
  pull_request:
    branches: [main]
    paths:
      - 'src/**'
";
        assert_eq!(
            push_trigger(yaml),
            Some(PushTrigger {
                present: true,
                path_filtered: false,
                tags_only: false
            })
        );
    }

    #[test]
    fn a_workflow_without_push_says_so() {
        let yaml = "on:\n  workflow_dispatch:\n";
        assert_eq!(
            push_trigger(yaml),
            Some(PushTrigger {
                present: false,
                path_filtered: false,
                tags_only: false
            })
        );
    }

    #[test]
    fn a_push_naming_only_tags_is_tags_only() {
        let yaml = "on:\n  push:\n    tags: ['v*']\n  workflow_dispatch:\n";
        let t = push_trigger(yaml).unwrap();
        assert!(t.present && !t.path_filtered && t.tags_only);
    }

    #[test]
    fn a_push_naming_branches_is_not_tags_only() {
        let yaml = "on:\n  push:\n    branches: [main]\n    tags: ['v*']\n";
        assert!(!push_trigger(yaml).unwrap().tags_only);
    }

    #[test]
    fn an_inline_trigger_is_unreadable_rather_than_unfiltered() {
        assert_eq!(push_trigger("on: [push]\njobs:\n"), None);
    }

    #[test]
    fn a_hash_inside_a_value_is_not_a_comment() {
        let yaml = "\
on:
  push:
    branches: [main]
    paths:
      - 'a#b/**'
";
        assert!(push_trigger(yaml).unwrap().path_filtered);
    }
}

/// 경로 필터 없는 push 채널이 실행하도록 설정된 테스트 범위. 태그 push에서만 도는 채널도 포함한다.
/// 이 저장소의 검사 workflow는 버전 태그 push에서만 돌므로, 덮인다는 것은 릴리스할 때 돈다는 뜻이고 브랜치 push에서 돈다는 뜻이 아니다.
/// 자동 트리거가 하나라도 있는지 묻는 검사와 다르며 경로 제한 채널은 포함하지 않는다.
#[derive(Debug, Default)]
pub struct FilterFreeCoverage {
    /// `--test <이름>` 으로 지목된 타깃 이름들.
    pub named: std::collections::BTreeSet<String>,
    /// -p/--package로 지정됐고 타깃 종류를 추가로 좁히지 않은 패키지.
    pub packages: std::collections::BTreeSet<String>,
    /// `--workspace` 를 좁힘 없이 부르는 잡이 있는가 — 있으면 전부 덮인다.
    pub whole_workspace: bool,
    excluded_workspace_calls: Vec<ExcludedWorkspaceCall>,
}

#[derive(Debug)]
struct ExcludedWorkspaceCall {
    packages: Vec<String>,
    targets: Vec<String>,
}

/// 단순한 Cargo 명령의 옵션 값을 읽는다. libtest 인자는 Cargo 옵션으로 세지 않는다.
pub fn cargo_option_values<'a>(command: &'a str, flags: &[&str]) -> Vec<&'a str> {
    let mut words = command.split_whitespace().take_while(|w| *w != "--");
    let mut values = Vec::new();
    while let Some(word) = words.next() {
        if flags.contains(&word) {
            values.extend(words.next());
        } else if let Some((flag, value)) = word.split_once('=')
            && flags.contains(&flag)
        {
            values.push(value);
        }
    }
    values
        .into_iter()
        .map(|value| value.trim_matches(['\'', '"', '`']))
        .collect()
}

/// 이 판독기는 리터럴 패키지 이름으로 된 제외를 판정한다. glob·버전 지정 등은
/// Cargo 해석 없이 어느 패키지가 포함되는지 보장할 수 없어 이 호출을 증거로 쓰지 않는다.
pub fn excludes_package(excluded: &[impl AsRef<str>], package: &str) -> bool {
    excluded.iter().any(|spec| {
        let spec = spec.as_ref();
        spec == package
            || spec.is_empty()
            || !spec
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

/// 호출을 특정 타깃/종류로 좁히는 플래그.
const NARROWING: &[&str] = &[
    "--test",
    "--lib",
    "--bins",
    "--bin",
    "--doc",
    "--example",
    "--examples",
    "--bench",
    "--benches",
];

fn cargo_long_flags(inv: &str) -> impl Iterator<Item = &str> {
    inv.split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .take_while(|w| *w != "--")
        .filter(|w| w.starts_with("--"))
        .map(|w| w.split_once('=').map_or(w, |(flag, _)| flag))
}

/// `--tests`와 `--all-targets`는 통합 타깃 전체를 포함한다.
fn narrows(inv: &str) -> bool {
    cargo_long_flags(inv).any(|flag| NARROWING.contains(&flag))
}

/// 기본 패키지 시험 타깃 선택을 바꾸는 Cargo 옵션이 있는가.
pub fn cargo_test_targets_narrowed(inv: &str) -> bool {
    cargo_long_flags(inv)
        .any(|flag| NARROWING.contains(&flag) || matches!(flag, "--tests" | "--all-targets"))
}

/// 접힘 스칼라와 일반 스칼라는 행을 합치고, 리터럴 스칼라는 백슬래시 연속행만 합친다.
fn run_commands(run: &crate::workflow_yaml::Field) -> Vec<String> {
    let literal = run.inline.starts_with('|');
    let block = literal || run.inline.starts_with('>');
    let inline =
        crate::workflow_yaml::narrow_scalar(&run.inline).unwrap_or_else(|_| run.inline.clone());
    let indent = run
        .children
        .iter()
        .filter(|(_, line)| !crate::workflow_yaml::is_blank(line))
        .map(|(_, line)| crate::workflow_yaml::indent_of(line))
        .min()
        .unwrap_or_default();
    let lines = (!block).then_some(inline.as_str()).into_iter().chain(
        run.children
            .iter()
            .map(|(_, line)| &line[indent.min(crate::workflow_yaml::indent_of(line))..]),
    );
    let mut commands = Vec::new();
    let mut current = String::new();
    let mut document: Option<HereDocument> = None;
    for raw in lines {
        if let Some(data) = &document {
            if data.ends_at(raw) {
                document = None;
            }
            continue;
        }
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        if !line.is_empty() {
            current.push_str(line.trim_end_matches('\\'));
            current.push(' ');
        }
        if (line.is_empty() || (literal && !line.ends_with('\\'))) && !current.is_empty() {
            let words = shell_words(&current);
            let at = here_document_at(&words);
            document = at
                .filter(|_| matches!(run.inline.as_str(), "|" | "|-" | "|+"))
                .and_then(|i| HereDocument::from_words(&words[i..]));
            commands.push(std::mem::take(&mut current));
            if at.is_some() && document.is_none() {
                break;
            }
        }
    }
    if !current.is_empty() {
        commands.push(current);
    }
    commands
}

/// 인용된 인자, 명령 구분자, 주석만 구별한다. 셸 변수와 제어문은 평가하지 않는다.
fn shell_words(line: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut chars = line.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match (quote, ch) {
            (Some(expected), ch) if ch == expected => quote = None,
            (None | Some('"'), '\\') => {
                start.get_or_insert(at);
                chars.next();
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => {
                start.get_or_insert(at);
                quote = Some(ch);
            }
            (None, '#') if start.is_none() => break,
            (None, ch) if ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '<') => {
                if let Some(from) = start.take() {
                    words.push(&line[from..at]);
                }
                if !ch.is_whitespace() {
                    let mut end = at + ch.len_utf8();
                    if ch == '<' && chars.next_if(|&(_, c)| c == '<').is_some() {
                        end += 1 + usize::from(chars.next_if(|&(_, c)| c == '-').is_some());
                    }
                    words.push(&line[at..end]);
                }
            }
            (None, _) => {
                start.get_or_insert(at);
            }
        }
    }
    if let Some(from) = start {
        words.push(&line[from..]);
    }
    words
}

fn starts_with_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let mut chars = name.bytes();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == b'_')
    })
}

/// 이 저장소에서 Xvfb 실행에 쓰는 옵션만 소비한다. 첫 피연산자부터 실행 명령이다.
fn xvfb_command<'a, 'b>(mut words: &'a [&'b str]) -> &'a [&'b str] {
    loop {
        words = match words {
            ["-a" | "--auto-servernum", rest @ ..] => rest,
            ["-e" | "--error-file" | "-s" | "--server-args", _, rest @ ..] => rest,
            [flag, rest @ ..]
                if flag.starts_with("--server-args=") || flag.starts_with("--error-file=") =>
            {
                rest
            }
            _ => return words,
        };
    }
}

fn direct_cargo_test(words: &[&str]) -> Option<String> {
    let first = words
        .iter()
        .position(|word| !starts_with_assignment(word))
        .unwrap_or(words.len());
    let ["cargo", "test", args @ ..] = &words[first..] else {
        return None;
    };
    if args
        .iter()
        .map(|word| word.trim_matches(['\'', '"']))
        .take_while(|word| *word != "--")
        .any(|word| word == "--no-run")
    {
        return None;
    }
    Some(args.join(" "))
}

fn here_document_at(words: &[&str]) -> Option<usize> {
    words.iter().position(|word| matches!(*word, "<<" | "<<-"))
}

/// 한 리터럴 스텝의 단일 here-document에서 리터럴 구분자만 읽는다.
struct HereDocument {
    delimiter: String,
    strip_tabs: bool,
}

impl HereDocument {
    fn from_words(words: &[&str]) -> Option<Self> {
        let [operator, raw, rest @ ..] = words else {
            return None;
        };
        if here_document_at(rest).is_some() {
            return None;
        }
        let delimiter = if let Some(quote @ ('\'' | '"')) = raw.chars().next() {
            let text = raw.strip_prefix(quote)?.strip_suffix(quote)?;
            if text.contains(quote) || (quote == '"' && text.contains('\\')) {
                return None;
            }
            text
        } else {
            if !raw
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
            {
                return None;
            }
            raw
        };
        Some(Self {
            delimiter: delimiter.to_owned(),
            strip_tabs: *operator == "<<-",
        })
    }

    fn ends_at(&self, line: &str) -> bool {
        let line = if self.strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        self.delimiter == line
    }
}

/// here-document를 여는 명령 이후와 `||` 오른쪽을 실행 증거에서 제외한다.
fn shell_commands<'a, 'b>(words: &'a [&'b str]) -> impl Iterator<Item = &'a [&'b str]> {
    let end = here_document_at(words).map_or(words.len(), |declaration| {
        words[..declaration]
            .iter()
            .rposition(|word| matches!(*word, ";" | "&" | "|"))
            .unwrap_or(0)
    });
    words[..end].split(|word| *word == ";").flat_map(|list| {
        let end = list
            .windows(2)
            .position(|pair| pair == ["|", "|"])
            .unwrap_or(list.len());
        list[..end].split(|word| matches!(*word, "&" | "|"))
    })
}

fn collect_cargo_tests(mut words: &[&str], tails: &mut Vec<String>) {
    if let ["env", rest @ ..] = words {
        words = rest;
        while let ["-u", _, rest @ ..] = words {
            words = rest;
        }
    }
    if let ["xvfb-run", rest @ ..] = words {
        words = xvfb_command(rest);
    }
    if let ["sh", "-c", script] = words {
        if let Some(script) = script.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            tails.extend(shell_commands(&shell_words(script)).filter_map(direct_cargo_test));
        }
    } else {
        tails.extend(direct_cargo_test(words));
    }
}

/// 한 셸 줄에서 실행 위치의 Cargo 시험과 인자를 읽는다. Xvfb의 단일 sh -c 호출도 읽는다.
fn cargo_test_command_tails(command: &str) -> Vec<String> {
    let mut tails = Vec::new();
    for words in shell_commands(&shell_words(command)) {
        collect_cargo_tests(words, &mut tails);
    }
    tails
}

/// 잡 하나 — 헤더에 적힌 이름과, 그 헤더부터 다음 헤더 직전까지의 본문.
#[derive(Debug, Clone)]
pub struct JobSpan {
    /// `jobs:` 아래 2 칸 헤더에 적힌 이름(뒤의 `:` 는 뗐다).
    pub name: String,
    /// 헤더 줄을 **포함한** 원문 본문. 다음 잡 머리 직전이나 `jobs:` 블록 끝(들여쓰기 없는 다음 줄)에서 끝난다.
    /// 주석이 그대로 남아 있다 — 아래 술어 설명 참조.
    pub body: String,
}

fn job_body(job: &crate::workflow_yaml::Job) -> String {
    job.raw.iter().fold(String::new(), |mut acc, (_, line)| {
        acc.push_str(line);
        acc.push('\n');
        acc
    })
}

/// 공용 판독([`crate::workflow_yaml::parse`])으로 잡을 나눈다. 구조가 지원 밖 표기면 Err(파일:행 오류 줄)다.
fn parsed_jobs(file: &str, yaml: &str) -> Result<Vec<crate::workflow_yaml::Job>, Vec<String>> {
    let (jobs, errs) = crate::workflow_yaml::parse(file, yaml);
    if errs.is_empty() { Ok(jobs) } else { Err(errs) }
}

/// jobs 아래의 잡 이름과 본문을 나눈다. 자동/수동 분류는 별도로 한다.
/// 잡·스텝 구조는 [`crate::workflow_yaml`]의 좁은 표기만 받고, 그 밖의 표기는 Err로 돌려준다.
/// 본문은 주석을 포함한 원문이다. jobs와 첫 헤더 사이의 내용은 어느 잡에도 포함하지 않는다.
pub fn job_spans(file: &str, yaml: &str) -> Result<Vec<JobSpan>, Vec<String>> {
    Ok(parsed_jobs(file, yaml)?
        .into_iter()
        .map(|j| JobSpan {
            body: job_body(&j),
            name: j.name,
        })
        .collect())
}

/// 자동·수동을 구분하지 않은 잡 이름들. 소비자는 파일별 수집 결과도 확인해야 한다.
pub fn job_headers(file: &str, yaml: &str) -> Result<Vec<String>, Vec<String>> {
    Ok(job_spans(file, yaml)?.into_iter().map(|j| j.name).collect())
}

/// [`job_headers`] 의 수. 이름이 필요 없는 자리에서 쓴다.
pub fn job_header_count(file: &str, yaml: &str) -> Result<usize, Vec<String>> {
    Ok(job_spans(file, yaml)?.len())
}

/// workflow_dispatch 조건 문자열이 있으면 수동 전용으로 분류한다.
/// 조건식을 평가하지 않아 OR로 연결된 자동 실행 조건이나 주석도 잘못 제외할 수 있다.
/// 자동 실행 채널 판정의 다른 소비자도 같은 제한을 공유한다.
fn is_manual_only(body: &str) -> bool {
    body.contains("github.event_name == 'workflow_dispatch'")
}

/// 수동 전용으로 분류한 잡을 제외한 이름들. 실제 실행 여부를 보장하지 않는다.
pub fn automatic_job_names(file: &str, yaml: &str) -> Result<Vec<String>, Vec<String>> {
    Ok(job_spans(file, yaml)?
        .into_iter()
        .filter(|j| !is_manual_only(&j.body))
        .map(|j| j.name)
        .collect())
}

/// 수동 전용으로 분류한 잡을 제외한 본문들. 트리거·경로 필터는 push_trigger에서 따로 확인한다.
/// Rust 밖에서도 같은 판독을 사용하려면 workflow-channels 바이너리를 호출한다.
pub fn automatic_job_bodies(file: &str, yaml: &str) -> Result<Vec<String>, Vec<String>> {
    Ok(job_spans(file, yaml)?
        .into_iter()
        .filter(|j| !is_manual_only(&j.body))
        .map(|j| j.body)
        .collect())
}

fn automatic_condition(fields: &[crate::workflow_yaml::Field]) -> bool {
    let Some(field) = fields.iter().find(|field| field.key == "if") else {
        return true;
    };
    let condition = strip_yaml_comments(&run_commands(field).join(" "));
    let condition = condition.trim();
    let scalar = crate::workflow_yaml::narrow_scalar(condition).ok();
    let condition = scalar.as_deref().unwrap_or(condition);
    let expr = condition
        .strip_prefix("${{")
        .and_then(|inner| inner.strip_suffix("}}"))
        .unwrap_or(condition);
    !expr.trim().eq_ignore_ascii_case("false") && !is_manual_only(expr)
}

/// 자동 잡의 원문과 실행 가능한 스텝에서 읽은 Cargo 시험 인자열.
pub struct JobCargoTests {
    pub body: String,
    pub tails: Vec<String>,
}

fn cargo_test_tails_in_job(job: &crate::workflow_yaml::Job) -> Vec<String> {
    let mut tails = Vec::new();
    for step in &job.steps {
        if !automatic_condition(&step.fields) || step.fields.iter().any(|field| field.key == "uses")
        {
            continue;
        }
        if let Some(run) = step.fields.iter().find(|field| field.key == "run") {
            tails.extend(
                run_commands(run)
                    .iter()
                    .flat_map(|cmd| cargo_test_command_tails(cmd)),
            );
        }
    }
    tails
}

fn automatic_jobs_with_steps(
    file: &str,
    yaml: &str,
) -> Result<impl Iterator<Item = crate::workflow_yaml::Job>, Vec<String>> {
    Ok(parsed_jobs(file, yaml)?
        .into_iter()
        .filter(|job| automatic_condition(&job.fields)))
}

/// 러너처럼 잡별 속성과 함께 대조할 수 있도록 Cargo 시험 호출을 잡별로 돌려준다.
pub fn automatic_job_cargo_tests(
    file: &str,
    yaml: &str,
) -> Result<Vec<JobCargoTests>, Vec<String>> {
    Ok(automatic_jobs_with_steps(file, yaml)?
        .map(|job| JobCargoTests {
            body: job_body(&job),
            tails: cargo_test_tails_in_job(&job),
        })
        .collect())
}

/// 자동 잡의 실행 가능한 스텝에서 직접 호출하는 Cargo 시험의 인자를 읽는다.
/// 트리거는 호출자가 확인한다. 조건식에서 리터럴 false와 수동 전용 표지를 제외한다.
/// 스크립트에 위임한 검사는 스크립트 결선을 따로 검증한다.
pub fn automatic_cargo_test_tails(file: &str, yaml: &str) -> Result<Vec<String>, Vec<String>> {
    Ok(automatic_jobs_with_steps(file, yaml)?
        .flat_map(|job| cargo_test_tails_in_job(&job))
        .collect())
}

/// 워크플로 디렉터리에서 경로 필터 없는 push 채널(태그 전용 포함)의 검사 범위를 읽는다. 판독하지 못한 파일은 Err로 반환한다.
/// Err 항목은 디렉터리 IO(`<디렉터리>: <오류>`), 파일 IO(`<파일>: 읽지 못했다: <오류>`), `on:` 판독 실패
/// (`<파일>: on: 을 못 읽었다`), 잡 구조 판독 실패(`<파일>:<행> 지원하지 않는 표기: …`)다. 잡 구조는 채널 선별 전에
/// 모든 파일에서 보고, 한 파일에서 `on:`과 잡 구조가 함께 실패하면 둘 다 낸다.
pub fn filter_free_coverage(
    workflows: &std::path::Path,
) -> Result<FilterFreeCoverage, Vec<String>> {
    let mut out = FilterFreeCoverage::default();
    let mut unreadable = Vec::new();
    let entries = match std::fs::read_dir(workflows) {
        Ok(e) => e,
        Err(e) => return Err(vec![format!("{}: {e}", workflows.display())]),
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                unreadable.push(format!("{name}: 읽지 못했다: {e}"));
                continue;
            }
        };
        let trigger = push_trigger(&text);
        if trigger.is_none() {
            unreadable.push(format!("{name}: on: 을 못 읽었다"));
        }
        let invocations = match automatic_cargo_test_tails(&name, &text) {
            Ok(b) => b,
            Err(errs) => {
                unreadable.extend(errs);
                continue;
            }
        };
        let Some(trigger) = trigger else {
            continue;
        };
        if !trigger.present || trigger.path_filtered {
            continue;
        }
        for inv in &invocations {
            let words = inv.split_whitespace().take_while(|w| *w != "--");
            let workspace = words.clone().any(|w| w == "--workspace");
            let targets = cargo_option_values(inv, &["--test"]);
            let excluded = cargo_option_values(inv, &["--exclude"]);
            if workspace && !excluded.is_empty() {
                if !targets.is_empty() || !narrows(inv) {
                    out.excluded_workspace_calls.push(ExcludedWorkspaceCall {
                        packages: excluded.into_iter().map(str::to_owned).collect(),
                        targets: targets.into_iter().map(str::to_owned).collect(),
                    });
                }
                continue;
            }
            out.named.extend(targets.into_iter().map(str::to_owned));
            if narrows(inv) {
                continue;
            }
            out.packages.extend(
                cargo_option_values(inv, &["-p", "--package"])
                    .into_iter()
                    .map(str::to_owned),
            );
            if workspace {
                out.whole_workspace = true;
            }
        }
    }
    if unreadable.is_empty() {
        Ok(out)
    } else {
        Err(unreadable)
    }
}

impl FilterFreeCoverage {
    /// 패키지 제외가 있는 workspace 호출을 읽었는가.
    pub fn has_workspace_exclusions(&self) -> bool {
        !self.excluded_workspace_calls.is_empty()
    }

    /// 해석한 검사 범위가 하나라도 있는가.
    pub fn is_empty(&self) -> bool {
        !self.whole_workspace
            && self.named.is_empty()
            && self.packages.is_empty()
            && !self.has_workspace_exclusions()
    }

    /// 이 타깃이 필터 없는 채널에 덮이는가. `stem` 은 `--test` 에 쓰는 타깃 이름,
    /// `package` 는 그 타깃이 속한 패키지 이름이다.
    pub fn covers(&self, stem: &str, package: &str) -> bool {
        self.whole_workspace
            || self.named.contains(stem)
            || self.packages.contains(package)
            || self.excluded_workspace_calls.iter().any(|call| {
                !excludes_package(&call.packages, package)
                    && (call.targets.is_empty() || call.targets.iter().any(|target| target == stem))
            })
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::local_path::LocalPathExt as _;

    fn coverage() -> FilterFreeCoverage {
        filter_free_coverage(&crate::repo_root().join_local(".github/workflows"))
            .unwrap_or_else(|bad| panic!("판독하지 못한 워크플로: {bad:?}"))
    }

    /// 전체 결과가 비면 판독 실패나 채널 삭제를 확인한다. named와 packages 중 한쪽만 빈 것은 정상일 수 있다.
    #[test]
    fn the_reader_is_not_silently_empty() {
        let c = coverage();
        assert!(
            !c.is_empty(),
            "필터 없는 채널을 하나도 못 읽었다 — 판독이 깨졌거나 채널이 전부 사라졌다"
        );
    }

    #[test]
    fn a_folded_scalar_narrowing_is_seen() {
        let dir = crate::temp_scratch::Scratch::new("folded-coverage");
        std::fs::write(
            dir.path().join_local("fixture.yml"),
            "on:\n  push:\njobs:\n  auto:\n    steps:\n      - run: >\n          cargo test -p tasty\n          --test fixture_guard\n",
        )
        .expect("write folded workflow");
        let c = filter_free_coverage(dir.path()).expect("read folded workflow");
        assert!(
            c.named.contains("fixture_guard"),
            "접힌 스칼라 안의 `--test fixture_guard` 를 못 읽었다: {:?}",
            c.named
        );
        assert!(
            !c.packages.contains("tasty"),
            "좁혀진 호출을 패키지 전체 채널로 셌다: {:?}",
            c.packages
        );
    }

    /// 자동·수동 잡을 같은 파일에 두어 수동 조건이 다른 잡의 명령까지 제외하지 않는지 확인한다.
    #[test]
    fn two_jobs_split_and_a_manual_one_does_not_silence_the_automatic_one() {
        let yaml = "on:\n  push:\n    branches: [main]\njobs:\n  auto:\n    steps:\n      \
                    - run: cargo test -p alpha\n  manual:\n    if: github.event_name == \
                    'workflow_dispatch'\n    steps:\n      - run: cargo test -p beta\n";
        let bodies = automatic_job_bodies("fixture.yml", yaml).unwrap();
        assert_eq!(
            bodies.len(),
            1,
            "자동 잡 하나만 남아야 한다. 잡 헤더와 수동 조건의 분류를 확인한다: {bodies:?}"
        );
        assert!(
            bodies[0].contains("cargo test -p alpha"),
            "자동 잡의 명령이 사라졌다: {bodies:?}"
        );
        assert!(
            !bodies.iter().any(|b| b.contains("cargo test -p beta")),
            "수동 전용 잡의 명령이 자동 채널로 새어 들어왔다: {bodies:?}"
        );
    }

    /// 잡 헤더를 닮은 주석은 헤더에서 제외하되 반환 본문에는 남겨야 한다.
    #[test]
    fn a_comment_shaped_like_a_job_header_is_not_a_job() {
        let yaml = "on:\n  push:\n    branches: [main]\njobs:\n  alpha:\n    steps:\n      \
                    - run: cargo test -p alpha\n\n  # 아래 잡이 무엇을 닫는지 적는다:\n  \
                    #  - 하나\n  beta:\n    steps:\n      - run: cargo test -p beta\n";
        let bodies = automatic_job_bodies("fixture.yml", yaml).unwrap();
        assert_eq!(
            bodies.len(),
            2,
            "잡은 둘인데 {}개로 읽었다. 주석을 헤더로 읽지 않았는지 확인한다: {bodies:?}",
            bodies.len()
        );
        assert!(
            bodies.iter().any(|b| b.contains("아래 잡이 무엇을 닫는지")),
            "잡 본문에서 주석이 사라졌다. 소비자가 원문을 검사할 수 있어야 한다: {bodies:?}"
        );
        assert_eq!(
            job_header_count("fixture.yml", yaml).unwrap(),
            2,
            "잡 헤더 수와 본문 수의 분류 기준이 달라졌다."
        );
    }

    /// 잡이 여럿인 실제 워크플로에서도 파일 수보다 많은 잡 본문을 읽는지 확인한다.
    #[test]
    fn the_repo_has_more_automatic_job_bodies_than_workflow_files() {
        let dir = crate::repo_root().join_local(".github/workflows");
        let mut files = 0usize;
        let mut bodies = 0usize;
        for e in std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
            .flatten()
        {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            files += 1;
            bodies += automatic_job_bodies(&p.display().to_string(), &text)
                .unwrap_or_else(|e| panic!("{}", e.join("\n")))
                .len();
        }
        assert!(
            files >= 8,
            "워크플로를 {files} 개밖에 못 읽었다 — 모수가 깨졌다"
        );
        assert!(
            bodies > files,
            "잡 본문 {bodies}개가 워크플로 {files}개 이하다. 잡이 여럿인 파일의 헤더를 읽었는지 확인한다."
        );
    }

    /// 이 저장소의 태그 채널에서 지목한 타깃과 패키지를 읽는지 확인한다. 덮이지 않는 답은 아래 합성 입력이 확인한다.
    #[test]
    fn the_repo_coverage_names_the_registered_targets() {
        let c = coverage();
        assert!(
            c.named.contains("it"),
            "SemVer 잡이 지목한 통합 시험 타깃(`--test it`)을 못 읽었다: {c:?}"
        );
        assert!(
            c.covers("cited_coordinates_exist", "tasty-doc-guards"),
            "`tasty-doc-guards` 가 필터 없는 채널에 안 덮인다: {c:?}"
        );
    }

    /// 태그 전용 채널은 세고, 경로 필터가 있는 채널과 push가 없는 workflow는 세지 않는다.
    #[test]
    fn the_coverage_answers_both_yes_and_no() {
        let dir = crate::temp_scratch::Scratch::new("tag-coverage");
        for (file, on, package) in [
            ("tag.yml", "  push:\n    tags: ['v*']\n", "alpha"),
            (
                "filtered.yml",
                "  push:\n    branches: [main]\n    paths:\n      - 'src/**'\n",
                "beta",
            ),
            ("manual.yml", "  workflow_dispatch:\n", "gamma"),
        ] {
            std::fs::write(
                dir.path().join_local(file),
                format!(
                    "on:\n{on}jobs:\n  auto:\n    steps:\n      - run: cargo test -p {package}\n"
                ),
            )
            .expect("write workflow");
        }
        let c = filter_free_coverage(dir.path()).expect("read workflows");
        assert!(
            c.covers("any_target", "alpha"),
            "태그 전용 채널이 도는 패키지를 덮이지 않는다고 답했다: {c:?}"
        );
        for package in ["beta", "gamma", "delta"] {
            assert!(
                !c.covers("any_target", package),
                "`{package}`는 필터 없는 push 채널이 돌지 않는데 덮인다고 답했다: {c:?}"
            );
        }
    }

    /// 각 제한 플래그를 독립된 입력으로 검사한다. 목록에서 입력을 생성하면 같은 오타를 공유할 수 있다.
    #[test]
    fn every_narrowing_flag_is_actually_read_as_narrowing() {
        let cases: [(&str, &str); 6] = [
            ("--test", "cargo test --workspace --locked --test e2e_tests"),
            ("--lib", "cargo test --workspace --locked --lib"),
            ("--bins", "cargo test --workspace --locked --bins"),
            ("--bin", "cargo test --workspace --locked --bin tasty"),
            ("--doc", "cargo test --workspace --locked --doc"),
            (
                "--example",
                "cargo test --workspace --locked --example demo",
            ),
        ];
        for (flag, inv) in cases {
            assert!(
                narrows(inv),
                "`{flag}`로 타깃을 제한한 호출을 전체 실행으로 읽었다. 제한 플래그 목록과 철자를 확인한다."
            );
        }
    }

    #[test]
    fn an_unnarrowed_invocation_is_not_read_as_narrowed() {
        assert!(
            !narrows("cargo test --workspace --locked --no-fail-fast"),
            "타깃 제한 플래그가 없는 호출을 제한된 실행으로 읽었다."
        );
        assert!(
            !narrows("cargo test --workspace --locked -p tasty-doc-guards"),
            "`-p` 는 패키지 선택이지 타깃 좁힘이 아니다 — 좁힘으로 읽으면 그 패키지를 \
             통째로 도는 잡이 커버리지에서 빠진다"
        );
    }
}

// 워크플로 스텝 판독.

/// 워크플로 잡 안의 스텝. 잡 결과와 각 검증 스텝의 실제 실행 여부는 다를 수 있다.
/// 이 타입은 선언을 읽으며 원격 실행 결과를 조회하지 않는다.
#[derive(Debug, Clone)]
pub struct Step {
    /// 이 스텝이 속한 잡 이름.
    pub job: String,
    /// 표시용 이름. `name` 값, 없으면 `uses` 값, 둘 다 없으면 `(이름 없음)`이다. 판정에 쓰지 않는다.
    pub name: String,
    /// 스텝 첫 줄(`- `가 있는 줄)의 파일 기준 줄 번호(1-based).
    pub line: usize,
    /// 잡 안 순번(1-based).
    pub ordinal: usize,
    /// 명시적인 if 조건이 있는지. 조건식의 의미나 앞 단계 실패 후 실행 여부는 평가하지 않는다.
    pub has_if: bool,
    /// `continue-on-error: true` 인가. 붙으면 이 스텝의 실패가 잡 결론에 안 들어간다.
    pub continue_on_error: bool,
    /// `name`·`uses` 필드를 뺀 스텝 줄들(주석을 지웠다). 이름과 액션 지목은 실행문이 아니므로 넣지 않는다.
    pub body: String,
}

/// `name`·`uses`가 모두 없는 스텝의 표시 이름. 가드 실패 메시지에만 나오고 앱 화면에는 나오지 않는다.
const UNNAMED_STEP: &str = "(이름 없음)";

/// 표시용 이름. 좁은 한 줄 값으로 읽히면 그 값, 아니면 주석을 지운 같은 줄 글자다.
fn display_value(file: &str, step: &crate::workflow_yaml::Step, key: &str) -> Option<String> {
    let f = step.fields.iter().find(|f| f.key == key)?;
    Some(
        crate::workflow_yaml::scalar(file, &step.fields, key)
            .ok()
            .flatten()
            .unwrap_or_else(|| strip_yaml_comments(&f.inline).trim().to_string()),
    )
}

/// 잡의 스텝들을 읽는다. 잡·스텝 구조는 [`crate::workflow_yaml`]의 좁은 표기이고(스텝은 6칸의 모든 `- `에서
/// 시작한다), 스텝마다 `if`·`continue-on-error`를 [`crate::workflow_yaml::step_conditions`]로 읽는다.
/// 지원 밖 표기가 하나라도 있으면 Err(파일:행 오류 줄)다. 소비자는 스텝을 하나도 읽지 못한 결과도 확인해야 한다.
pub fn job_steps(file: &str, yaml: &str) -> Result<Vec<Step>, Vec<String>> {
    let jobs = parsed_jobs(file, yaml)?;
    let mut out = Vec::new();
    let mut errs = Vec::new();
    for job in &jobs {
        for (k, s) in job.steps.iter().enumerate() {
            let cond = match crate::workflow_yaml::step_conditions(file, s) {
                Ok(c) => c,
                Err(e) => {
                    errs.extend(e);
                    continue;
                }
            };
            let label_lines: Vec<usize> = s
                .fields
                .iter()
                .filter(|f| f.key == "name" || f.key == "uses")
                .flat_map(|f| std::iter::once(f.line).chain(f.children.iter().map(|(n, _)| *n)))
                .collect();
            let kept: String = s
                .lines
                .iter()
                .filter(|(n, _)| !label_lines.contains(n))
                .fold(String::new(), |mut acc, (_, l)| {
                    acc.push_str(l);
                    acc.push('\n');
                    acc
                });
            out.push(Step {
                job: job.name.clone(),
                name: display_value(file, s, "name")
                    .or_else(|| display_value(file, s, "uses"))
                    .unwrap_or_else(|| UNNAMED_STEP.to_string()),
                line: s.line,
                ordinal: k + 1,
                has_if: cond.if_expr.is_some(),
                continue_on_error: cond.continue_on_error == Some(true),
                body: strip_yaml_comments(&kept),
            });
        }
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

/// 이 스텝이 검증을 돌리는가 — `cargo test` 또는 `cargo clippy`.
fn runs_verification(step: &Step) -> bool {
    let flat = step.body.replace('\n', " ");
    let mut words = flat.split_whitespace().peekable();
    while let Some(w) = words.next() {
        if w == "cargo" && matches!(words.peek(), Some(&"test") | Some(&"clippy")) {
            return true;
        }
    }
    false
}

/// 앞 스텝이 있고 명시적인 if·continue-on-error가 없는 cargo test/clippy 스텝을 찾는다.
/// 앞 스텝 실패로 실행되지 않을 수 있는 검증을 분류한다. 실패를 무시하는 스텝은 별도로 다룬다.
pub fn swallowable_verification_steps(file: &str, yaml: &str) -> Result<Vec<Step>, Vec<String>> {
    let steps = job_steps(file, yaml)?;
    let mut out = Vec::new();
    for (k, s) in steps.iter().enumerate() {
        if !runs_verification(s) || s.has_if || s.continue_on_error {
            continue;
        }
        if steps[..k].iter().any(|p| p.job == s.job) {
            out.push(s.clone());
        }
    }
    Ok(out)
}

/// 명시적인 if가 있는 검증 스텝을 따로 분류한다. 조건식 자체의 의미는 평가하지 않는다.
/// 정리·배포처럼 cargo test/clippy를 실행하지 않는 스텝은 포함하지 않는다.
pub fn protected_verification_steps(file: &str, yaml: &str) -> Result<Vec<Step>, Vec<String>> {
    Ok(job_steps(file, yaml)?
        .into_iter()
        .filter(|s| s.has_if && runs_verification(s))
        .collect())
}

#[cfg(test)]
mod step_tests {
    use super::*;

    /// 워크플로에서 생성하지 않은 합성 입력으로 각 조건을 독립적으로 확인한다.
    const FIXTURE: &str = r#"
name: fixture
on:
  push:
jobs:
  first:
    steps:
      - uses: actions/checkout@v4
      - name: cargo check
        run: cargo check --workspace --locked
      - name: swallowable
        run: cargo test --workspace --locked
      - name: protected
        if: ${{ !cancelled() }}
        run: cargo test --workspace --lib
      - name: swallowed failure is invisible
        continue-on-error: true
        run: cargo test --workspace --doc
  second:
    steps:
      - name: the first step of its job
        run: cargo test -p something
"#;

    #[test]
    fn the_step_reader_finds_steps_at_all() {
        let steps = job_steps("fixture.yml", FIXTURE).unwrap();
        assert_eq!(
            steps.len(),
            6,
            "픽스처에서 스텝을 {}개 읽었다(기대 6). 지원하는 헤더 들여쓰기를 확인한다.",
            steps.len()
        );
        let jobs: Vec<&str> = steps.iter().map(|s| s.job.as_str()).collect();
        assert!(
            jobs.contains(&"first") && jobs.contains(&"second"),
            "스텝의 잡 소속이 잘못됐다: {jobs:?}. 다른 잡의 선행 스텝을 섞지 않아야 한다."
        );
    }

    #[test]
    fn only_a_step_a_dead_neighbour_can_swallow_is_counted() {
        let got: Vec<String> = swallowable_verification_steps("fixture.yml", FIXTURE)
            .unwrap()
            .iter()
            .map(|s| s.name.trim().to_string())
            .collect();
        assert_eq!(
            got,
            vec!["swallowable".to_string()],
            "분류 결과가 다르다: {got:?}\n기대값은 swallowable 하나다. protected는 if가 있고, continue-on-error는 별도 분류이며, second는 잡의 첫 스텝이다."
        );
    }

    /// 두 분류가 같은 스텝을 중복 포함하지 않는지 확인한다.
    #[test]
    fn the_protected_and_the_swallowable_never_hold_the_same_step() {
        let prot: Vec<String> = protected_verification_steps("fixture.yml", FIXTURE)
            .unwrap()
            .iter()
            .map(|s| s.name.trim().to_string())
            .collect();
        assert_eq!(
            prot,
            vec!["protected".to_string()],
            "짝 술어가 고르는 것이 달라졌다: {prot:?} — 기대는 `protected` 하나다"
        );
        let swal: Vec<String> = swallowable_verification_steps("fixture.yml", FIXTURE)
            .unwrap()
            .iter()
            .map(|s| s.name.trim().to_string())
            .collect();
        for p in &prot {
            assert!(
                !swal.contains(p),
                "`{p}` 가 두 술어에 다 들어간다 — 두 수를 함께 읽는 전제가 깨진다"
            );
        }
    }

    /// 주석에서 다른 스텝의 cargo test를 설명해도 실제 명령으로 읽지 않는다.
    #[test]
    fn a_cargo_invocation_that_lives_only_in_a_comment_is_not_a_step_that_runs_it() {
        const COMMENTED: &str = r#"
jobs:
  only:
    steps:
      - uses: actions/checkout@v4
      - name: cargo check
        run: cargo check --locked
      - name: not a verification step
        run: echo hello
      # 아래 스텝은 cargo test --workspace 를 돌린다 — 이 줄은 주석이다
      - name: the real one
        run: cargo test --workspace
"#;
        let picked: Vec<String> = swallowable_verification_steps("fixture.yml", COMMENTED)
            .unwrap()
            .iter()
            .map(|s| s.name.trim().to_string())
            .collect();
        assert_eq!(
            picked,
            vec!["the real one".to_string()],
            "주석 안의 cargo test를 실제 명령으로 읽었다: {picked:?}. 실행문만 검사해야 한다."
        );
    }
}

/// 공용 판독(`workflow_yaml`)으로 바꾼 잡·스텝 경계와 지원 밖 표기 거절을 고정한다.
#[cfg(test)]
mod shared_reader_tests {
    use super::*;
    use crate::local_path::LocalPathExt as _;

    /// 이름 없는 스텝(`- run:`·`- id:`로 시작)은 앞 스텝에 합쳐지지 않고 제 순번을 받는다.
    #[test]
    fn a_nameless_step_is_its_own_step() {
        let yaml = "jobs:\n  j:\n    steps:\n      - name: a\n        run: echo\n      \
                    - run: cargo test --workspace\n      - id: x\n        run: cargo clippy\n";
        let steps = job_steps("fixture.yml", yaml).unwrap_or_else(|e| panic!("{e:?}"));
        let got: Vec<(usize, usize)> = steps.iter().map(|s| (s.ordinal, s.line)).collect();
        assert_eq!(
            got,
            vec![(1, 4), (2, 6), (3, 7)],
            "이름 없는 스텝이 제 스텝으로 읽히지 않았다(순번, 행): {steps:?}"
        );
        let swallowable: Vec<usize> = swallowable_verification_steps("fixture.yml", yaml)
            .unwrap_or_else(|e| panic!("{e:?}"))
            .iter()
            .map(|s| s.ordinal)
            .collect();
        assert_eq!(
            swallowable,
            vec![2, 3],
            "이름 없는 두 검증 스텝을 앞 스텝 뒤의 검증으로 세지 않았다"
        );
    }

    /// `uses` 값에 `cargo test`가 있어도 실행문(run)이 없는 스텝은 검증 스텝이 아니다.
    #[test]
    fn a_uses_value_mentioning_cargo_test_is_not_a_verification_step() {
        let yaml = "jobs:\n  j:\n    steps:\n      - name: first\n        run: echo\n      \
                    - uses: ./tools cargo test\n      - name: named\n        uses: ./tools cargo clippy\n";
        let steps = job_steps("fixture.yml", yaml).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(steps.len(), 3, "스텝 수가 다르다: {steps:?}");
        let swallowable =
            swallowable_verification_steps("fixture.yml", yaml).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(
            swallowable.is_empty(),
            "uses 값의 글자를 검증 실행문으로 셌다: {swallowable:?}"
        );
    }

    fn assert_rejected<T: std::fmt::Debug>(got: Result<T, Vec<String>>, want: &str) {
        match got {
            Ok(v) => panic!("지원 밖 표기를 받아들였다: {v:?}"),
            Err(errs) => assert!(
                errs.iter().any(|e| e.contains(want)),
                "`{want}`를 기대했다. 실제: {errs:?}"
            ),
        }
    }

    const STEP_HEAD: &str = "jobs:\n  j:\n    steps:\n      - name: first\n        run: echo\n      \
                             - name: probe\n";

    /// 스텝 조건이 블록 스칼라이거나 true/false가 아니면 스텝 판독 셋이 모두 실패한다.
    #[test]
    fn unsupported_step_conditions_fail_every_step_reader() {
        for (extra, want) in [
            (
                "        if: >-\n          ${{ !cancelled() }}\n",
                "fixture.yml:7 지원하지 않는 표기: if 값이 블록 스칼라다",
            ),
            (
                "        continue-on-error: yes\n",
                "fixture.yml:7 지원하지 않는 표기: continue-on-error 값이 true/false가 아니다",
            ),
        ] {
            let yaml = format!("{STEP_HEAD}{extra}        run: cargo test --workspace\n");
            assert_rejected(job_steps("fixture.yml", &yaml), want);
            assert_rejected(swallowable_verification_steps("fixture.yml", &yaml), want);
            assert_rejected(protected_verification_steps("fixture.yml", &yaml), want);
        }
    }

    /// 잡 머리 줄 끝의 주석(콜론으로 끝나도)은 잡 판독 전부가 거절한다.
    #[test]
    fn an_unsupported_job_header_fails() {
        for head in ["  build: # x\n", "  build: # x:\n"] {
            let yaml = format!("on:\n  push:\njobs:\n{head}    steps:\n      - run: cargo test\n");
            let want = "fixture.yml:4 지원하지 않는 표기: 잡 머리가 아니다";
            assert_rejected(job_spans("fixture.yml", &yaml), want);
            assert_rejected(automatic_job_bodies("fixture.yml", &yaml), want);
            assert_rejected(job_steps("fixture.yml", &yaml), want);
        }
    }

    /// `jobs:` 블록 뒤 최상위 키는 마지막 잡 본문에 들지 않는다. 들면 그 안의 수동 조건 글자가 잡을 수동으로 바꾼다.
    #[test]
    fn a_top_level_key_after_jobs_is_not_in_the_last_job() {
        let yaml = "on:\n  push:\njobs:\n  a:\n    steps:\n      - run: cargo test\nenv:\n  \
                    NOTE: \"github.event_name == 'workflow_dispatch'\"\n";
        let spans = job_spans("fixture.yml", yaml).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(spans.len(), 1);
        assert!(
            !spans[0].body.contains("NOTE"),
            "jobs 블록 뒤의 줄이 잡 본문에 들어갔다: {:?}",
            spans[0].body
        );
        assert_eq!(
            automatic_job_names("fixture.yml", yaml).unwrap_or_else(|e| panic!("{e:?}")),
            vec!["a".to_string()],
            "뒤 최상위 키의 글자로 자동 잡을 수동으로 분류했다"
        );
    }

    fn scratch_workflows(what: &str, files: &[(&str, &str)]) -> crate::temp_scratch::Scratch {
        let dir = crate::temp_scratch::Scratch::new(what);
        for (name, text) in files {
            std::fs::write(dir.path().join_local(name), text)
                .unwrap_or_else(|e| panic!("{name}를 못 썼다: {e}"));
        }
        dir
    }

    /// 경로 필터가 있어 채널에서 빠질 파일도 잡 구조는 먼저 본다. `on:`과 잡 구조가 함께 틀리면 둘 다 알린다.
    #[test]
    fn filter_free_coverage_checks_the_structure_before_the_channel_filter() {
        let filtered = "on:\n  push:\n    paths:\n      - 'src/**'\njobs:\n  build: # x\n    \
                        steps:\n      - run: cargo test --workspace\n";
        let dir = scratch_workflows("ffc-structure", &[("filtered.yml", filtered)]);
        assert_rejected(
            filter_free_coverage(dir.path()),
            "filtered.yml:6 지원하지 않는 표기: 잡 머리가 아니다",
        );
        let both = "on: [push]\njobs:\n  build: # x\n    steps:\n      - run: cargo test\n";
        let dir = scratch_workflows("ffc-both", &[("both.yml", both)]);
        let errs = filter_free_coverage(dir.path()).expect_err("두 판독이 모두 실패했다");
        for want in [
            "both.yml: on: 을 못 읽었다",
            "both.yml:3 지원하지 않는 표기: 잡 머리가 아니다",
        ] {
            assert!(
                errs.iter().any(|e| e.contains(want)),
                "`{want}`를 기대했다. 실제: {errs:?}"
            );
        }
    }

    #[test]
    fn filter_free_workspace_exclusions_apply_per_call() {
        let dir = crate::temp_scratch::Scratch::new("workflow-excludes");
        let file = dir.path().join_local("ci.yml");
        let yaml = "on:\n  push:\njobs:\n  ci:\n    steps:\n      - run: cargo test --workspace --exclude tasty-gallery\n";
        std::fs::write(&file, yaml).expect("write workflow");
        let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
        assert!(!coverage.is_empty());
        assert!(!coverage.whole_workspace);
        assert!(coverage.covers("unit", "tasty"));
        assert!(!coverage.covers("specimen_smoke", "tasty-gallery"));

        std::fs::write(
            file,
            format!(
                "{yaml}      - run: cargo test --workspace --exclude=tasty --test specimen_smoke\n"
            ),
        )
        .expect("write workflow");
        let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
        assert!(coverage.covers("specimen_smoke", "tasty-gallery"));
        assert!(!coverage.covers("mono_metrics", "tasty-gallery"));
    }

    #[test]
    fn one_run_line_can_restore_an_excluded_package() {
        let dir = crate::temp_scratch::Scratch::new("workflow-commands");
        let file = dir.path().join_local("ci.yml");
        std::fs::write(
            file,
            "on:\n  push:\njobs:\n  ci:\n    steps:\n      - run: cargo test --workspace --exclude tasty-gallery && cargo test -p tasty-gallery\n",
        )
        .expect("write workflow");
        let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
        assert!(!coverage.whole_workspace);
        assert!(coverage.covers("unit", "tasty"));
        assert!(coverage.covers("specimen_smoke", "tasty-gallery"));
    }

    #[test]
    fn a_named_test_does_not_narrow_the_next_workspace_call() {
        let dir = crate::temp_scratch::Scratch::new("workflow-narrowed-then-whole");
        let file = dir.path().join_local("ci.yml");
        std::fs::write(
            file,
            "on:\n  push:\njobs:\n  ci:\n    steps:\n      - run: cargo test -p tasty-gallery --test mono_metrics; cargo test --workspace\n",
        )
        .expect("write workflow");
        let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
        assert!(coverage.whole_workspace);
        assert!(coverage.named.contains("mono_metrics"));
        assert!(coverage.covers("unit", "tasty"));
    }

    #[test]
    fn non_executing_cargo_mentions_leave_coverage_empty() {
        let dir = crate::temp_scratch::Scratch::new("workflow-non-execution");
        let file = dir.path().join_local("ci.yml");
        let head = "on:\n  push:\njobs:\n  ci:\n    runs-on: ubuntu-latest\n";
        let steps = "    steps:\n";
        let command = "cargo test --workspace --exclude tasty-gallery";
        let fixtures = [
            format!(
                "    env:\n      MESSAGE: |\n        run: {command}\n{steps}      - run: echo skipped\n"
            ),
            format!("{steps}      - env:\n          run: {command}\n        run: echo skipped\n"),
            format!("{steps}      - run: echo {command}\n"),
            format!("{steps}      - run: echo 'x; {command}'\n"),
            format!("{steps}      - run: echo skipped # {command}\n"),
            format!("{steps}      - run: echo skipped; # {command}\n"),
            format!("{steps}      - if: ${{{{ false }}}}\n        run: {command}\n"),
            format!("    if: false # disabled\n{steps}      - run: {command}\n"),
            format!("{steps}      - run: {command} --examples\n"),
            format!("{steps}      - run: {command} --benches\n"),
            format!("{steps}      - run: {command} --no-run\n"),
            format!(
                "{steps}      - run: |\n          cat <<'EOF'\n          {command}\n          EOF\n"
            ),
            format!("{steps}      - run: true || {command}\n"),
        ];
        for suffix in fixtures {
            let yaml = format!("{head}{suffix}");
            std::fs::write(&file, &yaml).expect("write workflow");
            let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
            assert!(coverage.is_empty(), "{yaml}\n{coverage:?}");
            assert!(!coverage.covers("unit", "tasty"), "{yaml}");
        }
    }

    #[test]
    fn crossplatform_workflow_keeps_its_direct_cargo_calls() {
        let file = "crossplatform-check.yml";
        let yaml = std::fs::read_to_string(
            crate::repo_root()
                .join_local(".github/workflows")
                .join_local(file),
        )
        .expect("read workflow");
        let calls = automatic_cargo_test_tails(file, &yaml).expect("parse workflow");
        assert_eq!(
            calls,
            [
                "--workspace --exclude tasty-doc-guards --lib --bins --locked --no-fail-fast",
                "-p tasty-shm -p tasty-doc-guards --locked --no-fail-fast",
                "--workspace --exclude tasty-gallery --no-default-features --locked --no-fail-fast",
                "-p tasty-gallery --no-default-features --locked --no-fail-fast",
                // The delegated GUI unit is tested by linux_gui_keeps_the_delegated_test_and_clippy.
                "--workspace --locked --no-fail-fast --test e2e_tests -- multi_window_owner_routing --exact",
            ]
        );
    }

    #[test]
    fn xvfb_shell_keeps_each_cargo_call_and_its_own_options() {
        let old = "cargo test --workspace --exclude tasty-gallery --locked";
        let gallery = "cargo test -p tasty-gallery --locked";
        let cases = [
            (
                format!("{old} && {gallery}"),
                vec![
                    "--workspace --exclude tasty-gallery --locked",
                    "-p tasty-gallery --locked",
                ],
            ),
            (
                format!("{gallery} --lib; cargo test --workspace --locked"),
                vec!["-p tasty-gallery --locked --lib", "--workspace --locked"],
            ),
            (
                format!("{old}; {gallery} --no-run"),
                vec!["--workspace --exclude tasty-gallery --locked"],
            ),
        ];
        for (script, expected) in cases {
            let command = format!("xvfb-run -a sh -c '{script}'");
            assert_eq!(cargo_test_command_tails(&command), expected, "{script}");
        }
    }

    #[test]
    fn cargo_calls_before_an_uncertain_suffix_still_count() {
        let dir = crate::temp_scratch::Scratch::new("workflow-command-prefix");
        let file = dir.path().join_local("ci.yml");
        let head = "on:\n  push:\njobs:\n  ci:\n    runs-on: ubuntu-latest\n    steps:\n";
        let case = [
            (
                "      - run: cargo test --workspace --locked || exit 1\n",
                true,
                false,
                false,
            ),
            (
                "      - run: cargo test -p tasty-gallery --locked || exit 1\n",
                false,
                false,
                true,
            ),
            (
                "      - run: |\n          cargo test --workspace --locked\n          cat <<'EOF'\n          finished\n          EOF\n",
                true,
                false,
                false,
            ),
            (
                "      - run: |\n          cargo test --workspace --exclude tasty-gallery --locked\n          cat <<'EOF'\n          cargo test -p tasty-gallery\n          EOF\n",
                false,
                true,
                false,
            ),
            (
                "      - run: |\n          cargo test -p tasty-gallery --locked; cat <<'EOF'\n          finished\n          EOF\n",
                false,
                false,
                true,
            ),
        ];
        for (step, whole, excluded, gallery) in case {
            std::fs::write(&file, format!("{head}{step}")).expect("write workflow");
            let coverage = filter_free_coverage(dir.path()).expect("parse workflow");
            assert_eq!(coverage.whole_workspace, whole, "{step}");
            assert_eq!(coverage.has_workspace_exclusions(), excluded, "{step}");
            assert_eq!(
                coverage.packages.contains("tasty-gallery"),
                gallery,
                "{step}"
            );
        }
    }

    #[test]
    fn literal_run_resumes_after_the_here_document() {
        let prefix = "cargo test --workspace --exclude tasty-gallery --locked";
        let hidden = "cargo test --workspace --locked";
        let restored = "cargo test -p tasty-gallery --locked";
        let cases = [
            ("<<'EOF'", "", "EOF", true),
            ("<<\"END MARK\"", "", "END MARK", true),
            ("<<-'EOF'", "\t", "\tEOF", true),
            ("<<-EOF", "\t", " EOF", false),
        ];
        for (operator, body_indent, closing, closes) in cases {
            let yaml = format!(
                "jobs:\n  ci:\n    steps:\n      - run: |\n          {prefix}\n          cat {operator}\n          {body_indent}{hidden}\n          {closing}\n          {restored}\n"
            );
            let mut expected = vec!["--workspace --exclude tasty-gallery --locked"];
            if closes {
                expected.push("-p tasty-gallery --locked");
            }
            assert_eq!(
                automatic_cargo_test_tails("fixture.yml", &yaml).expect("parse workflow"),
                expected,
                "{operator}, closing {closing:?}"
            );
        }
    }
}
