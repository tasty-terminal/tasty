use super::*;
use crate::test_support::HomeEnvGuard;
use ed25519_dalek::{Signer, SigningKey};

const MANIFEST: &str = "id = \"com.example.trust\"\npermissions = [\"fs.read\"]\n";

fn plugin_dir(manifest: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join_local("tasty-plugin.toml"), manifest).expect("manifest");
    dir
}

fn sign(dir: &Path, sk: &SigningKey) {
    let manifest = std::fs::read(dir.join_local("tasty-plugin.toml")).expect("read");
    let digest = Sha256::digest(&manifest);
    let sig = sk.sign(digest.as_slice()).to_bytes();
    std::fs::write(dir.join_local("tasty-plugin.toml.sig"), sig).expect("sig");
}

fn write_pub(dir: &Path, sk: &SigningKey) {
    std::fs::write(
        dir.join_local("tasty-plugin.toml.pub"),
        sk.verifying_key().to_bytes(),
    )
    .expect("pub");
}

fn cause(dir: &Path) -> UnverifiedCause {
    match judge(dir) {
        TrustVerdict::Unverified(cause) => cause,
        other => panic!("expected an unverified verdict, got {other:?}"),
    }
}

#[test]
fn each_unverified_state_gets_its_own_cause() {
    let _home = HomeEnvGuard::tasty_home();
    let sk = SigningKey::from_bytes(&[9u8; 32]);
    let other = SigningKey::from_bytes(&[10u8; 32]);

    let unsigned = plugin_dir(MANIFEST);
    assert_eq!(cause(unsigned.path()), UnverifiedCause::Unsigned);

    let short_sig = plugin_dir(MANIFEST);
    std::fs::write(
        short_sig.path().join_local("tasty-plugin.toml.sig"),
        [0u8; 32],
    )
    .expect("sig");
    assert!(matches!(judge(short_sig.path()), TrustVerdict::Mismatch(_)));

    let no_pub = plugin_dir(MANIFEST);
    sign(no_pub.path(), &sk);
    assert!(matches!(
        cause(no_pub.path()),
        UnverifiedCause::MissingPubkey { .. }
    ));

    let with_pub = plugin_dir(MANIFEST);
    sign(with_pub.path(), &sk);
    write_pub(with_pub.path(), &sk);
    let pk = sk.verifying_key().to_bytes();
    assert_eq!(
        cause(with_pub.path()),
        UnverifiedCause::UnknownKey {
            fingerprint: pubkey_fingerprint(&pk),
        }
    );

    let wrong_pub = plugin_dir(MANIFEST);
    sign(wrong_pub.path(), &sk);
    write_pub(wrong_pub.path(), &other);
    assert_eq!(
        judge(wrong_pub.path()),
        TrustVerdict::Mismatch(PUBKEY_MISMATCH.to_string())
    );
}
