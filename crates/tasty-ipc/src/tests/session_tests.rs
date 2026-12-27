//! IPC `session` 단위 테스트.

use crate::caller::SessionToken;
use crate::session::{SessionError, SessionStore};
use tasty_memory::MemoryStore;
use tasty_plugin_manifest::Permission;
use tasty_utils::local_path::LocalPathExt as _;
use tempfile::TempDir;

fn fresh() -> (TempDir, MemoryStore) {
    let td = tempfile::tempdir().unwrap();
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    (td, mem)
}

fn perms(items: &[Permission]) -> Vec<Permission> {
    items.to_vec()
}

#[test]
fn issue_then_resolve_returns_session() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, session) = store
        .issue(
            "child:1",
            Some("com.tasty.claude".into()),
            perms(&[Permission::SurfaceRead, Permission::AgentManage]),
            None,
            1_000,
        )
        .unwrap();
    let resolved = store.resolve(&token, 2_000).unwrap().unwrap();
    assert_eq!(resolved.agent_id, "child:1");
    assert_eq!(resolved.parent.as_deref(), Some("com.tasty.claude"));
    assert!(resolved.permission_set().contains(&Permission::SurfaceRead));
    assert!(resolved.permission_set().contains(&Permission::AgentManage));
    assert_eq!(session.created_at_ms, 1_000);
}

#[test]
fn unknown_token_resolves_to_none() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let fake = SessionToken::generate();
    assert!(store.resolve(&fake, 1_000).unwrap().is_none());
}

#[test]
fn expired_token_is_evicted_on_resolve() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("a1", None, perms(&[]), Some(1_000), 1_000)
        .unwrap();
    assert!(store.resolve(&token, 2_000).unwrap().is_none());
    assert!(store.resolve(&token, 3_000).unwrap().is_none());
}

#[test]
fn revoked_token_resolves_to_none() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("a", None, perms(&[Permission::SurfaceRead]), None, 0)
        .unwrap();
    assert!(store.revoke(&token).unwrap());
    assert!(store.resolve(&token, 1_000).unwrap().is_none());
}

#[test]
fn revoke_unknown_returns_false() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let t = SessionToken::generate();
    assert!(!store.revoke(&t).unwrap());
}

#[test]
fn list_returns_alive_only_and_evicts_expired() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (alive_token, _) = store
        .issue("alive", None, perms(&[]), Some(10_000), 0)
        .unwrap();
    let (revoked_token, _) = store.issue("dead", None, perms(&[]), None, 0).unwrap();
    store.revoke(&revoked_token).unwrap();
    let (_expired_token, _) = store.issue("oldie", None, perms(&[]), Some(1), 0).unwrap();
    let all = store.list(1_000).unwrap();
    assert_eq!(all.len(), 1, "only alive should remain");
    assert_eq!(all[0].agent_id, "alive");
    assert!(store.resolve(&alive_token, 2_000).unwrap().is_some());
}

#[test]
fn empty_agent_id_rejected() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let err = store.issue("", None, perms(&[]), None, 0).unwrap_err();
    assert!(matches!(err, SessionError::InvalidArgument(_)));
}

#[test]
fn agent_id_is_limited_to_64_characters_of_any_kind() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    for name in [
        "a".repeat(64),
        "가".repeat(64),
        "claude:child-1".to_string(),
    ] {
        let (_, session) = store
            .issue(name.clone(), None, perms(&[]), None, 0)
            .unwrap();
        assert_eq!(session.agent_id, name);
    }
    for name in ["a".repeat(65), "가".repeat(65)] {
        let err = store.issue(name, None, perms(&[]), None, 0).unwrap_err();
        assert!(matches!(err, SessionError::InvalidArgument(_)), "{err}");
    }
}

#[test]
fn grant_then_revoke_removes_temp() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("a", None, perms(&[Permission::SurfaceRead]), None, 0)
        .unwrap();
    store.grant_permission(&token, "fs.write", None, 0).unwrap();
    assert!(store.revoke_permission(&token, "fs.write", 1_000).unwrap());
    assert!(!store.revoke_permission(&token, "fs.write", 1_000).unwrap());
    let s = store.resolve(&token, 1_000).unwrap().unwrap();
    assert!(s.temp_grants.is_empty(), "revoked grant removed from store");
}

#[test]
fn grant_with_ttl_expires_via_resolve() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store.issue("a", None, perms(&[]), None, 0).unwrap();
    store
        .grant_permission(&token, "fs.write", Some(1_000), 0)
        .unwrap();
    let s = store.resolve(&token, 1_000).unwrap().unwrap();
    assert!(s.temp_grants.is_empty(), "expired grant evicted on resolve");
}

#[test]
fn grant_duplicate_extends_expiry() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store.issue("a", None, perms(&[]), None, 0).unwrap();
    store
        .grant_permission(&token, "fs.write", Some(100), 0)
        .unwrap();
    store
        .grant_permission(&token, "fs.write", Some(10_000), 0)
        .unwrap();
    let s = store.resolve(&token, 200).unwrap().unwrap();
    assert_eq!(s.temp_grants.len(), 1);
    assert_eq!(s.temp_grants[0].expires_at_ms, Some(10_000));
}

#[test]
fn grant_none_ttl_overrides_finite() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store.issue("a", None, perms(&[]), None, 0).unwrap();
    store
        .grant_permission(&token, "fs.write", Some(100), 0)
        .unwrap();
    store.grant_permission(&token, "fs.write", None, 0).unwrap();
    let s = store.resolve(&token, 100_000).unwrap().unwrap();
    assert_eq!(s.temp_grants.len(), 1);
    assert_eq!(s.temp_grants[0].expires_at_ms, None);
}

#[test]
fn grant_existing_base_permission_skips() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("a", None, perms(&[Permission::SurfaceRead]), None, 0)
        .unwrap();
    let added = store
        .grant_permission(&token, "surface.read", Some(1_000), 0)
        .unwrap();
    assert!(!added);
    let s = store.resolve(&token, 100).unwrap().unwrap();
    assert!(s.temp_grants.is_empty());
}

#[test]
fn grant_unknown_permission_rejected() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store.issue("a", None, perms(&[]), None, 0).unwrap();
    let err = store
        .grant_permission(&token, "not.a.real.perm", None, 0)
        .unwrap_err();
    assert!(matches!(err, SessionError::InvalidArgument(_)));
}

#[test]
fn grant_on_unknown_token_rejected() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let fake = SessionToken::generate();
    let err = store
        .grant_permission(&fake, "fs.write", None, 0)
        .unwrap_err();
    assert!(matches!(err, SessionError::InvalidArgument(_)));
}

#[test]
fn find_by_agent_id_returns_match() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("child:42", None, perms(&[Permission::SurfaceRead]), None, 0)
        .unwrap();
    let (found_token, found) = store
        .find_by_agent_id("child:42", 1_000)
        .unwrap()
        .expect("should find");
    assert_eq!(found.agent_id, "child:42");
    assert_eq!(found_token.as_str(), token.as_str());
}

#[test]
fn find_by_agent_id_skips_revoked_and_expired() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (rt, _) = store.issue("dup", None, perms(&[]), None, 0).unwrap();
    store.revoke(&rt).unwrap();
    let (_et, _) = store.issue("dup", None, perms(&[]), Some(1), 0).unwrap();
    assert!(store.find_by_agent_id("dup", 10_000).unwrap().is_none());
}

#[test]
fn unknown_permission_tokens_are_dropped_on_load() {
    let (_td, mut mem) = fresh();
    let mut store = SessionStore::new(&mut mem, "_host");
    let (token, _) = store
        .issue("a", None, perms(&[Permission::SurfaceRead]), None, 0)
        .unwrap();
    let mut session = store.get_raw(&token).unwrap().unwrap();
    session.permissions.push("future.unknown.token".into());
    store.put(&token, &session).unwrap();
    let resolved = store.resolve(&token, 1_000).unwrap().unwrap();
    let set = resolved.permission_set();
    assert!(set.contains(&Permission::SurfaceRead));
    assert_eq!(set.len(), 1, "unknown token dropped");
}
