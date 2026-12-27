// 헤드리스 빌드는 창이 없으므로 콘솔 서브시스템으로 남겨 셸이 종료를 기다리고 출력을 받게 한다.
#![cfg_attr(
    all(windows, not(debug_assertions), feature = "gui"),
    windows_subsystem = "windows"
)]

use anyhow::Result;

/// dhat-heap feature로 할당을 계측하고 종료 시 dhat-heap.json을 기록한다.
/// 사용법: docs/dev-guide/memory-leak-soak.md.
#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

fn main() -> Result<std::process::ExitCode> {
    // 감독으로 다시 띄운 프로세스는 GUI 환경·로그·설정·CLI 를 거치지 않는다.
    if let Some(code) = tasty_run_supervisor::main_if_requested(std::env::args_os()) {
        return Ok(code);
    }
    #[cfg(all(target_os = "linux", feature = "gui"))]
    if std::env::var_os("DISPLAY").is_some()
        && std::env::var_os("GTK_IM_MODULE").as_deref() == Some(std::ffi::OsStr::new("xim"))
        && std::env::var_os("XMODIFIERS").as_deref() == Some(std::ffi::OsStr::new("@im=ibus"))
    {
        // GTK의 xim 모듈은 창을 실현하면서 XOpenIM에서 무기한 기다릴 수 있다.
        // 같은 IBus에 직접 연결하고 터미널과 플러그인에는 원래 선택을 넘긴다.
        tasty_utils::process::SESSION_GTK_IM_MODULE.get_or_init(|| "xim".into());
        // SAFETY: 감독이 아닌 실행의 첫 단계로 GUI, 로거, 작업 스레드를 시작하기 전이다.
        unsafe { std::env::set_var("GTK_IM_MODULE", "ibus:gtk-im-context-simple") };
    }
    #[cfg(feature = "dhat-heap")]
    let _profiler = dhat::Profiler::new_heap();
    tasty::boot::run()
}
