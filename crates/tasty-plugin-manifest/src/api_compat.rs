//! Host API version comparison shared with the dependency-free release lock checker.
//! A bare major denotes its initial minor. Do not accept patch, range, or prerelease syntax.
fn components(value: &str) -> Option<(u32, u32)> {
    fn number(text: &str) -> Option<u32> {
        if (text.len() > 1 && text.starts_with('0')) || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }
    let (major, minor) = value.split_once('.').unwrap_or((value, "0"));
    Some((number(major)?, number(minor)?))
}

pub fn supports(host: &str, required: &str) -> bool {
    matches!((components(host),components(required)),(Some((major,minor)),Some((m,n))) if major==m && n<=minor)
}

#[cfg(test)]
mod tests {
    use super::supports;
    #[test]
    fn minor_comparison_is_numeric_and_directional() {
        assert!(supports("1.10", "1.9"));
        assert!(supports("1", "1.0"));
        assert!(!supports("1.9", "1.10"));
        assert!(!supports("1", "1.1"));
        assert!(!supports("2", "1.1"));
        assert!(!supports("invalid", "invalid"));
    }
}
