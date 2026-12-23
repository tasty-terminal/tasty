//! remote-profile은 로컬 프로필 파일을 직접 읽고 쓴다. --name으로 대상을 지정한다.
//! --identity 경로는 `<name>-key` passkey로 저장하고 프로필에는 그 이름만 기록한다.
//! 프로필을 저장한 뒤에는 이 데이터 폴더에서 실행 중인 Tasty에 이름을 알린다.

use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result};
use tasty_i18n::{t, t_args, t_fmt, t_fmt2};
use tasty_ipc::client::IpcConnection;
use tasty_ipc::protocol::JsonRpcRequest;
use tasty_remote_profiles::{
    ConfigAvailability, ImportError, PasskeyCommand, Passkeys, ProfileCommand, ProfileOutcome,
    ProfilePatch, RemoteFileStore, RemoteProfile, RemoteProfiles, SshConfigHost,
    config_availability, enumerate_hosts, imported_as, is_known_kind, is_valid_shell,
    prepare_import, sanitize_passkey_name, user_config_path,
};

use crate::commands::remote_profile::RemoteProfileCommands;
use crate::out::outln;

/// `--identity <path>` 를 path kind passkey `<name>-key` 로 분리 저장하고 그 이름을
/// 반환한다(프로필 `passkey_ref` 로 연결). 같은 path 면 그대로 갱신(upsert).
fn link_identity_passkey(name: &str, identity: &str) -> (String, PasskeyCommand) {
    let pk_name = format!("{}-key", sanitize_passkey_name(name));
    (
        pk_name.clone(),
        PasskeyCommand::Path {
            name: pk_name,
            path: identity.to_owned(),
        },
    )
}

fn set_patch(
    patch: &mut ProfilePatch,
    key: &str,
    val: impl Into<tasty_remote_profiles::FieldValue>,
) {
    patch.fields.insert(key.into(), Some(val.into()));
}

fn save_profile(
    p: RemoteProfile,
    identity: Option<&String>,
    port_file: Option<&str>,
    command: impl FnOnce(RemoteProfile) -> ProfileCommand,
) -> Result<ProfileOutcome> {
    let linked = identity.map(|path| link_identity_passkey(&p.name, path).1);
    let name = p.name.clone();
    let saved = RemoteFileStore::for_home()?.profile(command(p), linked)?;
    announce(&name, port_file);
    Ok(saved)
}

/// 실행 중인 Tasty의 답을 기다리는 시간. 받은 쪽은 확인을 시작만 하고 답한다.
const ANNOUNCE_WAIT: Duration = Duration::from_secs(5);

/// 저장한 프로필의 이름을 실행 중인 Tasty에 알린다. 실행 중이 아니면 알릴 곳이 없다. 알리지 못해도
/// 저장은 끝났으므로 명령을 실패로 하지 않고 표준 오류에 적는다.
fn announce(name: &str, port_file: Option<&str>) {
    let Ok(port) = crate::port_file::read_port_diagnosed(port_file) else {
        return;
    };
    if crate::port_file::exited_owner(port_file, port).is_some() {
        return;
    }
    // 강제로 끝난 헤드리스 인스턴스의 포트 파일은 남아 있을 수 있다. 듣는 쪽이 없으면 꺼진 것이다.
    let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return;
    };
    if let Err(error) = tell(stream, name, port_file) {
        crate::out::errln!(
            "{}",
            t_fmt2(
                "cli.remote_profile.announce_failed",
                name,
                &format!("{error:#}")
            )
        );
    }
}

fn tell(stream: TcpStream, name: &str, port_file: Option<&str>) -> Result<()> {
    let mut connection =
        IpcConnection::local(stream, crate::port_file::read_matching_record(port_file)?)?;
    let request = JsonRpcRequest {
        jsonrpc: "2.0".into(),
        method: "network.profile_changed".into(),
        params: serde_json::json!({ "name": name }),
        id: Some(serde_json::json!(1)),
        session_token: None,
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
    };
    connection
        .send_reading_within(&request, ANNOUNCE_WAIT)?
        .map(|_| ())
        .context("no answer")
}

// The first commit succeeds before any SSH execution. The result patch has an in-lock
// precondition, so a slow probe cannot restore or overwrite a subsequently edited profile.
fn detect_saved(
    profile: Option<RemoteProfile>,
    force: bool,
) -> Result<Option<Result<crate::ssh::PortMode>>> {
    let Some(original) = profile else {
        anyhow::bail!("saved profile cannot be interpreted for detection");
    };
    let mut detected = original.clone();
    let passkeys = Passkeys::load();
    let result = if force {
        Some(crate::ssh::detect_for_profile(&detected, &passkeys))
    } else {
        crate::ssh::apply_shell_to_profile(&mut detected, &passkeys)
    };
    let failed = result.as_ref().is_some_and(|r| r.is_err());
    let mut patch = ProfilePatch {
        expected: Some(original.clone()),
        ..Default::default()
    };
    patch
        .fields
        .insert("detect_failed".into(), failed.then(|| "true".into()));
    RemoteFileStore::for_home()?.profile(
        ProfileCommand::Patch {
            name: original.name,
            patch,
        },
        None,
    )?;
    Ok(result)
}

/// `tasty tool remote-profile ...` 로컬 분기 진입점.
#[allow(clippy::cognitive_complexity)] // complexity-exempt: CLI 서브커맨드 평면 match 디스패치 — arm 수 많으나 중첩 얕음, 분해 시 라우팅 추적만 어려워짐
pub fn run(command: &RemoteProfileCommands, own_port_file: Option<&str>) -> Result<()> {
    match command {
        RemoteProfileCommands::AddSsh {
            name,
            host,
            user,
            port,
            identity,
            options,
            shell,
            label,
        } => {
            if !is_valid_shell(shell) {
                anyhow::bail!("{}", t_fmt("cli.remote_profile.unknown_shell", shell));
            }
            let mut p = RemoteProfile::new(name.clone(), "ssh");
            p.set_field("host", host.clone());
            if let Some(u) = user {
                p.set_field("user", u.clone());
            }
            if let Some(pt) = port {
                p.set_field("port", pt.to_string());
            }
            if !options.is_empty() {
                p.set_field("extra_options", options.clone());
            }
            p.set_field("shell", shell.clone());
            p.label = label.clone();
            if let Some(idf) = identity {
                p.passkey_ref = Some(link_identity_passkey(name, idf).0);
            }
            let saved = save_profile(p, identity.as_ref(), own_port_file, ProfileCommand::Insert)?;
            let detect = detect_saved(saved.profile, false)
                .context("profile save committed; detection status update failed")?;
            let key = "cli.remote_profile.ssh_added";
            outln!("{}", t_fmt2(key, name, host))?;
            report_detect(name, &detect)?;
            Ok(())
        }
        RemoteProfileCommands::AddAttach {
            name,
            ssh_ref,
            host,
            user,
            port,
            identity,
            options,
            remote_tasty,
            port_mode,
            port_file,
            label,
        } => {
            if ssh_ref.is_some() && host.is_some() {
                anyhow::bail!("{}", t("cli.remote_profile.attach_ref_xor_host"));
            }
            if ssh_ref.is_none() && host.is_none() {
                anyhow::bail!("{}", t("cli.remote_profile.attach_needs_ref_or_host"));
            }
            let profiles = RemoteProfiles::load();
            let mut p = RemoteProfile::new(name.clone(), "tasty-attach");
            if let Some(r) = ssh_ref {
                if profiles.get(r).is_none() {
                    crate::out::errln!("{}", t_fmt("cli.remote_profile.attach_ref_missing", r));
                }
                p.set_field("ssh_ref", r.clone());
            } else {
                if let Some(h) = host {
                    p.set_field("host", h.clone());
                }
                if let Some(u) = user {
                    p.set_field("user", u.clone());
                }
                if let Some(pt) = port {
                    p.set_field("port", pt.to_string());
                }
                if !options.is_empty() {
                    p.set_field("extra_options", options.clone());
                }
                if let Some(idf) = identity {
                    p.passkey_ref = Some(link_identity_passkey(name, idf).0);
                }
            }
            p.set_field("remote_tasty", remote_tasty.clone());
            p.set_field("port_mode", port_mode.clone());
            if let Some(pf) = port_file {
                p.set_field("port_file", pf.clone());
            }
            p.label = label.clone();
            let linked_identity = if ssh_ref.is_none() {
                identity.as_ref()
            } else {
                None
            };
            save_profile(p, linked_identity, own_port_file, ProfileCommand::Insert)?;
            let key = "cli.remote_profile.attach_added";
            outln!("{}", t_fmt(key, name))?;
            Ok(())
        }
        RemoteProfileCommands::List { json, kind } => {
            let profiles = RemoteProfiles::load();
            let matches_kind = |p: &RemoteProfile| kind.as_deref().is_none_or(|k| p.kind == k);
            if *json {
                let arr: Vec<_> = profiles
                    .profiles
                    .iter()
                    .filter(|p| matches_kind(p))
                    .map(profile_json)
                    .collect();
                outln!("{}", serde_json::to_string_pretty(&arr)?)?;
            } else {
                let rows: Vec<&RemoteProfile> = profiles
                    .profiles
                    .iter()
                    .filter(|p| matches_kind(p))
                    .collect();
                if rows.is_empty() {
                    outln!("{}", t("cli.remote_profile.list_empty"))?;
                } else {
                    // 헤더는 컬럼 폭을 언어별로 맞춰야 해서(CJK 는 표시 폭이 2배)
                    // 패딩까지 포함한 한 줄 전체를 번역 값으로 둔다.
                    outln!("{}", t("cli.remote_profile.list_header"))?;
                    for p in rows {
                        let (dest, detail) = summarize(p);
                        outln!(
                            "{:<16} {:<13} {:<24} {:<16} {}",
                            p.name,
                            p.kind,
                            dest,
                            detail,
                            status_of(p),
                        )?;
                    }
                }
            }
            Ok(())
        }
        RemoteProfileCommands::Show { name, json } => {
            let profiles = RemoteProfiles::load();
            let passkeys = Passkeys::load();
            let Some(p) = profiles.get(name) else {
                anyhow::bail!("{}", t_fmt("cli.remote_profile.not_found", name));
            };
            if *json {
                outln!("{}", serde_json::to_string_pretty(p)?)?;
                return Ok(());
            }
            // 필드 식별자와 미등록 kind의 raw 키를 같은 열에 표시하므로 라벨은 번역하지 않는다.
            // JSON과는 type/kind, passkey/passkey_ref처럼 이름이 다른 항목도 있다.
            outln!("name          : {}", p.name)?;
            outln!("type          : {}", p.kind)?;
            if let Some(l) = &p.label {
                outln!("label         : {l}")?;
            }
            if let Some(pk) = &p.passkey_ref {
                let status = if passkeys.get(pk).is_some() {
                    ""
                } else {
                    t("cli.remote_profile.show_passkey_missing")
                };
                outln!("passkey       : {pk}{status}")?;
            }
            if let Some(v) = p.as_ssh() {
                outln!("destination   : {}", v.ssh_destination())?;
                if let Some(port) = v.port() {
                    outln!("port          : {port}")?;
                }
                if !v.extra_options().is_empty() {
                    outln!("extra_options : {}", v.extra_options().join(", "))?;
                }
                outln!("shell         : {}", v.shell())?;
                if v.is_disabled() {
                    outln!(
                        "status        : {}",
                        t_fmt("cli.remote_profile.show_status_disabled", name)
                    )?;
                }
            } else if let Some(a) = p.as_attach() {
                match a.ssh_ref() {
                    Some(r) => outln!(
                        "ssh_ref       : {r} {}",
                        t("cli.remote_profile.show_ref_note")
                    )?,
                    None => {
                        outln!("destination   : {}", a.ssh_destination())?;
                        if let Some(port) = a.port() {
                            outln!("port          : {port}")?;
                        }
                        if !a.extra_options().is_empty() {
                            outln!("extra_options : {}", a.extra_options().join(", "))?;
                        }
                    }
                }
                outln!("remote_tasty  : {}", a.remote_tasty())?;
                outln!("port_mode     : {}", a.port_mode())?;
                if let Some(pf) = a.port_file() {
                    outln!("port_file     : {pf}")?;
                }
            } else {
                for (k, val) in &p.fields {
                    outln!("{k:<14}: {val:?}")?;
                }
            }
            Ok(())
        }
        RemoteProfileCommands::Edit {
            name,
            host,
            user,
            port,
            identity,
            options,
            ssh_ref,
            remote_tasty,
            port_mode,
            port_file,
            shell,
            label,
        } => {
            if let Some(s) = shell
                && !is_valid_shell(s)
            {
                anyhow::bail!("{}", t_fmt("cli.remote_profile.unknown_shell", s));
            }
            let mut patch = ProfilePatch::default();
            if let Some(h) = host {
                set_patch(&mut patch, "host", h.clone());
            }
            if let Some(u) = user {
                set_patch(&mut patch, "user", u.clone());
            }
            if let Some(pt) = port {
                set_patch(&mut patch, "port", pt.to_string());
            }
            if let Some(idf) = identity {
                patch.passkey_ref = Some(Some(link_identity_passkey(name, idf).0));
            }
            if !options.is_empty() {
                set_patch(&mut patch, "extra_options", options.clone());
            }
            if let Some(r) = ssh_ref {
                set_patch(&mut patch, "ssh_ref", r.clone());
            }
            if let Some(rt) = remote_tasty {
                set_patch(&mut patch, "remote_tasty", rt.clone());
            }
            if let Some(pm) = port_mode {
                set_patch(&mut patch, "port_mode", pm.clone());
            }
            if let Some(pf) = port_file {
                set_patch(&mut patch, "port_file", pf.clone());
            }
            if label.is_some() {
                patch.label = Some(label.clone());
            }
            if let Some(s) = shell {
                set_patch(&mut patch, "shell", s.clone());
            }
            let linked = identity
                .as_ref()
                .map(|idf| link_identity_passkey(name, idf).1);
            let saved = RemoteFileStore::for_home()?.profile(
                ProfileCommand::Patch {
                    name: name.clone(),
                    patch,
                },
                linked,
            )?;
            announce(name, own_port_file);
            let detect =
                if shell.is_some() && saved.profile.as_ref().is_some_and(|p| p.kind == "ssh") {
                    detect_saved(saved.profile, false)
                        .context("profile save committed; detection status update failed")?
                } else {
                    None
                };
            outln!("{}", t_fmt("cli.remote_profile.updated", name))?;
            report_detect(name, &detect)?;
            Ok(())
        }
        RemoteProfileCommands::Detect { name } => {
            let profiles = RemoteProfiles::load();
            let Some(p) = profiles.get(name).cloned() else {
                anyhow::bail!("{}", t_fmt("cli.remote_profile.not_found", name));
            };
            if p.as_attach().is_some() {
                return detect_attach(&profiles, &p);
            }
            // ssh kind(또는 기타): 셸 감지 프로브.
            match detect_saved(Some(p), true)?.expect("forced detection always returns a result") {
                Ok(mode) => outln!(
                    "{}",
                    t_fmt2("cli.remote_profile.detect_ok", name, mode.as_str())
                )?,
                Err(e) => outln!(
                    "{}",
                    t_args(
                        "cli.remote_profile.detect_failed",
                        &[&e.to_string(), name, name]
                    )
                )?,
            }
            Ok(())
        }
        RemoteProfileCommands::Remove { name } => {
            let saved = RemoteFileStore::for_home()?
                .profile(ProfileCommand::Remove { name: name.clone() }, None)?;
            if saved.removed {
                outln!("{}", t_fmt("cli.remote_profile.removed", name))?;
            } else {
                anyhow::bail!("{}", t_fmt("cli.remote_profile.not_found", name));
            }
            Ok(())
        }
        RemoteProfileCommands::ListLocal { json } => list_local(*json),
        RemoteProfileCommands::Import { from, name, label } => {
            let profiles = RemoteProfiles::load();
            let p = prepare_import(&profiles, &enumerate_hosts(), from, name, label.clone())
                .map_err(import_error_message)?;
            save_profile(p, None, own_port_file, ProfileCommand::Insert)?;
            outln!("{}", t_fmt2("cli.remote_profile.import_added", name, from))?;
            // 셸 감지는 SSH 접속을 발생시키므로 가져오기에 묶지 않는다 — 여러 건을
            // 가져올 때 접속이 연쇄로 일어난다. 필요할 때 사용자가 직접 돌린다.
            outln!("{}", t_fmt("cli.remote_profile.import_detect_hint", name))?;
            Ok(())
        }
    }
}

/// [`ImportError`] 를 사용자 문구로. 크레이트는 문자열을 갖지 않으므로 여기서 만든다.
fn import_error_message(e: ImportError) -> anyhow::Error {
    match e {
        ImportError::UnknownAlias(a) => {
            anyhow::anyhow!("{}", t_fmt("cli.remote_profile.import_unknown_alias", &a))
        }
        ImportError::NameTaken(n) => {
            anyhow::anyhow!("{}", t_fmt("cli.remote_profile.import_name_taken", &n))
        }
    }
}

/// `list-local` — 로컬 ssh config 의 alias 열거. ssh 를 실행하지 않는 순수 파일 읽기다.
fn list_local(json: bool) -> Result<()> {
    let hosts = enumerate_hosts();
    let profiles = RemoteProfiles::load();
    if json {
        // 기존 JSON 출력은 배열이다. 파일 부재·읽기 실패·빈 목록을 구분하려면
        // config_exists/config_readable을 제공하는 remote.profile.list_local IPC를 사용한다.
        let arr: Vec<_> = hosts
            .iter()
            .map(|h| {
                serde_json::json!({
                    "name": h.alias,
                    "source": h.source.display().to_string(),
                    "hostname": h.hostname,
                    "user": h.user,
                    "port": h.port,
                    "imported_as": imported_as(&profiles, &h.alias),
                })
            })
            .collect();
        outln!("{}", serde_json::to_string_pretty(&arr)?)?;
        return Ok(());
    }
    if hosts.is_empty() {
        // 텍스트 출력은 설정 파일 부재·읽기 실패·Host 항목 부재를 구분한다.
        let path = user_config_path();
        let avail = config_availability(path.as_deref());
        let shown = path
            .map(|p| tasty_utils::path::tilde_abbreviate(&p))
            .unwrap_or_else(|| "~/.ssh/config".into());
        outln!("{}", t_fmt(list_local_empty_key(avail), &shown))?;
        return Ok(());
    }
    // 헤더는 `list` 와 같은 이유로 패딩 포함 한 줄 전체를 번역 값으로 둔다.
    outln!("{}", t("cli.remote_profile.list_local_header"))?;
    for h in &hosts {
        outln!(
            "{:<20} {:<28} {:<20} {}",
            elide(&h.alias, 20),
            elide(&tasty_utils::path::tilde_abbreviate(&h.source), 28),
            elide(&target_hint(h), 20),
            imported_as(&profiles, &h.alias).unwrap_or("-"),
        )?;
    }
    Ok(())
}

/// 목록이 비었을 때의 문구 키. 부재·못 읽음 문장은 GUI "From ssh config" 섹션과 같다.
fn list_local_empty_key(avail: ConfigAvailability) -> &'static str {
    if !avail.exists {
        "cli.remote_profile.list_local_no_config"
    } else if !avail.readable {
        "cli.remote_profile.list_local_unreadable"
    } else {
        "cli.remote_profile.list_local_no_alias"
    }
}

/// 화면에만 쓰는 HostName[:Port] 요약. 둘 다 없으면 -를 반환한다.
fn target_hint(h: &SshConfigHost) -> String {
    match (&h.hostname, h.port) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.clone(),
        (None, Some(port)) => format!(":{port}"),
        (None, None) => "-".into(),
    }
}

/// 표 한 칸을 넘기는 값은 말줄임한다. alias 는 사용자가 쓴 로컬 파일에서 오므로 길이
/// 상한이 없다 — 열이 밀려 표가 통째로 어긋나는 것만 막는다(`--json` 은 원본 그대로).
fn elide(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        return s.to_string();
    }
    let head: String = s.chars().take(width.saturating_sub(1)).collect();
    format!("{head}…")
}

/// tasty-attach 프로필의 원격 포트를 실제로 발견해 검증한다(SSH 접속 1회).
fn detect_attach(profiles: &RemoteProfiles, p: &RemoteProfile) -> Result<()> {
    let passkeys = Passkeys::load();
    let (target, remote_tasty, port_mode, port_file) =
        crate::ssh::resolve_attach_target(p, profiles, &passkeys)?;
    let ssh = crate::ssh::resolve_ssh_path();
    let mode = crate::ssh::PortMode::parse(&port_mode)?;
    let verify = crate::ssh::verification_enabled();
    let debug = cfg!(debug_assertions);
    // 레코드의 포트만 보인다. 토큰은 출력하지 않는다.
    match crate::ssh::discover_remote_record(
        &ssh,
        &target,
        &remote_tasty,
        mode,
        verify,
        debug,
        port_file.as_deref(),
    ) {
        Ok(record) => {
            outln!(
                "{}",
                t_fmt2(
                    "cli.remote_profile.attach_detect_ok",
                    &p.name,
                    &record.port.to_string()
                )
            )?;
            Ok(())
        }
        Err(e) => {
            outln!(
                "{}",
                t_fmt("cli.remote_profile.attach_detect_failed", &e.to_string())
            )?;
            Ok(())
        }
    }
}

/// list --json 한 항목. kind 별 대표 필드를 노출한다.
fn profile_json(p: &RemoteProfile) -> serde_json::Value {
    if let Some(v) = p.as_ssh() {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "host": v.host(),
            "user": v.user(),
            "port": v.port(),
            "passkey_ref": p.passkey_ref,
            "shell": v.shell(),
            "detect_failed": v.detect_failed(),
        })
    } else if let Some(a) = p.as_attach() {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "ssh_ref": a.ssh_ref(),
            "host": a.host(),
            "port": a.port(),
            "passkey_ref": p.passkey_ref,
            "remote_tasty": a.remote_tasty(),
            "port_mode": a.port_mode(),
            "port_file": a.port_file(),
        })
    } else {
        serde_json::json!({ "name": p.name, "kind": p.kind })
    }
}

/// list 표의 (HOST/REF, DETAIL) 두 컬럼을 kind 별로 채운다.
fn summarize(p: &RemoteProfile) -> (String, String) {
    if let Some(v) = p.as_ssh() {
        (v.ssh_destination(), format!("shell={}", v.shell()))
    } else if let Some(a) = p.as_attach() {
        let host_ref = match a.ssh_ref() {
            Some(r) => format!("ref:{r}"),
            None => a.ssh_destination(),
        };
        (host_ref, format!("tasty={}", a.remote_tasty()))
    } else {
        (String::new(), String::new())
    }
}

/// list STATUS 컬럼. 비활성(ssh 감지 실패)·미등록 타입을 표시.
fn status_of(p: &RemoteProfile) -> &'static str {
    if p.as_ssh().map(|v| v.is_disabled()).unwrap_or(false) {
        t("cli.remote_profile.status_detect_failed")
    } else if !is_known_kind(&p.kind) {
        t("cli.remote_profile.status_unknown_kind")
    } else {
        ""
    }
}

/// `apply_shell_to_profile` 결과를 사용자에게 출력한다. 명시 셸(None)은 조용히 넘어간다.
fn report_detect(name: &str, detect: &Option<Result<crate::ssh::PortMode>>) -> Result<()> {
    match detect {
        Some(Ok(mode)) => outln!(
            "{}",
            t_fmt("cli.remote_profile.auto_detect_ok", mode.as_str())
        )?,
        Some(Err(e)) => outln!(
            "{}",
            t_args(
                "cli.remote_profile.auto_detect_failed",
                &[&e.to_string(), name, name]
            )
        )?,
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// STATUS 열은 GUI 배지와 같은 타입을 미등록으로 본다.
    #[test]
    fn status_marks_only_the_kinds_the_gui_marks_unknown() {
        for kind in ["ssh", "smb", "tasty-attach", "http"] {
            assert_eq!(status_of(&RemoteProfile::new("p", kind)), "", "{kind}");
        }
        assert_eq!(
            status_of(&RemoteProfile::new("p", "ftp")),
            t("cli.remote_profile.status_unknown_kind")
        );
    }

    /// 기본 경로에서 CLI의 부재·못 읽음 문장이 GUI 섹션 문장과 같은지.
    #[test]
    fn empty_lines_match_the_gui_section() {
        tasty_i18n::init("en");
        let path = "~/.ssh/config";
        let missing = ConfigAvailability {
            exists: false,
            readable: false,
        };
        let unreadable = ConfigAvailability {
            exists: true,
            readable: false,
        };
        assert_eq!(
            t_fmt(list_local_empty_key(missing), path),
            t("remote_tool.local_ssh_missing")
        );
        assert_eq!(
            t_fmt(list_local_empty_key(unreadable), path),
            t("remote_tool.local_ssh_unreadable")
        );
        let readable = ConfigAvailability {
            exists: true,
            readable: true,
        };
        assert_eq!(
            list_local_empty_key(readable),
            "cli.remote_profile.list_local_no_alias"
        );
    }
}
