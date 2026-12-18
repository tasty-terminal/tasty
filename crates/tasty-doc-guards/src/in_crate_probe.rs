//! 크레이트 안 실제 모듈 위치에 시험 코드를 잠시 붙여 `cargo check` 결과를 보는 프로브(in-crate probe).
//!
//! `compile_fail` doc-test는 크레이트 밖에서 컴파일하므로 `pub(crate)`·형제 모듈 가시성처럼 크레이트 안 위치에
//! 달린 규칙을 재지 못한다(밖에서는 늘 보이지 않아 실패하므로 거짓 통과가 된다). 프로브는 대상 파일 끝에 코드를
//! 붙여 그 모듈과 같은 권한으로 컴파일하고, 실패가 기대한 오류 코드·메시지로 그 붙인 줄 안에서 났는지 본다.
//! 같은 모양의 통과 프로브를 함께 두어 실패가 기대한 이유 때문임을 대조한다.
//!
//! 프로브 파일(`*.probe`)은 머리 줄 `//@ 키: 값`과 본문으로 이뤄진다.
//! - `why`: 무엇을 재는지(필수).
//! - `target`: 본문을 붙일 파일, 저장소 상대 경로(필수).
//! - `package`: `cargo check -p`에 줄 패키지(필수).
//! - `expect`: `pass` 또는 `fail <코드|코드…>`·`fail msg=<조각>`·`fail <코드> msg=<조각>`(필수).
//! - `also`: 실패 프로브에서 함께 나도 되는 오류 코드(쉼표로 나눔, 선택).
//! - `needs`: 있어야 하는 파일(쉼표로 나눔, 선택). 없으면 실행하지 않고 NOT_RUN으로 보고한다.
//! - `args`: `cargo check`에 더할 인자(공백으로 나눔, 선택. 없으면 `--lib`).
//!
//! 실행은 `in-crate-probe` 바이너리가 한다(파일 쓰기·복원·cargo 실행). 이 모듈은 순수 판정만 한다.

use std::fmt;

/// 머리 줄 앞머리.
pub const HEAD: &str = "//@ ";
/// 붙인 본문을 감싸는 표지. 대상 파일에 이미 있으면 앞 실행이 복원하지 못한 것이다.
pub const MARKER: &str = "// in-crate-probe:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    Pass,
    Fail {
        /// 기대 코드(하나라도 맞으면 된다). 비면 코드를 보지 않는다.
        codes: Vec<String>,
        /// 메시지에 들어야 할 조각.
        message: Option<String>,
    },
}

impl fmt::Display for Expect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expect::Pass => write!(f, "pass"),
            Expect::Fail { codes, message } => {
                write!(f, "fail")?;
                if !codes.is_empty() {
                    write!(f, " {}", codes.join("|"))?;
                }
                if let Some(m) = message {
                    write!(f, " msg={m}")?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub name: String,
    pub why: String,
    pub target: String,
    pub package: String,
    pub expect: Expect,
    pub also: Vec<String>,
    pub needs: Vec<String>,
    pub args: Vec<String>,
    pub body: String,
}

fn split_list(v: &str, sep: char) -> Vec<String> {
    v.split(sep)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn parse_expect(v: &str) -> Result<Expect, String> {
    let v = v.trim();
    if v == "pass" {
        return Ok(Expect::Pass);
    }
    let Some(rest) = v.strip_prefix("fail") else {
        return Err(format!("expect는 pass나 fail로 시작한다: `{v}`"));
    };
    let (code_part, message) = match rest.find("msg=") {
        Some(at) => (
            &rest[..at],
            Some(rest[at + 4..].trim().to_string()).filter(|m| !m.is_empty()),
        ),
        None => (rest, None),
    };
    let codes = split_list(code_part, '|');
    if let Some(bad) = codes.iter().find(|c| !is_code(c)) {
        return Err(format!("오류 코드 모양이 아니다: `{bad}`"));
    }
    if codes.is_empty() && message.is_none() {
        return Err("fail에는 코드나 msg=가 있어야 한다".into());
    }
    Ok(Expect::Fail { codes, message })
}

fn is_code(c: &str) -> bool {
    c.len() == 5 && c.starts_with('E') && c[1..].chars().all(|d| d.is_ascii_digit())
}

/// 프로브 파일 하나를 읽는다. `name`은 파일 이름(확장자 뺌).
pub fn parse(name: &str, text: &str) -> Result<Probe, String> {
    let mut probe = Probe {
        name: name.to_string(),
        why: String::new(),
        target: String::new(),
        package: String::new(),
        expect: Expect::Pass,
        also: Vec::new(),
        needs: Vec::new(),
        args: vec!["--lib".to_string()],
        body: String::new(),
    };
    let mut expect = None;
    let mut body = Vec::new();
    let mut in_head = true;
    for line in text.lines() {
        let head = line.strip_prefix(HEAD).filter(|_| in_head);
        let Some(head) = head else {
            in_head = false;
            body.push(line);
            continue;
        };
        let (key, value) = head
            .split_once(':')
            .ok_or_else(|| format!("{name}: 머리 줄에 `키:`가 없다: `{line}`"))?;
        let value = value.trim();
        match key.trim() {
            "why" => probe.why = value.to_string(),
            "target" => probe.target = value.to_string(),
            "package" => probe.package = value.to_string(),
            "expect" => expect = Some(parse_expect(value).map_err(|e| format!("{name}: {e}"))?),
            "also" => probe.also = split_list(value, ','),
            "needs" => probe.needs = split_list(value, ','),
            "args" => probe.args = value.split_whitespace().map(String::from).collect(),
            other => return Err(format!("{name}: 모르는 머리 키 `{other}`")),
        }
    }
    for (key, value) in [
        ("why", &probe.why),
        ("target", &probe.target),
        ("package", &probe.package),
    ] {
        if value.is_empty() {
            return Err(format!("{name}: `{key}`가 없다"));
        }
    }
    probe.expect = expect.ok_or_else(|| format!("{name}: `expect`가 없다"))?;
    if let Some(bad) = probe.also.iter().find(|c| !is_code(c)) {
        return Err(format!("{name}: also의 오류 코드 모양이 아니다: `{bad}`"));
    }
    probe.body = body.join("\n").trim().to_string();
    if probe.body.is_empty() {
        return Err(format!("{name}: 본문이 없다"));
    }
    if probe.body.contains(MARKER) {
        return Err(format!("{name}: 본문에 표지 `{MARKER}`를 쓰지 않는다"));
    }
    Ok(probe)
}

/// 대상 원문 끝에 본문을 붙인 결과와 본문이 차지하는 줄 범위(1부터, 양끝 포함).
pub fn splice(original: &str, probe: &Probe) -> (String, (usize, usize)) {
    let mut out = original.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("{MARKER} {} begin\n", probe.name));
    let first = out.lines().count() + 1;
    out.push_str(&probe.body);
    out.push('\n');
    let last = out.lines().count();
    out.push_str(&format!("{MARKER} {} end\n", probe.name));
    (out, (first, last))
}

/// `cargo --message-format=short`의 오류 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diag {
    /// (파일, 줄). 위치 없는 오류는 None.
    pub at: Option<(String, usize)>,
    pub code: Option<String>,
    pub message: String,
}

/// 짧은 형식 출력에서 오류만 읽는다. 요약 줄(`could not compile`, `aborting due to`)은 뺀다.
pub fn parse_diags(output: &str) -> Vec<Diag> {
    output.lines().filter_map(parse_diag_line).collect()
}

fn parse_diag_line(line: &str) -> Option<Diag> {
    let line = line.trim_end();
    let (loc, rest) = match line.find(": error") {
        Some(at) => (Some(&line[..at]), &line[at + 2..]),
        None if line.starts_with("error") => (None, line),
        None => return None,
    };
    let rest = rest.strip_prefix("error")?;
    let (code, rest) = match rest.strip_prefix('[') {
        Some(r) => {
            let close = r.find(']')?;
            (Some(r[..close].to_string()), &r[close + 1..])
        }
        None => (None, rest),
    };
    let message = rest.strip_prefix(':')?.trim().to_string();
    if loc.is_none()
        && (message.starts_with("could not compile") || message.starts_with("aborting due to"))
    {
        return None;
    }
    let at = loc.and_then(|loc| {
        let mut parts = loc.rsplitn(3, ':');
        let _col = parts.next()?;
        let line_no = parts.next()?.parse().ok()?;
        let file = parts.next()?.trim_start_matches("./").replace('\\', "/");
        Some((file, line_no))
    });
    Some(Diag { at, code, message })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    /// 실패를 기대했는데 컴파일됐다.
    UnexpectedPass,
    /// 통과를 기대했는데 실패했다.
    UnexpectedFail(String),
    /// 붙인 줄 안에서 실패했지만 기대한 코드·메시지가 아니다.
    WrongError(String),
    /// 붙인 줄 밖에서 오류가 났다(대상이나 기준 빌드가 깨졌다).
    Outside(String),
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::UnexpectedPass => "UNEXPECTED_PASS",
            Verdict::UnexpectedFail(_) => "UNEXPECTED_FAIL",
            Verdict::WrongError(_) => "WRONG_ERROR",
            Verdict::Outside(_) => "OUTSIDE_ERROR",
        }
    }
}

fn show(d: &Diag) -> String {
    let at =
        d.at.as_ref()
            .map_or("(위치 없음)".to_string(), |(f, l)| format!("{f}:{l}"));
    format!("{at} [{}] {}", d.code.as_deref().unwrap_or("-"), d.message)
}

fn matches_expect(d: &Diag, codes: &[String], message: &Option<String>) -> bool {
    let code_ok = codes.is_empty() || d.code.as_ref().is_some_and(|c| codes.contains(c));
    let msg_ok = message
        .as_ref()
        .is_none_or(|m| d.message.contains(m.as_str()));
    code_ok && msg_ok
}

/// cargo 종료 코드와 진단으로 판정한다. `range`는 `splice`가 준 줄 범위다.
pub fn judge(probe: &Probe, range: (usize, usize), success: bool, diags: &[Diag]) -> Verdict {
    let inside = |d: &Diag| {
        d.at.as_ref()
            .is_some_and(|(f, l)| *f == probe.target && range.0 <= *l && *l <= range.1)
    };
    let outside: Vec<String> = diags.iter().filter(|d| !inside(d)).map(show).collect();
    if !outside.is_empty() {
        return Verdict::Outside(outside.join("; "));
    }
    match &probe.expect {
        Expect::Pass if success && diags.is_empty() => Verdict::Ok,
        Expect::Pass if diags.is_empty() => Verdict::UnexpectedFail("오류 줄 없이 실패했다".into()),
        Expect::Pass => {
            Verdict::UnexpectedFail(diags.iter().map(show).collect::<Vec<_>>().join("; "))
        }
        Expect::Fail { .. } if success => Verdict::UnexpectedPass,
        Expect::Fail { .. } if diags.is_empty() => {
            Verdict::WrongError("오류 줄 없이 실패했다(빌드 자체가 돌지 않았을 수 있다)".into())
        }
        Expect::Fail { codes, message } => {
            let hit = diags.iter().any(|d| matches_expect(d, codes, message));
            let stray: Vec<String> = diags
                .iter()
                .filter(|d| {
                    !matches_expect(d, codes, message)
                        && !d.code.as_ref().is_some_and(|c| probe.also.contains(c))
                })
                .map(show)
                .collect();
            if hit && stray.is_empty() {
                Verdict::Ok
            } else {
                let all: Vec<String> = diags.iter().map(show).collect();
                Verdict::WrongError(all.join("; "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_path::LocalPathExt as _;

    const FAIL: &str = "//@ why: 형제 모듈에서 비공개 필드 리터럴\n//@ target: src/a/press.rs\n//@ package: tasty\n\
                        //@ expect: fail E0451\n//@ also: E0063\n#[allow(dead_code)]\nfn p() -> u8 {\n    0\n}\n";

    fn fail_probe() -> Probe {
        parse("f", FAIL).expect("parse")
    }

    #[test]
    fn a_probe_file_is_read_into_head_and_body() {
        let p = fail_probe();
        assert_eq!(p.target, "src/a/press.rs");
        assert_eq!(p.package, "tasty");
        assert_eq!(
            p.expect,
            Expect::Fail {
                codes: vec!["E0451".into()],
                message: None
            }
        );
        assert_eq!(p.also, ["E0063"]);
        assert_eq!(p.args, ["--lib"]);
        assert_eq!(p.body, "#[allow(dead_code)]\nfn p() -> u8 {\n    0\n}");
    }

    #[test]
    fn expectations_take_codes_alternatives_and_messages() {
        assert_eq!(parse_expect("pass"), Ok(Expect::Pass));
        assert_eq!(
            parse_expect("fail E0624|E0603"),
            Ok(Expect::Fail {
                codes: vec!["E0624".into(), "E0603".into()],
                message: None
            })
        );
        assert_eq!(
            parse_expect("fail msg=lifetime may not live long enough"),
            Ok(Expect::Fail {
                codes: vec![],
                message: Some("lifetime may not live long enough".into())
            })
        );
        assert!(parse_expect("fail").is_err());
        assert!(parse_expect("fail 451").is_err());
        assert!(parse_expect("maybe").is_err());
    }

    #[test]
    fn a_probe_without_required_heads_is_refused() {
        for missing in ["why", "target", "package", "expect"] {
            let text: String = FAIL
                .lines()
                .filter(|l| !l.starts_with(&format!("{HEAD}{missing}:")))
                .map(|l| format!("{l}\n"))
                .collect();
            let err = parse("f", &text).expect_err(missing);
            assert!(err.contains(missing), "{missing}: {err}");
        }
        assert!(
            parse(
                "f",
                "//@ why: x\n//@ target: a\n//@ package: p\n//@ expect: pass\n"
            )
            .is_err()
        );
        assert!(parse("f", &format!("{FAIL}{MARKER} x\n")).is_err());
        assert!(parse("f", &FAIL.replace("also:", "colour:")).is_err());
    }

    #[test]
    fn the_body_is_appended_and_its_lines_are_known() {
        let p = fail_probe();
        let (text, range) = splice("mod a;\nfn b() {}", &p);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(range, (4, 7));
        assert_eq!(lines[range.0 - 1], "#[allow(dead_code)]");
        assert_eq!(lines[range.1 - 1], "}");
        assert!(lines[2].starts_with(MARKER) && lines[7].starts_with(MARKER));
        assert!(text.starts_with("mod a;\nfn b() {}\n"));
    }

    #[test]
    fn short_diagnostics_are_read_with_location_code_and_message() {
        let out = "   Compiling tasty v0.14.2\n\
                   src/a/press.rs:5:5: error[E0451]: field `x` of struct `S` is private\n\
                   src/a/press.rs:6:1: error: lifetime may not live long enough\n\
                   src/a/press.rs:7:1: warning: unused variable: `y`\n\
                   error: could not compile `tasty` (lib) due to 2 previous errors\n\
                   error[E0463]: can't find crate for `x`\n";
        let d = parse_diags(out);
        assert_eq!(d.len(), 3, "{d:?}");
        assert_eq!(d[0].at, Some(("src/a/press.rs".into(), 5)));
        assert_eq!(d[0].code.as_deref(), Some("E0451"));
        assert_eq!(d[1].code, None);
        assert_eq!(d[1].message, "lifetime may not live long enough");
        assert_eq!(d[2].at, None);
        assert_eq!(d[2].code.as_deref(), Some("E0463"));
    }

    fn diag(file: &str, line: usize, code: Option<&str>, msg: &str) -> Diag {
        Diag {
            at: Some((file.into(), line)),
            code: code.map(String::from),
            message: msg.into(),
        }
    }

    #[test]
    fn a_fail_probe_is_ok_only_with_the_expected_error_inside_its_lines() {
        let p = fail_probe();
        let r = (4, 7);
        let hit = diag("src/a/press.rs", 5, Some("E0451"), "private");
        assert_eq!(judge(&p, r, false, std::slice::from_ref(&hit)), Verdict::Ok);
        // 함께 나도 되는 코드.
        let also = diag("src/a/press.rs", 5, Some("E0063"), "missing");
        assert_eq!(judge(&p, r, false, &[hit.clone(), also]), Verdict::Ok);
        // 컴파일됐다.
        assert_eq!(judge(&p, r, true, &[]), Verdict::UnexpectedPass);
        // 다른 이유(이름을 못 찾음)로 실패: 기대한 이유가 아니다.
        let other = diag("src/a/press.rs", 5, Some("E0412"), "cannot find type");
        assert_eq!(
            judge(&p, r, false, std::slice::from_ref(&other)).label(),
            "WRONG_ERROR"
        );
        assert_eq!(
            judge(&p, r, false, &[hit.clone(), other]).label(),
            "WRONG_ERROR"
        );
        // 붙인 줄 밖(대상 파일의 다른 줄, 다른 파일).
        let before = diag("src/a/press.rs", 3, Some("E0451"), "private");
        assert_eq!(judge(&p, r, false, &[before]).label(), "OUTSIDE_ERROR");
        let elsewhere = diag("src/b.rs", 5, Some("E0451"), "private");
        assert_eq!(
            judge(&p, r, false, &[hit, elsewhere]).label(),
            "OUTSIDE_ERROR"
        );
        // 오류 줄 없는 실패.
        assert_eq!(judge(&p, r, false, &[]).label(), "WRONG_ERROR");
    }

    #[test]
    fn a_message_expectation_matches_errors_without_codes() {
        let mut p = fail_probe();
        p.expect = parse_expect("fail msg=lifetime may not live long enough").unwrap();
        p.also.clear();
        let r = (4, 7);
        let hit = diag(
            "src/a/press.rs",
            6,
            None,
            "lifetime may not live long enough",
        );
        assert_eq!(judge(&p, r, false, &[hit]), Verdict::Ok);
        let miss = diag("src/a/press.rs", 6, None, "borrowed data escapes");
        assert_eq!(judge(&p, r, false, &[miss]).label(), "WRONG_ERROR");
    }

    /// 저장소에 둔 프로브 묶음: 모두 읽히고, 묶음마다 실패·통과 프로브가 함께 있으며, 대상은 크레이트 소스다.
    /// `selftest` 묶음은 지금 있는 파일만 대상으로 해 NOT_RUN 없이 돈다.
    #[test]
    fn the_committed_probe_sets_are_well_formed() {
        let root = crate::repo_root().join_local("crates/tasty-doc-guards/probes");
        let mut sets: Vec<std::path::PathBuf> = std::fs::read_dir(&root)
            .expect("probes 폴더")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        sets.sort();
        let names: Vec<String> = sets
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["selftest", "u2a"], "프로브 묶음 목록이 바뀌었다");
        for set in &sets {
            let mut probes = Vec::new();
            for entry in std::fs::read_dir(set).expect("묶음 폴더") {
                let path = entry.expect("항목").path();
                assert_eq!(
                    path.extension().and_then(|x| x.to_str()),
                    Some("probe"),
                    "{}: 묶음에는 .probe만 둔다",
                    path.display()
                );
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                let text = std::fs::read_to_string(&path).expect("프로브");
                probes.push(parse(&name, &text).unwrap_or_else(|e| panic!("{e}")));
            }
            let shown = set.display();
            assert!(
                probes.iter().any(|p| p.expect == Expect::Pass),
                "{shown}: 통과 대조가 없다"
            );
            assert!(
                probes.iter().any(|p| p.expect != Expect::Pass),
                "{shown}: 실패 프로브가 없다"
            );
            for p in &probes {
                let in_src = p.target.starts_with("src/")
                    || (p.target.starts_with("crates/") && p.target.contains("/src/"));
                assert!(
                    in_src && p.target.ends_with(".rs"),
                    "{}: 대상이 크레이트 소스가 아니다",
                    p.name
                );
                if set.ends_with("selftest") {
                    assert!(
                        p.needs.is_empty(),
                        "{}: selftest는 needs를 두지 않는다",
                        p.name
                    );
                    assert!(
                        crate::repo_root().join_local(&p.target).exists(),
                        "{}: selftest 대상 {}이 없다",
                        p.name,
                        p.target
                    );
                }
            }
        }
    }

    #[test]
    fn a_pass_probe_is_ok_only_without_errors() {
        let mut p = fail_probe();
        p.expect = Expect::Pass;
        let r = (4, 7);
        assert_eq!(judge(&p, r, true, &[]), Verdict::Ok);
        let e = diag("src/a/press.rs", 5, Some("E0451"), "private");
        assert_eq!(judge(&p, r, false, &[e]).label(), "UNEXPECTED_FAIL");
        assert_eq!(judge(&p, r, false, &[]).label(), "UNEXPECTED_FAIL");
    }
}
