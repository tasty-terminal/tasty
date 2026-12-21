//! 다른 컴퓨터(원격 Tasty)의 경로를 그 컴퓨터의 경로 문법으로 다룬다.
//!
//! 원격 경로는 이 컴퓨터의 `std::path` 규칙으로 잇거나 나누지 않는다. Windows의 `Path::join`은
//! POSIX 원격 폴더에 `\`를 넣고, POSIX의 `Path::parent`는 Windows 원격 경로의 `\`를 구분자로 보지 않는다.
//! [`RemotePath`]는 문법([`PathSyntax`])을 값과 함께 들고 다니며 문자열 연산만 한다.
//! 로컬 `Path`·`PathBuf`로 바꾸는 길은 일부러 두지 않는다.
//!
//! 문법은 원격 Tasty가 알린 값을 먼저 쓴다. 알리지 않은 옛 원격에서만 [`PathSyntax::guess`]로 모양을 본다.

/// 경로 문법. POSIX는 `/`만 구분자이고 `\`는 이름에 쓸 수 있는 글자다.
/// Windows는 `\`와 `/`를 모두 구분자로 읽고, 새로 잇는 구분자는 `\`다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PathSyntax {
    Posix,
    Windows,
}

/// [`PathSyntax::Posix`]의 IPC·descriptor 값.
const WIRE_POSIX: &str = "posix";
/// [`PathSyntax::Windows`]의 IPC·descriptor 값.
const WIRE_WINDOWS: &str = "windows";

impl PathSyntax {
    /// 이 빌드가 도는 OS의 경로 문법.
    pub const fn local() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Posix
        }
    }

    /// 원격이 문법을 알리지 않았을 때 경로 모양으로 추정한다. 규칙은 이것 하나다.
    /// `/`나 `~`로 시작하면 POSIX, 드라이브 접두(`C:`)가 있거나 `\`가 들어 있으면 Windows, 나머지는 POSIX다.
    /// `\`를 이름에 쓴 상대 POSIX 경로는 이 규칙으로 가리지 못한다.
    pub fn guess(raw: &str) -> Self {
        if raw.starts_with('/') || raw.starts_with('~') {
            Self::Posix
        } else if has_drive(raw) || raw.contains('\\') {
            Self::Windows
        } else {
            Self::Posix
        }
    }

    /// IPC·descriptor에 싣는 값.
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Posix => WIRE_POSIX,
            Self::Windows => WIRE_WINDOWS,
        }
    }

    /// [`PathSyntax::wire`] 값을 읽는다. 모르는 값이면 None이다.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            WIRE_POSIX => Some(Self::Posix),
            WIRE_WINDOWS => Some(Self::Windows),
            _ => None,
        }
    }

    /// 새로 이을 때 쓰는 구분자.
    pub const fn separator(self) -> char {
        match self {
            Self::Posix => '/',
            Self::Windows => '\\',
        }
    }

    fn is_separator(self, c: char) -> bool {
        c == '/' || (self == Self::Windows && c == '\\')
    }

    /// `~` 또는 `~` 뒤 구분자로 시작하는 입력이면 홈 아래의 나머지를 돌려준다.
    /// `~name`은 다른 사용자의 홈을 뜻할 수 있어 펼치지 않는다.
    pub fn home_relative(self, input: &str) -> Option<&str> {
        let rest = input.strip_prefix('~')?;
        if rest.is_empty() {
            return Some("");
        }
        let mut chars = rest.chars();
        let first = chars.next()?;
        self.is_separator(first).then_some(chars.as_str())
    }
}

fn has_drive(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// 원격 Tasty의 경로. 이 컴퓨터의 파일시스템에 쓰지 않는다.
///
/// ```compile_fail
/// use tasty_utils::host_path::{RemotePath,PathSyntax};
/// let path = RemotePath::new(PathSyntax::Posix, "/srv");
/// let _ = std::fs::metadata(path);
/// ```
/// `AsRef<Path>`·`Into<PathBuf>`·`Deref`를 구현하지 않아 로컬 경로 연산으로 새지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemotePath {
    syntax: PathSyntax,
    raw: String,
}

impl RemotePath {
    /// 원격이 알려 준 글자를 그대로 담는다. 정리는 [`RemotePath::normalize`]가 따로 한다.
    pub fn new(syntax: PathSyntax, raw: impl Into<String>) -> Self {
        Self {
            syntax,
            raw: raw.into(),
        }
    }

    pub fn syntax(&self) -> PathSyntax {
        self.syntax
    }

    /// IPC·플러그인에 넘기는 값. 원격이 읽을 수 있는 글자 그대로다.
    pub fn wire(&self) -> &str {
        &self.raw
    }

    /// 사람에게 보이는 값. 원격 OS의 표기를 바꾸지 않는다.
    pub fn display(&self) -> &str {
        &self.raw
    }

    /// Windows drive-relative paths depend on the remote drive's current directory.
    pub fn is_drive_relative(&self) -> bool {
        self.syntax == PathSyntax::Windows && has_drive(&self.raw) && !self.is_absolute()
    }

    /// 폴더 아래의 이름을 원격 문법의 구분자로 잇는다. `name`은 상대 이름이다.
    /// 빈 경로에 이으면 이름만 남는다.
    pub fn join(&self, name: &str) -> Self {
        let raw = if self.raw.is_empty() {
            name.to_string()
        } else if (self.raw.len() == 2 && self.is_drive_relative())
            || self
                .raw
                .chars()
                .next_back()
                .is_some_and(|c| self.syntax.is_separator(c))
        {
            format!("{}{name}", self.raw)
        } else {
            format!("{}{}{name}", self.raw, self.syntax.separator())
        };
        Self::new(self.syntax, raw)
    }

    /// 홈 기준 나머지(`~/` 뒤)를 이 홈 아래로 잇는다. 나머지가 비면 홈이다.
    pub fn under_home(&self, rest: &str) -> Self {
        if rest.is_empty() {
            self.clone()
        } else {
            self.join(rest)
        }
    }

    /// 부모 폴더. 루트이거나 루트 없는 한 구간이면 None이다.
    /// 빈 경로를 보내면 원격이 홈을 읽으므로 부모가 빈 경로가 되는 경우는 만들지 않는다.
    pub fn parent(&self) -> Option<Self> {
        let (root, rest) = split_root(&self.raw, self.syntax);
        let rest = rest.trim_matches(|c| self.syntax.is_separator(c));
        let (head, name) = match rest.rfind(|c| self.syntax.is_separator(c)) {
            Some(i) => (&rest[..i], &rest[i + 1..]),
            None => ("", rest),
        };
        let parent = format!("{root}{head}");
        (!name.is_empty() && !parent.is_empty()).then(|| Self::new(self.syntax, parent))
    }

    /// 마지막 이름. 루트나 빈 경로면 None이다.
    pub fn file_name(&self) -> Option<&str> {
        let (_, rest) = split_root(&self.raw, self.syntax);
        let rest = rest.trim_end_matches(|c| self.syntax.is_separator(c));
        let name = match rest.rfind(|c| self.syntax.is_separator(c)) {
            Some(i) => &rest[i + 1..],
            None => rest,
        };
        (!name.is_empty()).then_some(name)
    }

    /// `.`·`..`를 글자 그대로 정리하고 구분자를 문법의 것으로 맞춘다. 원격 링크는 풀지 않으므로 링크 폴더
    /// 안의 `..`는 링크의 부모다. 루트 위의 `..`는 루트에 머문다. 빈 구간과 끝의 구분자는 없앤다.
    pub fn normalize(&self) -> Self {
        let (root, parts) = components(&self.raw, self.syntax);
        let body = parts.join(&self.syntax.separator().to_string());
        let raw = if root.is_empty() && body.is_empty() {
            ".".to_string()
        } else {
            format!("{root}{body}")
        };
        Self::new(self.syntax, raw)
    }

    /// 현재 폴더와 관계없이 가리키는 경로인지. POSIX는 `/`로 시작할 때, Windows는 드라이브 루트(`C:\`·`C:/`),
    /// UNC(`\\host\share`), 구분자 하나로 시작하는 루트(`\dir`)일 때다.
    pub fn is_absolute(&self) -> bool {
        match self.syntax {
            PathSyntax::Posix => self.raw.starts_with('/'),
            PathSyntax::Windows => {
                let b = self.raw.as_bytes();
                (has_drive(&self.raw) && matches!(b.get(2), Some(b'\\' | b'/')))
                    || matches!(b.first(), Some(b'\\' | b'/'))
            }
        }
    }

    /// `base`와 같거나 그 아래인지 구간 단위로 본다. 문법이 다르면 false다.
    /// Windows는 대소문자를 가리지 않는다.
    pub fn starts_with(&self, base: &RemotePath) -> bool {
        if self.syntax != base.syntax {
            return false;
        }
        let (root, parts) = components(&self.raw, self.syntax);
        let (base_root, base_parts) = components(&base.raw, base.syntax);
        let same = |a: &str, b: &str| match self.syntax {
            PathSyntax::Posix => a == b,
            PathSyntax::Windows => a.to_lowercase() == b.to_lowercase(),
        };
        same(&root, &base_root)
            && parts.len() >= base_parts.len()
            && parts.iter().zip(&base_parts).all(|(a, b)| same(a, b))
    }
}

/// 경로를 루트와 나머지로 나눈다. Windows는 드라이브 루트(`C:\`)와 UNC 공유(`\\host\share\`)를 루트로 보고,
/// 루트 글자를 `\`로 맞춘다.
fn split_root(path: &str, syntax: PathSyntax) -> (String, &str) {
    if syntax == PathSyntax::Posix {
        return match path.strip_prefix('/') {
            Some(rest) => ("/".to_string(), rest),
            None => (String::new(), path),
        };
    }
    let is_sep = |c: char| syntax.is_separator(c);
    if has_drive(path) {
        let (prefix, rest) = path.split_at(2);
        let root = if rest.starts_with(is_sep) {
            format!("{prefix}\\")
        } else {
            prefix.to_owned()
        };
        return (root, rest);
    }
    if let Some(rest) = path
        .strip_prefix("\\\\")
        .or_else(|| path.strip_prefix("//"))
    {
        let mut parts = rest.splitn(3, is_sep);
        if let (Some(host), Some(share)) = (parts.next(), parts.next())
            && !host.is_empty()
            && !share.is_empty()
        {
            return (format!("\\\\{host}\\{share}\\"), parts.next().unwrap_or(""));
        }
    }
    match path.strip_prefix(is_sep) {
        Some(rest) => ("\\".to_string(), rest),
        None => (String::new(), path),
    }
}

/// 루트와 `.`·`..`를 정리한 구간 목록.
fn components(path: &str, syntax: PathSyntax) -> (String, Vec<&str>) {
    let (root, rest) = split_root(path, syntax);
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split(|c| syntax.is_separator(c)) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if root.is_empty()
                    || (syntax == PathSyntax::Windows && root.len() == 2 && has_drive(&root))
                {
                    parts.push("..");
                }
            }
            name => parts.push(name),
        }
    }
    (root, parts)
}

#[cfg(test)]
#[path = "tests/host_path_tests.rs"]
mod tests;
