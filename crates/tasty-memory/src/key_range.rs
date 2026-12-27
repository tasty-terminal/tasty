//! Key range of a prefix.
//!
//! A prefix lookup is written as `key >= prefix AND key < upper` instead of `key LIKE 'prefix%'`.
//! SQLite cannot use the `(scope, key)` index for `LIKE` on a column with the default `BINARY`
//! collation, because `LIKE` ignores ASCII case, so a `LIKE` lookup reads every key of the scope.
//! A range lookup reads only the keys that start with the prefix. Unlike `LIKE`, the range matches
//! case exactly.

use rusqlite::ToSql;

/// The smallest string greater than every string that starts with `prefix`, in the byte order
/// that the `BINARY` collation uses. `None` when no such string exists: `prefix` is empty or
/// holds only `char::MAX`.
pub(crate) fn upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        if let Some(next) = next_char(last) {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

/// UTF-8 byte order is code point order, so the next code point is the next string.
fn next_char(c: char) -> Option<char> {
    // `char::from_u32` rejects the surrogate range, which no `char` holds.
    let after_surrogates = 0xE000;
    match c as u32 + 1 {
        0xD800 => char::from_u32(after_surrogates),
        next => char::from_u32(next),
    }
}

/// Appends the conditions that limit `key` to the keys starting with `prefix`.
pub(crate) fn push(sql: &mut String, binds: &mut Vec<Box<dyn ToSql>>, prefix: &str) {
    if prefix.is_empty() {
        return;
    }
    sql.push_str(" AND key >= ?");
    binds.push(Box::new(prefix.to_string()));
    if let Some(upper) = upper_bound(prefix) {
        sql.push_str(" AND key < ?");
        binds.push(Box::new(upper));
    }
}

#[cfg(test)]
mod tests {
    use super::upper_bound;

    #[test]
    fn the_upper_bound_follows_the_last_character() {
        assert_eq!(upper_bound("tasty.run."), Some("tasty.run/".to_string()));
        assert_eq!(upper_bound("a\u{D7FF}"), Some("a\u{E000}".to_string()));
    }

    #[test]
    fn a_trailing_last_code_point_carries_to_the_character_before() {
        let prefix = format!("ab{}", char::MAX);
        assert_eq!(upper_bound(&prefix), Some("ac".to_string()));
    }

    #[test]
    fn no_upper_bound_exists_for_an_empty_or_all_maximum_prefix() {
        assert_eq!(upper_bound(""), None);
        assert_eq!(upper_bound(&char::MAX.to_string()), None);
    }
}
