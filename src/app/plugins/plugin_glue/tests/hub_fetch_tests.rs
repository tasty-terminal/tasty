//! 네트워크 없는 hub 대역과, 받은 아카이브를 설치할 수 있는 폴더로 푸는 시험.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use tasty_utils::local_path::LocalPathExt as _;

use super::*;

/// 메모리의 목록과 플러그인을 주는 hub. 기본값은 닿지 않는 hub다.
#[derive(Default)]
pub(crate) struct FakeHub {
    home: PathBuf,
    reachable: bool,
    page_size: usize,
    items: Vec<Item>,
    /// 목록을 읽은 횟수.
    reads: Arc<AtomicUsize>,
    /// 있으면 받기가 여기서 상대를 기다린다.
    gate: Option<Arc<Barrier>>,
}

struct Item {
    summary: PluginSummary,
    /// 받을 때의 최신 버전. 목록을 읽은 뒤 바뀐 것을 흉내 낸다.
    latest: String,
    /// 매니페스트에 적힌 id.
    manifest: String,
    min_tasty: Option<&'static str>,
    broken: Option<FetchError>,
}

impl FakeHub {
    /// `plugins`(id와 버전)를 이 순서로 가진 hub. 받은 것은 `home` 아래에 푼다.
    pub(crate) fn new(home: &Path, plugins: &[(&str, &str)]) -> Self {
        let items = plugins.iter().map(|(id, version)| Item {
            summary: PluginSummary {
                id: format!("item-{id}"),
                plugin_id: (*id).to_owned(),
                name: format!("Name {id}"),
                summary: format!("Summary {id}"),
                owner: "author".to_owned(),
                version: (*version).to_owned(),
                certified: true,
            },
            latest: (*version).to_owned(),
            manifest: (*id).to_owned(),
            min_tasty: None,
            broken: None,
        });
        Self {
            home: home.to_owned(),
            reachable: true,
            page_size: 10,
            items: items.collect(),
            reads: Arc::default(),
            gate: None,
        }
    }
    fn item(&mut self, id: &str) -> &mut Item {
        let found = self.items.iter_mut().find(|it| it.summary.plugin_id == id);
        found.expect("listed")
    }
    pub(crate) fn failing(mut self, id: &str, error: FetchError) -> Self {
        self.item(id).broken = Some(error);
        self
    }
    /// 이 플러그인은 `tasty` 이상을 요구한다. 실행 중인 Tasty는 1.0.0이고 릴리스처럼 부족하면 거절한다.
    pub(crate) fn made_for(mut self, id: &str, tasty: &'static str) -> Self {
        tasty_plugin_manifest::set_host_tasty_version(
            "1.0.0",
            tasty_plugin_manifest::VersionShortfall::Refuse,
        )
        .expect("every test in this binary sets the same host version");
        self.item(id).min_tasty = Some(tasty);
        self
    }
    /// hub가 인증하지 않았지만 파일은 올라가 있다.
    pub(crate) fn uncertified(mut self, id: &str) -> Self {
        self.item(id).summary.certified = false;
        self
    }
    /// 목록을 읽은 뒤 최신 버전이 `version`으로 바뀌었다.
    pub(crate) fn now_at(mut self, id: &str, version: &str) -> Self {
        self.item(id).latest = version.to_owned();
        self
    }
    /// 받은 파일의 매니페스트가 `other`를 가리킨다.
    pub(crate) fn packed_as(mut self, id: &str, other: &str) -> Self {
        self.item(id).manifest = other.to_owned();
        self
    }
    /// 목록을 읽은 횟수를 세는 값. hub를 넘긴 뒤에도 읽을 수 있다.
    pub(crate) fn reads(&self) -> Arc<AtomicUsize> {
        self.reads.clone()
    }
    /// 받기는 시험이 `gate`에 올 때까지 끝나지 않는다.
    pub(crate) fn held_by(mut self, gate: Arc<Barrier>) -> Self {
        self.gate = Some(gate);
        self
    }
    pub(crate) fn paged(mut self, size: usize) -> Self {
        self.page_size = size;
        self
    }
}

impl PluginHub for FakeHub {
    fn list(&self, query: &str, page: u32) -> Result<PluginPage, HubError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if !self.reachable {
            return Err(HubError::Unreachable("no hub in tests".into()));
        }
        let found: Vec<_> = self
            .items
            .iter()
            .map(|item| &item.summary)
            .filter(|item| item.name.contains(query))
            .collect();
        let skip = (page as usize - 1) * self.page_size;
        Ok(PluginPage {
            plugins: found
                .iter()
                .skip(skip)
                .take(self.page_size)
                .map(|item| (*item).clone())
                .collect(),
            page,
            pages: found.len().div_ceil(self.page_size).max(1) as u32,
        })
    }

    fn fetch(&self, item: &str, plugin_id: &str) -> Result<HubPackage, FetchError> {
        let item = self.items.iter().find(|it| it.summary.id == item);
        let item = item.expect("listed");
        assert_eq!(item.summary.plugin_id, plugin_id, "the id of the row");
        assert!(item.summary.certified, "only certified rows are shown");
        if let Some(gate) = &self.gate {
            gate.wait();
        }
        if let Some(error) = item.broken {
            return Err(error);
        }
        std::fs::create_dir_all(&self.home).unwrap();
        let bytes = archive(plugin_id, &item.manifest, &item.latest, item.min_tasty);
        HubPackage::unpack(&bytes, &self.home, plugin_id)
    }
}

/// 삭제 스레드가 끝나 `done`이 될 때까지 기다린다.
pub(crate) fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
}

pub(crate) fn wait_until_gone(dir: &Path) {
    wait_until("the unpacked folder is still there", || !dir.exists());
}

/// `folder` 폴더 하나에 매니페스트와 실행 파일이 든 tar.gz.
pub(crate) fn archive(folder: &str, id: &str, version: &str, min_tasty: Option<&str>) -> Vec<u8> {
    let min = min_tasty.map_or_else(String::new, |min| format!("min_tasty_version=\"{min}\"\n"));
    let manifest = format!(
        "manifest_version=1\nid=\"{id}\"\nname=\"{id}\"\nversion=\"{version}\"\napi_version=\"1\"\n\
         {min}[entry]\ntype=\"process\"\ncommand=\"unused\"\n"
    );
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let files = BTreeMap::from([
        ("tasty-plugin.toml", manifest),
        ("unused", format!("payload {version}")),
    ]);
    for (name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, format!("{folder}/{name}"), text.as_bytes())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

const ID: &str = "org.example.received";
/// hub가 인증해도 공식 목록에 없는 id.
const UNOFFICIAL: &str = "org.example.tool";

#[test]
fn a_received_archive_becomes_a_folder_that_goes_away_with_the_package() {
    let home = tempfile::tempdir().unwrap();
    let hub = FakeHub::new(home.path(), &[(ID, "1.2.0")]);
    let package = hub.fetch(&format!("item-{ID}"), ID).unwrap();
    assert_eq!((package.id(), package.version()), (ID, "1.2.0"));
    assert_eq!(package.other_tasty(), None);
    let dir = package.dir();
    assert!(dir.starts_with(home.path()));
    assert!(dir.join_local("unused").exists());
    drop(package);
    wait_until("the unpacked folder is still there", || {
        std::fs::read_dir(home.path()).unwrap().count() == 0
    });
}

#[test]
fn a_package_for_another_tasty_names_both_versions() {
    let home = tempfile::tempdir().unwrap();
    let hub = FakeHub::new(home.path(), &[(ID, "1.0.0")]).made_for(ID, "99.4.1");
    let package = hub.fetch(&format!("item-{ID}"), ID).unwrap();
    let fit = package.other_tasty().expect("made for another version");
    assert_eq!(fit, ("99.4".to_owned(), "1.0".to_owned()));
}

/// `major.minor`가 같으면 패치가 모자라도 묻지 않고 받아들인다. 다르면 계속한다고 했을 때만이다.
#[test]
fn only_another_major_minor_needs_consent() {
    let home = tempfile::tempdir().unwrap();
    for (min, asks) in [("1.0.1", false), ("1.1.0", true)] {
        let hub = FakeHub::new(home.path(), &[(ID, "1.0.0")]).made_for(ID, min);
        let package = hub.fetch(&format!("item-{ID}"), ID).unwrap();
        assert_eq!(package.other_tasty().is_some(), asks, "{min}");
        assert_eq!(package.any_tasty(false), !asks, "{min}");
        assert!(package.any_tasty(true), "{min}");
    }
}

/// 목록의 이름과 다른 플러그인이 든 파일이나 깨진 파일은 받지 않고, 푼 것도 남기지 않는다.
#[test]
fn a_wrong_or_broken_archive_leaves_nothing_behind() {
    let home = tempfile::tempdir().unwrap();
    for folder in [ID, "org.example.other"] {
        let other = archive(folder, "org.example.other", "1.0.0", None);
        let result = HubPackage::unpack(&other, home.path(), ID);
        assert_eq!(result.unwrap_err(), FetchError::Server, "{folder}");
    }
    let result = HubPackage::unpack(b"not an archive", home.path(), ID);
    assert_eq!(result.unwrap_err(), FetchError::Write);
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn every_page_is_read_in_order() {
    let home = tempfile::tempdir().unwrap();
    let ids = &OFFICIAL_PLUGIN_IDS[..5];
    let plugins: Vec<_> = ids.iter().map(|id| (*id, "1.0.0")).collect();
    let hub = FakeHub::new(home.path(), &plugins).paged(2);
    let found: Vec<_> = list_all(&hub)
        .unwrap()
        .into_iter()
        .map(|item| item.plugin_id)
        .collect();
    assert_eq!(found, ids);
    assert!(list_all(&FakeHub::default()).is_err());
}

/// 보일 것이 없는 쪽은 건너뛴다. 뒤로 갈 때는 앞쪽을 먼저 본다.
#[test]
fn a_page_without_certified_plugins_gives_way_to_the_nearest_one() {
    let home = tempfile::tempdir().unwrap();
    let ids = &OFFICIAL_PLUGIN_IDS[..5];
    let plugins: Vec<_> = ids.iter().map(|id| (*id, "1.0.0")).collect();
    // 한 쪽에 하나씩이고 1쪽과 4쪽만 인증됐다.
    let mut hub = FakeHub::new(home.path(), &plugins).paged(1);
    for n in [2, 3, 5] {
        hub = hub.uncertified(ids[n - 1]);
    }
    for (page, back, want) in [
        (1, false, 1),
        (2, false, 4),
        (3, true, 1),
        (4, false, 4),
        (5, false, 4),
    ] {
        let read = list_page(&hub, "", page, back).unwrap();
        assert_eq!((read.page, read.pages), (want as u32, 5), "from {page}");
        assert_eq!(read.plugins[0].plugin_id, ids[want - 1]);
    }
    let none = list_page(&hub, ids[4], 1, false).unwrap();
    assert!(none.plugins.is_empty());
}

/// hub가 인증했어도 Tasty가 아는 공식 id가 아니면 목록에 없고, 그런 것뿐인 쪽은 건너뛴다.
#[test]
fn a_certified_plugin_without_an_official_id_is_not_listed() {
    let home = tempfile::tempdir().unwrap();
    let official = OFFICIAL_PLUGIN_IDS[0];
    let plugins = [(UNOFFICIAL, "1.0.0"), (official, "1.0.0")];
    for size in [1, 2] {
        let hub = FakeHub::new(home.path(), &plugins).paged(size);
        let page = list_page(&hub, "", 1, false).unwrap();
        assert_eq!(page.page, if size == 1 { 2 } else { 1 });
        let ids: Vec<_> = page.plugins.iter().map(|it| &it.plugin_id).collect();
        assert_eq!(ids, [official]);
        assert_eq!(list_all(&hub).unwrap(), page.plugins);
    }
    let hub = FakeHub::new(home.path(), &plugins[..1]);
    assert!(list_page(&hub, "", 1, false).unwrap().plugins.is_empty());
    assert!(list_all(&hub).unwrap().is_empty());
}

/// 요청을 하나라도 보내면 답할 서버가 없어 `Unreachable`이 된다.
#[test]
fn a_plugin_without_an_official_id_is_refused_before_any_request() {
    let home = tempfile::tempdir().unwrap();
    let (hub, server) = served(Vec::new());
    assert!(server.join().unwrap().is_empty());
    let result = hub.fetch_into(home.path(), RECORDED.0, UNOFFICIAL);
    assert_eq!(result.unwrap_err(), FetchError::Server);
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

const PAGES: &str =
    include_str!("../../../../../crates/tasty-hub/tests/fixtures/plugin_list_pages.json");
const DETAIL: &str =
    include_str!("../../../../../crates/tasty-hub/tests/fixtures/plugin_detail.json");
/// 기록한 상세 응답의 항목과 플러그인.
const RECORDED: (&str, &str) = ("8g60sw64n0", "com.tasty.agent-stream");

/// 준비한 본문을 요청이 온 순서대로 돌려주는 로컬 서버를 읽는 [`OfficialHub`]. 받은 요청 줄을 함께 준다.
fn served(replies: Vec<Vec<u8>>) -> (OfficialHub, std::thread::JoinHandle<Vec<String>>) {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};
    use std::io::{BufRead as _, BufReader, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let answer = |body: Vec<u8>| {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&body));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\
                 Repr-Digest: sha-256=:{digest}:\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
            request
        };
        replies.into_iter().map(answer).collect()
    });
    let address = HubAddress::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    (OfficialHub(Client::new(address, "0.0.0")), server)
}

/// 기록한 목록에서 앞의 두 쪽을 모두 미인증으로 바꾼 것.
fn uncertified_pages() -> Vec<Vec<u8>> {
    let mut pages: Vec<serde_json::Value> = serde_json::from_str(PAGES).unwrap();
    for page in &mut pages[..2] {
        for item in page["items"].as_array_mut().unwrap() {
            item["certified"] = false.into();
        }
    }
    pages.iter().map(|page| page.to_string().into()).collect()
}

#[test]
fn recorded_pages_show_only_what_the_hub_certified() {
    let (hub, server) = served(uncertified_pages());
    let page = list_page(&hub, "", 1, false).unwrap();
    assert_eq!((page.page, page.pages), (3, 3));
    let ids: Vec<_> = page.plugins.iter().map(|it| &it.plugin_id).collect();
    assert_eq!(ids, ["com.tasty.markdown"]);
    assert_eq!(server.join().unwrap().len(), 3);

    let (hub, server) = served(uncertified_pages());
    assert_eq!(list_all(&hub).unwrap(), page.plugins);
    assert_eq!(server.join().unwrap().len(), 3);
}

/// 기록한 상세 응답에서 이 플랫폼의 파일을 `file`로 바꾼 것.
fn recorded_detail(file: &[u8]) -> serde_json::Value {
    use sha2::{Digest as _, Sha256};
    let mut detail: serde_json::Value = serde_json::from_str(DETAIL).unwrap();
    let files = detail["latestVersion"]["platformFiles"].as_array_mut();
    for record in files.unwrap() {
        if Some(record["target"].as_str().unwrap()) == current_target() {
            record["size"] = file.len().into();
            record["sha256"] = format!("{:x}", Sha256::digest(file)).into();
        }
    }
    detail
}

/// 파일이 올라가 있어도 미인증이면 요청하지 않고, 상세가 다른 플러그인의 것이면 받은 것을 쓰지 않는다.
#[test]
fn only_the_certified_plugin_of_the_row_becomes_a_package() {
    if current_target().is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let (item, id) = RECORDED;
    let file = archive(id, id, "0.2.26", None);
    let detail = recorded_detail(&file);

    let (hub, server) = served(vec![detail.to_string().into(), file.clone()]);
    let package = hub.fetch_into(home.path(), item, id).unwrap();
    assert_eq!((package.id(), package.version()), (id, "0.2.26"));
    let dir = package.dir();
    drop(package);
    wait_until_gone(&dir);
    assert_eq!(server.join().unwrap().len(), 2);

    let mut denied = detail.clone();
    denied["certified"] = false.into();
    let (hub, server) = served(vec![denied.to_string().into()]);
    let result = hub.fetch_into(home.path(), item, id);
    assert_eq!(result.unwrap_err(), FetchError::Server);
    assert_eq!(server.join().unwrap().len(), 1, "the file is not requested");

    let (hub, server) = served(vec![detail.to_string().into(), file]);
    let result = hub.fetch_into(home.path(), item, "com.tasty.claude");
    assert_eq!(result.unwrap_err(), FetchError::Server);
    server.join().unwrap();
    wait_until("something was left behind", || {
        std::fs::read_dir(home.path()).unwrap().count() == 0
    });
}

#[test]
fn every_hub_error_has_a_reason_on_screen() {
    let storage = std::io::Error::other("full");
    for (error, want) in [
        (HubError::Unreachable("x".into()), FetchError::Unreachable),
        (HubError::Timeout("x".into()), FetchError::Timeout),
        (HubError::Server("x".into()), FetchError::Server),
        (HubError::Unreadable("x".into()), FetchError::Server),
        (HubError::Mismatch, FetchError::Mismatch),
        (HubError::Storage(storage), FetchError::Write),
    ] {
        assert_eq!(FetchError::from(&error), want);
    }
}

#[test]
fn versions_compare_by_number() {
    assert!(newer("1.10.0", "1.9.9"));
    assert!(newer("1.1", "1.0.5"));
    assert!(!newer("1.0", "1.0.0"));
    assert!(!newer("1.0.0", "1.0.1"));
    assert!(newer("2.0.0-beta", "1.0.0"));
    assert!(newer("1.3.0", "1.2.0-rc.1"));
    assert!(newer("1.2.0", "1.2.0-rc.1"));
    assert!(!newer("1.2.0-rc.1", "1.2.0"));
    assert!(newer("1.2.0-rc.2", "1.2.0-rc.1"));
    assert!(!newer("1.2.0+build2", "1.2.0+build1"));
}
