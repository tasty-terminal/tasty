//! host가 실은 HTML을 host 전용 주소로 응답하는 규칙. Windows `NavigateToString`이 상한(2MB)을 넘는
//! 문서를 거절하면 같은 HTML을 이 주소로 한 번 다시 싣는다(docs/design/systems/webview.md
//! "Windows 큰 HTML 본문 — host 전용 주소").
//! 주소는 이름 해석이 되지 않는 예약 호스트를 쓰고, 그 호스트의 요청은 view의 리소스 처리기가 로컬에서
//! 응답한다. 처리기가 요청 정보(`Request`·`Uri`·`Method`·`ResourceContext`) 조회나 `SetResponse`에
//! 실패하면 응답을 설정하지 못한 채 반환한다(WebView2가 그 뒤에 하는 일은 확인하지 않았다). 이 모듈은 OS와
//! 무관한 판정과 본문 표만 갖는다.

use std::sync::Arc;

use tasty_html_script::top_level::{StartKind, same_target};

/// host 전용 주소의 호스트 접미사. `.invalid`는 이름 해석이 실패하도록 예약된 최상위 이름이다.
pub(super) const RESERVED_HOST_SUFFIX: &str = ".tasty-host-document.invalid";

/// 예약 호스트 요청을 모든 출처·요청 종류에서 받는 리소스 필터. 포트·경로가 붙어도 걸린다. 걸린 요청이
/// 예약 호스트인지는 `is_reserved`가 다시 판정한다(필터의 `*`는 더 넓게 걸린다).
pub(super) const RESERVED_FILTERS: [&str; 2] = [
    "http://*.tasty-host-document.invalid*",
    "https://*.tasty-host-document.invalid*",
];

/// host가 다시 싣기 요청에 다는 머리글. 값은 그 로드 번호다(WebView2 `Navigate`는 탐색 ID를 돌려주지 않아
/// 호출과 그 `NavigationStarting`을 이을 다른 수단이 없다). 페이지에는 새 탐색 요청에 이 머리글을 다는
/// 입력이 없다. 그러나 WebView2는 리다이렉트·다시 읽기·이력 이동에서 앞 요청의 머리글을 다시 보내고, 로드
/// 번호는 문서 주소에도 드러난다. 그래서 판정은 머리글이 있는지가 아니라 그 번호가 지금 호스트 로드 번호와
/// 같은지다(`sent_for_current_load`).
pub(super) const HOST_LOAD_HEADER: &str = "X-Tasty-Host-Load";

/// 로드 `load`의 다시 싣기 요청에 다는 머리글 줄(`CreateWebResourceRequest`의 headers).
pub(super) fn host_load_header(load: u64) -> String {
    format!("{HOST_LOAD_HEADER}: {load}")
}

/// 시작 요청의 `HOST_LOAD_HEADER` 조회 결과. 머리글이 없는 것과 조회가 실패한 것을 가른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostLoadHeader {
    /// 머리글이 없다(WebView2 `Contains`가 거짓). 페이지가 시작한 탐색이다.
    Absent,
    /// 머리글의 로드 번호.
    Load(u64),
    /// 머리글을 읽지 못했다(`RequestHeaders`·`Contains`·`GetHeader` 오류, 번호가 아닌 값).
    Unreadable,
}

/// `HOST_LOAD_HEADER` 값을 로드 번호로 읽는다. 읽지 못하면 None이다(시작 처리기는 `Unreadable`로 본다).
pub(super) fn parse_host_load(value: &str) -> Option<u64> {
    value.trim().parse().ok()
}

/// 호스트가 `load_url`로 이 주소를 보낼지. 예약 주소는 다시 싣기(머리글을 단 요청)만 여는 주소라
/// `load_url`로는 보내지 않는다. 판정은 시작 처리기와 같은 `is_reserved`다(URL 파서로 해석한 호스트).
/// 그래서 주소만 같은 페이지 탐색이 호스트 요청으로 읽힐 구간(바탕 포커스 장벽을 기다리는 `Navigate`)이
/// 생기지 않는다.
pub(super) fn host_may_load_url(url: &str) -> bool {
    !is_reserved(url)
}

/// `load_url`의 첫 판정. 예약 주소면 탐색을 보내지 않고 그 로드를 거절된 로드로 끝내며(Failed, 자기
/// 세대) true를 돌려준다. 호출자는 지목을 세우지 않고 돌아간다.
pub(super) fn refuse_load_url(
    url: &str,
    nav_state: &std::cell::Cell<super::NavState>,
    chrome_generation: &std::cell::Cell<Option<u64>>,
    load: u64,
) -> bool {
    if host_may_load_url(url) {
        return false;
    }
    super::load_generation::end_rejected_load(nav_state, chrome_generation, load, load);
    true
}

/// 호스트의 새 로드·이동 요청은 앞 요청을 대신한다. 앞 요청이 세운 원격 허용 지목(`Designation::Next`)과
/// 호스트 Reload 기록을 지운다. 지목을 세우는 요청(허용한 `load_url`, 이력이 있는 이력 이동, `reload`)은
/// 이 뒤에 자기 지목을 세운다. 세우지 않는 요청(거절한 `load_url`, 이력이 없는 이력 이동, `load_html`)
/// 뒤에는 지목이 남지 않는다.
pub(super) fn replace_host_request(
    documents: &mut HostDocuments,
    top_level: &mut tasty_html_script::top_level::TopLevelAdmission,
) {
    documents.host_reload(false);
    top_level.drop_next();
}

/// 시작 전에 취소한 예약 주소 탐색이 지금 호스트 로드가 보낸 것인지. `header`는 그 시작 요청의
/// `HOST_LOAD_HEADER` 값, `latest`는 지금 호스트 로드 번호다. WebView2는 다시 읽기·이력 이동·리다이렉트에서
/// 앞 요청의 머리글을 다시 보내므로, 머리글이 있는 것만으로는 지금 로드가 보낸 탐색이 아니다. 번호가 지금
/// 로드와 같을 때만이다. 머리글 조회가 실패했으면(`Unreadable`) 그 로드의 다시 싣기를 보냈고 아직 시작하지
/// 않았으며 취소한 시작이 그 다시 싣기의 주소일 때(`awaiting_retry`, `HostDocuments::awaiting_start`)만 그
/// 시작으로 본다. 그 시작을 받지 않으므로 로드가 기다리는 탐색을 잃은 것이다. 보이는 문서 주소의 Reload처럼
/// 다른 주소의 시작은 기다리는 로드를 끝내지 않는다. 머리글이 없는 시작(페이지 탐색)은 지금 로드가 보낸 것이 아니다.
pub(super) fn sent_for_current_load(
    header: HostLoadHeader,
    latest: u64,
    awaiting_retry: bool,
) -> bool {
    match header {
        HostLoadHeader::Load(load) => load == latest,
        HostLoadHeader::Unreadable => awaiting_retry,
        HostLoadHeader::Absent => false,
    }
}

/// Win32 `NavigateToString`이 받는 문자열의 최대 크기(UTF-16 바이트).
const NAVIGATE_TO_STRING_MAX_BYTES: usize = 2 * 1024 * 1024;

/// `E_INVALIDARG`. 상한을 넘는 문서에서 관측한 거절 코드다(0x80070057).
const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;

/// view 인스턴스 `view`가 `surface`에서 `load`번째로 실은 문서의 주소. 같은 view의 문서는 출처가 같다.
pub(super) fn host_document_url(surface: u32, view: u64, load: u64) -> String {
    format!("http://v{surface}-{view}{RESERVED_HOST_SUFFIX}/{load}")
}

/// 주소의 호스트가 예약 호스트인지. scheme은 http·https 모두 본다(로컬 종결 대상을 넓게 잡는다).
/// URL 파서(WHATWG)가 해석하면 해석한 호스트만 본다. WebView2가 시작 URI를 정규화하듯 백분율 부호화한 점·
/// 대문자·끝 점은 해석 뒤 같은 호스트이고, 역슬래시는 경로 구분자라 그 뒤는 호스트가 아니다. 해석에 실패한
/// 주소는 원문의 호스트 후보(`raw_host`)만 백분율 부호를 풀고 소문자로 바꿔 본다(경로·질의는 보지 않는다).
pub(super) fn is_reserved(uri: &str) -> bool {
    match url::Url::parse(uri) {
        Ok(parsed) => {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some_and(reserved_host)
        }
        Err(_) => raw_host(uri).is_some_and(|host| reserved_host(&percent_decoded_lower(host))),
    }
}

fn reserved_host(host: &str) -> bool {
    host.trim_end_matches('.')
        .to_ascii_lowercase()
        .ends_with(RESERVED_HOST_SUFFIX)
}

/// 백분율 부호(`%XX`)를 바이트로 풀고 ASCII 소문자로 바꾼 원문. 풀 수 없는 부호는 그대로 둔다.
fn percent_decoded_lower(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        let pair = bytes
            .get(i + 1)
            .copied()
            .and_then(hex)
            .zip(bytes.get(i + 2).copied().and_then(hex));
        match (bytes[i], pair) {
            (b'%', Some((hi, lo))) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_ascii_lowercase()
}

/// URL 파서가 해석하지 못한 http(s) 주소의 호스트 후보. scheme(대소문자 무시) 뒤의 `/`·`\`를 건너뛴 뒤 첫
/// `/`·`?`·`#`·`\` 앞을 authority로 보고, 그 마지막 `@` 뒤에서 첫 `:` 앞이다. http(s)가 아니면 None이다.
fn raw_host(uri: &str) -> Option<&str> {
    let (scheme, rest) = uri.trim().split_once(':')?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    Some(host.split(':').next().unwrap_or_default())
}

/// 거절된 `NavigateToString`을 host 전용 주소로 다시 실을지. 상한을 넘는 문서의 `E_INVALIDARG`이고,
/// 그 로드가 지금 로드이며, view가 이 경로를 허용할 때만이다. 다른 거절은 실패로 끝난다.
pub(super) fn retry_via_host_document(
    code: i32,
    html: &str,
    latest: u64,
    rejected: u64,
    allowed: bool,
) -> bool {
    allowed
        && latest == rejected
        && code == E_INVALIDARG
        && html.encode_utf16().count() * 2 > NAVIGATE_TO_STRING_MAX_BYTES
}

/// 다시 싣기를 준비할 만큼 큰 문서인지. UTF-16 바이트는 UTF-8 길이의 두 배를 넘지 않으므로, 이 값이
/// 거짓이면 `retry_via_host_document`도 거짓이다. 작은 문서마다 본문을 복사하지 않으려는 거름이다.
pub(super) fn may_exceed_limit(html: &str) -> bool {
    html.len() * 2 > NAVIGATE_TO_STRING_MAX_BYTES
}

/// 표의 문서 하나. `shown`은 이 view에 commit된(지금 또는 마지막으로 보인) 문서다.
struct Entry {
    load: u64,
    url: String,
    body: Arc<str>,
    /// 이 문서를 연 main 탐색의 `NavigationId`. 시작 전에는 None, ID를 모르면 Some(None).
    /// 보낸 문서는 시작한 탐색 하나에만 묶인다. 같은 주소의 다른 탐색은 호스트가 보낸 것이 아니다.
    nav: Option<Option<u64>>,
    shown: bool,
}

/// 진행 중인 main 탐색.
struct Main {
    nav: Option<u64>,
    /// 예약 주소 탐색이면 표의 그 문서 주소, 아니면 None.
    url: Option<String>,
    /// 이 탐색의 문서 요청에 본문을 실은 응답을 넘겼다(`served`, `SetResponse` 성공 뒤).
    served: bool,
}

/// view 하나의 host 전용 문서 표. 보낼 문서와 마지막으로 commit된 문서만 갖는다.
#[derive(Default)]
pub(super) struct HostDocuments {
    entries: Vec<Entry>,
    main: Option<Main>,
    /// 시작 전에 취소한 탐색. 그 완료는 chrome 상태를 바꾸지 않는다.
    cancelled: Option<u64>,
    /// 호스트 `reload()`가 보낸 Reload가 아직 시작하지 않았다.
    host_reload: bool,
}

/// 탐색 시작에 대한 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StartDecision {
    /// 예약 주소가 아니다. 표는 관여하지 않는다.
    NotReserved,
    /// 호스트가 보낸 다시 싣기다. 사용자 탐색이 아니다(WebView2는 API `Navigate`도 사용자 시작으로 본다).
    HostLoad,
    /// commit된 문서의 다시 읽기(WebView2가 Reload로 보고한 탐색).
    Reload,
    /// 위 둘이 아닌 예약 주소 탐색이다(표에 없는 주소, 페이지가 스스로 연 주소, 리다이렉트, 이력 이동).
    /// 시작 전에 취소한다.
    Cancel,
}

impl HostDocuments {
    /// 다시 싣기 직전에 그 로드의 본문을 넣는다.
    pub(super) fn sent(&mut self, load: u64, url: String, body: Arc<str>) {
        self.entries.retain(|e| e.load != load);
        self.entries.push(Entry {
            load,
            url,
            body,
            nav: None,
            shown: false,
        });
    }

    /// 로드 `load`의 다시 싣기를 보냈고 그 시작이 아직 어느 탐색에도 묶이지 않았으며, `uri`가 그 다시 싣기의
    /// 주소인지.
    pub(super) fn awaiting_start(&self, load: u64, uri: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.load == load && !e.shown && e.nav.is_none() && same_target(&e.url, uri))
    }

    /// 호스트 `reload()`가 Reload를 보냈는지(true) 또는 다른 호스트 요청이 그것을 대신했는지(false).
    pub(super) fn host_reload(&mut self, sent: bool) {
        self.host_reload = sent;
    }

    /// 시작 전에 취소한 Reload가 호스트 `reload()`가 보낸 것인지. 기록은 한 번만 쓴다.
    pub(super) fn take_host_reload(&mut self) -> bool {
        std::mem::take(&mut self.host_reload)
    }

    /// 시작 전에 취소한 탐색이 호스트 `reload()`의 Reload일 수 있는지(지목 판정용). 참이면 기록을 꺼낸다.
    /// `kind`는 `NavigationKind` 조회 결과, `redirect`는 `IsRedirected` 조회 결과이고 둘 다 조회 실패는
    /// None이다. 가릴 수 없는 취소가 지목을 남기지 않게 하는 쪽으로 읽는다. 종류를 읽지 못한 취소는
    /// 리다이렉트 여부와 관계없이 그 Reload일 수 있다. Reload는 리다이렉트가 아니거나 리다이렉트 조회가
    /// 실패했을 때 그렇다. 종류를 읽은 Reload 아닌 취소는 아니다. 본문·세대 판정은 종류 조회 실패를
    /// `Other`로, 리다이렉트 조회 실패를 리다이렉트로 본다(`navigation_started`).
    pub(super) fn take_cancelled_host_reload(
        &mut self,
        kind: Option<StartKind>,
        redirect: Option<bool>,
    ) -> bool {
        let maybe_host_reload = match kind {
            None => true,
            Some(StartKind::Reload) => redirect != Some(true),
            Some(_) => false,
        };
        maybe_host_reload && self.take_host_reload()
    }

    /// 다시 싣기 `Navigate`가 바로 거절됐다. 시작 신호가 오지 않으므로 여기서 지운다.
    pub(super) fn rejected(&mut self, load: u64) {
        self.entries.retain(|e| e.load != load || e.shown);
    }

    /// 시작 전에 취소한 탐색을 기록한다. ID를 모르면 기록하지 않는다.
    pub(super) fn cancelled(&mut self, nav: Option<u64>) {
        if nav.is_some() {
            self.cancelled = nav;
        }
    }

    /// 이 완료가 시작 전에 취소한 탐색의 것인지. 맞으면 기록을 지운다.
    pub(super) fn take_cancelled(&mut self, nav: Option<u64>) -> bool {
        if nav.is_some() && self.cancelled == nav {
            self.cancelled = None;
            return true;
        }
        false
    }

    /// main frame `NavigationStarting`. 새 탐색은 앞 탐색을 대신한다. `kind`는 WebView2가 보고한 탐색
    /// 종류(모르면 `Other`), `redirected`는 리다이렉트 hop인지(조회 실패는 리다이렉트), `header`는 시작
    /// 요청의 `HOST_LOAD_HEADER` 조회 결과다(없음과 조회 실패를 가른다).
    ///
    /// 예약 주소는 둘만 받는다. 호스트가 보낸 다시 싣기(보낸 문서의 주소와 로드 번호 머리글이 맞고, 그 문서가
    /// 아직 어느 탐색에도 묶이지 않은 리다이렉트가 아닌 새 탐색. 그 탐색 ID에 묶는다)와 commit된 문서의
    /// Reload다. 머리글이 없는 새 탐색(페이지가 스스로 시작한 탐색)은 보낸 문서의 주소라도 받지 않는다.
    /// 예외는 commit된 문서의 탐색 ID 있는 Reload다. 머리글이 정상적으로 없어도(`Absent`) 받고, 머리글
    /// 조회가 실패하면(`Unreadable`) 받지 않는다. 탐색 ID를
    /// 읽지 못한 시작은 다시 싣기든 Reload든 묶을 수 없어 받지 않는다. 받지 않은(`Cancel`) 시작은 지금 main 탐색의 기록을 바꾸지
    /// 않는다. 호출자가 그 탐색을 시작 전에 취소한다.
    pub(super) fn navigation_started(
        &mut self,
        uri: &str,
        nav: Option<u64>,
        kind: StartKind,
        redirected: bool,
        header: HostLoadHeader,
    ) -> StartDecision {
        // 시작한 Reload는 호스트 `reload()`가 보낸 Reload의 기록을 소비한다. 취소한 Reload의 기록은 호출자가
        // `take_host_reload`로 꺼낸다.
        let reload_start = kind == StartKind::Reload && !redirected;
        if !is_reserved(uri) {
            self.main = Some(Main {
                nav,
                url: None,
                served: false,
            });
            if reload_start {
                self.host_reload = false;
            }
            return StartDecision::NotReserved;
        }
        let found = match (redirected, kind) {
            (false, StartKind::Other) if nav.is_some() => self
                .entries
                .iter_mut()
                .find(|e| {
                    header == HostLoadHeader::Load(e.load)
                        && !e.shown
                        && e.nav.is_none()
                        && same_target(&e.url, uri)
                })
                .map(|entry| {
                    entry.nav = Some(nav);
                    (entry.url.clone(), StartDecision::HostLoad)
                }),
            // 머리글 조회가 실패한 Reload는 받지 않는다(조회 실패에는 본문을 주지 않는다).
            (false, StartKind::Reload) if nav.is_some() && header != HostLoadHeader::Unreadable => {
                self.entries
                    .iter()
                    .find(|e| e.shown && same_target(&e.url, uri))
                    .map(|entry| (entry.url.clone(), StartDecision::Reload))
            }
            _ => None,
        };
        // 취소한 탐색은 시작하지 않으므로, 이미 받은 main 탐색의 기록을 그대로 둔다.
        let Some((url, decision)) = found else {
            return StartDecision::Cancel;
        };
        if reload_start {
            self.host_reload = false;
        }
        self.main = Some(Main {
            nav,
            url: Some(url),
            served: false,
        });
        decision
    }

    /// 예약 호스트 리소스 요청에 보낼 본문. None이면 404다. 지금 main 탐색의 문서 요청이고
    /// 같은 주소의 subframe 탐색이 없을 때만 본문을 준다. 본문을 꺼낸 것만으로는 보냈다고 보지 않는다.
    /// 호출자는 그 본문을 실은 응답을 실제로 넘긴 뒤에 `served`를 부른다.
    pub(super) fn respond(
        &mut self,
        uri: &str,
        is_get: bool,
        is_document: bool,
        subframe_pending: bool,
    ) -> Option<Arc<str>> {
        if !is_get || !is_document || subframe_pending {
            return None;
        }
        let main = self.main.as_mut()?;
        let url = main.url.as_deref()?;
        if !same_target(url, uri) {
            return None;
        }
        Some(self.entries.iter().find(|e| e.url == url)?.body.clone())
    }

    /// `respond`가 준 본문을 실은 응답을 넘겼다(`SetResponse` 성공). 응답을 만들지 못해 404를 보냈거나
    /// 넘기지 못한 탐색은 성공으로 끝나도 실패로 보고, 보이던 문서를 지우지 않는다.
    pub(super) fn served(&mut self) {
        if let Some(main) = self.main.as_mut() {
            main.served = true;
        }
    }

    /// main frame commit(`ContentLoading`). 본문을 보낸 그 탐색이 오류 페이지가 아닌 문서로 commit하면
    /// 그 문서를 commit된 문서로 두고 지난 문서를 지운다. 예약 주소가 아닌 문서가 commit하면 지난
    /// host 문서를 지운다.
    pub(super) fn committed(&mut self, nav: Option<u64>, is_error_page: bool) {
        let Some(main) = self.main.as_ref().filter(|m| same_nav(m.nav, nav)) else {
            return;
        };
        if is_error_page {
            return;
        }
        match main.url.clone() {
            Some(url) if main.served => self.show(&url),
            Some(_) => {}
            None => self.entries.retain(|e| !e.shown),
        }
    }

    fn show(&mut self, url: &str) {
        let Some(load) = self.entries.iter().find(|e| e.url == url).map(|e| e.load) else {
            return;
        };
        // 앞 로드와 다른 commit 문서는 지운다. 뒤에 보낸 로드는 아직 나가는 중이라 남긴다.
        self.entries
            .retain(|e| e.load >= load && (e.load == load || !e.shown));
        for e in &mut self.entries {
            if e.load == load {
                e.shown = true;
            }
        }
    }

    /// main frame `NavigationCompleted`. 실패했거나 본문을 보내지 않은 탐색이 연 보낸 문서는 지운다
    /// (commit된 문서는 남는다). 지금 예약 주소 탐색인데 본문을 로컬로 보내지 못했으면 true다.
    /// 그 완료는 성공으로 와도 chrome을 실패로 끝내야 한다.
    pub(super) fn navigation_completed(&mut self, nav: Option<u64>, success: bool) -> bool {
        let current = self.main.as_ref().is_some_and(|m| same_nav(m.nav, nav));
        if !current {
            // 대신된 앞 탐색의 늦은 종료. 그 탐색이 연, commit하지 않은 보낸 문서만 지운다.
            if nav.is_some() {
                self.entries.retain(|e| e.shown || e.nav != Some(nav));
            }
            return false;
        }
        let Some(main) = self.main.take() else {
            return false;
        };
        let Some(url) = main.url else {
            if success {
                self.entries.retain(|e| !e.shown);
            }
            return false;
        };
        if success && main.served {
            // commit 신호를 받지 못한 성공(ContentLoading 누락)도 commit으로 본다.
            self.show(&url);
        } else {
            self.entries.retain(|e| e.url != url || e.shown);
        }
        !main.served
    }

    /// 렌더 process가 끝났다. commit하지 않은 문서는 버리고 commit된 문서만 남긴다.
    pub(super) fn renderer_ended(&mut self) {
        self.entries.retain(|e| e.shown);
        self.main = None;
    }

    /// browser process가 끝났다. 이 view는 다시 만들어야 하므로 표를 비운다.
    pub(super) fn browser_ended(&mut self) {
        self.entries.clear();
        self.main = None;
    }

    #[cfg(test)]
    fn loads(&self) -> Vec<(u64, bool)> {
        self.entries.iter().map(|e| (e.load, e.shown)).collect()
    }
}

/// 두 `NavigationId`가 같은 탐색인지. 한쪽을 모르면 어느 탐색과도 같다고 보지 않는다. ID를 읽지 못한
/// commit·완료가 지금 main 탐색의 기록·본문·취소 기록을 바꾸지 않게 하는 닫힌 쪽이다
/// (`load_generation::chrome_state_after_end`와 같다).
fn same_nav(a: Option<u64>, b: Option<u64>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests;
