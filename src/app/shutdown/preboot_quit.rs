//! 부팅 전 화면(셸 경로 설정, 첫 실행 마법사, App 안의 부팅 오류)과 로딩 화면에서의 종료와 새 창 요청.
//! 첫 실행 마법사는 메인 창 없이 자기 창에 뜨고 나머지는 메인 창에 뜬다. 이 화면이 떠 있는 동안에는 창 이벤트를 그
//! 화면만 받으므로 다른 창을 열어도 그 창은 그려지지 않고 입력도 받지 못한다. 사용자가 터미널을 쓰기 전이라 종료는 확인 없이 그 화면의 창 닫기와 같이 끝낸다. 새 창은 부팅 전
//! 화면에서 만들지 않는다. 로딩 중의 새 창 요청은 부팅이 끝날 때까지 보류된다.

use winit::event_loop::ActiveEventLoop;

use crate::app::App;

impl App {
    /// 셸 경로 설정, 첫 실행 마법사, App 안의 부팅 오류 화면 가운데 하나가 떠 있다.
    pub(in super::super) fn shows_preboot_screen(&self) -> bool {
        self.setup_window.is_some() || self.state.shell_setup_mode || self.state.boot_error_mode
    }

    /// 부팅 전 화면이나 로딩 화면이 떠 있으면 종료 요청을 처리하고 true를 돌려준다.
    pub(in super::super) fn quit_before_boot(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if self.state.boot_error_mode {
            exit_from_boot_error();
        }
        if self.setup_window.is_some() {
            self.leave_setup_window(event_loop);
            return true;
        }
        if self.state.shell_setup_mode {
            event_loop.exit();
            return true;
        }
        if self.boot.is_some() {
            self.begin_shutdown(event_loop);
            return true;
        }
        false
    }

    /// 첫 실행 마법사를 저장하지 않고 끝낸다. 마법사의 버튼 줄이 꺼진 동안, 곧 설정을 저장하거나, 플러그인 버전 경고에
    /// 답을 기다리거나, 플러그인을 확인하거나 내려받거나 OS 승인을 기다리거나 설치하는 동안에는 무시한다.
    pub(in super::super) fn leave_setup_window(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(setup) = &mut self.setup_window {
            if setup.screen.close_locked() {
                return;
            }
            setup.screen.cancel();
        }
        event_loop.exit();
    }
}

/// 부팅 오류 화면을 닫으면 이 실행이 쓴 instance 파일을 지우고 실패 코드로 끝낸다.
/// 정상 종료 경로를 타지 않으므로 다음 실행이 낡은 기록을 읽지 않게 여기서 지운다.
pub(in super::super) fn exit_from_boot_error() -> ! {
    crate::boot::single_instance::instance_file::remove_owned();
    std::process::exit(1);
}

// X11 EventLoop 도우미를 쓰는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "tests/preboot_quit_tests.rs"]
mod tests;
