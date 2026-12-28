//! 설치 링크에는 카탈로그 주소나 파일 경로가 들어갈 수 없다.
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Theme,
    LanguagePack,
    Script,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::LanguagePack => "language-pack",
            Self::Script => "script",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLink {
    pub(crate) kind: Kind,
    pub(crate) slug: String,
    pub(crate) version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LinkError {
    #[error("invalid Tasty installation link")]
    Invalid,
    #[error("unsupported installation link version, update Tasty")]
    Update,
}

pub(crate) fn reserved(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || lower
            .strip_prefix("com")
            .or_else(|| lower.strip_prefix("lpt"))
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
}

fn number(s: &str) -> bool {
    !s.is_empty() && (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn semver(s: &str) -> bool {
    if s.len() > 64 {
        return false;
    }
    let (base, pre) = s
        .split_once('-')
        .map_or((s, None), |(base, pre)| (base, Some(pre)));
    let mut parts = base.split('.');
    (0..3).all(|_| parts.next().is_some_and(number))
        && parts.next().is_none()
        && pre.is_none_or(|pre| {
            pre.split('.').all(|id| {
                !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && (!id.bytes().all(|b| b.is_ascii_digit()) || number(id))
            })
        })
}

impl InstallLink {
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn slug(&self) -> &str {
        &self.slug
    }
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn parse(text: &str) -> Result<Self, LinkError> {
        use LinkError::Invalid;
        let query = text.strip_prefix("tasty://install?").ok_or(Invalid)?;
        if query.len() > 512 || query.contains('#') {
            return Err(Invalid);
        }
        let mut fields = [None, None, None, None];
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').ok_or(Invalid)?;
            let index = match key {
                "v" => 0,
                "kind" => 1,
                "slug" => 2,
                "version" => 3,
                _ => return Err(Invalid),
            };
            if fields[index].replace(decode(value)?).is_some() {
                return Err(Invalid);
            }
        }
        let [Some(v), Some(kind), Some(slug), Some(version)] = fields else {
            return Err(Invalid);
        };
        if v != "1" {
            return Err(LinkError::Update);
        }
        let kind = match kind.as_str() {
            "theme" => Kind::Theme,
            "language-pack" => Kind::LanguagePack,
            "script" => Kind::Script,
            _ => return Err(Invalid),
        };
        if !(1..=63).contains(&slug.len())
            || slug.starts_with('-')
            || !slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || reserved(&slug)
            || (kind == Kind::Theme && matches!(slug.as_str(), "mocha" | "latte"))
            || !semver(&version)
        {
            return Err(Invalid);
        }
        Ok(Self {
            kind,
            slug,
            version,
        })
    }
}

// URL 정규화가 경로나 사용자 정보를 없애기 전에 외부 형식을 검사하고 값만 한 번 푼다.
fn decode(s: &str) -> Result<String, LinkError> {
    let mut bytes = s.bytes();
    let mut out = String::new();
    while let Some(b) = bytes.next() {
        let c = if b == b'%' {
            let mut digit = || {
                bytes
                    .next()
                    .and_then(|v| char::from(v).to_digit(16))
                    .ok_or(LinkError::Invalid)
            };
            (digit()? * 16 + digit()?) as u8
        } else {
            b
        };
        if !c.is_ascii_graphic() {
            return Err(LinkError::Invalid);
        }
        out.push(char::from(c));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const OK: &str = "tasty://install?v=1&kind=theme&slug=aa&version=1.2.3";

    #[test]
    fn a_single_decoding_and_string_semver_accept_large_components() {
        let link=InstallLink::parse("tasty://install?slug=%61-0&v=1&version=900719925474099200000.0.0-a.0&kind=language-pack").unwrap();
        assert_eq!(link.slug(), "a-0");
        assert_eq!(link.kind(), Kind::LanguagePack);
        assert!(InstallLink::parse(&OK.replace("theme", "script")).is_ok());
        assert_eq!(
            InstallLink::parse(&OK.replace("v=1", "v=2")),
            Err(LinkError::Update)
        );
    }

    #[test]
    fn a_link_cannot_supply_a_url_credentials_or_a_path() {
        for host in [
            "a@install",
            "install:443",
            "install/",
            "install/.",
            "install#",
            "install/path",
            "%69nstall",
        ] {
            assert!(InstallLink::parse(&OK.replace("install", host)).is_err());
        }
        for extra in [
            "#",
            "&",
            "&v=1",
            "&url=https://example.org",
            "&hub=X",
            "&slug=aa",
            "&version=1.2.3",
        ] {
            assert!(InstallLink::parse(&format!("{OK}{extra}")).is_err());
        }
        for bad in [
            "",
            "con",
            "com9",
            "nul",
            "lpt1",
            "mocha",
            "latte",
            "-x",
            "UPPER",
            "%252f",
            "%2e%2e",
            "a%2fb",
            "%",
            "a.b",
            "a_b",
            &"a".repeat(64),
        ] {
            assert!(InstallLink::parse(&OK.replace("aa", bad)).is_err(), "{bad}");
        }
        for bad in [
            "1",
            "1.2",
            "1.2.03",
            "01.2.3",
            "1.2.3-01",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3+build",
            "1.2.3%2Bmeta",
            "1.2.3/",
            &"1".repeat(65),
        ] {
            assert!(
                InstallLink::parse(&OK.replace("1.2.3", bad)).is_err(),
                "{bad}"
            );
        }
        for bad in ["plugin", "skill", "other", ""] {
            assert!(InstallLink::parse(&OK.replace("theme", bad)).is_err());
        }
    }
}
