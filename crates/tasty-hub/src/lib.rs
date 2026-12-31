#![forbid(unsafe_code)]

//! Tasty Hub에서 테마와 플러그인을 찾아 받고, 받은 테마를 기록한다. 플러그인은 받은 파일을
//! 돌려주기만 하고 풀거나 설치하지 않는다.
//!
//! - [`HubAddress`]: 앱이 쓰는 hub 주소. 공식 주소로 정해져 있다.
//! - [`Client`]: 목록과 파일을 읽는다. 호출은 응답이 올 때까지 막으므로 작업 스레드에서 부른다.
//! - [`InstalledThemes`]: 테마 폴더에 파일을 두고 어느 항목의 어느 버전인지 기록한다.
//!
//! 받을 주소는 이 크레이트가 hub 주소로 만든다. hub의 리다이렉트는 따르지 않는다.
//! 예외로 마법사의 모두 설치는 [`OfficialRelease`]로 GitHub에서 직접 받는다.

mod address;
mod client;
mod installed;
mod link;
mod release;
pub use link::{InstallLink, Kind, LinkError};
pub use release::{OfficialRelease, ReleasePlugin, current_platform};

pub use address::{AddressError, HubAddress};
pub use client::{Client, PAGE_SIZE, ThemeDownload, ThemePage, ThemeSummary};
pub use client::{Finding, Proposal, ReviewedDownload, ScriptReview, Warning};
pub use client::{
    PluginDetail, PluginDownload, PluginFile, PluginPage, PluginSummary, current_target,
};
pub use installed::{InstalledTheme, InstalledThemes, lock_theme_folder, theme_folder_record};

/// 사용자에게 사유를 보일 수 있도록 나눈 실패.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
    /// 주소를 찾지 못했거나 연결에 실패했다.
    #[error("could not reach the hub: {0}")]
    Unreachable(String),
    /// 연결 또는 응답 대기 시간이 초과됐다.
    #[error("request timed out: {0}")]
    Timeout(String),
    /// hub가 오류나 읽을 수 없는 응답을 돌려줬다.
    #[error("the hub gave an unusable answer: {0}")]
    Server(String),
    /// 받은 파일이 hub의 기록과 다르다.
    #[error("the file does not match the hub's record")]
    Mismatch,
    /// 이 버전의 Tasty가 읽을 수 없는 테마다.
    #[error("this version of Tasty cannot read the theme: {0}")]
    Unreadable(String),
    /// 파일을 저장하거나 지우지 못했다.
    #[error("could not change the theme folder: {0}")]
    Storage(#[from] std::io::Error),
}
