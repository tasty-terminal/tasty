//! 파일 형식 식별 시스템.
//!
//! `FileFormatRegistry` 가 모든 detector 를 보관하고 `identify` 가 매칭되는
//! `DetectorId` 를 반환한다. 매칭 실패는 `None` (= unknown) — 등록된 별도
//! "$unknown" detector 는 없다.

pub mod config;
pub(crate) mod evaluator;
pub mod info;
pub(crate) mod lua_eval;
pub mod registry;
pub(crate) mod structure_eval;
pub mod types;

pub use config::{DetectorDecl, DetectorDeclError, DetectorRuleDecl};
pub use info::DetectorInfo;
pub use registry::{
    ContributionSnapshot, DetectorSnapshot, FileFormatRegistry, UserConfigSnapshot,
};
pub use types::{
    DetectDepth, DetectorId, DetectorRule, DetectorRuleKind, FileFormatDetector, FileTarget,
    RuleOrigin, is_valid_detector_id, looks_like_url,
};

/// 호스트 기본 detector TOML. 소비자는 이 값을 공유해 경로별 사본을 만들지 않는다.
pub const HOST_DEFAULTS_TOML: &str = include_str!("defaults/default-file-format.toml");
