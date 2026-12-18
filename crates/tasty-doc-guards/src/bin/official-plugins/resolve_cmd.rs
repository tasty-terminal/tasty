//! `official-plugins`의 해석 하위 명령(`resolve`·`floor-sources`·`floor`). 판정은 라이브러리
//! `official_plugins_resolve`가 하고, 여기서는 폴더 입력을 읽고 결과 줄과 파일을 쓴다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::official_plugins::{PLATFORMS, parse_lock, render};
use tasty_doc_guards::official_plugins_resolve::{
    CandidateFiles, DEFAULT_REPOSITORY, FloorSources, Verdict, candidate_order,
    floor_from_resolution, floor_sources as plan_floor, merge_floor, parse_release_list,
    parse_version, read_host,
};

use super::{Args, DEFECT, Stop, env_error, read, required, usage};

/// 사유를 한 줄 칸에 넣는다.
fn one_line(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

fn write(path: &Path, text: &str) -> Result<(), Stop> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| env_error(format!("{}를 만들지 못했다: {e}", dir.display())))?;
    }
    std::fs::write(path, text)
        .map_err(|e| env_error(format!("{}에 쓰지 못했다: {e}", path.display())))
}

/// 받은 파일의 바이트. 있으면 읽고, 없으면 `None`. 읽기 오류는 환경 오류다. 바이트의 형식(UTF-8 포함)은
/// 판정(`judge`)이 본다.
fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, Stop> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(env_error(format!("{}를 읽지 못했다: {e}", path.display()))),
    }
}

/// 자산 명부에 있는 이름은 받은 파일이 있어야 한다. 래퍼가 받지 못했으면 이미 환경 오류로 멈췄어야 한다.
fn listed_file(
    dir: &Path,
    assets: &BTreeMap<String, String>,
    name: &str,
) -> Result<Option<Vec<u8>>, Stop> {
    if !assets.contains_key(name) {
        return Ok(None);
    }
    let text = read_optional(&dir.join_local(name))?;
    if text.is_none() {
        return Err(usage(format!(
            "{}: 자산 명부에 있는 {name}을 받은 파일이 없다",
            dir.display()
        )));
    }
    Ok(text)
}

fn load_candidate(dir: &Path) -> Result<CandidateFiles, Stop> {
    let mut assets = BTreeMap::new();
    for line in read(&dir.join_local("assets.tsv"))?.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (name, digest) = line.split_once('\t').unwrap_or((line, ""));
        assets.insert(name.to_string(), digest.to_string());
    }
    let tag_commit = read(&dir.join_local("tag-commit"))?.trim().to_string();
    let meta = listed_file(dir, &assets, "release-meta.toml")?;
    let mut tsvs = BTreeMap::new();
    for p in PLATFORMS {
        if let Some(bytes) = listed_file(dir, &assets, &format!("plugins-{p}.tsv"))? {
            tsvs.insert(p.to_string(), bytes);
        }
    }
    Ok(CandidateFiles {
        assets,
        tag_commit,
        meta,
        tsvs,
    })
}

/// `id\t판` 줄.
fn read_floor_table(path: &Path) -> Result<BTreeMap<String, String>, Stop> {
    let mut floor = BTreeMap::new();
    for line in read(path)?.lines() {
        if line.is_empty() {
            continue;
        }
        let Some((id, version)) = line.split_once('\t') else {
            return Err(usage(format!(
                "{}: 하한 줄을 읽지 못했다: {line}",
                path.display()
            )));
        };
        if parse_version(version).is_none()
            || floor.insert(id.to_string(), version.to_string()).is_some()
        {
            return Err(usage(format!(
                "{}: 하한 줄을 읽지 못했다: {line}",
                path.display()
            )));
        }
    }
    Ok(floor)
}

fn render_floor(floor: &BTreeMap<String, String>) -> String {
    floor.iter().map(|(id, v)| format!("{id}\t{v}\n")).collect()
}

pub(super) fn resolve(args: &Args) -> Result<ExitCode, Stop> {
    let list = parse_release_list(&read(required(&args.releases, "--releases")?)?)
        .map_err(|e| usage(format!("--releases: {e}")))?;
    let candidates = required(&args.candidates, "--candidates")?;
    let out = required(&args.out, "--out")?;
    let root = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let repository = args.repository.as_deref().unwrap_or(DEFAULT_REPOSITORY);
    let mut host = read_host(&root, repository).map_err(usage)?;
    if let Some(path) = &args.floor {
        host.floor = read_floor_table(path)?;
    }
    for id in &host.builtins {
        println!("builtin\t{id}");
    }
    let mut passed = 0usize;
    for tag in candidate_order(&list) {
        let files = load_candidate(&candidates.join_local(&tag))?;
        match tasty_doc_guards::official_plugins_resolve::judge(&tag, &files, &host) {
            Verdict::Ok(lock) => {
                let lock_path = out
                    .join_local(&tag)
                    .join_local("official-plugins.lock.toml");
                write(&lock_path, &render(&lock))?;
                let mut floor = host.floor.clone();
                merge_floor(&mut floor, &lock);
                write(
                    &out.join_local(&tag).join_local("floor.tsv"),
                    &render_floor(&floor),
                )?;
                println!("candidate\t{tag}\tok\t{}", lock_path.display());
                passed += 1;
            }
            Verdict::Ineligible { condition, reason } => {
                println!(
                    "candidate\t{tag}\tineligible\t{condition}\t{}",
                    one_line(&reason)
                );
            }
        }
    }
    for r in list.iter().filter(|r| !r.draft) {
        if tasty_doc_guards::official_plugins_resolve::release_tag_version(&r.tag).is_none() {
            println!(
                "candidate\t{}\tineligible\t1\t태그가 vX.Y.Z가 아니다",
                one_line(&r.tag)
            );
        }
    }
    if passed == 0 {
        eprintln!("[official-plugins] 오프라인 판정을 통과한 후보가 없다");
        return Ok(ExitCode::from(DEFECT));
    }
    Ok(ExitCode::SUCCESS)
}

fn plan_sources(args: &Args) -> Result<Result<FloorSources, String>, Stop> {
    let list = parse_release_list(&read(required(&args.tasty_releases, "--tasty-releases")?)?)
        .map_err(|e| usage(format!("--tasty-releases: {e}")))?;
    let target = required(&args.target, "--target")?;
    if parse_version(target).is_none() {
        return Err(usage(format!("--target {target}이 X.Y.Z가 아니다")));
    }
    Ok(plan_floor(&list, target))
}

pub(super) fn floor_sources(args: &Args) -> Result<ExitCode, Stop> {
    match plan_sources(args)? {
        Ok(FloorSources::None) => {}
        Ok(FloorSources::Legacy(tags)) => {
            for tag in tags {
                println!("legacy\t{tag}");
            }
        }
        Ok(FloorSources::Resolution(tag)) => println!("resolution\t{tag}"),
        Err(e) => {
            eprintln!("[official-plugins] {e}");
            return Ok(ExitCode::from(DEFECT));
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn floor(args: &Args) -> Result<ExitCode, Stop> {
    let sources = required(&args.sources, "--sources")?;
    let out = required(&args.out, "--out")?;
    let plan = match plan_sources(args)? {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("[official-plugins] {e}");
            return Ok(ExitCode::from(DEFECT));
        }
    };
    let mut floor = BTreeMap::new();
    match plan {
        FloorSources::None => println!("floor_source\tnone"),
        FloorSources::Legacy(tags) => {
            for tag in tags {
                let path = sources.join_local(format!("{tag}.lock.toml"));
                let Some(bytes) = read_optional(&path)? else {
                    println!("floor_source\tlegacy\t{tag}\tno-lock");
                    continue;
                };
                let parsed = std::str::from_utf8(&bytes)
                    .map_err(|_| vec!["UTF-8이 아니다".to_string()])
                    .and_then(parse_lock);
                match parsed {
                    Ok(lock) => merge_floor(&mut floor, &lock),
                    Err(errors) => {
                        eprintln!(
                            "[official-plugins] {tag} 태그 커밋의 잠금 파일을 읽지 못했다(본체 기록 결함): {}",
                            errors.join("; ")
                        );
                        return Ok(ExitCode::from(DEFECT));
                    }
                }
                println!("floor_source\tlegacy\t{tag}\tlock");
            }
        }
        FloorSources::Resolution(tag) => {
            let path = sources.join_local(format!("{tag}.resolution.txt"));
            let bytes = read_optional(&path)?;
            let parsed = bytes
                .as_deref()
                .ok_or_else(|| format!("{tag}의 감사 묶음 resolution.txt가 없다"))
                .and_then(|b| {
                    std::str::from_utf8(b)
                        .map_err(|_| "resolution.txt가 UTF-8이 아니다".to_string())
                })
                .and_then(floor_from_resolution);
            match parsed {
                Ok(f) => floor = f,
                Err(e) => {
                    eprintln!("[official-plugins] 직전 판 {tag}의 하한 기록 결함: {e}");
                    return Ok(ExitCode::from(DEFECT));
                }
            }
            println!("floor_source\tresolution\t{tag}");
        }
    }
    write(out, &render_floor(&floor))?;
    for (id, v) in &floor {
        println!("prior_floor\t{id}\t{v}");
    }
    Ok(ExitCode::SUCCESS)
}
