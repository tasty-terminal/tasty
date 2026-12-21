//! Preset 디스크 저장소.
//!
//! 위치: `~/.tasty/presets/{workspace,tab,pane}/<name>.toml`
//! preset.name과 파일명이 다르면 파일명을 사용한다. 같은 kind 안의 이름은 중복할 수 없다.

mod command;
#[cfg(test)]
#[path = "storage/tests/command_tests.rs"]
mod command_tests;
mod mutation;
#[cfg(test)]
#[path = "storage/tests/mutation_tests.rs"]
mod mutation_tests;
mod observed;

use tasty_utils::local_path::LocalPathExt as _;

pub use command::{OwnedPreset, PresetChange};
pub use mutation::PresetMutationOutcome;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::model::{LayoutPreset, PanePreset, PresetKind, TabPreset, WorkspacePreset};

#[derive(Debug, Error)]
pub enum PresetError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("serialization error: {0}")]
    Toml(#[from] toml::ser::Error),
    #[error("deserialization error: {0}")]
    TomlDe(#[from] toml::de::Error),
    #[error("invalid preset name: {0}")]
    InvalidName(String),
    #[error("preset already exists: kind={0:?} name={1}")]
    AlreadyExists(PresetKind, String),
    #[error("preset not found: kind={0:?} name={1}")]
    NotFound(PresetKind, String),
    #[error("home directory unavailable")]
    HomeUnavailable,
    #[error(
        "preset rename partially saved: kind={kind:?} from={from} to={to}; destination saved, source removal not confirmed: {source}"
    )]
    RenamePartial {
        kind: PresetKind,
        from: String,
        to: String,
        source: io::Error,
    },
}

pub type PresetResult<T> = Result<T, PresetError>;

#[derive(Debug, Default, Clone)]
pub struct PresetStore {
    root: Option<PathBuf>,
    observed: observed::Observations,
    workspaces: BTreeMap<String, WorkspacePreset>,
    tabs: BTreeMap<String, TabPreset>,
    panes: BTreeMap<String, PanePreset>,
}

impl PresetStore {
    /// `~/.tasty/presets/` 에서 모든 preset 을 로드. 디렉토리 없으면 빈 store.
    pub fn load_default() -> Self {
        let root = match tasty_utils::path::tasty_home() {
            Some(home) => home.join_local("presets"),
            None => {
                tracing::warn!("tasty_home unavailable; preset store starts empty");
                return Self::default();
            }
        };
        let mut s = Self {
            root: Some(root.clone()),
            ..Default::default()
        };
        s.workspaces = scan_workspaces(&root.join_local("workspace"), &mut s.observed);
        s.tabs = scan_tabs(&root.join_local("tab"), &mut s.observed);
        s.panes = scan_panes(&root.join_local("pane"), &mut s.observed);
        s
    }

    /// 테스트용 — 임의 디렉토리에 store 를 연다.
    pub fn load_from(root: PathBuf) -> Self {
        let mut s = Self {
            root: Some(root.clone()),
            ..Default::default()
        };
        s.workspaces = scan_workspaces(&root.join_local("workspace"), &mut s.observed);
        s.tabs = scan_tabs(&root.join_local("tab"), &mut s.observed);
        s.panes = scan_panes(&root.join_local("pane"), &mut s.observed);
        s
    }

    fn root(&self) -> PresetResult<&Path> {
        self.root.as_deref().ok_or(PresetError::HomeUnavailable)
    }

    fn kind_dir(&self, kind: PresetKind) -> PresetResult<PathBuf> {
        Ok(self.root()?.join_local(kind.as_str()))
    }

    // ── list/get ───────────────────────────────────────────────────────

    pub fn list(&self, kind: PresetKind) -> Vec<String> {
        match kind {
            PresetKind::Workspace => self.workspaces.keys().cloned().collect(),
            PresetKind::Tab => self.tabs.keys().cloned().collect(),
            PresetKind::Pane => self.panes.keys().cloned().collect(),
        }
    }

    pub fn get_workspace(&self, name: &str) -> Option<&WorkspacePreset> {
        self.workspaces.get(name)
    }
    pub fn get_tab(&self, name: &str) -> Option<&TabPreset> {
        self.tabs.get(name)
    }
    pub fn get_pane(&self, name: &str) -> Option<&PanePreset> {
        self.panes.get(name)
    }

    // ── save (실패 if 충돌) ─────────────────────────────────────────────

    pub fn save_workspace(&mut self, preset: WorkspacePreset) -> PresetResult<()> {
        self.save_inner(preset, false)
    }
    pub fn save_tab(&mut self, preset: TabPreset) -> PresetResult<()> {
        self.save_inner(preset, false)
    }
    pub fn save_pane(&mut self, preset: PanePreset) -> PresetResult<()> {
        self.save_inner(preset, false)
    }

    pub fn save_workspace_overwrite(&mut self, preset: WorkspacePreset) -> PresetResult<()> {
        self.save_inner(preset, true)
    }
    pub fn save_tab_overwrite(&mut self, preset: TabPreset) -> PresetResult<()> {
        self.save_inner(preset, true)
    }
    pub fn save_pane_overwrite(&mut self, preset: PanePreset) -> PresetResult<()> {
        self.save_inner(preset, true)
    }

    fn mutation_lock(&self) -> PresetResult<tasty_utils::file_replace::WriteLock> {
        let root = self.root()?;
        std::fs::create_dir_all(root)?;
        let namespace = root.join_local(".preset-mutations");
        match std::fs::symlink_metadata(&namespace) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => {
                return Err(io::Error::other("preset mutation lock namespace is occupied").into());
            }
        }
        match std::fs::symlink_metadata(root.join_local(".preset-mutations.lock")) {
            Ok(metadata) if metadata.is_symlink() => {
                return Err(
                    io::Error::other("preset participant lock must not be a symlink").into(),
                );
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        Ok(tasty_utils::file_replace::lock(&namespace)?)
    }

    fn save_inner<P: LayoutPreset + PresetKindAccess>(
        &mut self,
        preset: P,
        overwrite: bool,
    ) -> PresetResult<()> {
        let _guard = self.mutation_lock()?;
        self.save_inner_locked(preset, overwrite)
    }

    fn save_inner_locked<P: LayoutPreset + PresetKindAccess>(
        &mut self,
        mut preset: P,
        overwrite: bool,
    ) -> PresetResult<()> {
        let kind = P::KIND;
        let name = preset.name().to_string();
        validate_name(&name)?;
        if !overwrite && self.contains_inner(kind, &name) {
            return Err(PresetError::AlreadyExists(kind, name));
        }
        // 파일명과 저장된 이름을 맞춘다.
        preset.set_name(name.clone());
        // 저장 전에 surface ID를 정규화한다.
        preset.normalize_surface_ids();
        let path = self.kind_dir(kind)?.join_local(format!("{name}.toml"));
        let serialized = toml::to_string_pretty(preset.serialize_ref())?;
        self.observed.replace(&path, serialized.as_bytes())?;
        P::insert_into_store(self, name, preset);
        Ok(())
    }

    fn contains_inner(&self, kind: PresetKind, name: &str) -> bool {
        match kind {
            PresetKind::Workspace => self.workspaces.contains_key(name),
            PresetKind::Tab => self.tabs.contains_key(name),
            PresetKind::Pane => self.panes.contains_key(name),
        }
    }

    // ── unique_name (충돌 시 -N suffix) ──────────────────────────────────

    pub fn unique_name(&self, kind: PresetKind, base: &str) -> String {
        unique_name_for(kind, base, |name| self.contains_inner(kind, name))
    }
}

// ── 직렬화/insert dispatch trait (kind 분기 회피) ────────────────────────

trait PresetKindAccess: LayoutPreset {
    fn serialize_ref(&self) -> &Self {
        self
    }
    fn insert_into_store(store: &mut PresetStore, name: String, preset: Self);
}

impl PresetKindAccess for WorkspacePreset {
    fn insert_into_store(store: &mut PresetStore, name: String, preset: Self) {
        store.workspaces.insert(name, preset);
    }
}
impl PresetKindAccess for TabPreset {
    fn insert_into_store(store: &mut PresetStore, name: String, preset: Self) {
        store.tabs.insert(name, preset);
    }
}
impl PresetKindAccess for PanePreset {
    fn insert_into_store(store: &mut PresetStore, name: String, preset: Self) {
        store.panes.insert(name, preset);
    }
}

// ── 디스크 스캔 ──────────────────────────────────────────────────────────

fn scan_workspaces(
    dir: &Path,
    observed: &mut observed::Observations,
) -> BTreeMap<String, WorkspacePreset> {
    scan_dir::<WorkspacePreset>(dir, observed)
}
fn scan_tabs(dir: &Path, observed: &mut observed::Observations) -> BTreeMap<String, TabPreset> {
    scan_dir::<TabPreset>(dir, observed)
}
fn scan_panes(dir: &Path, observed: &mut observed::Observations) -> BTreeMap<String, PanePreset> {
    scan_dir::<PanePreset>(dir, observed)
}

#[allow(clippy::cognitive_complexity)] // complexity-exempt: 디렉토리 스캔 — 확장자/스템/읽기/파싱/id-마이그레이션 되쓰기까지 파일 하나당 여러 실패 지점을 각각 continue 로 흡수하는 구조. 중첩은 얕지만 분기 수가 많음(tasty-themes::scan::do_scan 과 동형 패턴).
fn scan_dir<P: LayoutPreset>(
    dir: &Path,
    observed: &mut observed::Observations,
) -> BTreeMap<String, P> {
    let mut out = BTreeMap::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for ent in entries.flatten() {
        let path = ent.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let raw = match observed.read(&path) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(path = %path.display(), "preset read failed: {e}");
                continue;
            }
        };
        let mut preset: P = match toml::from_str(&raw) {
            Ok(p) => p,
            Err(_) => {
                observed.reject_parse(&path);
                tracing::warn!(path = %path.display(), "preset parse failed; original protected");
                continue;
            }
        };
        // 파일명을 이름으로 사용한다.
        preset.set_name(stem.clone());
        // 누락·중복 ID를 정규화했으면 디스크에 다시 쓴다. 실패는 경고하며
        // 메모리 결과는 유지한다. 다음 로드에서 다시 시도한다.
        if preset.normalize_surface_ids() {
            match toml::to_string_pretty(&preset) {
                Ok(s) => {
                    if let Err(e) = observed.replace(&path, s.as_bytes()) {
                        tracing::warn!(
                            path = %path.display(),
                            "preset id migration rewrite failed (in-memory normalization still applied): {e}"
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(path = %path.display(), "preset id migration serialize failed: {e}");
                }
            }
        }
        out.insert(stem, preset);
    }
    out
}

/// Pure naming policy shared by storage and value-only editors.
pub fn unique_name_for(kind: PresetKind, base: &str, contains: impl Fn(&str) -> bool) -> String {
    let sanitized = sanitize_name(base);
    let base = if sanitized.is_empty() {
        kind.as_str().to_string()
    } else {
        sanitized
    };
    if !contains(&base) {
        return base;
    }
    for n in 2u32..10_000 {
        let cand = format!("{base}-{n}");
        if !contains(&cand) {
            return cand;
        }
    }
    // 극단적 fallback
    format!("{base}-{}", std::process::id())
}

// ── helpers ─────────────────────────────────────────────────────────────

pub fn validate_name(name: &str) -> PresetResult<()> {
    if name.is_empty() {
        return Err(PresetError::InvalidName("(empty)".into()));
    }
    if name.len() > 100 {
        return Err(PresetError::InvalidName(name.into()));
    }
    // 경로 구분/숨김 파일/제어 문자 금지
    for ch in name.chars() {
        if ch == '/' || ch == '\\' || ch == '\0' || ch.is_control() {
            return Err(PresetError::InvalidName(name.into()));
        }
    }
    if name.starts_with('.') {
        return Err(PresetError::InvalidName(name.into()));
    }
    Ok(())
}

fn sanitize_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
            out.push(ch);
        } else if ch == ' ' {
            out.push('-');
        }
        // 그 외는 drop
    }
    while out.starts_with('.') {
        out.remove(0);
    }
    out
}

// ── tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PresetPane, PresetPaneNode, PresetSurface, PresetSurfaceLayout, PresetTab};
    use tempfile::tempdir;

    pub(super) fn ws(name: &str) -> WorkspacePreset {
        WorkspacePreset {
            name: name.into(),
            subtitle: String::new(),
            description: String::new(),
            layout: PresetPaneNode::Leaf {
                pane: PresetPane {
                    tabs: vec![PresetTab {
                        explicit_name: None,
                        layout: PresetSurfaceLayout::Leaf {
                            surface: PresetSurface {
                                id: None,
                                kind: "terminal".into(),
                                cwd: None,
                                startup_command: None,
                                params: serde_json::Value::Null,
                            },
                        },
                    }],
                    active_tab: 0,
                },
            },
        }
    }

    #[test]
    fn save_then_load_roundtrip() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        let s2 = PresetStore::load_from(tmp.path().into());
        let got = s2.get_workspace("dev").unwrap();
        assert_eq!(got.name, "dev");
    }

    #[test]
    fn save_rejects_duplicate_name() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        let err = s.save_workspace(ws("dev")).unwrap_err();
        assert!(matches!(err, PresetError::AlreadyExists(_, _)));
    }

    #[test]
    fn save_overwrite_replaces() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        let mut a = ws("dev");
        a.subtitle = "v1".into();
        s.save_workspace(a).unwrap();
        let mut b = ws("dev");
        b.subtitle = "v2".into();
        s.save_workspace_overwrite(b).unwrap();
        assert_eq!(s.get_workspace("dev").unwrap().subtitle, "v2");
    }

    #[test]
    fn delete_removes_file_and_cache() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        s.delete(PresetKind::Workspace, "dev").unwrap();
        assert!(s.get_workspace("dev").is_none());
        let f = tmp.path().join_local("workspace/dev.toml");
        assert!(!f.exists());
    }

    #[test]
    fn rename_moves_file_and_updates_cache() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        s.rename(PresetKind::Workspace, "dev", "main").unwrap();
        assert!(s.get_workspace("dev").is_none());
        assert!(s.get_workspace("main").is_some());
        assert!(!tmp.path().join_local("workspace/dev.toml").exists());
        assert!(tmp.path().join_local("workspace/main.toml").exists());
        assert_eq!(s.get_workspace("main").unwrap().name, "main");
    }

    #[test]
    fn invalid_name_rejected() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        for bad in ["", "a/b", "..", ".hidden", "x\0y"] {
            let mut p = ws("placeholder");
            p.name = bad.into();
            let r = s.save_workspace(p);
            assert!(r.is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn unique_name_appends_suffix() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        assert_eq!(s.unique_name(PresetKind::Workspace, "dev"), "dev");
        s.save_workspace(ws("dev")).unwrap();
        assert_eq!(s.unique_name(PresetKind::Workspace, "dev"), "dev-2");
        s.save_workspace(ws("dev-2")).unwrap();
        assert_eq!(s.unique_name(PresetKind::Workspace, "dev"), "dev-3");
    }

    #[test]
    fn unique_name_sanitizes_input() {
        let tmp = tempdir().unwrap();
        let s = PresetStore::load_from(tmp.path().into());
        assert_eq!(
            s.unique_name(PresetKind::Workspace, "my workspace"),
            "my-workspace"
        );
        assert_eq!(s.unique_name(PresetKind::Workspace, ""), "workspace");
        assert_eq!(s.unique_name(PresetKind::Workspace, "../etc/x"), "etcx");
    }

    #[test]
    fn load_skips_garbage_files() {
        let tmp = tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join_local("workspace")).unwrap();
        std::fs::write(
            tmp.path().join_local("workspace/bad.toml"),
            b"this is not toml [[[",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join_local("workspace/good.toml"),
            toml::to_string(&ws("good")).unwrap(),
        )
        .unwrap();
        std::fs::write(tmp.path().join_local("workspace/skip.txt"), b"hi").unwrap();

        let s = PresetStore::load_from(tmp.path().into());
        assert_eq!(s.list(PresetKind::Workspace), vec!["good".to_string()]);
    }

    #[test]
    fn missing_directory_is_empty_store() {
        let tmp = tempdir().unwrap();
        let s = PresetStore::load_from(tmp.path().into());
        assert!(s.list(PresetKind::Workspace).is_empty());
        assert!(s.list(PresetKind::Tab).is_empty());
        assert!(s.list(PresetKind::Pane).is_empty());
    }

    // ── surface id 마이그레이션/영속 ─────────────────────────────────────

    /// 단일 leaf workspace 의 surface id 를 꺼낸다.
    fn leaf_id(ws: &WorkspacePreset) -> Option<u32> {
        let PresetPaneNode::Leaf { pane } = &ws.layout else {
            panic!("expected leaf pane");
        };
        match &pane.tabs[0].layout {
            PresetSurfaceLayout::Leaf { surface } => surface.id,
            _ => panic!("expected leaf layout"),
        }
    }

    #[test]
    fn missing_ids_are_assigned_on_load_and_persisted() {
        let tmp = tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join_local("workspace")).unwrap();
        // id 없는 구버전 TOML 을 직접 기록(ws() 는 id:None → 직렬화 시 id 생략).
        let path = tmp.path().join_local("workspace/legacy.toml");
        let raw = toml::to_string_pretty(&ws("legacy")).unwrap();
        assert!(!raw.contains("id"), "fixture must have no id field");
        std::fs::write(&path, raw).unwrap();

        let s = PresetStore::load_from(tmp.path().into());
        let got = s.get_workspace("legacy").unwrap();
        assert!(leaf_id(got).is_some(), "id assigned on load");

        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(
            on_disk.contains("id ="),
            "migration persisted to disk: {on_disk}"
        );
        let s2 = PresetStore::load_from(tmp.path().into());
        assert_eq!(leaf_id(s2.get_workspace("legacy").unwrap()), leaf_id(got));
    }

    #[test]
    fn saved_preset_has_surface_ids() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        assert!(leaf_id(s.get_workspace("dev").unwrap()).is_some());
        let on_disk = std::fs::read_to_string(tmp.path().join_local("workspace/dev.toml")).unwrap();
        assert!(on_disk.contains("id ="), "save writes id: {on_disk}");
    }

    #[test]
    fn load_is_idempotent_no_rewrite_when_ids_present() {
        let tmp = tempdir().unwrap();
        let mut s = PresetStore::load_from(tmp.path().into());
        s.save_workspace(ws("dev")).unwrap();
        let path = tmp.path().join_local("workspace/dev.toml");
        let first = std::fs::read_to_string(&path).unwrap();
        let _ = PresetStore::load_from(tmp.path().into());
        let second = std::fs::read_to_string(&path).unwrap();
        assert_eq!(first, second, "no rewrite when ids already valid");
    }
}
