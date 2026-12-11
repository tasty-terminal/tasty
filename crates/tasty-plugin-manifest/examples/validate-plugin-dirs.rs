//! 플러그인 폴더의 `tasty-plugin.toml`을 현재 호스트의 파서와 검증기([`Manifest::load`])로 읽는다.
//! 공식 플러그인 릴리스에서 받은 매니페스트가 이 tasty와 맞는지 받는 단계에서 확인하는 데 쓴다
//! (`scripts/fetch-official-plugins.sh`). 감지기·핸들러 본문처럼 호스트 타입이 필요한 검사는
//! 하지 않는다. 그 검사는 호스트가 플러그인을 등록할 때 한다.
//!
//! ```text
//! cargo run -p tasty-plugin-manifest --example validate-plugin-dirs -- [--tasty-version <X.Y.Z>] [--require-bundle] <plugin dir>...
//! ```
//!
//! `--tasty-version`을 주면 매니페스트의 `min_tasty_version`을 그 본체 버전과도 비교한다.
//! 배포 패키징은 패키징하는 본체 버전을 넘겨 그 판이 읽지 못할 플러그인을 받는 단계에서 막는다.
//! `--require-bundle`을 주면 TOML로 읽은 매니페스트의 `bundle`이 true여야 한다(키가 없으면 기본값 true).
//! 배포 패키징의 받기 계획에는 잠금의 `bundle = true` 항목만 있으므로, 인용 키 등 어떤 표기로든 false인
//! 매니페스트는 메타와 번들 판정이 다르다.
//!
//! 표준 출력에 폴더마다 `valid\t<id>\t<version>\t<폴더>`, 표준 오류에 거부는 `invalid\t<폴더>\t<이유>`,
//! 매니페스트를 읽지 못한 것은 `unreadable\t<폴더>\t<이유>`를 쓴다.
//! 이 줄들은 로그가 아니라 호출 스크립트가 읽는 판정 출력이라 `tracing`을 쓰지 않는다.
//! 종료코드: 0은 모두 통과, 1은 하나 이상 거부(형식·검증·최소 판), 2는 인자 없음·잘못된 `--tasty-version`·출력 실패,
//! 3은 하나 이상 매니페스트 파일 읽기 오류(거부보다 앞선다). UTF-8이 아닌 매니페스트는 읽은 바이트의 결함이라 거부다.
//! 종료코드 계약의 정본은 docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절이다.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use tasty_plugin_manifest::Manifest;

/// 출력에 실패하면 판정을 알릴 수 없으므로 종료코드 2로 끝낸다.
fn run(
    tasty_version: Option<&std::ffi::OsStr>,
    require_bundle: bool,
    dirs: &[PathBuf],
) -> std::io::Result<ExitCode> {
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    if let Some(version) = tasty_version {
        let set = tasty_plugin_manifest::set_host_tasty_version(
            &version.to_string_lossy(),
            tasty_plugin_manifest::VersionShortfall::Refuse,
        );
        if let Err(e) = set {
            writeln!(err, "{e}")?;
            return Ok(ExitCode::from(2));
        }
    }
    if dirs.is_empty() {
        writeln!(
            err,
            "usage: validate-plugin-dirs [--tasty-version <X.Y.Z>] [--require-bundle] <plugin dir>..."
        )?;
        return Ok(ExitCode::from(2));
    }
    let mut failed = 0usize;
    let mut unreadable = 0usize;
    for dir in dirs {
        match Manifest::load_for_host(dir) {
            Ok(m) if require_bundle && !m.bundle => {
                writeln!(
                    err,
                    "invalid\t{}\t매니페스트와 메타의 번들 판정 불일치: bundle = false",
                    dir.display()
                )?;
                failed += 1;
            }
            Ok(m) => writeln!(out, "valid\t{}\t{}\t{}", m.id, m.version, dir.display())?,
            Err(e) if is_read_error(&e) => {
                // 문맥 문구가 원인을 이미 담으므로 연쇄 표시(`{:#}`)를 쓰지 않는다.
                writeln!(err, "unreadable\t{}\t{e}", dir.display())?;
                unreadable += 1;
            }
            Err(e) => {
                writeln!(err, "invalid\t{}\t{e:#}", dir.display())?;
                failed += 1;
            }
        }
    }
    if unreadable > 0 {
        writeln!(
            err,
            "{unreadable} of {} manifest(s) could not be read",
            dirs.len()
        )?;
        return Ok(ExitCode::from(3));
    }
    if failed == 0 {
        return Ok(ExitCode::SUCCESS);
    }
    writeln!(err, "{failed} of {} manifest(s) failed", dirs.len())?;
    Ok(ExitCode::from(1))
}

/// 매니페스트 파일을 읽지 못한 오류인지. 바이트는 읽었으나 UTF-8이 아닌 경우는 거부로 둔다.
fn is_read_error(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|io| io.kind() != std::io::ErrorKind::InvalidData)
}

fn main() -> ExitCode {
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let mut tasty_version = None;
    let mut require_bundle = false;
    loop {
        if args.first().is_some_and(|a| a == "--tasty-version") {
            tasty_version = Some(args.get(1).cloned().unwrap_or_default());
            args.drain(..2.min(args.len()));
        } else if args.first().is_some_and(|a| a == "--require-bundle") {
            require_bundle = true;
            args.remove(0);
        } else {
            break;
        }
    }
    let dirs: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
    run(tasty_version.as_deref(), require_bundle, &dirs).unwrap_or(ExitCode::from(2))
}
