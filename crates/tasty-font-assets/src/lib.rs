//! 번들 D2Coding 글꼴 바이트. 의존이 없어 글꼴 레지스트리(`tasty-font`)와 egui 테마가 함께 쓰고,
//! cosmic-text 를 끌어오지 않고도 플러그인이 같은 바이트를 받는다.
#![forbid(unsafe_code)]

/// D2Coding ligature Regular ttf bytes embedded at compile time (OFL 1.1).
pub const D2CODING_REGULAR_TTF: &[u8] = include_bytes!("../assets/D2Coding-ligature-Regular.ttf");

/// D2Coding ligature Bold ttf bytes embedded at compile time (OFL 1.1).
pub const D2CODING_BOLD_TTF: &[u8] = include_bytes!("../assets/D2Coding-ligature-Bold.ttf");
