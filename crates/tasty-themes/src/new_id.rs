//! 새 테마 파일의 id(확장자를 뺀 파일 이름)를 정하는 규칙. hub에서 받은 테마와 가져온 테마가 함께 쓴다.

use crate::store::{BUILTIN_LATTE_ID, BUILTIN_MOCHA_ID};

/// 파일 이름의 최대 바이트. 파일 시스템의 상한 255에서 확장자와 겹칠 때 붙이는 번호를 뺀 여유다.
const MAX_STEM_BYTES: usize = 200;
/// 테마 이름에서 쓸 수 있는 id를 만들지 못했을 때의 이름.
const FALLBACK_STEM: &str = "theme";
/// 설정을 읽을 때 내장 테마의 id로 바뀌는 옛 이름(`Settings::normalize`). 이 id를 고르면 다음에 다른 테마가 된다.
const LEGACY_IDS: [&str; 2] = ["catppuccin-mocha", "catppuccin-latte"];

/// 다른 테마가 쓰지 않는 id. 겹치면 뒤에 번호를 `-2`부터 붙인다. 번호까지 모두 쓰였으면 `None`이다.
pub fn free_id<E>(
    stem: &str,
    mut is_taken: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<String>, E> {
    if !is_taken(stem)? {
        return Ok(Some(stem.to_owned()));
    }
    for number in 2..1000 {
        let id = format!("{stem}-{number}");
        if !is_taken(&id)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// 화면에 보이는 이름으로 만든 새 id. 내장 테마와 같은 이름이면 겹친 것과 같이 번호를 붙인다.
/// 쓸 수 있는 id가 하나도 남지 않으면 `None`이다.
pub fn from_label(label: &str, is_taken: impl Fn(&str) -> bool) -> Option<String> {
    let refused = |id: &str| {
        let refused = !is_selectable(id) || !is_usable_stem(id) || is_taken(id);
        Ok::<_, std::convert::Infallible>(refused)
    };
    [slug(label).as_str(), FALLBACK_STEM]
        .into_iter()
        .filter(|stem| !stem.is_empty())
        .find_map(|stem| match free_id(stem, refused) {
            Ok(id) => id,
        })
}

/// 소문자로 바꾸고 파일 이름에 쓸 수 없는 글자와 공백을 `-` 하나로 바꾼다.
fn slug(label: &str) -> String {
    let mut out = String::new();
    for c in label.to_lowercase().chars() {
        let c = if c.is_whitespace() || is_refused_char(c) {
            '-'
        } else {
            c
        };
        if out.len() + c.len_utf8() > MAX_STEM_BYTES {
            break;
        }
        if c != '-' || !out.ends_with('-') {
            out.push(c);
        }
    }
    out.trim_matches(['-', '.']).to_owned()
}

fn is_refused_char(c: char) -> bool {
    c.is_control() || "<>:\"/\\|?*".contains(c)
}

/// 설정에 적은 뒤 다시 읽어도 그대로인 id인지. 새 테마에 붙이거나 있는 테마를 고르기 전에 본다. 이런 이름의
/// 파일이 이미 있으면 그 파일은 그대로 쓴다.
pub fn is_selectable(id: &str) -> bool {
    !LEGACY_IDS.contains(&id)
}

/// 사용자 테마의 id로 쓸 수 있는 파일 이름인지. 내장 테마의 id는 쓰지 않는다.
pub fn is_usable_stem(stem: &str) -> bool {
    let builtin = [BUILTIN_MOCHA_ID, BUILTIN_LATTE_ID];
    !stem.is_empty()
        && stem.len() <= MAX_STEM_BYTES
        && stem.trim() == stem
        && !stem.starts_with('.')
        && !stem.ends_with('.')
        && !stem.chars().any(is_refused_char)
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

    #[test]
    fn a_label_becomes_a_file_name() {
        let free = |_: &str| false;
        for (label, id) in [
            ("My Theme", "my-theme"),
            ("a/b: c", "a-b-c"),
            ("한글 테마", "한글-테마"),
            ("..hidden.", "hidden"),
            ("???", "theme"),
            ("", "theme"),
        ] {
            assert_eq!(from_label(label, free).as_deref(), Some(id), "{label:?}");
        }
        let long = from_label(&"가".repeat(500), free).expect("an id");
        assert!(long.len() <= MAX_STEM_BYTES && is_usable_stem(&long));
    }

    #[test]
    fn a_taken_id_gets_a_number_from_two() {
        let taken = |id: &str| ["dusk", "dusk-2"].contains(&id);
        assert_eq!(from_label("Dusk", taken).as_deref(), Some("dusk-3"));
        assert_eq!(from_label("Mocha", |_| false).as_deref(), Some("mocha-2"));
        assert_eq!(from_label("Dusk", |_| true), None);
        let legacy = from_label("Catppuccin Mocha", |_| false);
        assert_eq!(legacy.as_deref(), Some("catppuccin-mocha-2"));
    }

    #[test]
    fn windows_device_names_are_not_used() {
        assert!(!is_usable_stem("con") && !is_usable_stem("COM1.x"));
        assert!(is_usable_stem("console"));
        assert_eq!(from_label("CON", |_| false).as_deref(), Some("con-2"));
        assert_eq!(from_label("com1.x", |_| false).as_deref(), Some("theme"));
    }
}
