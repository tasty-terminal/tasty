use super::*;
use tasty_host_plugin::trust_verdict::{judge, sign_manifest_for_tests};
use tasty_utils::local_path::LocalPathExt as _;

const ID: &str = "com.example.install-trust";

struct TempHome {
    dir: tempfile::TempDir,
}
impl TempHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        tasty_utils::path::push_home_override(dir.path().to_path_buf());
        Self { dir }
    }
}
impl TempHome {
    fn path(&self) -> &std::path::Path {
        self.dir.path()
    }
}
impl Drop for TempHome {
    fn drop(&mut self) {
        tasty_utils::path::pop_home_override();
    }
}

fn plugin_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join_local("tasty-plugin.toml"),
        format!("id = \"{ID}\"\n"),
    )
    .expect("manifest");
    dir
}

#[test]
fn an_unverified_plugin_needs_an_explicit_choice_every_time() {
    let home = TempHome::new();
    let dir = plugin_dir();
    let err = authorize(dir.path(), ID, &InstallChoice::VerifiedOnly)
        .expect_err("unverified plugin must not pass without a choice");
    let refused = err
        .downcast_ref::<UnverifiedRefused>()
        .expect("the refusal carries the cause");
    assert_eq!(refused.cause, UnverifiedCause::Unsigned);
    assert!(err.to_string().contains("no signature"), "{err}");
    let response = install_error_response(serde_json::json!(73), &err);
    assert_eq!(response.id, serde_json::json!(73));
    assert_eq!(
        response.error.as_ref().unwrap().data.as_ref().unwrap()["plugin_id"],
        ID
    );
    assert_eq!(
        response.error.as_ref().unwrap().data.as_ref().unwrap()["unverified"],
        "unsigned"
    );

    authorize(dir.path(), ID, &InstallChoice::AllowUnverified).expect("explicit choice");
    // 선택은 남지 않는다. 다음 설치도 고르지 않으면 거절한다.
    assert_eq!(
        judge(dir.path()),
        TrustVerdict::Unverified(UnverifiedCause::Unsigned)
    );
    authorize(dir.path(), ID, &InstallChoice::VerifiedOnly).expect_err("asks again");
    assert!(
        std::fs::read_dir(home.path())
            .expect("home")
            .next()
            .is_none(),
        "authorizing writes nothing"
    );
}

#[test]
fn a_key_that_is_not_built_in_stays_unverified() {
    let _home = TempHome::new();
    let dir = plugin_dir();
    let pubkey = sign_manifest_for_tests(dir.path(), [23; 32]).expect("sign");
    std::fs::write(dir.path().join_local("tasty-plugin.toml.pub"), pubkey).expect("pub");

    let err = authorize(dir.path(), ID, &InstallChoice::VerifiedOnly).expect_err("unknown key");
    let refused = err
        .downcast_ref::<UnverifiedRefused>()
        .expect("the refusal carries the cause");
    assert_eq!(
        refused.cause,
        UnverifiedCause::UnknownKey {
            fingerprint: tasty_host_plugin::bundle_sig::pubkey_fingerprint(&pubkey),
        }
    );
    authorize(dir.path(), ID, &InstallChoice::AllowUnverified).expect("explicit choice");
}

#[test]
fn a_bad_signature_is_refused_whatever_is_chosen() {
    let _home = TempHome::new();
    let dir = plugin_dir();
    std::fs::write(dir.path().join_local("tasty-plugin.toml.sig"), b"invalid").unwrap();
    assert!(matches!(judge(dir.path()), TrustVerdict::Mismatch(_)));
    for choice in [InstallChoice::VerifiedOnly, InstallChoice::AllowUnverified] {
        let error = authorize(dir.path(), ID, &choice).expect_err("signature mismatch");
        assert!(error.to_string().contains("signature mismatch"));
        assert!(error.downcast_ref::<UnverifiedRefused>().is_none());
    }
}
