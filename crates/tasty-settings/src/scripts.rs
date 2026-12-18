//! 등록 Lua 스크립트와 승인한 엔트리 파일 해시를 저장한다. Settings.scripts에 영속한다.
//! 단축키는 여기 복제하지 않고 KeybindingSettings가 script_id로 참조한다.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 자동실행에 허용한 호스트 이벤트 이름. 이 목록 밖 이름은 트리거로 등록하지 않는다.
pub const AUTO_TRIGGER_EVENTS: [&str; 14] = [
    "tasty.startup.post",
    "window.create.post",
    "window.delete.post",
    "window.relay.post",
    "workspace.create.post",
    "workspace.delete.post",
    "workspace.change.post",
    "tab.create.post",
    "tab.delete.post",
    "tab.change.post",
    "pane.create.post",
    "pane.delete.post",
    "surface.create.post",
    "surface.delete.post",
];

/// `name` 이 자동실행 트리거로 등록 가능한 이벤트인지.
pub fn is_auto_trigger_event(name: &str) -> bool {
    AUTO_TRIGGER_EVENTS.contains(&name)
}

/// 스크립트 자동실행 트리거. 단축키 바인딩과 별도로 ScriptEntry에 저장한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutoTrigger {
    /// host lifecycle 이벤트 발화 시 실행. `name` 은 [`AUTO_TRIGGER_EVENTS`] 중 하나.
    Event { name: String },
}

/// 등록된 스크립트 1개.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptEntry {
    /// 안정적 고유 id. 단축키 바인딩이 이 값으로 스크립트를 참조하므로 제거 후 재사용하지 않는다.
    pub id: String,
    /// 표시 이름. 미지정 시 파일명으로 대체(호출자 책임).
    pub name: String,
    /// 스크립트 파일 절대 경로.
    pub path: PathBuf,
    /// 등록/승인 시점의 **엔트리 파일** SHA256(hex). TOFU 기준값.
    /// transitive `require` 의존 파일은 커버하지 않는다(docs/features/lua-hooks/index.md#실행-격리--안전-장치 한계).
    pub sha256: String,
    /// 자동실행 트리거 목록 (N개 허용). 기존 config 에 키가 없으면 빈 vec
    /// (serde default — 마이그레이션 안전). 엔트리 제거 시 함께 사라진다.
    #[serde(default)]
    pub triggers: Vec<AutoTrigger>,
}

/// 스크립트 목록 저장소. `Settings.scripts` 로 config 에 영속.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScriptRegistry {
    #[serde(default)]
    scripts: Vec<ScriptEntry>,
    /// 다음 id 시퀀스. 제거 후 재사용 방지(단축키 바인딩 안정성).
    #[serde(default)]
    next_id: u64,
}

impl ScriptRegistry {
    /// 등록된 스크립트 순회.
    pub fn iter(&self) -> impl Iterator<Item = &ScriptEntry> {
        self.scripts.iter()
    }

    /// 등록 개수.
    pub fn len(&self) -> usize {
        self.scripts.len()
    }

    /// 비었는지.
    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    /// id 로 조회.
    pub fn get(&self, id: &str) -> Option<&ScriptEntry> {
        self.scripts.iter().find(|s| s.id == id)
    }

    /// 새 스크립트 등록. id 를 자동 생성해 반환한다.
    pub fn add(&mut self, name: String, path: PathBuf, sha256: String) -> String {
        let id = format!("script-{}", self.next_id);
        self.next_id += 1;
        self.scripts.push(ScriptEntry {
            id: id.clone(),
            name,
            path,
            sha256,
            triggers: Vec::new(),
        });
        id
    }

    /// `event` 를 트리거로 등록한 스크립트 순회 (자동실행 dispatch 용).
    pub fn entries_for_event<'a>(
        &'a self,
        event: &'a str,
    ) -> impl Iterator<Item = &'a ScriptEntry> {
        self.scripts.iter().filter(move |s| {
            s.triggers
                .iter()
                .any(|t| matches!(t, AutoTrigger::Event { name } if name == event))
        })
    }

    /// 트리거를 추가한다. 이미 같은 값이 있어도 스크립트가 존재하면 true다.
    pub fn add_trigger(&mut self, id: &str, trigger: AutoTrigger) -> bool {
        match self.scripts.iter_mut().find(|s| s.id == id) {
            Some(e) => {
                if !e.triggers.contains(&trigger) {
                    e.triggers.push(trigger);
                }
                true
            }
            None => false,
        }
    }

    /// 트리거 제거. 존재해서 제거했으면 true.
    pub fn remove_trigger(&mut self, id: &str, trigger: &AutoTrigger) -> bool {
        match self.scripts.iter_mut().find(|s| s.id == id) {
            Some(e) => {
                let before = e.triggers.len();
                e.triggers.retain(|t| t != trigger);
                e.triggers.len() != before
            }
            None => false,
        }
    }

    /// id 로 제거. 존재해서 제거했으면 true.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.scripts.len();
        self.scripts.retain(|s| s.id != id);
        self.scripts.len() != before
    }

    /// 이름 변경. 존재했으면 true.
    pub fn rename(&mut self, id: &str, name: String) -> bool {
        match self.scripts.iter_mut().find(|s| s.id == id) {
            Some(e) => {
                e.name = name;
                true
            }
            None => false,
        }
    }

    /// 승인 시 해시 갱신(TOFU). 존재했으면 true.
    pub fn update_hash(&mut self, id: &str, sha256: String) -> bool {
        match self.scripts.iter_mut().find(|s| s.id == id) {
            Some(e) => {
                e.sha256 = sha256;
                true
            }
            None => false,
        }
    }
}

impl ScriptEntry {
    /// 승인과 단축키·자동 실행에서 같은 파일을 연다. 설정의 원문은 보존한다.
    pub fn resolve_path(path: &Path) -> std::io::Result<PathBuf> {
        tasty_utils::path_resolve::resolve_native_path(path).map_err(std::io::Error::other)
    }
}

/// 파일 내용의 SHA256 을 hex 문자열로 계산. **엔트리 파일만** 해시한다.
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(ScriptEntry::resolve_path(path)?)?;
    Ok(hash_bytes(&bytes))
}

/// 바이트열의 SHA256 을 소문자 hex 문자열로.
pub fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn hash_bytes_matches_known_vector() {
        // SHA256("abc") = ba7816bf...
        assert_eq!(
            hash_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hash_file_reads_content() {
        let dir = tempfile::Builder::new()
            .prefix("tasty-script-hash-")
            .tempdir()
            .unwrap();
        let path = dir.path().join_local("s.lua");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(hash_file(&path).unwrap(), hash_bytes(b"abc"));
        use tasty_utils::path_resolve::{
            LaunchDir, pop_launch_dir_override, push_launch_dir_override,
        };
        push_launch_dir_override(LaunchDir::Known(dir.path().to_owned()));
        let relative = hash_file(Path::new("s.lua"));
        pop_launch_dir_override();
        assert_eq!(relative.unwrap(), hash_bytes(b"abc"));
    }

    #[test]
    fn add_generates_unique_stable_ids() {
        let mut reg = ScriptRegistry::default();
        let id1 = reg.add("a".into(), PathBuf::from("/tmp/a.lua"), "h1".into());
        let id2 = reg.add("b".into(), PathBuf::from("/tmp/b.lua"), "h2".into());
        assert_ne!(id1, id2);
        reg.remove(&id1);
        let id3 = reg.add("c".into(), PathBuf::from("/tmp/c.lua"), "h3".into());
        assert_ne!(id3, id1);
        assert_ne!(id3, id2);
    }

    #[test]
    fn crud_roundtrip() {
        let mut reg = ScriptRegistry::default();
        let id = reg.add("orig".into(), PathBuf::from("/tmp/x.lua"), "oldhash".into());
        assert_eq!(reg.len(), 1);
        assert!(reg.rename(&id, "renamed".into()));
        assert!(reg.update_hash(&id, "newhash".into()));
        let e = reg.get(&id).unwrap();
        assert_eq!(e.name, "renamed");
        assert_eq!(e.sha256, "newhash");
        assert!(reg.remove(&id));
        assert!(reg.is_empty());
        assert!(!reg.remove(&id));
    }

    #[test]
    fn serde_toml_roundtrip_preserves_entries() {
        let mut reg = ScriptRegistry::default();
        reg.add(
            "hello".into(),
            PathBuf::from("/home/u/hello.lua"),
            "abc123".into(),
        );
        let s = toml::to_string(&reg).unwrap();
        let back: ScriptRegistry = toml::from_str(&s).unwrap();
        assert_eq!(back.len(), 1);
        let e = back.iter().next().unwrap();
        assert_eq!(e.name, "hello");
        assert_eq!(e.sha256, "abc123");
    }

    #[test]
    fn deserializes_empty_to_default() {
        let reg: ScriptRegistry = toml::from_str("").unwrap();
        assert!(reg.is_empty());
    }

    #[test]
    fn trigger_survives_toml_roundtrip() {
        let mut reg = ScriptRegistry::default();
        let id = reg.add("t".into(), PathBuf::from("/tmp/t.lua"), "h".into());
        assert!(reg.add_trigger(
            &id,
            AutoTrigger::Event {
                name: "window.create.post".into()
            }
        ));
        let s = toml::to_string(&reg).unwrap();
        let back: ScriptRegistry = toml::from_str(&s).unwrap();
        let e = back.get(&id).unwrap();
        assert_eq!(
            e.triggers,
            vec![AutoTrigger::Event {
                name: "window.create.post".into()
            }]
        );
    }

    #[test]
    fn missing_triggers_field_defaults_empty() {
        // triggers 키 없는 기존 config 조각 → 빈 vec (마이그레이션 안전).
        let toml_str = r#"
            next_id = 1
            [[scripts]]
            id = "script-0"
            name = "old"
            path = "/tmp/old.lua"
            sha256 = "abc"
        "#;
        let reg: ScriptRegistry = toml::from_str(toml_str).unwrap();
        assert!(reg.get("script-0").unwrap().triggers.is_empty());
    }

    #[test]
    fn add_trigger_dedups_and_remove_clears() {
        let mut reg = ScriptRegistry::default();
        let id = reg.add("t".into(), PathBuf::from("/tmp/t.lua"), "h".into());
        let trig = AutoTrigger::Event {
            name: "tab.create.post".into(),
        };
        assert!(reg.add_trigger(&id, trig.clone()));
        assert!(reg.add_trigger(&id, trig.clone())); // 중복 — 무시되지만 true(존재)
        assert_eq!(reg.get(&id).unwrap().triggers.len(), 1);
        assert!(reg.remove_trigger(&id, &trig));
        assert!(reg.get(&id).unwrap().triggers.is_empty());
        assert!(!reg.remove_trigger(&id, &trig));
        assert!(!reg.add_trigger("no-such", trig));
    }

    #[test]
    fn entries_for_event_filters_by_trigger() {
        let mut reg = ScriptRegistry::default();
        let a = reg.add("a".into(), PathBuf::from("/tmp/a.lua"), "h".into());
        let _b = reg.add("b".into(), PathBuf::from("/tmp/b.lua"), "h".into());
        reg.add_trigger(
            &a,
            AutoTrigger::Event {
                name: "window.create.post".into(),
            },
        );
        let hits: Vec<_> = reg.entries_for_event("window.create.post").collect();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, a);
        assert_eq!(reg.entries_for_event("tab.create.post").count(), 0);
    }

    #[test]
    fn trigger_event_whitelist() {
        assert!(is_auto_trigger_event("window.create.post"));
        assert!(is_auto_trigger_event("tasty.startup.post"));
        assert!(!is_auto_trigger_event("surface.focused")); // plugin 버스 전용 — lua fire 없음
        assert!(!is_auto_trigger_event(""));
    }
}
