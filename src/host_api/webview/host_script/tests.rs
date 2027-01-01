use super::*;
use tasty_plugin_protocol::MAX_WEBVIEW_SCRIPT_NAME;

#[test]
fn registration_is_idempotent_and_replacement_revokes_the_old_url() {
    let scripts = Scripts::new(23);
    let first = scripts.set("app.js", "문서").unwrap();
    assert_eq!(first.bytes, 6);
    assert_eq!(first, scripts.set("app.js", "문서").unwrap());
    assert_eq!(&*scripts.lookup(&first.url).unwrap(), "문서".as_bytes());
    let second = scripts.set("app.js", "next").unwrap();
    assert_ne!(first.url, second.url);
    assert!(scripts.lookup(&first.url).is_none());
    assert!(scripts.remove("app.js"));
    assert!(!scripts.remove("app.js"));
    assert!(scripts.lookup(&second.url).is_none());
    assert_ne!(scripts.set("app.js", "next").unwrap().url, second.url);
}

#[test]
fn only_the_exact_registered_address_matches() {
    let scripts = Scripts::new(23);
    let url = scripts.set("a.js", "").unwrap().url;
    let token = url
        .strip_prefix("http://r23-")
        .unwrap()
        .split_once('.')
        .unwrap()
        .0;
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|c| c.is_ascii_hexdigit()));
    assert!(super::super::host_document::is_reserved(&url));
    let other = Scripts::new(24);
    other.set("a.js", "").unwrap();
    assert!(other.lookup(&url).is_none());
    for bad in [
        url.replace("r23-", "r24-"),
        url.replace(token, "fake"),
        url.replace("http:", "https:"),
        url.replace("r23-", "R23-"),
        url.replace("/a.js", ":80/a.js"),
        url.replace("a.js", "%61.js"),
        url.replace("r23-", "%7223-"),
        format!("{url}/x"),
        format!("{url}?x"),
        format!("{url}#x"),
    ] {
        assert!(scripts.lookup(&bad).is_none(), "{bad}");
    }
}

#[test]
fn limits_are_in_bytes_and_a_failed_replacement_is_atomic() {
    let scripts = Scripts::new(1);
    for name in [
        "",
        ".a",
        "-a",
        "_a",
        "a/b",
        "a%20b",
        "a b",
        "a한",
        &"a".repeat(MAX_WEBVIEW_SCRIPT_NAME + 1),
    ] {
        assert!(scripts.set(name, "").is_err(), "{name}");
    }
    let max = "a".repeat(MAX_WEBVIEW_SCRIPT_NAME);
    let full = "x".repeat(MAX_WEBVIEW_SCRIPT_BYTES);
    assert!(scripts.set("a", &format!("{full}x")).is_err());
    scripts.set(&max, &full).unwrap();
    scripts.set("0A._-", &full).unwrap();
    let third = scripts.set("c", "").unwrap();
    scripts.set("d", "").unwrap();
    assert!(scripts.set("e", "").is_err());
    assert!(scripts.set("c", "x").is_err());
    assert!(scripts.lookup(&third.url).is_some());
    scripts.set(&max, "x").unwrap();
    scripts.set("c", "x").unwrap();
}

#[test]
fn only_script_get_requests_in_one_owner_document_are_served() {
    let scripts = Arc::new(Scripts::new(1));
    let url = scripts.set("a", "ok").unwrap().url;
    let epoch = Arc::new(AtomicU64::default());
    let grant = Grant::default();
    grant.bind(Arc::downgrade(&scripts));
    let served = || grant.respond(&url, true, true).is_some();
    grant.started(StartDecision::NotReserved, "about:blank");
    assert!(!served());
    grant.request(Some(&epoch));
    grant.sending(false);
    grant.started(StartDecision::NotReserved, "about:blank");
    assert!(!served());
    for uri in [
        "http://example.invalid",
        "https://example.invalid",
        "file:///a",
        "blob:abc",
        "",
        "about:srcdoc",
        "data:text/htmlx,foo",
    ] {
        grant.request(Some(&epoch));
        grant.sending(true);
        grant.started(StartDecision::NotReserved, uri);
        assert!(!served(), "{uri}");
    }
    for (decision, uri) in [
        (StartDecision::NotReserved, "about:blank"),
        (StartDecision::NotReserved, "data:text/html,hi"),
        (
            StartDecision::HostLoad,
            "http://v1-1.tasty-host-document.invalid/2",
        ),
    ] {
        grant.request(Some(&epoch));
        grant.sending(true);
        assert!(!served());
        grant.started(decision, uri);
        assert!(served());
        assert!(grant.respond(&url, false, true).is_none());
        assert!(grant.respond(&url, true, false).is_none());
        grant.started(decision, uri);
        assert!(!served());
    }
    grant.request(Some(&epoch));
    grant.sending(true);
    grant.started(
        StartDecision::Reload,
        "http://v1-1.tasty-host-document.invalid/2",
    );
    assert!(!served());
    grant.request(Some(&epoch));
    grant.sending(true);
    grant.started(StartDecision::NotReserved, "about:blank");
    grant.request(None);
    assert!(!served());
    grant.request(Some(&epoch));
    grant.sending(true);
    grant.started(StartDecision::NotReserved, "about:blank");
    epoch.fetch_add(1, Ordering::Release);
    assert!(!served());
}

#[test]
fn view_recreation_keeps_the_registration_but_owner_loss_revokes_it() {
    let scripts = Arc::new(Scripts::new(1));
    let url = scripts.set("a", "ok").unwrap().url;
    let epoch = Arc::new(AtomicU64::default());
    let view = || {
        let grant = Grant::default();
        grant.bind(Arc::downgrade(&scripts));
        grant.request(Some(&epoch));
        grant.sending(true);
        grant.started(StartDecision::NotReserved, "about:blank");
        assert!(grant.respond(&url, true, true).is_some());
        grant
    };
    drop(view());
    let new_view = view();
    drop(scripts);
    assert!(new_view.respond(&url, true, true).is_none());
}
