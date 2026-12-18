//! 헤드리스 빌드 도우미와 E2E 하네스의 Cargo 입력 목록 및 최신성 판정.
#![allow(dead_code)] // 도우미는 publish를, 하네스는 check를 사용한다.

#[path = "../../crates/tasty-utils/src/local_path.rs"]
mod local_path;
use self::local_path::LocalPathExt as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
#[cfg(test)]
use std::time::UNIX_EPOCH;

fn sidecar(bin: &Path) -> PathBuf {
    let mut path = bin.as_os_str().to_os_string();
    path.push(".e2e-inputs");
    path.into()
}

fn binary_stamp(bin: &Path) -> io::Result<(String, SystemTime)> {
    let meta = fs::metadata(bin)?;
    let modified = meta.modified()?;
    let nanos = tasty_utils::time::since_epoch(modified)
        .map_err(io::Error::other)?
        .as_nanos();
    Ok((format!("v2 {} {nanos}", meta.len()), modified))
}

#[allow(
    clippy::disallowed_methods,
    reason = "독립 rustc 빌드 도구가 두 checkout의 실제 경로를 대조한다"
)]
fn validate(bin: &Path, manifest: &str, checkout: &Path) -> io::Result<bool> {
    let mut fields = manifest.splitn(3, '\n');
    let (Some(recorded_stamp), Some(origin), Some(inputs)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return Err(io::Error::other("빌드 입력 목록의 형식을 읽을 수 없다"));
    };
    let origin = Path::new(origin);
    if !origin.is_absolute() {
        return Err(io::Error::other("빌드 checkout에 절대경로가 필요하다"));
    }
    // Cargo 입력은 목록을 만든 checkout에만 해당한다. 외부 override는 현재 checkout에서 검사한다.
    if origin != checkout {
        let canonical_origin = fs::canonicalize(origin);
        let canonical_checkout = fs::canonicalize(checkout);
        if !matches!((canonical_origin, canonical_checkout), (Ok(a), Ok(b)) if a == b) {
            return Ok(false);
        }
    }

    let (stamp, modified) = binary_stamp(bin)?;
    if recorded_stamp != stamp {
        return Err(io::Error::other(format!(
            "{}: 빌드 입력 목록과 바이너리가 맞지 않는다",
            bin.display()
        )));
    }
    if inputs.is_empty() {
        return Err(io::Error::other("빌드 입력 목록이 비어 있다"));
    }
    for path in inputs.lines().map(Path::new) {
        if !path.is_absolute() {
            return Err(io::Error::other(format!(
                "빌드 입력에 절대경로가 필요하다: {}",
                path.display()
            )));
        }
        let input_mtime = fs::metadata(path)
            .and_then(|meta| meta.modified())
            .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
        if input_mtime >= modified {
            return Err(io::Error::other(format!(
                "{}: mtime이 바이너리와 같거나 새롭다",
                path.display()
            )));
        }
    }
    Ok(true)
}

/// 현재 checkout의 입력 목록을 검사했으면 true를 돌려준다.
pub fn check(bin: &Path, checkout: &Path) -> io::Result<bool> {
    match fs::read_to_string(sidecar(bin)) {
        Ok(manifest) => validate(bin, &manifest, checkout),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Cargo가 생성한 바이너리의 dep-info 규칙에는 전이 path 의존성의 입력도 포함된다.
fn cargo_inputs(rule: &str) -> io::Result<Vec<PathBuf>> {
    let (_, inputs) = rule
        .split_once(": ")
        .filter(|(_, inputs)| !inputs.contains('\n') && !inputs.contains('\r'))
        .ok_or_else(|| io::Error::other("Cargo dep-info의 입력 규칙을 읽을 수 없다"))?;
    // Cargo는 경로 안의 공백을 역슬래시로 이스케이프한다. Windows 경로 구분자는 유지한다.
    Ok(inputs
        .replace(r"\ ", "\0")
        .split(' ')
        .filter(|input| !input.is_empty())
        .map(|input| PathBuf::from(input.replace('\0', " ")))
        .collect())
}

pub fn publish(bin: &Path, dep_info: &Path, pending: &Path, root: &Path) -> io::Result<()> {
    let (stamp, _) = binary_stamp(bin)?;
    let mut manifest = format!("{stamp}\n{}\n", root.display());
    let rule = fs::read_to_string(dep_info)?;
    for path in cargo_inputs(rule.trim_end_matches(['\r', '\n']))? {
        let absolute = root.join_local(path);
        let input = absolute.to_str().ok_or_else(|| {
            io::Error::other(format!(
                "빌드 입력 경로를 기록할 수 없다: {}",
                absolute.display()
            ))
        })?;
        manifest.push_str(input);
        manifest.push('\n');
    }
    if !validate(bin, &manifest, root)? {
        return Err(io::Error::other(
            "빌드 입력 목록의 checkout이 일치하지 않는다",
        ));
    }
    fs::write(pending, manifest)?;
    fs::rename(pending, sidecar(bin))
}

#[cfg(test)]
mod tests {
    use super::local_path::LocalPathExt as _;
    use super::*;
    use std::time::Duration;
    use tasty_doc_guards::temp_scratch::Scratch;

    fn stamp(path: &Path, modified: SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    #[test]
    fn published_inputs_check_the_app_and_transitive_sources() {
        let scratch = Scratch::new("e2e-build-inputs");
        let dir = scratch.path();
        let bin = dir.join_local("target-e2e-headless/debug/tasty");
        let app = dir.join_local("main.rs");
        let dependency = dir.join_local("transitive dependency.rs");
        let gallery = dir.join_local("gallery.rs");
        let dep_info = dir.join_local("tasty.d");
        let pending = dir.join_local("pending");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        for path in [&bin, &app, &dependency, &gallery] {
            fs::write(path, b"fixture").unwrap();
        }
        let base = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let built = base + Duration::from_secs(2);
        stamp(&app, base);
        stamp(&dependency, base);
        stamp(&bin, built);
        stamp(&gallery, built + Duration::from_secs(1));
        let escaped = |path: &Path| path.to_string_lossy().replace(' ', r"\ ");
        fs::write(
            &dep_info,
            format!(
                "{}: {} {}\n",
                escaped(&bin),
                escaped(&app),
                escaped(&dependency)
            ),
        )
        .unwrap();

        assert!(!check(&bin, dir).unwrap(), "목록이 없는 외부 override");
        publish(&bin, &dep_info, &pending, dir).unwrap();
        assert!(
            check(&bin, dir).unwrap(),
            "목록에 없는 갤러리 파일은 무시한다"
        );

        stamp(&dependency, built);
        let error = check(&bin, dir).unwrap_err().to_string();
        assert!(error.contains("transitive dependency.rs") && error.contains("mtime"));
        stamp(&dependency, base);
        stamp(&app, built + Duration::from_secs(1));
        assert!(publish(&bin, &dep_info, &pending, dir).is_err());
        assert!(
            check(&bin, dir)
                .unwrap_err()
                .to_string()
                .contains("main.rs")
        );

        stamp(&app, base);
        fs::remove_file(&dependency).unwrap();
        assert!(
            check(&bin, dir)
                .unwrap_err()
                .to_string()
                .contains("transitive dependency.rs")
        );
        stamp(&bin, built + Duration::from_secs(1));
        assert!(
            check(&bin, dir)
                .unwrap_err()
                .to_string()
                .contains("목록과 바이너리가 맞지 않는다")
        );
    }

    #[test]
    fn a_foreign_checkout_cannot_use_the_builders_input_list() {
        let scratch = Scratch::new("e2e-build-inputs-checkout");
        let origin = scratch.path().join_local("checkout A");
        let current = scratch.path().join_local("checkout B");
        fs::create_dir_all(&origin).unwrap();
        fs::create_dir_all(&current).unwrap();
        let source = origin.join_local("main.rs");
        let bin = origin.join_local("tasty");
        let dep_info = origin.join_local("tasty.d");
        let pending = origin.join_local("pending");
        fs::write(&source, b"source").unwrap();
        fs::write(&bin, b"binary").unwrap();
        fs::write(&dep_info, "tasty: main.rs\n").unwrap();
        let base = UNIX_EPOCH + Duration::from_secs(1_000_000);
        stamp(&source, base);
        stamp(&bin, base + Duration::from_secs(1));
        publish(&bin, &dep_info, &pending, &origin).unwrap();
        assert!(check(&bin, &origin).unwrap());
        assert!(!check(&bin, &current).unwrap());

        fs::remove_file(source).unwrap();
        assert!(check(&bin, &origin).is_err());
        assert!(!check(&bin, &current).unwrap());
    }
}
