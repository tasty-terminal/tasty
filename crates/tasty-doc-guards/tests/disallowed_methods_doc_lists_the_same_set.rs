//! clippy.toml의 disallowed-methods를 분야 구획으로 나눠 읽고, 분야마다 정해진 문서 표와 대조한다.
//! 분야·문서 표·좌표 방식·하한은 아래 `FIELDS`에 있다.
//! 마지막 두 마디 방식은 크레이트 경로를 생략한 문서 표기와 비교하려고 타입·메서드 두 마디를 쓴다.
//! 같은 이름의 메서드가 여러 타입에 있어 메서드 이름만으로 비교하면 안 된다.
//! 전체 경로 방식은 모듈만 다른 같은 타입·메서드 이름을 가르려고 경로 전체를 비교한다.
//! 문서의 타입 생략(마지막 두 마디 방식만)과 중괄호 축약은 펼쳐 읽고, 해석하지 못하면 실패한다.
//! 지정한 절의 첫 표만 검사한다. 대체 방법·사유 설명과 실제 Clippy 실행 여부는 검사하지 않는다.
//! TOML 파서 없이 줄 단위로 읽으므로 항목은 한 줄에 하나이고 `{ path = "…"`로 시작해야 한다.

use std::collections::BTreeSet;
use tasty_doc_guards::local_path::LocalPathExt as _;

const MANIFEST: &str = "clippy.toml";
const ARRAY_KEY: &str = "disallowed-methods";

/// 배열 안에서 구획을 여는 주석 줄의 머리. 뒤에 분야 이름이 온다.
const MARKER: &str = "# 분야:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoordMode {
    /// 경로의 마지막 두 마디(타입, 메서드). 문서가 크레이트 경로를 생략할 때 쓴다.
    LastTwo,
    /// 경로 전체. 문서도 전체 경로를 적어야 한다.
    FullPath,
}

struct DocTable {
    file: &'static str,
    /// 절을 여는 제목 줄 전체.
    heading: &'static str,
}

struct Field {
    /// `clippy.toml` 구획 표지의 이름.
    name: &'static str,
    /// 없으면 이 분야에는 항목을 둘 수 없다.
    doc: Option<DocTable>,
    mode: CoordMode,
    /// 구획에서 읽은 고유 좌표 수의 하한. 양쪽 수집이 함께 비어 대조만 통과하지 않도록 확인한다.
    min_entries: usize,
}

/// 항목을 더하는 분야는 자기 행의 하한을 올린다.
const FIELDS: &[Field] = &[
    Field {
        name: "색",
        doc: Some(DocTable {
            file: "docs/design/systems/theme.md",
            heading: "### clippy 강제 — disallowed-methods",
        }),
        mode: CoordMode::LastTwo,
        min_entries: 4,
    },
    Field {
        name: "시스템 대화상자",
        doc: Some(DocTable {
            file: "docs/dev-guide/clippy-policy.md",
            heading: "## 시스템 대화상자",
        }),
        mode: CoordMode::FullPath,
        min_entries: 20,
    },
    Field {
        name: "경로",
        doc: Some(DocTable {
            file: "docs/concepts/path-resolution.md",
            heading: "## clippy 강제 — disallowed-methods",
        }),
        mode: CoordMode::FullPath,
        min_entries: 7,
    },
    Field {
        name: "시간",
        doc: Some(DocTable {
            file: "docs/dev-guide/crash-diagnostics.md",
            heading: "## 시간 API 호출 규칙",
        }),
        mode: CoordMode::FullPath,
        min_entries: 8,
    },
];

/// 두 표기가 만나는 좌표. 마지막 두 마디 방식은 `타입::메서드`, 전체 경로 방식은 경로 그대로다.
type Coord = String;

/// 한 분야의 구획에서 읽은 것.
#[derive(Clone, Default)]
struct Section {
    seen: bool,
    coords: BTreeSet<Coord>,
    entry_lines: usize,
}

fn read(rel: &str) -> String {
    let path = tasty_doc_guards::repo_root().join_local(rel);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("읽을 수 없다: {} — {e}", path.display()))
}

fn coord(path: &str, mode: CoordMode) -> Coord {
    let seg: Vec<&str> = path.split("::").collect();
    match mode {
        CoordMode::LastTwo => {
            assert!(
                seg.len() >= 2,
                "`{path}` 에 `::` 가 없다 — (타입, 메서드) 좌표를 만들 수 없다"
            );
            format!("{}::{}", seg[seg.len() - 2], seg[seg.len() - 1])
        }
        CoordMode::FullPath => {
            assert!(
                seg.len() >= 2,
                "`{path}` 에 `::` 가 없다 — 전체 경로 방식은 타입을 이어받지 않는다"
            );
            path.to_string()
        }
    }
}

/// 앞 공백을 떼고 `token`으로 시작하면 그 뒤를 낸다.
fn after<'a>(s: &'a str, token: &str) -> Option<&'a str> {
    s.trim_start().strip_prefix(token)
}

/// 배열 본문의 줄. 시작은 설정 줄 자체이고 주석이나 줄 중간의 같은 표기는 시작이 아니다.
fn array_body(toml: &str) -> Vec<&str> {
    let mut lines = toml.lines();
    let opened = lines
        .by_ref()
        .find_map(|line| {
            after(line, ARRAY_KEY)
                .and_then(|rest| after(rest, "="))
                .and_then(|rest| after(rest, "["))
        })
        .unwrap_or_else(|| panic!("`{MANIFEST}` 에서 `{ARRAY_KEY}` 배열을 못 찾았다"))
        .trim();
    assert!(
        opened.is_empty() || opened.starts_with('#'),
        "`{MANIFEST}` 의 `{ARRAY_KEY} = [` 줄에는 항목을 적지 않는다: `{opened}`"
    );
    let mut body = Vec::new();
    for line in lines {
        if line.trim_start().starts_with(']') {
            return body;
        }
        body.push(line);
    }
    panic!("`{MANIFEST}` 의 `{ARRAY_KEY}` 배열이 안 닫혔다");
}

/// 구획을 모르는 채로 항목 줄을 센다. 구획 판독이 흘린 줄이 있는지 보는 대조값이다.
fn count_entry_lines(body: &[&str]) -> usize {
    body.iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .count()
}

/// 항목 줄의 첫 키 `path`의 값. 줄의 다른 자리에 있는 같은 표기는 찾지 않는다.
fn entry_path(trimmed: &str) -> &str {
    let rest = after(trimmed, "{")
        .and_then(|rest| after(rest, "path"))
        .and_then(|rest| after(rest, "="))
        .and_then(|rest| after(rest, "\""))
        .unwrap_or_else(|| {
            panic!("`{ARRAY_KEY}` 의 항목 줄은 `{{ path = \"…\"` 로 시작해야 한다: `{trimmed}`")
        });
    rest.split_once('"')
        .unwrap_or_else(|| panic!("`path = \"` 가 안 닫혔다: `{trimmed}`"))
        .0
}

/// 항목 줄에서 첫 인라인 표가 닫힌 자리 뒤의 나머지. 문자열 안의 중괄호는 세지 않는다.
fn after_first_table(trimmed: &str) -> &str {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, c) in trimmed.char_indices() {
        match (quote, c) {
            (Some('"'), _) if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') if depth <= 1 => return &trimmed[at + 1..],
            (None, '}') => depth -= 1,
            (None, _) => {}
        }
    }
    panic!("`{ARRAY_KEY}` 의 항목이 그 줄에서 안 닫혔다 — 한 항목은 한 줄에 적는다: `{trimmed}`");
}

/// 항목 줄에 항목이 하나뿐인지 본다. 첫 항목 뒤에는 쉼표와 주석만 올 수 있다.
/// 둘째 항목은 `entry_path`가 읽지 않아 문서 대조에서 빠지므로 여기서 막는다.
fn assert_one_entry(trimmed: &str) {
    let rest = after_first_table(trimmed).trim_start();
    let rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
    assert!(
        rest.is_empty() || rest.starts_with('#'),
        "`{ARRAY_KEY}` 의 항목은 한 줄에 하나만 적는다 — 첫 항목 뒤에 `{rest}` 가 남았다: `{trimmed}`"
    );
}

fn open_section(name: &str, fields: &[Field], out: &mut [Section]) -> usize {
    let at = fields
        .iter()
        .position(|field| field.name == name)
        .unwrap_or_else(|| {
            panic!("`{MANIFEST}` 에 모르는 분야 `{name}` 의 구획 표지가 있다 — 가드의 분야 표에 있는 이름만 쓴다")
        });
    assert!(
        !out[at].seen,
        "`{MANIFEST}` 에 분야 `{name}` 의 구획 표지가 두 번 나온다"
    );
    out[at].seen = true;
    at
}

/// 배열 본문을 분야 구획으로 나눠 읽는다. 결과는 `fields`와 같은 순서다.
fn read_sections(body: &[&str], fields: &[Field]) -> Vec<Section> {
    let mut out = vec![Section::default(); fields.len()];
    let mut current: Option<usize> = None;
    for line in body {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix(MARKER) {
            current = Some(open_section(name.trim(), fields, &mut out));
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let at = current.unwrap_or_else(|| {
            panic!("`{MANIFEST}` 의 구획 표지 앞에 항목이 있다 — 어느 분야인지 모른다: `{trimmed}`")
        });
        let path = entry_path(trimmed);
        assert_one_entry(trimmed);
        out[at].coords.insert(coord(path, fields[at].mode));
        out[at].entry_lines += 1;
    }
    for (field, section) in fields.iter().zip(&out) {
        assert!(
            section.seen,
            "`{MANIFEST}` 에 분야 `{}` 의 구획 표지가 없다 — `{MARKER} {}` 줄을 배열 안에 둔다",
            field.name, field.name
        );
    }
    out
}

fn line_total_problem(sections: &[Section], independent: usize) -> Option<String> {
    let total: usize = sections.iter().map(|section| section.entry_lines).sum();
    (total != independent).then(|| {
        format!(
            "  `{MANIFEST}` 의 항목 줄은 {independent}개인데 구획 판독은 {total}개를 읽었다 — 판독이 줄을 흘렸다"
        )
    })
}

/// 중괄호로 적은 여러 메서드를 펼친다.
fn expand_braces(spec: &str) -> Vec<String> {
    let Some((head, rest)) = spec.split_once('{') else {
        return vec![spec.to_string()];
    };
    let (inner, tail) = rest
        .split_once('}')
        .unwrap_or_else(|| panic!("중괄호가 안 닫혔다: `{spec}` — 축약을 못 펴면 판정 불가다"));
    inner
        .split(',')
        .map(|alt| format!("{head}{}{tail}", alt.trim()))
        .collect()
}

/// 코드펜스 밖의 줄만 `Some`으로 낸다. 펜스 줄과 펜스 안의 줄은 `None`이다.
/// 펜스 판정은 cited_anchors_resolve.rs의 `prose_lines`와 같다.
fn prose_lines(md: &str) -> Vec<Option<&str>> {
    let mut out = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    for line in md.lines() {
        let text = line.trim_start();
        let marker = text.as_bytes().first().copied().unwrap_or_default();
        let count = text.bytes().take_while(|b| *b == marker).count();
        if let Some((opened, width)) = fence {
            if marker == opened && count >= width && text[count..].trim().is_empty() {
                fence = None;
            }
            out.push(None);
        } else if matches!(marker, b'`' | b'~') && count >= 3 {
            fence = Some((marker, count));
            out.push(None);
        } else {
            out.push(Some(line));
        }
    }
    out
}

fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    let rest = &line[hashes..];
    ((1..=6).contains(&hashes) && (rest.is_empty() || rest.starts_with(' '))).then_some(hashes)
}

/// 제목 줄이 `heading`과 같은 절의 본문. 같거나 얕은 다음 제목 앞에서 끝나고 더 깊은 소절은 절 안이다.
fn doc_section<'a, 'b>(
    lines: &'b [Option<&'a str>],
    heading: &str,
) -> Option<&'b [Option<&'a str>]> {
    let starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.is_some_and(|line| line.trim_end() == heading))
        .map(|(at, _)| at)
        .collect();
    assert!(
        starts.len() <= 1,
        "제목 줄 `{heading}` 이 둘 이상이다({}곳) — 어느 절의 표인지 정할 수 없다",
        starts.len()
    );
    let start = *starts.first()?;
    let level = heading_level(heading)
        .unwrap_or_else(|| panic!("가드의 분야 표에 적힌 `{heading}` 은 제목 줄이 아니다"));
    let rest = &lines[start + 1..];
    let end = rest
        .iter()
        .position(|line| line.and_then(heading_level).is_some_and(|n| n <= level))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// 펜스 밖에서 `|`로 시작하는 줄이 이어진 첫 묶음.
fn first_table<'a>(section: &[Option<&'a str>]) -> Vec<&'a str> {
    section
        .iter()
        .map(|line| line.map(str::trim).filter(|line| line.starts_with('|')))
        .skip_while(Option::is_none)
        .take_while(Option::is_some)
        .flatten()
        .collect()
}

/// markdown_tables_render_whole.rs의 `is_delimiter_row`와 같은 판정이다.
fn is_delimiter_row(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn spec_coord(spec: &str, mode: CoordMode, carried: &mut Option<String>, row: &str) -> Coord {
    if mode == CoordMode::FullPath || spec.contains("::") {
        let full = coord(spec, mode);
        if mode == CoordMode::LastTwo {
            *carried = full.split_once("::").map(|(ty, _)| ty.to_string());
        }
        return full;
    }
    // 같은 셀에서 생략한 타입은 앞 메서드의 타입을 이어받는다.
    let ty = carried
        .clone()
        .unwrap_or_else(|| panic!("`{spec}` 이 타입 없이 나왔는데 이어받을 것이 없다: `{row}`"));
    format!("{ty}::{spec}")
}

fn row_coords(row: &str, mode: CoordMode, out: &mut BTreeSet<Coord>) {
    let first_cell = row.trim_matches('|').split('|').next().unwrap_or_default();
    let mut carried: Option<String> = None;
    for span in first_cell.split('`').skip(1).step_by(2) {
        for spec in expand_braces(span) {
            out.insert(spec_coord(&spec, mode, &mut carried, row));
        }
    }
}

/// 지정된 절의 첫 표에서 첫 열을 읽는다. 절이 없으면 `None`이다.
/// 둘째 행이 구분 행일 때만 첫 행을 머리 행으로 보고 건너뛴다.
fn doc_coords(md: &str, heading: &str, mode: CoordMode) -> Option<BTreeSet<Coord>> {
    let lines = prose_lines(md);
    let rows = first_table(doc_section(&lines, heading)?);
    let skip = if rows.get(1).is_some_and(|row| is_delimiter_row(row)) {
        2
    } else {
        0
    };
    let mut out = BTreeSet::new();
    for row in &rows[skip..] {
        row_coords(row, mode, &mut out);
    }
    Some(out)
}

fn mismatches(
    field: &Field,
    doc: &DocTable,
    doc_set: &BTreeSet<Coord>,
    section_set: &BTreeSet<Coord>,
) -> Vec<String> {
    let name = field.name;
    let file = doc.file;
    let mut out = Vec::new();
    for item in section_set.difference(doc_set) {
        out.push(format!(
            "  분야 `{name}`: `{MANIFEST}` 에만 있다: `{item}` — `{file}` 의 문서 표가 부분 사본이다"
        ));
    }
    for item in doc_set.difference(section_set) {
        out.push(format!(
            "  분야 `{name}`: `{file}` 에만 있다: `{item}` — 차단되지 않는 함수를 차단된다고 적었다"
        ));
    }
    out
}

/// 한 분야의 구획을 그 분야의 문서 표와 대조한다. `md`는 문서 표가 정해진 분야의 문서 본문이다.
fn check_field(field: &Field, section: &Section, md: &str) -> Vec<String> {
    let name = field.name;
    if section.coords.len() < field.min_entries {
        return vec![format!(
            "  분야 `{name}`: `{MANIFEST}` 구획에서 고유 좌표 {}개만 읽었다(하한 {}). 하한을 낮추기 전에 목록과 판독을 확인한다.",
            section.coords.len(),
            field.min_entries
        )];
    }
    let Some(doc) = &field.doc else {
        if section.coords.is_empty() {
            return Vec::new();
        }
        return vec![format!(
            "  분야 `{name}`: 구획에 항목이 있는데 대조할 문서 표가 없다 — 이 분야의 문서 표를 정해 가드의 분야 표에 적어라"
        )];
    };
    match doc_coords(md, doc.heading, field.mode) {
        Some(doc_set) => mismatches(field, doc, &doc_set, &section.coords),
        None if section.coords.is_empty() => Vec::new(),
        None => vec![format!(
            "  분야 `{name}`: `{}` 에서 `{}` 절을 못 찾았다 — 제목이 바뀌었으면 가드의 분야 표를 고쳐라",
            doc.file, doc.heading
        )],
    }
}

/// 구획 읽기의 실패는 패닉이고 분야별 대조보다 먼저 난다. `docs`는 `fields`와 같은 순서의 문서 본문이다.
fn judge(toml: &str, fields: &[Field], docs: &[String]) -> Vec<String> {
    let body = array_body(toml);
    let sections = read_sections(&body, fields);
    let mut wrong: Vec<String> = line_total_problem(&sections, count_entry_lines(&body))
        .into_iter()
        .collect();
    for ((field, section), md) in fields.iter().zip(&sections).zip(docs) {
        wrong.extend(check_field(field, section, md));
    }
    wrong
}

#[test]
fn the_doc_table_lists_exactly_the_disallowed_methods() {
    let docs: Vec<String> = FIELDS
        .iter()
        .map(|field| {
            field
                .doc
                .as_ref()
                .map(|doc| read(doc.file))
                .unwrap_or_default()
        })
        .collect();
    let wrong = judge(&read(MANIFEST), FIELDS, &docs);
    assert!(
        wrong.is_empty(),
        "{MANIFEST}의 {ARRAY_KEY} 구획이 분야별 문서 표와 다르다. 목록을 바꿀 때 그 분야의 문서 표도 함께 갱신한다.\n{}",
        wrong.join("\n")
    );
}

mod disallowed_mutations {
    use super::*;

    const COLOR: Field = Field {
        name: "색",
        doc: Some(DocTable {
            file: "색.md",
            heading: "### 색 표",
        }),
        mode: CoordMode::LastTwo,
        min_entries: 0,
    };
    const PATHS: Field = Field {
        name: "경로",
        doc: Some(DocTable {
            file: "경로.md",
            heading: "## 경로 표",
        }),
        mode: CoordMode::FullPath,
        min_entries: 0,
    };
    const TIME: Field = Field {
        name: "시간",
        doc: None,
        mode: CoordMode::FullPath,
        min_entries: 0,
    };
    const TIME_WITH_DOC: Field = Field {
        name: "시간",
        doc: Some(DocTable {
            file: "시간.md",
            heading: "## 시간 표",
        }),
        mode: CoordMode::FullPath,
        min_entries: 0,
    };

    const COLOR_MD: &str =
        "### 색 표\n\n| 차단 함수 | 대체 |\n|---|---|\n| `Color32::from_rgb` | x |\n";
    const PATHS_MD: &str =
        "## 경로 표\n\n| 금지 함수 | 대체 |\n|---|---|\n| `std::env::current_dir` | x |\n";

    fn text(lines: &[&str]) -> String {
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }

    fn set(items: &[&str]) -> BTreeSet<Coord> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn color() -> (&'static Field, &'static DocTable) {
        let field = FIELDS
            .iter()
            .find(|field| field.name == "색")
            .expect("분야 표에 색이 없다");
        (field, field.doc.as_ref().expect("색 분야의 문서 표가 없다"))
    }

    fn real_sections() -> Vec<Section> {
        read_sections(&array_body(&read(MANIFEST)), FIELDS)
    }

    /// 색 분야의 (문서 표 집합, 구획 집합).
    fn real() -> (BTreeSet<Coord>, BTreeSet<Coord>) {
        let (field, doc) = color();
        let at = FIELDS
            .iter()
            .position(|other| other.name == field.name)
            .expect("분야 표에 색이 없다");
        let doc_set =
            doc_coords(&read(doc.file), doc.heading, field.mode).expect("색 분야의 문서 절이 없다");
        (doc_set, real_sections()[at].coords.clone())
    }

    fn real_mismatches(doc_set: &BTreeSet<Coord>, section_set: &BTreeSet<Coord>) -> Vec<String> {
        let (field, doc) = color();
        mismatches(field, doc, doc_set, section_set)
    }

    #[test]
    fn the_real_pair_agrees() {
        let (doc, manifest) = real();
        assert_eq!(real_mismatches(&doc, &manifest), Vec::<String>::new());
    }

    #[test]
    fn a_new_disallowed_method_missing_from_the_doc_is_caught() {
        let (doc, mut manifest) = real();
        manifest.insert("Color32::from_additive".into());
        let found = real_mismatches(&doc, &manifest);
        assert_eq!(
            found.len(),
            1,
            "매니페스트에 추가한 메서드를 검출하지 못했다: {found:?}"
        );
        assert!(found[0].contains("부분 사본"), "{found:?}");
    }

    #[test]
    fn a_row_deleted_from_the_doc_is_caught() {
        let (mut doc, manifest) = real();
        let key = doc.iter().next().expect("문서 표가 비었다").clone();
        doc.remove(&key);
        let found = real_mismatches(&doc, &manifest);
        assert_eq!(
            found.len(),
            1,
            "문서에서 빠진 메서드를 검출하지 못했다: {found:?}"
        );
    }

    #[test]
    fn a_doc_only_entry_is_caught() {
        let (mut doc, manifest) = real();
        doc.insert("Color32::from_nothing".into());
        let found = real_mismatches(&doc, &manifest);
        assert_eq!(
            found.len(),
            1,
            "문서에만 추가된 메서드를 검출하지 못했다: {found:?}"
        );
        assert!(found[0].contains("차단되지 않는"), "{found:?}");
    }

    #[test]
    fn the_method_name_alone_would_fold_six_into_five() {
        let (_, manifest) = real();
        let names: BTreeSet<&str> = manifest
            .iter()
            .filter_map(|item| item.rsplit("::").next())
            .collect();
        assert!(
            names.len() < manifest.len(),
            "메서드 이름만으로도 중복이 없다. 타입을 함께 비교해야 한다는 테스트 전제를 확인한다."
        );
    }

    #[test]
    fn the_real_manifest_has_every_field_marker_and_the_color_floor() {
        let names: Vec<&str> = FIELDS.iter().map(|field| field.name).collect();
        assert_eq!(names, ["색", "시스템 대화상자", "경로", "시간"]);
        let sections = real_sections();
        assert!(sections.iter().all(|section| section.seen));
        assert!(
            sections[0].coords.len() >= 4,
            "색 구획에서 {}개만 읽었다",
            sections[0].coords.len()
        );
    }

    // 파서 오류별 합성 입력에서 원인을 구별하는 진단 부분을 확인한다.

    #[test]
    #[should_panic(expected = "배열을 못 찾았다")]
    fn a_missing_array_says_the_key_moved() {
        array_body("[lints]\n");
    }

    #[test]
    #[should_panic(expected = "배열이 안 닫혔다")]
    fn an_unclosed_array_says_so() {
        array_body("disallowed-methods = [\n    # 분야: 색\n    { path = \"A::b\" },");
    }

    #[test]
    #[should_panic(expected = "로 시작해야 한다")]
    fn an_entry_without_a_path_key_is_not_silently_skipped() {
        let body =
            array_body("disallowed-methods = [\n    # 분야: 색\n    { paff = \"A::b\" },\n]\n");
        read_sections(&body, &[COLOR]);
    }

    #[test]
    #[should_panic(expected = "` 가 안 닫혔다")]
    fn an_unterminated_path_string_says_so() {
        let body =
            array_body("disallowed-methods = [\n    # 분야: 색\n    { path = \"A::b },\n]\n");
        read_sections(&body, &[COLOR]);
    }

    #[test]
    #[should_panic(expected = "`::` 가 없다")]
    fn a_path_without_a_type_segment_says_so() {
        coord("from_rgb", CoordMode::LastTwo);
    }

    #[test]
    #[should_panic(expected = "중괄호가 안 닫혔다")]
    fn an_unclosed_brace_shorthand_says_so() {
        expand_braces("A::from_rgba_{unmultiplied");
    }

    #[test]
    fn a_missing_doc_section_says_the_heading_moved() {
        let sections = read_sections(
            &["# 분야: 색", r#"{ path = "A::b", reason = "r" },"#],
            &[COLOR],
        );
        let found = check_field(&COLOR, &sections[0], "## 다른 절\n\n| 차단 함수 | 대체 |\n");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("절을 못 찾았다"), "{found:?}");
    }

    #[test]
    fn braces_expand() {
        assert_eq!(
            expand_braces("egui::Color32::from_rgba_{unmultiplied,premultiplied}"),
            vec![
                "egui::Color32::from_rgba_unmultiplied".to_string(),
                "egui::Color32::from_rgba_premultiplied".to_string(),
            ]
        );
        assert_eq!(expand_braces("A::b"), vec!["A::b".to_string()]);
    }

    #[test]
    fn the_doc_reader_carries_the_type_across_a_slash() {
        let md = "## 색 생성 정책\n\n### clippy 강제 — disallowed-methods\n\n| 차단 함수 | 대체 |\n|---|---|\n\
                  | `HexColor::from_rgb` / `from_rgba` | x |\n\n### 다음\n";
        let got = doc_coords(
            md,
            "### clippy 강제 — disallowed-methods",
            CoordMode::LastTwo,
        )
        .expect("절이 있다");
        assert!(got.contains("HexColor::from_rgba"), "{got:?}");
    }

    #[test]
    #[should_panic(expected = "이어받을 것이 없다")]
    fn a_bare_method_with_no_type_to_carry_is_not_silently_skipped() {
        let md = "## 색 생성 정책\n\n### clippy 강제 — disallowed-methods\n\n| 차단 함수 | 대체 |\n|---|---|\n\
                  | `from_rgba` | x |\n\n### 다음\n";
        doc_coords(
            md,
            "### clippy 강제 — disallowed-methods",
            CoordMode::LastTwo,
        );
    }

    // 구획 읽기.

    #[test]
    #[should_panic(expected = "구획 표지 앞에 항목이 있다")]
    fn an_entry_before_any_marker_has_no_field() {
        read_sections(
            &[r#"{ path = "A::b", reason = "r" },"#, "# 분야: 색"],
            &[COLOR],
        );
    }

    #[test]
    #[should_panic(expected = "모르는 분야 `글꼴`")]
    fn a_marker_with_an_unknown_field_name_fails() {
        read_sections(&["# 분야: 색", "# 분야: 글꼴"], &[COLOR]);
    }

    #[test]
    #[should_panic(expected = "분야 `색` 의 구획 표지가 두 번")]
    fn the_same_marker_twice_fails() {
        read_sections(&["# 분야: 색", "", "# 분야: 색"], &[COLOR]);
    }

    #[test]
    #[should_panic(expected = "분야 `시간` 의 구획 표지가 없다")]
    fn a_field_without_its_marker_fails() {
        read_sections(&["# 분야: 색", "", "# 분야: 경로"], &[COLOR, PATHS, TIME]);
    }

    #[test]
    #[should_panic(expected = "분야 `경로` 의 구획 표지가 없다")]
    fn a_comment_that_only_looks_like_a_marker_is_not_one() {
        let toml = text(&[
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    { path = "egui::Color32::from_rgb", reason = "r" },"#,
            "",
            "    # 분야 경로",
            r#"    { path = "std::env::current_dir", reason = "r" },"#,
            "",
            "    # 분야: 시간",
            "]",
        ]);
        judge(
            &toml,
            &[COLOR, PATHS, TIME],
            &[COLOR_MD.to_string(), PATHS_MD.to_string(), String::new()],
        );
    }

    #[test]
    #[should_panic(expected = "로 시작해야 한다")]
    fn a_reason_first_entry_is_refused_even_when_the_reason_quotes_a_path() {
        read_sections(
            &[
                "# 분야: 색",
                r#"{ reason = "예: path = \"X::y\" 꼴로 적는다", path = "A::b" },"#,
            ],
            &[COLOR],
        );
    }

    #[test]
    #[should_panic(expected = "로 시작해야 한다")]
    fn an_entry_whose_only_path_is_inside_the_reason_is_refused() {
        read_sections(
            &[
                "# 분야: 색",
                r#"{ reason = "예: path = \"X::y\" 꼴로 적는다" },"#,
            ],
            &[COLOR],
        );
    }

    #[test]
    #[should_panic(expected = "한 줄에 하나만 적는다")]
    fn a_second_entry_on_the_same_line_is_not_silently_dropped() {
        let toml = text(&[
            "disallowed-methods = [",
            "    # 분야: 경로",
            r#"    { path = "std::env::current_dir" }, { path = "std::env::home_dir" },"#,
            "]",
        ]);
        judge(&toml, &[PATHS], &[PATHS_MD.to_string()]);
    }

    #[test]
    #[should_panic(expected = "한 줄에 하나만 적는다")]
    fn a_second_entry_after_a_reason_that_holds_a_brace_is_refused() {
        read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "} 와 \" 를 담는다" }, { path = "std::env::home_dir" },"#,
            ],
            &[PATHS],
        );
    }

    #[test]
    #[should_panic(expected = "그 줄에서 안 닫혔다")]
    fn an_entry_that_does_not_close_on_its_line_is_refused() {
        read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir","#,
                r#"  reason = "r" },"#,
            ],
            &[PATHS],
        );
    }

    #[test]
    fn braces_inside_strings_and_a_trailing_comment_do_not_make_a_second_entry() {
        let sections = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "예: }, { path = \"X::in_reason\" }" }, # 예: { path = "X::in_comment" }"#,
                r#"{ path = "std::env::home_dir", reason = 'literal \' } # 쉼표 없는 끝 항목"#,
                r#"{ path = "std::env::temp_dir", extra = { nested = "}" } },"#,
            ],
            &[PATHS],
        );
        assert_eq!(sections[0].entry_lines, 3);
        assert_eq!(
            sections[0].coords,
            set(&[
                "std::env::current_dir",
                "std::env::home_dir",
                "std::env::temp_dir"
            ])
        );
    }

    #[test]
    fn path_examples_in_comments_and_reasons_are_not_entries() {
        let toml = text(&[
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    # 예: { path = "X::in_comment", reason = "r" },"#,
            r#"    { path = "egui::Color32::from_rgb", reason = "예: path = \"X::in_reason\"" },"#,
            r#"    { path = "egui::Color32::from_gray", reason = "r" },"#,
            "",
            "    # 분야: 경로",
            r#"    { path = "std::env::current_dir", reason = "r" },"#,
            "]",
        ]);
        let body = array_body(&toml);
        let sections = read_sections(&body, &[COLOR, PATHS]);
        assert_eq!(count_entry_lines(&body), 3);
        assert_eq!(
            line_total_problem(&sections, count_entry_lines(&body)),
            None
        );
        assert_eq!(
            sections[0].coords,
            set(&["Color32::from_rgb", "Color32::from_gray"])
        );
        assert_eq!(sections[1].coords, set(&["std::env::current_dir"]));
    }

    #[test]
    fn an_entry_line_the_section_reader_dropped_is_caught_by_the_independent_count() {
        let body = [
            "# 분야: 색",
            r#"{ path = "egui::Color32::from_rgb", reason = "r" },"#,
            r#"{ path = "egui::Color32::from_gray", reason = "r" },"#,
        ];
        let mut sections = read_sections(&body, &[COLOR]);
        assert_eq!(
            line_total_problem(&sections, count_entry_lines(&body)),
            None
        );
        sections[0].entry_lines -= 1;
        let found = line_total_problem(&sections, count_entry_lines(&body));
        assert!(
            found.as_deref().is_some_and(|line| line.contains("흘렸다")),
            "{found:?}"
        );
    }

    #[test]
    fn only_the_real_array_is_read_when_the_head_comment_shows_an_example() {
        let toml = text(&[
            "# 예: disallowed-methods = [",
            "# disallowed-methods = [",
            r#"#     { path = "X::in_comment", reason = "r" },"#,
            "# ]",
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    { path = "egui::Color32::from_rgb", reason = "r" },"#,
            "]",
            "other-key = [",
            r#"    { path = "X::after_array" },"#,
            "]",
        ]);
        let body = array_body(&toml);
        let sections = read_sections(&body, &[COLOR]);
        assert_eq!(count_entry_lines(&body), 1);
        assert_eq!(sections[0].entry_lines, 1);
        assert_eq!(sections[0].coords, set(&["Color32::from_rgb"]));
    }

    #[test]
    #[should_panic(expected = "배열을 못 찾았다")]
    fn an_example_in_the_head_comment_is_not_the_array() {
        array_body(&text(&[
            "# 예: disallowed-methods = [",
            "# disallowed-methods = [",
            r#"#     { path = "X::in_comment", reason = "r" },"#,
            "# ]",
        ]));
    }

    // 분야별 대조.

    #[test]
    fn an_empty_section_with_no_doc_section_is_an_empty_table() {
        let md = "## 다른 절\n\n본문\n";
        let empty = read_sections(&["# 분야: 경로"], &[PATHS]);
        assert_eq!(check_field(&PATHS, &empty[0], md), Vec::<String>::new());

        let one = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
            ],
            &[PATHS],
        );
        let found = check_field(&PATHS, &one[0], md);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("절을 못 찾았다"), "{found:?}");
    }

    #[test]
    fn an_entry_in_a_field_without_a_doc_table_fails() {
        let sections = read_sections(
            &[
                "# 분야: 시간",
                r#"{ path = "std::time::Instant::now", reason = "r" },"#,
            ],
            &[TIME],
        );
        let found = check_field(&TIME, &sections[0], "");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("분야 `시간`"), "{found:?}");
        assert!(found[0].contains("문서 표를 정해"), "{found:?}");
    }

    #[test]
    fn an_entry_added_to_one_field_only_breaks_that_field() {
        let docs = [COLOR_MD.to_string(), PATHS_MD.to_string()];
        let before = text(&[
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    { path = "egui::Color32::from_rgb", reason = "r" },"#,
            "",
            "    # 분야: 경로",
            r#"    { path = "std::env::current_dir", reason = "r" },"#,
            "]",
        ]);
        assert_eq!(judge(&before, &[COLOR, PATHS], &docs), Vec::<String>::new());

        let after = text(&[
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    { path = "egui::Color32::from_rgb", reason = "r" },"#,
            "",
            "    # 분야: 경로",
            r#"    { path = "std::env::current_dir", reason = "r" },"#,
            r#"    { path = "std::env::home_dir", reason = "r" },"#,
            "]",
        ]);
        let found = judge(&after, &[COLOR, PATHS], &docs);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("분야 `경로`"), "{found:?}");
        assert!(found[0].contains("`std::env::home_dir`"), "{found:?}");
        assert!(found[0].contains("부분 사본"), "{found:?}");
    }

    #[test]
    fn an_entry_written_under_the_wrong_marker_breaks_the_field_it_sits_in() {
        let toml = text(&[
            "disallowed-methods = [",
            "    # 분야: 색",
            r#"    { path = "egui::Color32::from_rgb", reason = "r" },"#,
            r#"    { path = "std::env::home_dir", reason = "r" },"#,
            "",
            "    # 분야: 경로",
            r#"    { path = "std::env::current_dir", reason = "r" },"#,
            "]",
        ]);
        let found = judge(
            &toml,
            &[COLOR, PATHS],
            &[COLOR_MD.to_string(), PATHS_MD.to_string()],
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("분야 `색`"), "{found:?}");
        assert!(found[0].contains("`env::home_dir`"), "{found:?}");
        assert!(found[0].contains("부분 사본"), "{found:?}");
    }

    #[test]
    fn a_row_deleted_from_a_full_path_doc_table_is_caught() {
        let sections = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
                r#"{ path = "std::env::home_dir", reason = "r" },"#,
            ],
            &[PATHS],
        );
        let found = check_field(&PATHS, &sections[0], PATHS_MD);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`std::env::home_dir`"), "{found:?}");
        assert!(found[0].contains("부분 사본"), "{found:?}");
    }

    #[test]
    fn full_paths_tell_apart_what_the_last_two_segments_fold() {
        const TIME_LAST_TWO: Field = Field {
            name: "시간",
            doc: Some(DocTable {
                file: "시간.md",
                heading: "## 시간 표",
            }),
            mode: CoordMode::LastTwo,
            min_entries: 0,
        };
        let body = [
            "# 분야: 시간",
            r#"{ path = "std::time::Instant::now", reason = "r" },"#,
        ];
        let md =
            "## 시간 표\n\n| 금지 함수 | 대체 |\n|---|---|\n| `tokio::time::Instant::now` | x |\n";

        let full = read_sections(&body, &[TIME_WITH_DOC]);
        let found = check_field(&TIME_WITH_DOC, &full[0], md);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("`std::time::Instant::now`") && found[0].contains("부분 사본"));
        assert!(
            found[1].contains("`tokio::time::Instant::now`") && found[1].contains("차단되지 않는")
        );

        let folded = read_sections(&body, &[TIME_LAST_TWO]);
        assert_eq!(
            check_field(&TIME_LAST_TWO, &folded[0], md),
            Vec::<String>::new()
        );

        let short = "## 시간 표\n\n| 금지 함수 | 대체 |\n|---|---|\n| `Instant::now` | x |\n";
        assert_eq!(check_field(&TIME_WITH_DOC, &full[0], short).len(), 2);
    }

    #[test]
    #[should_panic(expected = "전체 경로 방식은 타입을 이어받지 않는다")]
    fn a_full_path_doc_cell_without_a_path_separator_fails() {
        let md = "## 경로 표\n\n| 금지 함수 | 대체 |\n|---|---|\n| `std::env::current_dir` / `home_dir` | x |\n";
        doc_coords(md, "## 경로 표", CoordMode::FullPath);
    }

    #[test]
    fn matching_full_path_entries_pass() {
        let paths = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
                r#"{ path = "std::env::home_dir", reason = "r" },"#,
            ],
            &[PATHS],
        );
        let paths_md = "## 경로 표\n\n| 금지 함수 | 대체 |\n|---|---|\n\
                        | `std::env::current_dir` | x |\n| `std::env::home_dir` | y |\n";
        assert_eq!(
            check_field(&PATHS, &paths[0], paths_md),
            Vec::<String>::new()
        );
        let braces = "## 경로 표\n\n| 금지 함수 | 대체 |\n|---|---|\n| `std::env::{current_dir, home_dir}` | x |\n";
        assert_eq!(check_field(&PATHS, &paths[0], braces), Vec::<String>::new());

        let time = read_sections(
            &[
                "# 분야: 시간",
                r#"{ path = "std::time::Instant::now", reason = "r" },"#,
                r#"{ path = "std::time::SystemTime::now", reason = "r" },"#,
            ],
            &[TIME_WITH_DOC],
        );
        let time_md = "## 시간 표\n\n| 금지 함수 | 대체 |\n|---|---|\n\
                       | `std::time::Instant::now` | x |\n| `std::time::SystemTime::now` | y |\n";
        assert_eq!(time[0].coords.len(), 2);
        assert_eq!(
            check_field(&TIME_WITH_DOC, &time[0], time_md),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_repeated_entry_line_does_not_fill_the_floor() {
        const FLOORED: Field = Field {
            name: "색",
            doc: Some(DocTable {
                file: "색.md",
                heading: "### 색 표",
            }),
            mode: CoordMode::LastTwo,
            min_entries: 4,
        };
        let line = r#"{ path = "egui::Color32::from_rgb", reason = "r" },"#;
        let sections = read_sections(&["# 분야: 색", line, line, line, line], &[FLOORED]);
        assert_eq!(sections[0].entry_lines, 4);
        let found = check_field(&FLOORED, &sections[0], COLOR_MD);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("하한 4"), "{found:?}");
    }

    #[test]
    fn a_doc_table_below_the_floor_names_the_missing_rows() {
        const FLOORED: Field = Field {
            name: "경로",
            doc: Some(DocTable {
                file: "경로.md",
                heading: "## 경로 표",
            }),
            mode: CoordMode::FullPath,
            min_entries: 2,
        };
        let two = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
                r#"{ path = "std::env::home_dir", reason = "r" },"#,
            ],
            &[FLOORED],
        );
        let found = check_field(&FLOORED, &two[0], PATHS_MD);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`std::env::home_dir`"), "{found:?}");
        assert!(found[0].contains("부분 사본"), "{found:?}");
        assert!(!found[0].contains("하한"), "{found:?}");

        let one = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
            ],
            &[FLOORED],
        );
        let found = check_field(&FLOORED, &one[0], PATHS_MD);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("하한 2"), "{found:?}");
    }

    // 문서 절과 표.

    #[test]
    fn a_heading_that_only_starts_with_the_field_heading_is_another_section() {
        let md =
            "## 경로 표 예시\n\n| 금지 함수 | 대체 |\n|---|---|\n| `std::env::current_dir` | x |\n";
        assert_eq!(doc_coords(md, "## 경로 표", CoordMode::FullPath), None);
        let sections = read_sections(
            &[
                "# 분야: 경로",
                r#"{ path = "std::env::current_dir", reason = "r" },"#,
            ],
            &[PATHS],
        );
        let found = check_field(&PATHS, &sections[0], md);
        assert!(found[0].contains("절을 못 찾았다"), "{found:?}");
    }

    #[test]
    #[should_panic(expected = "둘 이상이다")]
    fn two_sections_with_the_field_heading_fail() {
        let md = text(&[
            "## 경로 표",
            "",
            "| `std::env::current_dir` | x |",
            "",
            "## 경로 표",
            "",
            "| `std::env::home_dir` | x |",
        ]);
        doc_coords(&md, "## 경로 표", CoordMode::FullPath);
    }

    #[test]
    fn a_table_under_a_deeper_heading_belongs_to_the_section() {
        let md = text(&[
            "## 경로 표",
            "",
            "설명",
            "",
            "### 목록",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `std::env::current_dir` | x |",
            "",
            "## 다음 절",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `std::env::home_dir` | x |",
        ]);
        assert_eq!(
            doc_coords(&md, "## 경로 표", CoordMode::FullPath),
            Some(set(&["std::env::current_dir"]))
        );
        // 표가 없는 절은 다음 절의 표를 읽지 않는다.
        let no_table = text(&[
            "## 경로 표",
            "",
            "## 다음 절",
            "",
            "| `std::env::home_dir` | x |",
        ]);
        assert_eq!(
            doc_coords(&no_table, "## 경로 표", CoordMode::FullPath),
            Some(BTreeSet::new())
        );
    }

    #[test]
    fn a_header_row_with_another_column_name_is_not_an_entry() {
        let md = text(&[
            "## 경로 표",
            "",
            "| 함수(`모듈::이름` 꼴) | 대체 |",
            "|---|---|",
            "| `std::env::current_dir` | x |",
        ]);
        assert_eq!(
            doc_coords(&md, "## 경로 표", CoordMode::FullPath),
            Some(set(&["std::env::current_dir"]))
        );
    }

    #[test]
    fn a_table_without_a_delimiter_row_has_no_header() {
        let md = text(&[
            "## 경로 표",
            "",
            "| `std::env::current_dir` | x |",
            "| `std::env::home_dir` | y |",
        ]);
        assert_eq!(
            doc_coords(&md, "## 경로 표", CoordMode::FullPath),
            Some(set(&["std::env::current_dir", "std::env::home_dir"]))
        );
    }

    #[test]
    fn a_delimiter_row_with_alignment_marks_is_still_a_delimiter() {
        for delimiter in ["|:---|---|", "| :---: | :---: |", "|---:|---:|"] {
            let md = text(&[
                "## 경로 표",
                "",
                "| 함수(`모듈::이름` 꼴) | 대체 |",
                delimiter,
                "| `std::env::current_dir` | x |",
            ]);
            assert_eq!(
                doc_coords(&md, "## 경로 표", CoordMode::FullPath),
                Some(set(&["std::env::current_dir"])),
                "구분 행 `{delimiter}`"
            );
        }
    }

    #[test]
    fn a_heading_and_table_inside_a_fence_are_not_the_section() {
        let fenced = [
            "```markdown",
            "## 경로 표",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `X::example` | x |",
            "```",
            "",
        ];
        let real = [
            "## 경로 표",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `std::env::current_dir` | x |",
        ];
        let both = text(&[fenced.as_slice(), real.as_slice()].concat());
        assert_eq!(
            doc_coords(&both, "## 경로 표", CoordMode::FullPath),
            Some(set(&["std::env::current_dir"]))
        );
        assert_eq!(
            doc_coords(&text(&fenced), "## 경로 표", CoordMode::FullPath),
            None
        );
    }

    #[test]
    fn a_fence_inside_the_section_neither_ends_it_nor_supplies_the_table() {
        let md = text(&[
            "## 경로 표",
            "",
            "표는 아래 꼴로 적는다.",
            "",
            "```markdown",
            "## 다른 절",
            "# 더 얕은 절",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `X::example` | x |",
            "```",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `std::env::current_dir` | x |",
        ]);
        assert_eq!(
            doc_coords(&md, "## 경로 표", CoordMode::FullPath),
            Some(set(&["std::env::current_dir"]))
        );
    }

    #[test]
    fn a_shorter_or_different_fence_line_does_not_close_a_fence() {
        let real = [
            "## 경로 표",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `std::env::current_dir` | x |",
        ];
        let backticks = [
            "````markdown",
            "```",
            "## 경로 표",
            "",
            "| 금지 함수 | 대체 |",
            "|---|---|",
            "| `X::in_four_backticks` | x |",
            "```",
            "````",
            "",
        ];
        let tildes = [
            "~~~",
            "```",
            "## 경로 표",
            "",
            "| `X::in_tildes` | x |",
            "```",
            "~~~",
            "",
        ];
        for fenced in [backticks.as_slice(), tildes.as_slice()] {
            let md = text(&[fenced, real.as_slice()].concat());
            assert_eq!(
                doc_coords(&md, "## 경로 표", CoordMode::FullPath),
                Some(set(&["std::env::current_dir"]))
            );
        }
    }
}
