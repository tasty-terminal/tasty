//! 로그인 한 번: 브라우저의 답을 기다리고, 토큰을 받고, 성립시킨다.

use std::fmt;
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tasty_account_hub::{
    AppClient, CancelHandle, DesktopLogin, DeviceName, InvalidInput, LoginError, LoginGrant,
    PendingPage, RefreshToken, SetupError, Uuid,
};
use zeroize::Zeroizing;

use crate::account::{Account, Login, Shared, lock, spawn};
use crate::describe;
use crate::local::{Local, LoginMark};

/// 앱이 로그인 한 번에 쓰는 시간. 라이브러리의 상한(10분)보다 먼저 끝낸다.
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(5 * 60);

/// [`Account::sign_in`]에 주는 것.
#[derive(Debug, Clone)]
pub struct SignInOptions {
    pub pages: Pages,
    /// 이 계정으로 승인했을 때만 로그인한다. 다른 계정이면 받은 토큰을 폐기하고
    /// [`SignInFailure::OtherAccount`]로 끝낸다.
    pub account: Option<Uuid>,
    /// 보통 [`SIGN_IN_LIMIT`]이다.
    pub limit: Duration,
}

/// 로그인을 마친 브라우저에 보일 HTML 문서. 인라인 스타일만 쓸 수 있다.
#[derive(Debug, Clone)]
pub struct Pages {
    pub done: String,
    pub denied: String,
    pub failed: String,
}

/// 앱이 로그인을 그만둔 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    /// 사용자가 취소를 눌렀다.
    User,
    /// 시간이 지났다.
    Timeout,
    /// 설정 창을 닫았다.
    Closed,
    /// 다시 로그인을 눌러 새 시도가 시작됐다.
    Replaced,
}

/// 로그인하지 못한 까닭. 자세한 것은 로그에 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFailure {
    Canceled(CancelReason),
    /// 사용자가 Hub의 승인 화면에서 거절했다.
    Denied,
    /// 브라우저의 답을 받을 포트를 열지 못했다. 열 주소가 없다.
    Port,
    /// 정해 둔 계정과 다른 계정으로 승인했다.
    OtherAccount,
    Failed,
}

/// 브라우저에서 열 주소. 로그에 남지 않게 `Debug`가 내용을 가린다.
pub struct AuthorizeUrl(Zeroizing<String>);

impl AuthorizeUrl {
    /// 주소. 브라우저를 열거나 사용자가 복사할 때만 쓴다.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AuthorizeUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthorizeUrl([redacted])")
    }
}

type Done = Box<dyn FnOnce(Result<Login, SignInFailure>) + Send>;
/// 이름 붙인 스레드를 띄우는 함수.
type Spawn = fn(&str, Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// 진행 중인 로그인. 버려도 계속된다.
#[derive(Clone)]
pub struct SignIn(Arc<Inner>);

struct Inner {
    local: Local,
    mark: LoginMark,
    url: AuthorizeUrl,
    port: CancelHandle,
    /// 끝나면 비운다. 먼저 꺼낸 쪽이 이유를 정하고, 그 뒤의 이유는 버린다.
    done: Mutex<Option<Done>>,
    /// 정해진 실패. `done`을 쥔 채 정한다.
    failure: OnceLock<SignInFailure>,
}

impl SignIn {
    pub fn url(&self) -> &AuthorizeUrl {
        &self.0.url
    }

    /// 성립하면 그 로그인의 표식이 된다.
    pub fn mark(&self) -> LoginMark {
        self.0.mark
    }

    /// 로그인을 그만둔다. 기다리지 않는다. 제때였으면 그 자리에서 `done`에 까닭을 주고 참을 돌려준다. 이미 성립했거나
    /// 끝났으면 거짓이고 바뀌는 것이 없다.
    ///
    /// 토큰을 받는 중이었으면 뒤에서 받은 토큰을 폐기한다.
    pub fn cancel(&self, reason: CancelReason) -> bool {
        let mut done = lock(&self.0.done);
        if done.is_none() {
            return false;
        }
        self.0.port.cancel();
        // 거짓이면 이미 성립했다. 결과는 로그인 스레드가 준다.
        if !self.0.local.cancel_attempt(self.0.mark) {
            return false;
        }
        let taken = done.take();
        let failure = SignInFailure::Canceled(reason);
        self.settle(failure);
        drop(done);
        if let Some(done) = taken {
            done(Err(failure));
        }
        true
    }

    /// 먼저 정해진 실패를 남긴다.
    fn settle(&self, failure: SignInFailure) -> SignInFailure {
        *self.0.failure.get_or_init(|| failure)
    }

    fn is_over(&self) -> bool {
        lock(&self.0.done).is_none()
    }

    /// 성립했다. 이 뒤의 취소는 듣지 않는다.
    fn succeed(&self, login: Login) {
        let taken = lock(&self.0.done).take();
        if let Some(done) = taken {
            done(Ok(login));
        }
    }

    /// 실패로 끝낸다. 취소가 먼저 끝냈으면 그 까닭이 남는다. 정해진 까닭을 준다.
    fn fail(&self, failure: SignInFailure) -> SignInFailure {
        let mut done = lock(&self.0.done);
        self.0.local.cancel_attempt(self.0.mark);
        let taken = done.take();
        let failure = self.settle(failure);
        drop(done);
        if let Some(done) = taken {
            done(Err(failure));
        }
        failure
    }
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("mark", &self.0.mark)
            .field("url", &self.0.url)
            .finish_non_exhaustive()
    }
}

impl Account {
    /// 로그인을 시작한다. 앞선 시도가 있으면 [`CancelReason::Replaced`]로 끝낸다. 앞 시도가 막 성립했으면 그 로그인은
    /// 남고 앞 시도의 `done`이 그것을 준다. 그 뒤에 새 시도까지 성립하면 새 로그인으로 바뀌고 앞 로그인의 연결은 Hub에서
    /// 끊는다.
    ///
    /// 127.0.0.1의 임의 포트를 열고 바로 돌아온다. 부른 쪽은 [`SignIn::url`]을 브라우저에서 연다. 결과는 `done`에 한 번
    /// 준다. 오류를 돌려줬으면 `done`을 부르지 않는다. 여러 스레드에서 함께 부르지 않는다.
    ///
    /// Hub에 보일 기기 이름은 [`Local::device_name`]의 것이다. 규칙에 맞지 않으면 보내지 않는다.
    pub fn sign_in(
        &self,
        options: SignInOptions,
        done: impl FnOnce(Result<Login, SignInFailure>) + Send + 'static,
    ) -> Result<SignIn, SignInFailure> {
        self.sign_in_with(options, Box::new(done), spawn)
    }

    fn sign_in_with(
        &self,
        options: SignInOptions,
        done: Done,
        spawn: Spawn,
    ) -> Result<SignIn, SignInFailure> {
        let shared = &self.shared;
        let former = lock(&shared.attempt).take();
        if let Some(former) = former {
            former.cancel(CancelReason::Replaced);
        }
        let mark = shared.local.begin_attempt().map_err(|error| {
            tracing::error!("could not start a Tasty Hub login: {error}");
            SignInFailure::Failed
        })?;
        let port = DesktopLogin::start(&shared.hub).map_err(|error| {
            shared.local.cancel_attempt(mark);
            setup_failure(&error)
        })?;
        let sign_in = SignIn(Arc::new(Inner {
            local: shared.local.clone(),
            mark,
            url: AuthorizeUrl(Zeroizing::new(port.authorize_url().to_owned())),
            port: port.cancel_handle(),
            done: Mutex::new(Some(done)),
            failure: OnceLock::new(),
        }));
        let not_started = |error| {
            tracing::error!("could not start a Tasty Hub login: {error}");
            shared.local.cancel_attempt(mark);
            SignInFailure::Failed
        };
        // 시간을 잴 수 없으면 시작하지 않는다. 앱이 정한 시간에 끝나지 않는다.
        let running = watch_limit(&sign_in, options.limit, spawn).map_err(not_started)?;
        let run = Run {
            shared: shared.clone(),
            sign_in: sign_in.clone(),
            options,
        };
        let run = move || {
            run.run(port);
            // 여기서 시간 재기도 끝난다.
            drop(running);
        };
        spawn("hub-sign-in", Box::new(run)).map_err(not_started)?;
        *lock(&shared.attempt) = Some(sign_in.clone());
        Ok(sign_in)
    }
}

/// 시간이 지나면 취소하는 스레드를 띄운다. 돌려준 것을 버리면 끝난다.
fn watch_limit(sign_in: &SignIn, limit: Duration, spawn: Spawn) -> io::Result<mpsc::Sender<()>> {
    let (running, ended) = mpsc::channel::<()>();
    let sign_in = sign_in.clone();
    let watch = move || {
        if ended.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            sign_in.cancel(CancelReason::Timeout);
        }
    };
    spawn("hub-sign-in-limit", Box::new(watch))?;
    Ok(running)
}

fn setup_failure(error: &SetupError) -> SignInFailure {
    tracing::error!("could not start a Tasty Hub login: {error}");
    match error {
        SetupError::Listen(_) => SignInFailure::Port,
        _ => SignInFailure::Failed,
    }
}

/// 토큰을 받은 뒤의 실패. 받은 토큰은 쓰지 않고 폐기한다.
struct Stopped {
    failure: SignInFailure,
    token: Option<RefreshToken>,
}

impl Stopped {
    fn before_tokens(reason: &str) -> Self {
        tracing::warn!("the Tasty Hub login failed: {reason}");
        Self {
            failure: SignInFailure::Failed,
            token: None,
        }
    }
}

/// `hub-sign-in` 스레드의 일.
struct Run {
    shared: Arc<Shared>,
    sign_in: SignIn,
    options: SignInOptions,
}

impl Run {
    fn run(self, port: DesktopLogin) {
        let Some((grant, page)) = self.wait(port) else {
            return;
        };
        match self.complete(grant) {
            Ok((login, replaced)) => {
                self.sign_in.succeed(login);
                page.send(&self.options.pages.done);
                if let Some(replaced) = replaced {
                    replaced.end_replaced();
                }
            }
            Err(stopped) => {
                self.sign_in.fail(stopped.failure);
                page.send(&self.options.pages.failed);
                if let Some(token) = stopped.token {
                    self.revoke(&token);
                }
            }
        }
    }

    fn wait(&self, port: DesktopLogin) -> Option<(LoginGrant, PendingPage)> {
        match port.wait() {
            Ok(approved) => return Some(approved),
            Err(LoginError::Refused { refusal, page }) => {
                page.send(self.refuse(refusal.is_access_denied()));
            }
            Err(LoginError::TimedOut) => {
                self.sign_in.cancel(CancelReason::Timeout);
            }
            // 취소한 쪽이 이미 까닭을 줬으면 여기서는 바뀌는 것이 없다.
            Err(error) => {
                if !self.sign_in.is_over() {
                    tracing::warn!("the Tasty Hub login failed: {error}");
                }
                self.sign_in.fail(SignInFailure::Failed);
            }
        }
        None
    }

    /// Hub가 거절했다. 브라우저에 보일 페이지를 준다. 그사이 취소가 먼저 끝냈으면 앱과 같게 실패 페이지다.
    fn refuse(&self, denied: bool) -> &str {
        let failure = if denied {
            SignInFailure::Denied
        } else {
            tracing::warn!("the Tasty Hub refused the login request");
            SignInFailure::Failed
        };
        let pages = &self.options.pages;
        match self.sign_in.fail(failure) {
            SignInFailure::Denied => &pages.denied,
            _ => &pages.failed,
        }
    }

    fn complete(&self, grant: LoginGrant) -> Result<(Login, Option<Login>), Stopped> {
        if self.sign_in.is_over() {
            return Err(Stopped {
                failure: SignInFailure::Failed,
                token: None,
            });
        }
        // 기록을 쓸 수 없으면 어차피 성립하지 않으므로 토큰을 받지 않는다.
        let name = match self.shared.local.device_name().wait() {
            Ok(Ok(name)) => name,
            Ok(Err(problem)) => return Err(Stopped::before_tokens(&problem.to_string())),
            Err(stopped) => return Err(Stopped::before_tokens(&stopped.to_string())),
        };
        let name = name.and_then(|name| parse_device_name(&name).ok().flatten());
        let client = self.shared.client();
        let client = client.map_err(|error| Stopped::before_tokens(&error.to_string()))?;
        let tokens = client.exchange_code(&grant, name.as_ref());
        let tokens = tokens.map_err(|error| Stopped::before_tokens(&describe::token(&error)))?;
        let stopped = |failure| Stopped {
            failure,
            token: Some(tokens.refresh_token.clone()),
        };
        if self
            .options
            .account
            .is_some_and(|id| id != tokens.account_id)
        {
            return Err(stopped(SignInFailure::OtherAccount));
        }
        let login = self.shared.establish(self.sign_in.mark(), &tokens);
        login.map_err(|reason| {
            tracing::warn!("the Tasty Hub login was not kept: {reason}");
            stopped(SignInFailure::Failed)
        })
    }

    fn revoke(&self, token: &RefreshToken) {
        let result = self.shared.client().map(|client| {
            client
                .revoke(AppClient::Desktop, token.expose())
                .map_err(|error| describe::token(&error))
        });
        match result {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => {
                tracing::warn!("could not give back the tokens of an unused login: {reason}");
            }
            Err(error) => {
                tracing::warn!("could not give back the tokens of an unused login: {error}");
            }
        }
    }
}

/// 사용자가 적은 기기 이름을 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceNameProblem {
    /// 제어 문자, 줄을 나누는 문자, 글자 방향을 바꾸는 문자가 있다. 길이도 넘으면 이것이 먼저다.
    BadCharacters,
    /// 64자가 넘는다.
    TooLong,
}

/// 앞뒤 공백을 자르고 검사한다. 남는 글자가 없으면 이름을 보내지 않는다는 뜻의 `None`이다.
///
/// 자르는 것은 유니코드의 공백 구분자(Zs)뿐이다. 탭이나 줄을 나누는 문자는 끝에 있어도 자르지 않고 쓸 수 없다고 알린다.
pub fn parse_device_name(text: &str) -> Result<Option<DeviceName>, DeviceNameProblem> {
    let text = text.trim_matches(is_space_separator);
    if text.is_empty() {
        return Ok(None);
    }
    // 라이브러리는 길이를 먼저 보므로 글자를 하나씩 묻는다.
    let refused = |c: char| DeviceName::new(c) == Err(InvalidInput::DeviceNameCharacter);
    if text.chars().any(refused) {
        return Err(DeviceNameProblem::BadCharacters);
    }
    DeviceName::new(text)
        .map(Some)
        .map_err(|_| DeviceNameProblem::TooLong)
}

/// 유니코드의 공백 구분자(Zs).
fn is_space_separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 포트가 열리지 않는 일은 만들 수 없어 오류를 나누는 것만 본다.
    #[test]
    fn a_port_that_does_not_open_has_its_own_reason() {
        let port = SetupError::Listen(std::io::Error::other("no port"));
        assert_eq!(setup_failure(&port), SignInFailure::Port);
        assert_eq!(setup_failure(&SetupError::Random), SignInFailure::Failed);
    }

    #[test]
    fn a_device_name_is_trimmed_and_its_characters_come_first() {
        let name = |text: &str| {
            parse_device_name(text).map(|name| name.map(|name| name.as_str().to_owned()))
        };
        assert_eq!(name("  내 책상 "), Ok(Some("내 책상".to_owned())));
        assert_eq!(
            name("\u{3000}내 책상\u{a0}"),
            Ok(Some("내 책상".to_owned()))
        );
        assert_eq!(name(" \u{3000} "), Ok(None));
        assert_eq!(name(&"가".repeat(64)), Ok(Some("가".repeat(64))));
        assert_eq!(name(&"가".repeat(65)), Err(DeviceNameProblem::TooLong));
        for bad in ["a\nb", "a\u{202e}b", "a\u{2028}b", " \ta", "\u{2028}a"] {
            assert_eq!(name(bad), Err(DeviceNameProblem::BadCharacters));
            let turned: String = bad.chars().rev().collect();
            assert_eq!(name(&turned), Err(DeviceNameProblem::BadCharacters));
            let long = format!("{bad}{}", "x".repeat(70));
            assert_eq!(name(&long), Err(DeviceNameProblem::BadCharacters));
        }
    }

    /// 가짜 키 저장소를 부르지 않는 계정. Hub에도 요청하지 않는다.
    fn account(home: &std::path::Path) -> Account {
        let hub = tasty_account_hub::HubUrl::parse("http://127.0.0.1:9").expect("an address");
        let store = crate::vault::OsKeyStore::new(home, &hub);
        Account::start(home, &hub, Box::new(store)).expect("a worker")
    }

    fn options() -> SignInOptions {
        SignInOptions {
            pages: Pages {
                done: "done".to_owned(),
                denied: "denied".to_owned(),
                failed: "failed".to_owned(),
            },
            account: None,
            limit: SIGN_IN_LIMIT,
        }
    }

    /// 거절한 콜백을 받은 바로 뒤에 취소가 먼저 끝냈으면 앱과 브라우저가 같은 결과를 보인다.
    #[test]
    fn the_page_of_a_refusal_follows_the_reason_that_came_first() {
        let home = tempfile::tempdir().expect("a home");
        let account = account(home.path());
        for (canceled, denied, page) in [
            (false, true, "denied"),
            (false, false, "failed"),
            (true, true, "failed"),
        ] {
            let (sender, ended) = mpsc::channel();
            let done = move |result: Result<Login, _>| {
                sender.send(result.err()).expect("the test waits");
            };
            let sign_in = account.sign_in(options(), done).expect("a port");
            let run = Run {
                shared: account.shared.clone(),
                sign_in: sign_in.clone(),
                options: options(),
            };
            if canceled {
                assert!(sign_in.cancel(CancelReason::User));
            }
            assert_eq!(run.refuse(denied), page);
            let expected = match (canceled, denied) {
                (true, _) => SignInFailure::Canceled(CancelReason::User),
                (_, true) => SignInFailure::Denied,
                _ => SignInFailure::Failed,
            };
            assert_eq!(ended.recv(), Ok(Some(expected)));
            sign_in.0.port.cancel();
        }
    }

    /// 시간을 잴 스레드나 로그인 스레드를 띄우지 못하면 시작하지 않는다.
    #[test]
    fn a_login_without_its_time_limit_does_not_start() {
        fn no_limit(name: &str, run: Box<dyn FnOnce() + Send>) -> io::Result<()> {
            match name {
                "hub-sign-in-limit" => Err(io::Error::other("no thread")),
                _ => spawn(name, run),
            }
        }
        fn no_login(name: &str, run: Box<dyn FnOnce() + Send>) -> io::Result<()> {
            match name {
                "hub-sign-in" => Err(io::Error::other("no thread")),
                _ => spawn(name, run),
            }
        }
        let home = tempfile::tempdir().expect("a home");
        let account = account(home.path());
        for (spawn, starts) in [(no_limit as Spawn, false), (no_login, false), (spawn, true)] {
            let (sender, ended) = mpsc::channel();
            let done = move |result: Result<Login, _>| {
                sender.send(result.err()).expect("the test waits");
            };
            let started = account.sign_in_with(options(), Box::new(done), spawn);
            assert_eq!(started.is_ok(), starts);
            match started {
                Ok(sign_in) => assert!(sign_in.cancel(CancelReason::User)),
                Err(failure) => {
                    assert_eq!(failure, SignInFailure::Failed);
                    assert!(ended.recv().is_err(), "`done` is dropped, not called");
                }
            }
        }
    }
}
