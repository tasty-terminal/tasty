//! 비밀이 아닌 기록 파일 `hub-account.json`.
//!
//! 읽지 못한 파일은 건드리지 않는다. 처음 쓰는 기기로 다루는 것은 파일이 없을 때뿐이다. 그러지 않으면 저장 칸이 옛
//! 상태로 돌아간 것을 알아챌 수 없다.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tasty_account_envelope::{DeviceRecord, Generation, KeyEpoch, Mode};
use tasty_account_hub::Uuid;
use tasty_utils::file_replace;

use crate::local::{KeyStateHash, LoginMark};
use crate::noted::KeyNote;

pub(crate) const FILE_NAME: &str = "hub-account.json";
const VERSION: u64 = 1;

/// 기록 파일을 쓸 수 없는 까닭. 파일은 그대로 남아 있다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordsProblem {
    /// 권한이나 입출력 오류로 읽지 못했다.
    #[error("could not read the Tasty Hub record: {0}")]
    Unreadable(String),
    /// 내용을 해석할 수 없다.
    #[error("the Tasty Hub record is damaged")]
    Damaged,
    /// 더 새 버전의 Tasty가 썼다.
    #[error("the Tasty Hub record was written by a newer version of Tasty")]
    Newer,
}

#[derive(Clone, Default)]
pub(crate) struct Records {
    /// 사용자가 정한 기기 이름. 규칙에 맞는지는 쓰는 쪽이 본다.
    pub(crate) device_name: Option<String>,
    /// Hub 주소마다의 기록.
    pub(crate) hubs: BTreeMap<String, HubRecord>,
}

/// 기기 이름은 뺀다.
impl std::fmt::Debug for Records {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Records")
            .field("hubs", &self.hubs)
            .finish_non_exhaustive()
    }
}

/// 아무것도 적지 않은 Hub는 없는 것과 같다.
impl PartialEq for Records {
    fn eq(&self, other: &Self) -> bool {
        let hubs = |records: &Self| {
            let used = |(_, hub): &(&String, &HubRecord)| **hub != HubRecord::default();
            records
                .hubs
                .iter()
                .filter(used)
                .map(|(name, hub)| (name.clone(), hub.clone()))
                .collect::<Vec<_>>()
        };
        self.device_name == other.device_name && hubs(self) == hubs(other)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HubRecord {
    /// 성립한 로그인의 표식. 없으면 로그아웃 상태다.
    pub(crate) login: Option<LoginMark>,
    /// 키 저장소에 로그인 항목이 있을 수 있다. 쓰기 전에 참으로 바꾸고, 지웠거나 없다고 확인한 뒤에만 거짓으로 바꾼다.
    pub(crate) login_item: bool,
    /// 데이터 키 항목에 대한 같은 값.
    pub(crate) key_item: bool,
    /// 로그아웃했는데 데이터 키 항목이 남았을 수 있다. 참이면 그 항목을 쓰지 않고 먼저 지운다. 지웠거나 새 키를 저장하면
    /// 거짓이다. 만료된 로그인의 키는 다시 로그인하면 쓰므로 `key_item`만으로는 둘을 나눌 수 없다.
    pub(crate) key_discard: bool,
    /// 계정마다 이 기기가 본 상태. 로그아웃해도 남긴다.
    pub(crate) accounts: BTreeMap<Uuid, DeviceRecord>,
    /// 계정마다, 사용자가 새 복구 키를 간직했다고 하지 않은 변경의 지문. 로그아웃해도 남긴다. 빈 목록은 두지 않는다.
    pub(crate) key_notes: BTreeMap<Uuid, Vec<KeyNote>>,
}

impl HubRecord {
    /// 조건에 맞는 지문만 남긴다.
    pub(crate) fn retain_key_notes(&mut self, account: Uuid, keeps: impl FnMut(&KeyNote) -> bool) {
        if let Some(notes) = self.key_notes.get_mut(&account) {
            notes.retain(keeps);
            if notes.is_empty() {
                self.key_notes.remove(&account);
            }
        }
    }
}

pub(crate) fn path_in(home: &Path) -> PathBuf {
    use tasty_utils::local_path::LocalPathExt as _;
    home.join_local(FILE_NAME)
}

pub(crate) fn read(path: &Path) -> Result<Records, RecordsProblem> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        // 끊긴 링크는 파일이 없는 것이 아니다.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && path.symlink_metadata().is_err() =>
        {
            return Ok(Records::default());
        }
        Err(error) => return Err(RecordsProblem::Unreadable(error.to_string())),
    };
    let version: FileVersion =
        serde_json::from_slice(&bytes).map_err(|_| RecordsProblem::Damaged)?;
    if version.version > VERSION {
        return Err(RecordsProblem::Newer);
    }
    serde_json::from_slice::<File>(&bytes)
        .ok()
        .filter(|file| file.version == VERSION)
        .and_then(File::into_records)
        .ok_or(RecordsProblem::Damaged)
}

pub(crate) fn write(path: &Path, records: &Records) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(&File::from_records(records))?;
    if let Some(home) = path.parent() {
        std::fs::create_dir_all(home)?;
    }
    // 전원이 끊겨 비거나 잘린 파일이 남으면 손상으로 읽혀 로그인이 막힌다.
    let options = file_replace::Options {
        sync: true,
        ..Default::default()
    };
    file_replace::replace_with(path, &bytes, options)
}

#[derive(Deserialize)]
struct FileVersion {
    version: u64,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,
    #[serde(default)]
    hubs: BTreeMap<String, FileHub>,
}

#[derive(Serialize, Deserialize)]
struct FileHub {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<String>,
    login_item: bool,
    key_item: bool,
    key_discard: bool,
    #[serde(default)]
    accounts: BTreeMap<String, FileAccount>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    key_notes: BTreeMap<String, Vec<FileKeyNote>>,
}

#[derive(Serialize, Deserialize)]
struct FileKeyNote {
    state: String,
    key_epoch: u64,
    account_revision: u64,
}

#[derive(Serialize, Deserialize)]
struct FileAccount {
    mode: String,
    key_epoch: u64,
    generations: [Option<u64>; 3],
}

impl File {
    fn from_records(records: &Records) -> Self {
        let hubs = records.hubs.iter();
        Self {
            version: VERSION,
            device_name: records.device_name.clone(),
            hubs: hubs
                .map(|(hub, record)| (hub.clone(), FileHub::from_record(record)))
                .collect(),
        }
    }

    fn into_records(self) -> Option<Records> {
        let hubs = self.hubs.into_iter();
        Some(Records {
            device_name: self.device_name,
            hubs: hubs
                .map(|(hub, record)| Some((hub, record.into_record()?)))
                .collect::<Option<_>>()?,
        })
    }
}

impl FileHub {
    fn from_record(record: &HubRecord) -> Self {
        let accounts = record.accounts.iter();
        Self {
            login: record.login.map(|mark| mark.to_string()),
            login_item: record.login_item,
            key_item: record.key_item,
            key_discard: record.key_discard,
            accounts: accounts
                .map(|(id, seen)| (id.to_string(), FileAccount::from_record(seen)))
                .collect(),
            key_notes: record
                .key_notes
                .iter()
                .map(|(id, notes)| {
                    let notes = notes.iter().map(FileKeyNote::from_record).collect();
                    (id.to_string(), notes)
                })
                .collect(),
        }
    }

    fn into_record(self) -> Option<HubRecord> {
        let login = match self.login {
            Some(text) => Some(LoginMark::parse(&text)?),
            None => None,
        };
        let accounts = self.accounts.into_iter();
        Some(HubRecord {
            login,
            // 표식은 로그인 항목을 쓴 뒤에만 적는다. 데이터 키는 로그인한 동안에 생기므로, 파일이 그보다 앞의 사본으로
            // 돌아가면 항목이 있는데 없다고 적혀 있다. 표식이 있으면 두 항목이 있을 수 있다고 본다. 파일의 값을 믿으면
            // 로그아웃이 비밀을 남기고 성공한다.
            login_item: self.login_item || login.is_some(),
            key_item: self.key_item || self.key_discard || login.is_some(),
            key_discard: self.key_discard,
            accounts: accounts
                .map(|(id, seen)| Some((Uuid::parse_str(&id).ok()?, seen.into_record()?)))
                .collect::<Option<_>>()?,
            key_notes: self
                .key_notes
                .into_iter()
                .map(|(id, notes)| {
                    let notes = notes.into_iter().map(FileKeyNote::into_record);
                    Some((Uuid::parse_str(&id).ok()?, notes.collect::<Option<_>>()?))
                })
                .collect::<Option<_>>()?,
        })
    }
}

impl FileKeyNote {
    fn from_record(note: &KeyNote) -> Self {
        Self {
            state: note.state.to_string(),
            key_epoch: note.key_epoch,
            account_revision: note.revision,
        }
    }

    fn into_record(self) -> Option<KeyNote> {
        Some(KeyNote {
            state: KeyStateHash::parse(&self.state)?,
            key_epoch: self.key_epoch,
            revision: self.account_revision,
        })
    }
}

impl FileAccount {
    fn from_record(record: &DeviceRecord) -> Self {
        Self {
            mode: record.mode.as_str().to_owned(),
            key_epoch: record.key_epoch.get(),
            generations: record.generations.map(|seen| seen.map(Generation::get)),
        }
    }

    fn into_record(self) -> Option<DeviceRecord> {
        let mode = [Mode::Encrypted, Mode::Plain]
            .into_iter()
            .find(|mode| mode.as_str() == self.mode)?;
        let mut generations = [None; 3];
        for (out, seen) in generations.iter_mut().zip(self.generations) {
            *out = match seen {
                Some(value) => Some(Generation::new(value).ok()?),
                None => None,
            };
        }
        Some(DeviceRecord {
            mode,
            key_epoch: KeyEpoch::new(self.key_epoch).ok()?,
            generations,
        })
    }
}
