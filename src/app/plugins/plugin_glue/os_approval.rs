//! 플러그인 파일 작업이 OS 인증을 받는 자리. 창에서 누른 작업도 IPC·CLI 요청도 작업마다 새로 요청한다.

use tasty_host_plugin::install_approval::{ApprovalReply, Request, os};

/// 이 빌드가 설치·제거·번들 업데이트에 OS 인증을 요구하는지. 개발 빌드는 생략한다.
pub(crate) fn required() -> bool {
    #[cfg(all(test, target_os = "linux"))]
    if test_os::installed() {
        return true;
    }
    !cfg!(debug_assertions)
}

/// 작업 스레드에서 부른다. 성공하면 OS가 요청의 승인 값을 관리자 소유 저장소에 쓴 것이다.
pub(super) fn authorize(request: Request) -> ApprovalReply {
    #[cfg(all(test, target_os = "linux"))]
    if let Some(result) = test_os::answer(&request) {
        return request.finish(result);
    }
    os::authorize(request)
}

/// 이 빌드가 OS 인증을 요구하면 받고, 아니면 요청을 바로 승인한다. 작업 스레드에서 부른다.
#[cfg(feature = "gui")]
pub(crate) fn authorize_if_required(request: Request) -> ApprovalReply {
    if required() {
        authorize(request)
    } else {
        request.finish(tasty_host_plugin::install_approval::AuthResult::Approved)
    }
}

/// OS 인증 대역. 설치하면 개발 빌드에서도 배포 빌드의 승인 경로를 탄다. 프로세스 전역이므로 혼자 도는
/// 시험에서만 쓴다. 그 시험(`os_auth_tests`)이 Linux에서만 컴파일되므로 조건을 맞춘다.
#[cfg(all(test, target_os = "linux"))]
pub(super) mod test_os {
    use std::sync::Mutex;
    use tasty_host_plugin::install_approval::{AuthResult, Operation, Request};

    type Answer = Box<dyn FnMut(&Request) -> AuthResult + Send>;
    struct Fake {
        asked: Vec<Operation>,
        answer: Answer,
    }
    static OS: Mutex<Option<Fake>> = Mutex::new(None);

    pub(crate) fn install(answer: impl FnMut(&Request) -> AuthResult + Send + 'static) {
        *OS.lock().unwrap() = Some(Fake {
            asked: Vec::new(),
            answer: Box::new(answer),
        });
    }
    pub(super) fn installed() -> bool {
        OS.lock().unwrap().is_some()
    }
    pub(super) fn answer(request: &Request) -> Option<AuthResult> {
        let mut os = OS.lock().unwrap();
        let fake = os.as_mut()?;
        fake.asked.push(request.operation());
        Some((fake.answer)(request))
    }
    /// 마지막으로 읽은 뒤 OS에 요청한 작업.
    pub(crate) fn take_asked() -> Vec<Operation> {
        std::mem::take(&mut OS.lock().unwrap().as_mut().expect("fake OS").asked)
    }
}
