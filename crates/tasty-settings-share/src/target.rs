//! 데스크톱 앱이 문서를 읽을 때의 기준: 플랫폼과 아는 키.

use tasty_account_doc::{KeyToken, Platform, Target};
use tasty_settings::keybindings::parse_key_token;

/// 이 빌드의 플랫폼.
pub const fn current_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

/// `platform`의 데스크톱 앱. 앱 아이콘과 사용자 SVG는 데스크톱이 읽는 섹션에 나오지 않아 판정을 두지 않는다.
pub fn desktop_target(platform: Platform) -> Target<'static> {
    Target {
        knows_key: Some(&knows_key),
        ..Target::new(platform)
    }
}

/// 단축키가 이 토큰을 실행할 수 있는지. 두 번 누르기는 일반 바인딩 파서가 아니라 별도 입력 경로가 받는다.
fn knows_key(token: &KeyToken) -> bool {
    token.is_double_tap() || parse_key_token(&token.to_string()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_account_doc::SectionKind;

    const DESKTOPS: [Platform; 3] = [Platform::Linux, Platform::Macos, Platform::Windows];

    #[test]
    fn every_desktop_reads_the_desktop_sections_only() {
        for platform in DESKTOPS {
            let target = desktop_target(platform);
            assert_eq!(target.platform, platform);
            let read = SectionKind::ALL
                .iter()
                .filter(|kind| kind.readers().includes(target.platform));
            assert_eq!(read.count(), 17);
        }
        assert!(DESKTOPS.contains(&current_platform()));
    }

    #[test]
    fn every_desktop_knows_every_key_of_the_specification() {
        for platform in DESKTOPS {
            let knows = desktop_target(platform)
                .knows_key
                .expect("the desktop judges keys");
            for text in [
                "alt+shift+w",
                "ctrl++",
                "+",
                "ctrl+-",
                "ctrl+minus",
                "extra+pageup",
                "f24",
                "가",
                "shift+shift",
            ] {
                assert!(knows(&text.parse().expect("a token")), "{text}");
            }
        }
    }
}
