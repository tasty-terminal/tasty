//! 플러그인 폴더 하나의 신뢰 판정. Add plugin 탭, 설치 명령, 확인 필요 탭의 등록,
//! release 부팅 탐색이 같은 판정을 쓴다.
//!
//! 매니페스트 서명은 인증 제도가 아니다. 판정은 "Tasty에 내장된 키로 출처를 확인했는가"만
//! 말하며, 미인증 플러그인도 사용자가 경고를 보고 고르면 쓸 수 있다. 그 선택은 저장하지 않으므로
//! 설치할 때마다 다시 고른다.

use std::path::Path;
use tasty_utils::local_path::LocalPathExt as _;

use sha2::{Digest, Sha256};

use crate::bundle_sig::{
    SigVerifyError, TrustDecision, pubkey_fingerprint, read_pubkey_sidecar, signature_verifies_with,
};

/// 공개 키 파일의 키로 서명이 검증되지 않을 때의 원인 문자열.
pub const PUBKEY_MISMATCH: &str = "tasty-plugin.toml.pub does not match the signature";

/// 키로 출처를 확인하지 못한 원인.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnverifiedCause {
    /// Tasty에 내장되지 않은 키로 서명했고, 공개 키 파일의 키로 서명이 검증된다.
    UnknownKey {
        /// 공개 키의 SHA-256 지문.
        fingerprint: String,
    },
    /// Tasty에 내장되지 않은 키로 서명했고, 공개 키 파일이 없거나 읽을 수 없다.
    MissingPubkey {
        /// 서명의 R 성분에서 계산한 표시용 값. 공개 키 지문과 비교할 수 없다.
        fingerprint: String,
    },
    /// 서명 파일이 없다.
    Unsigned,
    /// 로컬 설치는 파일 출처를 확인할 수 없다.
    Uncertified,
}

impl UnverifiedCause {
    /// 화면·CLI가 쓰는 원인 이름.
    pub fn token(&self) -> &'static str {
        match self {
            UnverifiedCause::UnknownKey { .. } => "unknown-key",
            UnverifiedCause::MissingPubkey { .. } => "missing-pubkey",
            UnverifiedCause::Unsigned => "unsigned",
            Self::Uncertified => "uncertified",
        }
    }

    /// 사람이 읽는 영어 원인. 오류 응답과 로그에 쓴다.
    pub fn describe(&self) -> String {
        match self {
            UnverifiedCause::UnknownKey { fingerprint, .. } => {
                format!("signed by a key that is not built into Tasty ({fingerprint})")
            }
            UnverifiedCause::MissingPubkey { .. } => {
                "signed by a key that is not built into Tasty, and tasty-plugin.toml.pub is missing or unreadable".to_string()
            }
            Self::Uncertified => "the full package is not certified".into(),
            UnverifiedCause::Unsigned => "no signature (tasty-plugin.toml.sig is missing)".to_string(),
        }
    }
}

/// 폴더 하나의 판정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustVerdict {
    /// 임베드 키로 서명이 검증된다.
    Trusted,
    /// 키로 확인하지 못했다.
    Unverified(UnverifiedCause),
    /// 서명이 매니페스트와 일치하지 않는다. 사용자가 골라도 쓸 수 없다.
    Mismatch(String),
}

/// 서명과 임베드 키로 판정한다.
pub fn judge(dir: &Path) -> TrustVerdict {
    match crate::bundle_sig::verify_bundle_signature(dir) {
        Ok(TrustDecision::Trusted) => TrustVerdict::Trusted,
        Ok(TrustDecision::Untrusted { fingerprint, .. }) => unknown_key_verdict(dir, fingerprint),
        Err(SigVerifyError::SidecarMissing) => TrustVerdict::Unverified(UnverifiedCause::Unsigned),
        // 파싱할 수 있는 임베드 키가 없는 빌드에서도 모르는 키의 서명은 같은 원인으로 본다.
        Err(SigVerifyError::NoValidTrustedKeys) => {
            unknown_key_verdict(dir, signature_r_fingerprint(dir))
        }
        Err(e) => TrustVerdict::Mismatch(e.to_string()),
    }
}

/// 모르는 키의 서명을 공개 키 파일과 대조한다. 공개 키 파일의 키가 서명 키가 아니면
/// 서명 오류로 분류한다.
fn unknown_key_verdict(dir: &Path, r_fingerprint: String) -> TrustVerdict {
    let Some(pubkey) = read_pubkey_sidecar(dir) else {
        return TrustVerdict::Unverified(UnverifiedCause::MissingPubkey {
            fingerprint: r_fingerprint,
        });
    };
    match signature_verifies_with(dir, &pubkey) {
        Ok(true) => TrustVerdict::Unverified(UnverifiedCause::UnknownKey {
            fingerprint: pubkey_fingerprint(&pubkey),
        }),
        Ok(false) => TrustVerdict::Mismatch(PUBKEY_MISMATCH.to_string()),
        Err(e) => TrustVerdict::Mismatch(e.to_string()),
    }
}

/// 서명의 R 성분 지문. [`verify_bundle_signature`] 가 모르는 키에 붙이는 값과 같다.
fn signature_r_fingerprint(dir: &Path) -> String {
    match std::fs::read(dir.join_local("tasty-plugin.toml.sig")) {
        Ok(sig) if sig.len() == 64 => {
            let mut r = [0u8; 32];
            r.copy_from_slice(&sig[..32]);
            pubkey_fingerprint(&r)
        }
        _ => String::new(),
    }
}

/// `tasty-plugin.toml` 의 SHA-256 (hex).
pub fn manifest_sha256(dir: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(dir.join_local("tasty-plugin.toml"))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// 시험용. `seed` 키로 매니페스트에 서명해 `.sig` 를 쓰고 공개 키를 돌려준다.
#[cfg(any(test, feature = "test-support"))]
pub fn sign_manifest_for_tests(dir: &Path, seed: [u8; 32]) -> std::io::Result<[u8; 32]> {
    use ed25519_dalek::{Signer, SigningKey};
    let sk = SigningKey::from_bytes(&seed);
    let digest = Sha256::digest(std::fs::read(dir.join_local("tasty-plugin.toml"))?);
    std::fs::write(
        dir.join_local("tasty-plugin.toml.sig"),
        sk.sign(digest.as_slice()).to_bytes(),
    )?;
    Ok(sk.verifying_key().to_bytes())
}

#[cfg(test)]
#[path = "tests/trust_verdict_tests.rs"]
mod tests;
