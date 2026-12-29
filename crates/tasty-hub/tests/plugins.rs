//! 플러그인 목록·상세·다운로드. 기록해 둔 hub 응답을 로컬 서버가 돌려준다.

mod common;

use common::{Reply, serve};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tasty_hub::{HubError, PluginDownload, current_target};

const LIST: &str = include_str!("fixtures/plugin_list.json");
/// 같은 형식의 목록을 두 개씩 세 쪽으로 나눈 것.
const PAGES: &str = include_str!("fixtures/plugin_list_pages.json");
const DETAIL: &str = include_str!("fixtures/plugin_detail.json");
const ITEM: &str = "8g60sw64n0";
const TARGET: &str = "aarch64-apple-darwin";
const ARCHIVE: &[u8] = b"\x1f\x8b archive \xff bytes";

fn recorded() -> Value {
    serde_json::from_str(DETAIL).expect("fixture")
}

fn file_of<'a>(detail: &'a mut Value, target: &str) -> &'a mut Value {
    detail["latestVersion"]["platformFiles"]
        .as_array_mut()
        .expect("files")
        .iter_mut()
        .find(|file| file["target"] == target)
        .expect("target")
}

/// 기록의 `TARGET` 파일을 `ARCHIVE`로 바꾼 상세 응답.
fn detail() -> Value {
    let mut detail = recorded();
    let file = file_of(&mut detail, TARGET);
    file["size"] = ARCHIVE.len().into();
    file["sha256"] = format!("{:x}", Sha256::digest(ARCHIVE)).into();
    detail
}

fn download(detail: &Value, file: Reply) -> (Result<PluginDownload, HubError>, Vec<String>) {
    let (client, server) = serve(vec![Reply::json(&detail.to_string()), file]);
    let result = client.download_plugin(ITEM, TARGET);
    (result, server.join().expect("server"))
}

/// 파일을 요청하기 전에 거절하는지 본다. 서버는 상세 요청 하나에만 답한다.
fn refused_before_download(detail: &Value) -> HubError {
    let (client, server) = serve(vec![Reply::json(&detail.to_string())]);
    let error = client.download_plugin(ITEM, TARGET).expect_err("refused");
    assert_eq!(server.join().expect("server").len(), 1);
    error
}

#[test]
fn lists_a_page_of_plugins_and_leaves_out_unusable_ones() {
    let mut list: Value = serde_json::from_str(LIST).expect("fixture");
    let items = list["items"].as_array_mut().expect("items");
    for (key, value) in [
        ("id", json!("../x")),
        ("latestVersion", Value::Null),
        ("pluginId", json!("com/example")),
        ("pluginId", Value::Null),
        ("kind", json!("theme")),
    ] {
        let mut bad = items[0].clone();
        bad[key] = value;
        items.push(bad);
    }
    let (client, server) = serve(vec![Reply::json(&list.to_string())]);
    let page = client.plugins(" agent ", 1).expect("list");
    assert_eq!((page.page, page.pages), (1, 5));
    let ids: Vec<_> = page.plugins.iter().map(|p| p.plugin_id.as_str()).collect();
    assert_eq!(ids, ["com.tasty.agent-stream", "com.tasty.claude"]);
    let first = &page.plugins[0];
    assert_eq!(first.id, ITEM);
    assert_eq!(first.name, "Agent Stream");
    assert_eq!(first.owner, "author");
    assert_eq!(first.version, "0.2.26");
    assert!(first.certified);
    assert_eq!(
        server.join().expect("server"),
        ["GET /api/v1/items?kind=plugin&sort=popular&page=1&limit=10&q=agent HTTP/1.1"]
    );
}

#[test]
fn every_page_reports_its_number_and_the_page_count() {
    let pages: Vec<Value> = serde_json::from_str(PAGES).expect("fixture");
    let replies = pages.iter().map(|page| Reply::json(&page.to_string()));
    let (client, server) = serve(replies.collect());
    let mut ids = Vec::new();
    for number in 1..=3 {
        let page = client.plugins("", number).expect("list");
        assert_eq!((page.page, page.pages), (number, 3));
        ids.extend(page.plugins.into_iter().map(|it| it.plugin_id));
    }
    assert_eq!(
        ids,
        [
            "com.tasty.agent-stream",
            "com.tasty.claude",
            "com.tasty.explorer",
            "com.tasty.git-viewer",
            "com.tasty.markdown",
        ]
    );
    let requests = server.join().expect("server");
    assert_eq!(requests.len(), 3);
    for (request, number) in requests.iter().zip(1..) {
        assert!(request.contains(&format!("page={number}&")), "{request}");
    }
}

#[test]
fn a_detail_names_the_file_of_this_platform() {
    let (client, server) = serve(vec![Reply::json(DETAIL)]);
    let detail = client.plugin(ITEM).expect("detail");
    assert_eq!(detail.summary.plugin_id, "com.tasty.agent-stream");
    assert!(detail.description.contains("\n\n"));
    match current_target() {
        Some(target) => {
            let file = detail.file.expect("a file for this platform");
            assert!(file.file_name.contains(target), "{}", file.file_name);
            assert!(file.size > 0);
        }
        None => assert_eq!(detail.file, None),
    }
    assert_eq!(
        server.join().expect("server"),
        ["GET /api/v1/items/plugin/8g60sw64n0 HTTP/1.1"]
    );
}

#[test]
fn an_answer_about_another_item_is_refused() {
    for (key, value) in [("id", "other"), ("kind", "theme"), ("pluginId", "a/b")] {
        let mut other = recorded();
        other[key] = value.into();
        let (client, server) = serve(vec![Reply::json(&other.to_string())]);
        assert!(
            matches!(client.plugin(ITEM), Err(HubError::Server(_))),
            "{key}"
        );
        server.join().expect("server");
    }
}

#[test]
fn downloads_the_requested_platform_from_the_configured_hub() {
    let mut detail = detail();
    file_of(&mut detail, TARGET)["downloadUrl"] = "https://elsewhere.example.test/x".into();
    let (result, requests) = download(&detail, Reply::file(ARCHIVE, ARCHIVE));
    let file = result.expect("download");
    assert_eq!(file.bytes(), ARCHIVE);
    assert_eq!(file.item(), ITEM);
    assert_eq!(file.plugin_id(), "com.tasty.agent-stream");
    assert_eq!(file.version(), "0.2.26");
    assert_eq!(file.target(), TARGET);
    assert!(file.file_name().contains(TARGET));
    assert_eq!(file.sha256(), format!("{:x}", Sha256::digest(ARCHIVE)));
    assert_eq!(
        requests,
        [
            "GET /api/v1/items/plugin/8g60sw64n0 HTTP/1.1",
            "GET /api/v1/items/plugin/8g60sw64n0/versions/0.2.26/download/aarch64-apple-darwin HTTP/1.1"
        ]
    );
}

#[test]
fn a_file_unlike_the_record_is_refused() {
    let mut altered = ARCHIVE.to_vec();
    altered[0] ^= 1;
    let short = &ARCHIVE[1..];
    for (name, file) in [
        ("body", Reply::file(&altered, &altered)),
        ("header", Reply::file(ARCHIVE, &altered)),
        ("no header", {
            let mut file = Reply::file(ARCHIVE, ARCHIVE);
            file.headers.clear();
            file
        }),
        ("short", Reply::file(short, short)),
    ] {
        let (result, _) = download(&detail(), file);
        assert!(matches!(result, Err(HubError::Mismatch)), "{name}");
    }
    // 해시가 맞아도 기록의 크기와 다르면 받지 않는다.
    let mut longer = detail();
    file_of(&mut longer, TARGET)["size"] = (ARCHIVE.len() + 1).into();
    let (result, _) = download(&longer, Reply::file(ARCHIVE, ARCHIVE));
    assert!(matches!(result, Err(HubError::Mismatch)));
    let mut shorter = detail();
    file_of(&mut shorter, TARGET)["size"] = (ARCHIVE.len() - 1).into();
    let (result, _) = download(&shorter, Reply::file(ARCHIVE, ARCHIVE));
    assert!(matches!(result, Err(HubError::Mismatch)));
}

#[test]
fn a_withdrawn_version_is_refused() {
    let mut withdrawn = detail();
    withdrawn["latestVersion"]["yanked"] = true.into();
    let error = refused_before_download(&withdrawn);
    assert!(matches!(error, HubError::Server(reason) if reason.contains("withdrawn")));

    let mut file = Reply::file(ARCHIVE, ARCHIVE);
    file.headers.push_str("Tasty-Yanked: true\r\n");
    let (result, _) = download(&detail(), file);
    assert!(matches!(result, Err(HubError::Server(reason)) if reason.contains("withdrawn")));
}

/// 파일이 올라가 있어도 인증하지 않은 플러그인은 받지 않는다. 표시가 없는 응답도 같다.
#[test]
fn an_uncertified_plugin_is_refused_before_the_file_is_requested() {
    let mut denied = detail();
    denied["certified"] = false.into();
    let mut unmarked = detail();
    unmarked.as_object_mut().expect("item").remove("certified");
    for case in [denied, unmarked] {
        let error = refused_before_download(&case);
        assert!(matches!(error, HubError::Server(reason) if reason.contains("not certified")));
    }
}

#[test]
fn an_unusable_record_is_refused_before_the_file_is_requested() {
    let mut missing = detail();
    file_of(&mut missing, TARGET)["target"] = "other".into();
    let mut twice = detail();
    let copy = file_of(&mut twice, TARGET).clone();
    twice["latestVersion"]["platformFiles"]
        .as_array_mut()
        .expect("files")
        .push(copy);
    let mut links_only = detail();
    links_only["latestVersion"]["platformFiles"] = Value::Null;
    let mut unpublished = detail();
    unpublished["latestVersion"] = Value::Null;
    let mut version = detail();
    version["latestVersion"]["version"] = "../1".into();
    let mut cases = vec![missing, twice, links_only, unpublished, version];
    for (key, value) in [
        ("size", json!(0)),
        ("size", json!(64 * 1024 * 1024 + 1)),
        ("sha256", json!("abc")),
        ("sha256", json!("A".repeat(64))),
    ] {
        let mut bad = detail();
        file_of(&mut bad, TARGET)[key] = value;
        cases.push(bad);
    }
    for case in &cases {
        assert!(matches!(refused_before_download(case), HubError::Server(_)));
    }
}
