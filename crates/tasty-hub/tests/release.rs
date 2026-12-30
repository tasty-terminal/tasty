mod common;

use common::{Reply, serve};
use tasty_hub::{HubError, OfficialRelease};

fn redirect(location: &str) -> Reply {
    Reply {
        status: "302 Found",
        headers: format!("Location: {location}\r\n"),
        body: Vec::new(),
    }
}

#[test]
fn pins_the_tag_and_follows_asset_redirects_without_a_digest_check() {
    let (client, server) = serve(vec![
        redirect("/tasty-terminal/tasty-official-plugins/releases/tag/v1.2.3"),
        redirect("/list"),
        Reply::json("id\tversion\tplatform\tfile\tsha256\na\t1\tlinux-x64\ta.tar.gz\tignored\n"),
        redirect("/archive"),
        Reply::file("archive", "different"),
    ]);
    let release = OfficialRelease::new(client.address().clone(), "1");
    let tag = release.latest_tag().unwrap();
    assert_eq!(tag, "v1.2.3");
    let plugins = release.plugins(&tag, "linux-x64").unwrap();
    assert_eq!(
        release.download(&tag, &plugins[0].file).unwrap(),
        b"archive"
    );
    let requests = server.join().unwrap();
    let base = "/tasty-terminal/tasty-official-plugins/releases";
    assert_eq!(
        requests,
        [
            "latest",
            "download/v1.2.3/plugins-linux-x64.tsv",
            "/list",
            "download/v1.2.3/a.tar.gz",
            "/archive"
        ]
        .map(|path| {
            if path.starts_with('/') {
                format!("GET {path} HTTP/1.1")
            } else {
                format!("GET {base}/{path} HTTP/1.1")
            }
        })
    );
}

#[test]
fn rejects_missing_or_malformed_tags_and_oversized_lists() {
    let (client, server) = serve(vec![
        Reply::json("no redirect"),
        redirect("/tasty-terminal/tasty-official-plugins/releases/tag/v1.2"),
        Reply::json(&"x".repeat(1024 * 1024 + 1)),
    ]);
    let release = OfficialRelease::new(client.address().clone(), "1");
    for _ in 0..2 {
        assert!(matches!(release.latest_tag(), Err(HubError::Server(_))));
    }
    assert!(
        matches!(release.plugins("v1.2.3", "linux-x64"), Err(HubError::Server(message)) if message.contains("too large"))
    );
    server.join().unwrap();
}

#[test]
fn stops_after_five_asset_redirects_and_reports_connection_failure() {
    let (client, server) = serve((0..6).map(|_| redirect("/asset")).collect());
    let release = OfficialRelease::new(client.address().clone(), "1");
    assert!(matches!(
        release.download("v1.2.3", "a.tar.gz"),
        Err(HubError::Server(_))
    ));
    assert_eq!(server.join().unwrap().len(), 6);
    assert!(matches!(
        release.latest_tag(),
        Err(HubError::Unreachable(_))
    ));
}
