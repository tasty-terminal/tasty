//! hub에서 받은 테마의 파일과 기록.
//!
//! 테마 폴더의 `hub-installed.json`에 테마 id마다 hub 주소·항목·버전·파일 해시를 적는다. 파일이
//! 기록한 해시와 다르면 사용자가 고친 자기 테마로 본다. 그런 파일은 덮어쓰거나 지우지 않는다.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tasty_utils::file_replace;

use crate::client::hex;
use crate::{HubAddress, HubError, ThemeDownload};

const RECORD_FILE: &str = "hub-installed.json";
/// 파일 이름의 최대 바이트. 파일 시스템의 상한 255에서 확장자와 겹칠 때 붙이는 번호를 뺀 여유다.
const MAX_STEM_BYTES: usize = 200;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    themes: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    hub: String,
    item: String,
    version: String,
    sha256: String,
}

/// 받은 그대로 남아 있는 테마 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledTheme {
    /// 설정이 쓰는 테마 id. 파일 이름에서 `.toml`을 뺀 값이다.
    pub theme_id: String,
    pub version: String,
}

/// 테마 폴더 하나의 설치 기록. 파일을 읽고 쓰므로 작업 스레드에서 부른다.
#[derive(Debug, Clone)]
pub struct InstalledThemes {
    dir: PathBuf,
    hub: String,
}

impl InstalledThemes {
    pub fn new(dir: PathBuf, hub: &HubAddress) -> Self {
        Self {
            dir,
            hub: hub.origin(),
        }
    }

    /// 이 hub에서 받은 테마. 키는 항목 id다.
    pub fn list(&self) -> io::Result<BTreeMap<String, InstalledTheme>> {
        let mut out = BTreeMap::new();
        for (theme_id, entry) in self.read()?.themes {
            if entry.hub == self.hub && self.is_untouched(&theme_id, &entry)? {
                out.insert(
                    entry.item,
                    InstalledTheme {
                        theme_id,
                        version: entry.version,
                    },
                );
            }
        }
        Ok(out)
    }

    /// 받은 파일을 폴더에 두고 테마 id를 돌려준다. 같은 항목이 그대로 있으면 그 파일을 바꾼다.
    pub fn install(&self, download: &ThemeDownload) -> Result<String, HubError> {
        std::fs::create_dir_all(&self.dir)?;
        let _lock = file_replace::lock(&self.record_path())?;
        let mut record = self.read()?;
        let previous = record
            .themes
            .iter()
            .filter(|(_, entry)| entry.hub == self.hub && entry.item == download.item)
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .collect::<Vec<_>>();
        let mut theme_id = None;
        for (id, entry) in previous {
            if self.is_untouched(&id, &entry)? {
                theme_id = Some(id);
            } else {
                record.themes.remove(&id);
            }
        }
        let theme_id = match theme_id {
            Some(id) => id,
            None => self.free_id(&stem(&download.file_name, &download.item))?,
        };
        file_replace::replace(&self.theme_path(&theme_id), &download.bytes)?;
        record.themes.insert(
            theme_id.clone(),
            Entry {
                hub: self.hub.clone(),
                item: download.item.clone(),
                version: download.version.clone(),
                sha256: download.sha256.clone(),
            },
        );
        self.write(&record)?;
        Ok(theme_id)
    }

    /// 받은 그대로인 파일을 지운다. 사용자가 고친 파일은 남기고 기록만 지운다.
    pub fn remove(&self, item: &str) -> Result<(), HubError> {
        let _lock = file_replace::lock(&self.record_path())?;
        let mut record = self.read()?;
        let mut kept = BTreeMap::new();
        for (id, entry) in std::mem::take(&mut record.themes) {
            if entry.hub != self.hub || entry.item != item {
                kept.insert(id, entry);
            } else if self.is_untouched(&id, &entry)? {
                file_replace::remove(&self.theme_path(&id))?;
            }
        }
        record.themes = kept;
        self.write(&record)?;
        Ok(())
    }

    /// 테마 `theme_id`의 파일이 폴더에 남아 있는지. 내용을 읽을 수 있는지는 보지 않는다.
    pub fn has_file(&self, theme_id: &str) -> io::Result<bool> {
        self.theme_path(theme_id).try_exists()
    }

    fn record_path(&self) -> PathBuf {
        self.dir.join_local(RECORD_FILE)
    }

    fn theme_path(&self, theme_id: &str) -> PathBuf {
        self.dir.join_local(format!("{theme_id}.toml"))
    }

    /// 해석할 수 없는 기록은 없는 것으로 본다. 그러면 이미 받은 파일은 사용자 테마로 남는다.
    fn read(&self) -> io::Result<Record> {
        let Some(bytes) = read_if_present(&self.record_path())? else {
            return Ok(Record::default());
        };
        Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!("{RECORD_FILE} is not readable and will be replaced: {error}");
            Record::default()
        }))
    }

    fn write(&self, record: &Record) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(record)?;
        file_replace::replace(&self.record_path(), &bytes)
    }

    fn is_untouched(&self, theme_id: &str, entry: &Entry) -> io::Result<bool> {
        // 기록 파일은 사용자가 고칠 수 있다. 폴더 밖을 가리키는 id는 쓰지 않는다.
        if !is_usable_stem(theme_id) {
            return Ok(false);
        }
        let bytes = read_if_present(&self.theme_path(theme_id))?;
        Ok(bytes.is_some_and(|bytes| hex(&Sha256::digest(&bytes)) == entry.sha256))
    }

    /// 다른 테마가 쓰지 않는 id. 겹치면 뒤에 번호를 붙인다.
    fn free_id(&self, stem: &str) -> io::Result<String> {
        if !self.is_taken(stem)? {
            return Ok(stem.to_owned());
        }
        for number in 2..1000 {
            let id = format!("{stem}-{number}");
            if !self.is_taken(&id)? {
                return Ok(id);
            }
        }
        Err(io::Error::other("no free name for the theme file"))
    }

    fn is_taken(&self, id: &str) -> io::Result<bool> {
        match std::fs::symlink_metadata(self.theme_path(id)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn read_if_present(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// hub가 준 파일 이름에서 만든 테마 id. 파일 이름으로 쓸 수 없으면 항목 id로 만든다.
fn stem(file_name: &str, item: &str) -> String {
    file_name
        .strip_suffix(".toml")
        .filter(|stem| is_usable_stem(stem))
        .map_or_else(|| format!("hub-{item}"), str::to_owned)
}

fn is_usable_stem(stem: &str) -> bool {
    let builtin = [
        tasty_themes::BUILTIN_MOCHA_ID,
        tasty_themes::BUILTIN_LATTE_ID,
    ];
    !stem.is_empty()
        && stem.len() <= MAX_STEM_BYTES
        && stem.trim() == stem
        && !stem.starts_with('.')
        && !stem.ends_with('.')
        && !stem
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !builtin.iter().any(|id| stem.eq_ignore_ascii_case(id))
        && !is_windows_device(stem)
}

/// Windows가 확장자와 관계없이 장치로 여는 이름. 어느 OS에서 받아도 같은 이름이 되게 모두에서 거른다.
fn is_windows_device(stem: &str) -> bool {
    let name = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) {
        return true;
    }
    name.strip_prefix("com")
        .or_else(|| name.strip_prefix("lpt"))
        .is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: &str = "https://hub.example.test";

    fn download(item: &str, version: &str, file_name: &str, text: &str) -> ThemeDownload {
        ThemeDownload {
            item: item.into(),
            version: version.into(),
            file_name: file_name.into(),
            sha256: hex(&Sha256::digest(text.as_bytes())),
            bytes: text.into(),
        }
    }

    fn themes(dir: &Path, hub: &str) -> InstalledThemes {
        let hub = HubAddress::parse(hub).expect("valid");
        InstalledThemes::new(dir.join_local("themes"), &hub)
    }

    fn text(dir: &Path, id: &str) -> String {
        std::fs::read_to_string(dir.join_local("themes").join_local(format!("{id}.toml")))
            .expect(id)
    }

    #[test]
    fn install_update_and_remove() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = themes(dir.path(), HUB);
        assert!(store.list().expect("list").is_empty());

        let id = store
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        assert_eq!(id, "ocean");
        assert_eq!(
            store.list().expect("list")["abc"],
            InstalledTheme {
                theme_id: "ocean".into(),
                version: "1.0.0".into()
            }
        );

        // 새 버전의 파일 이름이 달라도 고른 테마가 끊기지 않게 같은 id를 쓴다.
        let id = store
            .install(&download("abc", "2.0.0", "sea.toml", "label = \"2\""))
            .expect("update");
        assert_eq!(id, "ocean");
        assert_eq!(text(dir.path(), "ocean"), "label = \"2\"");
        assert_eq!(store.list().expect("list")["abc"].version, "2.0.0");

        store.remove("abc").expect("remove");
        assert!(store.list().expect("list").is_empty());
        assert!(!dir.path().join_local("themes/ocean.toml").exists());
    }

    #[test]
    fn an_edited_theme_belongs_to_the_user() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = themes(dir.path(), HUB);
        store
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        let path = dir.path().join_local("themes/ocean.toml");
        std::fs::write(&path, "label = \"mine\"").expect("edit");
        assert!(store.list().expect("list").is_empty());

        let id = store
            .install(&download("abc", "2.0.0", "ocean.toml", "label = \"2\""))
            .expect("install again");
        assert_eq!(id, "ocean-2");
        assert_eq!(text(dir.path(), "ocean"), "label = \"mine\"");

        std::fs::write(
            dir.path().join_local("themes/ocean-2.toml"),
            "label = \"too\"",
        )
        .expect("edit");
        store.remove("abc").expect("remove");
        assert_eq!(text(dir.path(), "ocean"), "label = \"mine\"");
        assert_eq!(text(dir.path(), "ocean-2"), "label = \"too\"");
    }

    #[test]
    fn a_users_own_file_is_never_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join_local("themes")).expect("mkdir");
        std::fs::write(
            dir.path().join_local("themes/ocean.toml"),
            "label = \"own\"",
        )
        .expect("write");
        let store = themes(dir.path(), HUB);
        let id = store
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        assert_eq!(id, "ocean-2");
        assert_eq!(text(dir.path(), "ocean"), "label = \"own\"");
    }

    #[test]
    fn another_hub_is_another_source() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = themes(dir.path(), HUB);
        let second = themes(dir.path(), "http://localhost:4321");
        first
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        assert!(second.list().expect("list").is_empty());
        second.remove("abc").expect("nothing to remove");
        assert_eq!(first.list().expect("list").len(), 1);
    }

    #[test]
    fn a_broken_record_leaves_the_files_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = themes(dir.path(), HUB);
        store
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        std::fs::write(dir.path().join_local("themes").join_local(RECORD_FILE), "{")
            .expect("break");
        assert!(store.list().expect("list").is_empty());
        let id = store
            .install(&download("abc", "1.0.0", "ocean.toml", "label = \"1\""))
            .expect("install");
        assert_eq!(id, "ocean-2");
    }

    #[test]
    fn a_record_cannot_point_outside_the_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = themes(dir.path(), HUB);
        std::fs::create_dir(dir.path().join_local("themes")).expect("mkdir");
        let outside = dir.path().join_local("outside.toml");
        std::fs::write(&outside, "keep").expect("write");
        let record = serde_json::json!({"themes": {"../outside": {
            "hub": HUB, "item": "abc", "version": "1", "sha256": hex(&Sha256::digest(b"keep")),
        }}});
        std::fs::write(
            dir.path().join_local("themes").join_local(RECORD_FILE),
            record.to_string(),
        )
        .expect("write");
        store.remove("abc").expect("remove");
        assert!(outside.exists());
    }

    #[test]
    fn unusable_names_fall_back_to_the_item_id() {
        for name in [
            "mocha.toml",
            "Latte.toml",
            "con.toml",
            "COM1.x.toml",
            "a/b.toml",
            "..toml",
            ".toml",
            " a.toml",
            "a\u{7}.toml",
            "ocean.txt",
        ] {
            assert_eq!(stem(name, "abc"), "hub-abc", "{name}");
        }
        assert_eq!(stem("바다 테마.toml", "abc"), "바다 테마");
        assert_eq!(stem("company.toml", "abc"), "company");
    }
}
