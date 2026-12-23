//! 머신 목록 파일(`machines.json`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

/// 목록의 머신 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    /// 접속에 쓰는 `tasty-attach` 프로필 이름. 접속할 때마다 프로필을 다시 읽는다. 이 머신 자신을
    /// 가리키는 항목([`Machine::this_machine`])에는 없다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// 목록을 가진 이 머신 자신이다. 프로필 없이 이 머신의 Tasty 포트로 바로 닿는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub this_machine: bool,
    /// 이 머신을 고르는 데 쓰는 라벨. 뜻은 쓰는 쪽이 정한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

/// 이름으로 찾는 머신 목록.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machines {
    #[serde(default)]
    machines: BTreeMap<String, Machine>,
}

/// 목록을 읽고 쓰다 난 오류.
#[derive(Debug)]
pub enum RegistryError {
    /// 데이터 홈을 정할 수 없다.
    NoHome,
    /// 이름이 `[a-z0-9_-]` 1~64자가 아니다.
    BadName(String),
    /// 라벨이 `[a-z0-9_.-]` 1~64자가 아니다.
    BadLabel(String),
    /// 같은 이름의 머신이 이미 있다.
    Exists(String),
    /// 파일을 읽거나 쓰지 못했다.
    Io(PathBuf, std::io::Error),
    /// 파일이 목록 형식이 아니다.
    Format(PathBuf, serde_json::Error),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHome => write!(f, "the Tasty data home is unknown"),
            Self::BadName(name) => write!(f, "machine name {name:?} is not [a-z0-9_-]{{1,64}}"),
            Self::BadLabel(label) => write!(f, "label {label:?} is not [a-z0-9_.-]{{1,64}}"),
            Self::Exists(name) => write!(f, "machine {name:?} already exists"),
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Format(path, error) => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for RegistryError {}

/// 머신 이름으로 쓸 수 있는 문자열인가.
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 라벨로 쓸 수 있는 문자열인가.
pub fn valid_label(label: &str) -> bool {
    (1..=64).contains(&label.len())
        && label.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
}

impl Machine {
    /// 이 머신으로 가는 통로를 연다. 이 머신 자신이면 `this_port` 가 주는 포트로 바로 열고, 아니면
    /// 프로필로 연다.
    pub fn open(
        &self,
        this_port: impl FnOnce() -> Result<u16, String>,
    ) -> anyhow::Result<crate::Link> {
        if self.this_machine {
            Ok(crate::Link::loopback(
                this_port().map_err(anyhow::Error::msg)?,
            ))
        } else {
            crate::Link::open(&self.profile)
        }
    }
}

impl Machines {
    /// 데이터 홈의 목록 파일 경로.
    pub fn path() -> Result<PathBuf, RegistryError> {
        tasty_utils::path::tasty_home()
            .map(|home| home.join_local("machines.json"))
            .ok_or(RegistryError::NoHome)
    }

    /// 파일에서 읽는다. 파일이 없으면 빈 목록이다.
    pub fn load_from(path: &Path) -> Result<Self, RegistryError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(RegistryError::Io(path.to_path_buf(), error)),
        };
        serde_json::from_str(&text)
            .map_err(|error| RegistryError::Format(path.to_path_buf(), error))
    }

    /// 파일에 쓴다. 옆에 임시 파일을 쓰고 이름을 바꿔, 쓰다 끊겨도 앞 내용이 남는다.
    pub fn save_to(&self, path: &Path) -> Result<(), RegistryError> {
        let io = |error| RegistryError::Io(path.to_path_buf(), error);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| RegistryError::Format(path.to_path_buf(), error))?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, format!("{text}\n")).map_err(io)?;
        std::fs::rename(&partial, path).map_err(io)
    }

    /// 파일의 목록을 읽어 고치고 다시 쓴다. 다른 프로세스나 스레드가 함께 고쳐도 어느 쪽의 변경도 사라지지
    /// 않게 파일 잠금 안에서 한다. `change`가 실패하면 쓰지 않는다. 메인 루프에서 부르지 않는다.
    pub fn edit<T, E: From<RegistryError>>(
        path: &Path,
        change: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let io = |error| RegistryError::Io(path.to_path_buf(), error);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let _held = tasty_utils::file_replace::lock(path).map_err(io)?;
        let mut list = Self::load_from(path)?;
        let done = change(&mut list)?;
        list.save_to(path)?;
        Ok(done)
    }

    /// 이 머신 자신을 가리키는 항목의 이름.
    pub fn this_machine(&self) -> Option<&str> {
        self.iter()
            .find(|(_, machine)| machine.this_machine)
            .map(|(name, _)| name)
    }

    /// 이 머신 자신을 `this-machine`으로 올린다. 이미 올라 있으면 그대로 둔다.
    pub fn add_this_machine(&mut self) -> Result<(), RegistryError> {
        if self.this_machine().is_some() {
            return Ok(());
        }
        self.add(
            "this-machine",
            Machine {
                profile: String::new(),
                this_machine: true,
                labels: Vec::new(),
            },
        )
    }

    /// 머신을 더한다. 같은 이름이 있으면 거절한다. 라벨은 정렬하고 겹친 것을 하나로 둔다.
    pub fn add(&mut self, name: &str, mut machine: Machine) -> Result<(), RegistryError> {
        if !valid_name(name) {
            return Err(RegistryError::BadName(name.to_string()));
        }
        if let Some(bad) = machine.labels.iter().find(|label| !valid_label(label)) {
            return Err(RegistryError::BadLabel(bad.clone()));
        }
        if self.machines.contains_key(name) {
            return Err(RegistryError::Exists(name.to_string()));
        }
        machine.labels.sort();
        machine.labels.dedup();
        self.machines.insert(name.to_string(), machine);
        Ok(())
    }

    /// 머신을 뺀다. 있었으면 그 머신을 돌려준다.
    pub fn remove(&mut self, name: &str) -> Option<Machine> {
        self.machines.remove(name)
    }

    pub fn get(&self, name: &str) -> Option<&Machine> {
        self.machines.get(name)
    }

    /// 이름순으로 돈다.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Machine)> {
        self.machines
            .iter()
            .map(|(name, machine)| (name.as_str(), machine))
    }

    pub fn is_empty(&self) -> bool {
        self.machines.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(profile: &str, labels: &[&str]) -> Machine {
        Machine {
            profile: profile.to_string(),
            this_machine: false,
            labels: labels.iter().map(|l| (*l).to_string()).collect(),
        }
    }

    #[test]
    fn edits_made_at_the_same_time_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("home").join_local("machines.json");
        std::thread::scope(|scope| {
            for n in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    Machines::edit(path, |list| list.add(&format!("m{n}"), machine("box", &[])))
                        .unwrap();
                });
            }
        });
        assert_eq!(Machines::load_from(&path).unwrap().iter().count(), 8);
        let refused = Machines::edit(&path, |list| {
            list.remove("m0");
            list.add("m1", machine("box", &[]))
        });
        assert!(matches!(refused, Err(RegistryError::Exists(_))));
        assert_eq!(Machines::load_from(&path).unwrap().iter().count(), 8);
    }

    #[test]
    fn this_machine_is_listed_once() {
        let mut list = Machines::default();
        list.add_this_machine().unwrap();
        assert_eq!(list.this_machine(), Some("this-machine"));
        list.remove("this-machine");
        let me = Machine {
            this_machine: true,
            ..machine("", &["gpu"])
        };
        list.add("desk", me).unwrap();
        list.add_this_machine().unwrap();
        assert_eq!(list.this_machine(), Some("desk"));
        assert_eq!(list.iter().count(), 1);
    }

    #[test]
    fn this_machine_is_stored_without_a_profile_and_opens_on_its_own_port() {
        let me = Machine {
            profile: String::new(),
            this_machine: true,
            labels: vec!["linux".into()],
        };
        let text = serde_json::to_value(&me).unwrap();
        assert_eq!(
            text,
            serde_json::json!({"this_machine": true, "labels": ["linux"]})
        );
        assert_eq!(serde_json::from_value::<Machine>(text).unwrap(), me);
        // 앞서 쓴 목록의 항목은 다른 머신으로 읽힌다.
        let old: Machine = serde_json::from_value(serde_json::json!({"profile": "box"})).unwrap();
        assert!(!old.this_machine);
        assert!(me.open(|| Ok(4242)).is_ok());
        assert!(me.open(|| Err("no port".into())).is_err());
    }

    #[test]
    fn a_saved_list_reads_back_and_a_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("nested").join_local("machines.json");
        assert!(Machines::load_from(&path).unwrap().is_empty());
        let mut list = Machines::default();
        list.add("build-box", machine("box", &["linux", "gpu", "linux"]))
            .unwrap();
        list.save_to(&path).unwrap();
        let read = Machines::load_from(&path).unwrap();
        assert_eq!(read, list);
        assert_eq!(read.get("build-box").unwrap().labels, ["gpu", "linux"]);
        assert!(!path.with_extension("json.partial").exists());
    }

    #[test]
    fn add_refuses_a_bad_name_a_bad_label_and_a_taken_name() {
        let mut list = Machines::default();
        assert!(matches!(
            list.add("../x", machine("p", &[])),
            Err(RegistryError::BadName(_))
        ));
        assert!(matches!(
            list.add("a", machine("p", &["Has Space"])),
            Err(RegistryError::BadLabel(_))
        ));
        list.add("a", machine("p", &[])).unwrap();
        assert!(matches!(
            list.add("a", machine("q", &[])),
            Err(RegistryError::Exists(_))
        ));
        assert_eq!(list.get("a").unwrap().profile, "p");
        assert_eq!(list.remove("a"), Some(machine("p", &[])));
        assert_eq!(list.remove("a"), None);
    }

    #[test]
    fn a_file_that_is_not_a_list_is_an_error_not_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("machines.json");
        std::fs::write(&path, "[1, 2").unwrap();
        assert!(matches!(
            Machines::load_from(&path),
            Err(RegistryError::Format(..))
        ));
    }
}
