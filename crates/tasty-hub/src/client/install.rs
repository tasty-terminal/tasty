//! 브라우저에서 지정한 버전을 검증한 뒤 확인 화면에 필요한 정보와 같은 바이트를 보관한다.
use super::{Client, FileBody, MAX_JSON_BYTES, MAX_THEME_BYTES, OwnerBody, hex, json, printable};
use crate::{HubError, InstallLink, Kind, link};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Warning {
    None,
    Caution,
    Danger,
}
#[derive(Debug, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub line: u32,
    pub level: String,
}
#[derive(Debug)]
pub struct ScriptReview {
    pub level: Warning,
    pub findings: Vec<Finding>,
    pub truncated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    kind: String,
    #[serde(alias = "id")]
    slug: String,
    name: String,
    owner: OwnerBody,
    latest_version: Option<Version>,
}
#[derive(Deserialize)]
struct History {
    next: Option<String>,
    versions: Vec<Version>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    version: String,
    yanked: bool,
    file: Option<FileBody>,
    language_code: Option<String>,
    language_pack_form: Option<String>,
    warning_level: Option<Warning>,
    warning_findings: Option<Vec<Finding>>,
    warning_findings_truncated: Option<bool>,
}

pub struct ReviewedDownload {
    link: InstallLink,
    name: String,
    owner: String,
    warnings: Option<ScriptReview>,
    relative: PathBuf,
    bytes: Vec<u8>,
    digest: String,
}

impl ReviewedDownload {
    pub fn link(&self) -> &InstallLink {
        &self.link
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn owner(&self) -> &str {
        &self.owner
    }
    pub fn warnings(&self) -> Option<&ScriptReview> {
        self.warnings.as_ref()
    }
    pub fn relative_path(&self) -> &Path {
        &self.relative
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

fn invalid() -> HubError {
    HubError::Server("invalid installation metadata".into())
}
fn withdrawn() -> HubError {
    HubError::Server("the version was withdrawn".into())
}

fn language_path(code: &str, form: &str) -> Result<PathBuf, HubError> {
    let builtin = ["en", "ko", "ja", "zh-Hans"];
    if !(1..=32).contains(&code.len())
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || link::reserved(code)
    {
        return Err(invalid());
    }
    match form {
        "override" if builtin.contains(&code) => {
            Ok(Path::new("lang").join_local(format!("{code}.toml")))
        }
        "new" if !builtin.iter().any(|id| id.eq_ignore_ascii_case(code)) => {
            Ok(Path::new("lang").join_local(code).join_local("pack.toml"))
        }
        _ => Err(invalid()),
    }
}

impl Client {
    /// 조회와 검증만 한다. 사용자가 고른 확인 창에서만 쓰기를 시작한다.
    pub fn review(&self, link: InstallLink) -> Result<ReviewedDownload, HubError> {
        let kind = link.kind.as_str();
        let slug = link.slug.as_str();
        let url = self.address.join(&["api", "v1", "items", kind, slug]);
        let detail: Detail = json(&self.get(url, MAX_JSON_BYTES)?.bytes)?;
        if detail.kind != kind
            || detail.slug != slug
            || detail.name.trim().is_empty()
            || detail.owner.display_name.trim().is_empty()
        {
            return Err(invalid());
        }
        let selected = match detail.latest_version {
            Some(v) if v.version == link.version => v,
            _ => {
                let url = self
                    .address
                    .join(&["api", "v1", "items", kind, slug, "versions"]);
                let mut page = url.clone();
                let mut cursors = std::collections::HashSet::new();
                let mut remaining = 16 * 1024 * 1024usize;
                loop {
                    let bytes = self.get(page, MAX_JSON_BYTES.min(remaining))?.bytes;
                    remaining = remaining.checked_sub(bytes.len()).ok_or_else(invalid)?;
                    let history: History = json(&bytes)?;
                    let mut matching = history
                        .versions
                        .into_iter()
                        .filter(|v| v.version == link.version);
                    if let Some(v) = matching.next() {
                        if matching.next().is_some() {
                            return Err(invalid());
                        }
                        break v;
                    }
                    let next = history.next.ok_or_else(invalid)?;
                    if next.is_empty()
                        || next.len() > 2048
                        || !cursors.insert(next.clone())
                        || cursors.len() > 1024
                    {
                        return Err(invalid());
                    }
                    page = url.clone();
                    page.query_pairs_mut().append_pair("after", &next);
                }
            }
        };
        if selected.yanked {
            return Err(withdrawn());
        }
        let file = selected.file.ok_or_else(invalid)?;
        let (relative, limit, warnings) = match link.kind {
            Kind::Theme => (
                Path::new("themes").join_local(format!("{slug}.toml")),
                MAX_THEME_BYTES,
                None,
            ),
            Kind::LanguagePack => (
                language_path(
                    selected.language_code.as_deref().ok_or_else(invalid)?,
                    selected.language_pack_form.as_deref().ok_or_else(invalid)?,
                )?,
                2 * 1024 * 1024,
                None,
            ),
            Kind::Script => {
                let review = ScriptReview {
                    level: selected.warning_level.ok_or_else(invalid)?,
                    findings: selected.warning_findings.ok_or_else(invalid)?,
                    truncated: selected.warning_findings_truncated.ok_or_else(invalid)?,
                };
                if review.findings.len() > 100
                    || review.findings.iter().any(|f| {
                        f.line == 0
                            || f.rule.is_empty()
                            || f.rule.chars().any(char::is_control)
                            || !matches!(f.level.as_str(), "danger" | "caution" | "info")
                    })
                {
                    return Err(invalid());
                }
                (
                    Path::new("scripts").join_local(format!("{slug}.lua")),
                    1024 * 1024,
                    Some(review),
                )
            }
        };
        let url = self.address.join(&[
            "api",
            "v1",
            "items",
            kind,
            slug,
            "versions",
            &link.version,
            "download",
        ]);
        let answer = self.get(url, limit)?;
        if answer.yanked {
            return Err(withdrawn());
        }
        let digest = Sha256::digest(&answer.bytes);
        let sha = hex(&digest);
        let header = format!(
            "sha-256=:{}:",
            base64::engine::general_purpose::STANDARD.encode(digest)
        );
        if file.sha256 != sha || answer.digest.as_ref() != Some(&header) {
            return Err(HubError::Mismatch);
        }
        let text =
            std::str::from_utf8(&answer.bytes).map_err(|e| HubError::Unreadable(e.to_string()))?;
        if link.kind == Kind::Theme {
            tasty_themes::ThemeFile::parse(text)
                .map_err(|e| HubError::Unreadable(e.to_string()))?;
        }
        Ok(ReviewedDownload {
            link,
            name: printable(&detail.name),
            owner: printable(&detail.owner.display_name),
            relative,
            warnings,
            digest: sha,
            bytes: answer.bytes,
        })
    }
}

/// 승인할 파일 내용과 덮어쓸 파일의 상태를 묶는다. 창을 닫으면 이 값만 버린다.
pub struct Proposal {
    download: ReviewedDownload,
    root: PathBuf,
    before: Option<tasty_utils::file_replace::Fingerprint>,
}

fn previous(
    root: &Path,
    relative: &Path,
) -> Result<Option<tasty_utils::file_replace::Fingerprint>, HubError> {
    let mut path = root.to_owned();
    for part in relative.components() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_symlink() => return Err(invalid()),
            Ok(m) if m.is_dir() => continue,
            Ok(m) if m.is_file() && path == root.join_local(relative) => {
                return Ok(Some(tasty_utils::file_replace::Fingerprint::read(&path)?));
            }
            Ok(_) => return Err(invalid()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    Err(invalid())
}

impl Proposal {
    pub fn new(download: ReviewedDownload, root: PathBuf) -> Result<Self, HubError> {
        let before = previous(&root, &download.relative)?;
        Ok(Self {
            download,
            root,
            before,
        })
    }
    pub fn destination(&self) -> PathBuf {
        self.root.join_local(&self.download.relative)
    }
    pub fn download(&self) -> &ReviewedDownload {
        &self.download
    }
    pub fn replaces_existing(&self) -> bool {
        self.before.is_some()
    }

    /// 설치 버튼을 누른 뒤 호출한다. 확인 뒤 파일이 바뀌면 다시 확인해야 한다.
    pub fn install(self, approve_replace: bool) -> Result<PathBuf, HubError> {
        tasty_utils::loop_thread::assert_may_wait("hub install");
        if self.replaces_existing() && !approve_replace {
            return Err(invalid());
        }
        let target = self.root.join_local(&self.download.relative);
        if previous(&self.root, &self.download.relative)? != self.before {
            return Err(invalid());
        }
        std::fs::create_dir_all(target.parent().ok_or_else(invalid)?)?;
        let _lock = tasty_utils::file_replace::lock(&target)?;
        if previous(&self.root, &self.download.relative)? != self.before {
            return Err(invalid());
        }
        tasty_utils::file_replace::replace(&target, &self.download.bytes)?;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_paths_keep_override_and_new_packs_apart() {
        assert_eq!(
            language_path("ko", "override").unwrap(),
            Path::new("lang/ko.toml")
        );
        assert_eq!(
            language_path("fr-CA", "new").unwrap(),
            Path::new("lang/fr-CA/pack.toml")
        );
        for (code, form) in [
            ("KO", "new"),
            ("en", "new"),
            ("zh-Hans", "new"),
            ("xx", "override"),
            ("x/y", "new"),
            ("nul", "new"),
            ("com1", "new"),
            ("..", "new"),
            ("fr", "unknown"),
        ] {
            assert!(language_path(code, form).is_err());
        }
    }
}
