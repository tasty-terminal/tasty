//! 머신 목록(`machines.json`)을 관리하고, 머신에 접속해 한도와 사용량을 읽는다.
//! 목록은 이 컴퓨터의 파일이고 접속은 프로필이 정한 길로 가므로 이 Tasty 의 IPC 를 거치지 않는다.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use tasty_i18n::t_fmt;
use tasty_machines::{Machine, Machines, RegistryError};

use crate::commands::machine::MachineCommands;
use crate::out::outln;

/// 목록 오류를 사용자 문구로 바꾼다.
fn explain(error: RegistryError) -> anyhow::Error {
    match error {
        RegistryError::BadName(name) => anyhow!("{}", t_fmt("cli.machine.bad_name", &name)),
        RegistryError::BadLabel(label) => anyhow!("{}", t_fmt("cli.machine.bad_label", &label)),
        RegistryError::Exists(name) => anyhow!("{}", t_fmt("cli.machine.exists", &name)),
        other => anyhow!("{other}"),
    }
}

fn row(name: &str, machine: &Machine) -> Value {
    let mut out = json!({"name": name, "labels": machine.labels});
    if machine.this_machine {
        out["this_machine"] = json!(true);
    } else {
        out["profile"] = json!(machine.profile);
    }
    out
}

/// 머신 하나에 접속해 한도와 사용량을 붙인 행. 닿지 못하면 이유를 싣는다.
fn status_row(name: &str, machine: &Machine) -> Value {
    let mut out = row(name, machine);
    let this_port = || crate::port_file::read_port(None).map_err(|e| format!("{e:#}"));
    match machine.open(this_port).and_then(|link| link.capacity()) {
        Ok(capacity) => {
            out["reachable"] = json!(true);
            out["capacity"] = json!(capacity);
        }
        Err(error) => {
            out["reachable"] = json!(false);
            out["error"] = json!(format!("{error:#}"));
        }
    }
    out
}

/// `tasty tool machine ...` 로컬 분기 진입점.
pub fn run(command: &MachineCommands) -> Result<()> {
    let path = Machines::path().map_err(explain)?;
    let load = || Machines::load_from(&path).map_err(explain);
    match command {
        MachineCommands::Add {
            name,
            profile,
            this,
            labels,
        } => {
            let profile = match (profile, this) {
                (Some(profile), false) => profile.clone(),
                (None, true) => String::new(),
                _ => bail!("{}", tasty_i18n::t("cli.machine.profile_or_this")),
            };
            if !this
                && tasty_remote_profiles::RemoteProfiles::load()
                    .get(&profile)
                    .is_none()
            {
                bail!("{}", t_fmt("cli.remote_profile.not_found", &profile));
            }
            let machine = Machine {
                profile,
                this_machine: *this,
                labels: labels.clone(),
            };
            Machines::edit(&path, |list| list.add(name, machine)).map_err(explain)?;
            outln!("{}", t_fmt("cli.machine.added", name))?;
        }
        MachineCommands::List => {
            let rows: Vec<Value> = load()?.iter().map(|(n, m)| row(n, m)).collect();
            outln!("{}", serde_json::to_string_pretty(&rows)?)?;
        }
        MachineCommands::Remove { name } => {
            let removed = Machines::edit(&path, |list| {
                Ok::<_, RegistryError>(list.remove(name).is_some())
            });
            if !removed.map_err(explain)? {
                bail!("{}", t_fmt("cli.machine.not_found", name));
            }
            outln!("{}", t_fmt("cli.machine.removed", name))?;
        }
        MachineCommands::Status { name } => {
            let list = load()?;
            let rows: Vec<Value> = match name {
                Some(name) => {
                    let machine = list
                        .get(name)
                        .ok_or_else(|| anyhow!("{}", t_fmt("cli.machine.not_found", name)))?;
                    vec![status_row(name, machine)]
                }
                None => list.iter().map(|(n, m)| status_row(n, m)).collect(),
            };
            outln!("{}", serde_json::to_string_pretty(&rows)?)?;
        }
    }
    Ok(())
}
