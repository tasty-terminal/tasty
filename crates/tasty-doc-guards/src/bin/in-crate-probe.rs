//! 크레이트 안 실제 위치 프로브를 실행한다. 판정 규칙과 프로브 파일 모양은 `tasty_doc_guards::in_crate_probe`.
//!
//! 사용: `in-crate-probe <프로브 파일이나 폴더>...` (저장소 루트에서 실행한다)
//!
//! 프로브마다 대상 파일 끝에 본문을 붙이고 `cargo check --locked -p <패키지> --message-format=short <인자>`를 돌린
//! 뒤 원문으로 되돌린다. 되돌린 내용이 원문과 바이트 단위로 같은지 확인한다. 같은 (패키지, 인자) 조합은 먼저
//! 프로브 없이 한 번 돌려 기준 빌드가 통과하는지 본다. 기준이 깨졌으면 그 조합의 프로브는 NOT_RUN이다.
//!
//! 종료 코드: 0 모두 OK, 1 OK가 아닌 판정이 있음, 2 사용법·프로브 파일·파일 입출력 오류, 3 실패는 없지만 NOT_RUN이
//! 있음(대상이나 `needs` 파일이 아직 없거나 기준 빌드가 깨짐). 3은 통과가 아니다.
//!
//! 저장소 소스 파일을 잠시 고치므로 같은 checkout에서 다른 빌드·소스 가드와 함께 돌리지 않는다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use tasty_doc_guards::in_crate_probe::{self, MARKER, Probe, Verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!("사용: in-crate-probe <프로브 파일이나 폴더>...");
        return ExitCode::from(2);
    }
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("in-crate-probe: {e}");
            ExitCode::from(2)
        }
    }
}

fn probe_files(args: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for a in args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut found: Vec<PathBuf> = std::fs::read_dir(&p)
                .map_err(|e| format!("{a}: {e}"))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "probe"))
                .collect();
            found.sort();
            if found.is_empty() {
                return Err(format!("{a}: .probe 파일이 없다"));
            }
            out.extend(found);
        } else if p.is_file() {
            out.push(p);
        } else {
            return Err(format!("{a}: 없다"));
        }
    }
    Ok(out)
}

fn load(path: &Path) -> Result<Probe, String> {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("{}: 이름을 못 읽었다", path.display()))?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    in_crate_probe::parse(name, &text)
}

/// 대상 파일을 원문으로 되돌린다. 패닉으로 빠져도 되돌린다.
struct Restore<'a> {
    path: &'a Path,
    original: &'a [u8],
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        if let Err(e) = std::fs::write(self.path, self.original) {
            eprintln!("in-crate-probe: {} 복원 실패: {e}", self.path.display());
        }
    }
}

/// `cargo check`를 돌려 (성공 여부, stderr).
fn cargo_check(package: &str, args: &[String]) -> Result<(bool, String), String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let out = Command::new(cargo)
        .args(["check", "--locked", "-p", package, "--message-format=short"])
        .args(args)
        .output()
        .map_err(|e| format!("cargo를 실행하지 못했다: {e}"))?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

fn run_one(probe: &Probe) -> Result<Verdict, String> {
    let path = Path::new(&probe.target);
    let original = std::fs::read(path).map_err(|e| format!("{}: {e}", probe.target))?;
    let text = String::from_utf8(original.clone())
        .map_err(|_| format!("{}: UTF-8이 아니다", probe.target))?;
    if text.contains(MARKER) {
        return Err(format!(
            "{}에 앞 실행의 프로브 표지가 남아 있다. 원문을 먼저 되돌린다",
            probe.target
        ));
    }
    let (spliced, range) = in_crate_probe::splice(&text, probe);
    let verdict = {
        let _restore = Restore {
            path,
            original: &original,
        };
        std::fs::write(path, &spliced).map_err(|e| format!("{}: {e}", probe.target))?;
        let (success, stderr) = cargo_check(&probe.package, &probe.args)?;
        in_crate_probe::judge(probe, range, success, &in_crate_probe::parse_diags(&stderr))
    };
    let back = std::fs::read(path).map_err(|e| format!("{}: {e}", probe.target))?;
    if back != original {
        return Err(format!("{}를 원문으로 되돌리지 못했다", probe.target));
    }
    Ok(verdict)
}

fn missing(probe: &Probe) -> Option<String> {
    std::iter::once(&probe.target)
        .chain(&probe.needs)
        .find(|p| !Path::new(p).exists())
        .map(|p| format!("{p} 없음"))
}

/// 기준 빌드(프로브 없이)를 돌려 결과를 한 줄로 알리고 돌려준다.
fn baseline_of(key: &(String, Vec<String>)) -> Result<Result<(), String>, String> {
    let (success, stderr) = cargo_check(&key.0, &key.1)?;
    let state = if success {
        Ok(())
    } else {
        Err(in_crate_probe::parse_diags(&stderr)
            .into_iter()
            .next()
            .map_or("오류 줄 없음".to_string(), |d| d.message))
    };
    let shown = match &state {
        Ok(()) => "OK".to_string(),
        Err(e) => format!("FAIL {e}"),
    };
    println!(
        "BASELINE package={} args={} {shown}",
        key.0,
        key.1.join(" ")
    );
    Ok(state)
}

/// 프로브 하나를 판정해 한 줄로 알린다. 실행하지 않았으면 None.
fn judge_one(
    probe: &Probe,
    baseline: &mut BTreeMap<(String, Vec<String>), Result<(), String>>,
) -> Result<Option<Verdict>, String> {
    let head = format!(
        "PROBE {} expect={} target={}",
        probe.name, probe.expect, probe.target
    );
    if let Some(why) = missing(probe) {
        println!("{head} NOT_RUN {why}");
        return Ok(None);
    }
    let key = (probe.package.clone(), probe.args.clone());
    if !baseline.contains_key(&key) {
        let state = baseline_of(&key)?;
        baseline.insert(key.clone(), state);
    }
    if let Some(Err(e)) = baseline.get(&key) {
        println!("{head} NOT_RUN 기준 빌드 실패: {e}");
        return Ok(None);
    }
    let verdict = run_one(probe)?;
    let detail = match &verdict {
        Verdict::Ok | Verdict::UnexpectedPass => String::new(),
        Verdict::UnexpectedFail(d) | Verdict::WrongError(d) | Verdict::Outside(d) => {
            format!(" {d}")
        }
    };
    println!("{head} {}{detail}", verdict.label());
    Ok(Some(verdict))
}

fn run(args: &[String]) -> Result<u8, String> {
    if !Path::new("Cargo.toml").exists() {
        return Err("저장소 루트에서 실행한다(Cargo.toml이 없다)".into());
    }
    let probes: Vec<Probe> = probe_files(args)?
        .iter()
        .map(|p| load(p))
        .collect::<Result<_, _>>()?;
    let mut baseline = BTreeMap::new();
    let (mut ok, mut bad, mut not_run) = (0usize, 0usize, 0usize);
    for probe in &probes {
        match judge_one(probe, &mut baseline)? {
            None => not_run += 1,
            Some(Verdict::Ok) => ok += 1,
            Some(_) => bad += 1,
        }
    }
    println!(
        "PROBES ok={ok} bad={bad} not_run={not_run} total={}",
        probes.len()
    );
    Ok(if bad > 0 {
        1
    } else if not_run > 0 {
        3
    } else {
        0
    })
}
