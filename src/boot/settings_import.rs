//! 설정 가져오기가 기동과 헤드리스 루프에 끼는 자리.

/// 실행 폴더를 로그에 남기고, 끝나지 않은 가져오기를 되돌린다. 첫 실행 판정, 언어, 설정 읽기가 모두 이 뒤에 온다.
/// 이 홈의 writer 잠금을 확인하지 못했어도 복구 기록의 잠금을 얻지 못하면 아무것도 하지 않는다.
pub(super) fn log_launch_dir_and_recover() {
    tasty_utils::path_resolve::log_launch_dir();
    crate::app::settings::settings_import::recovery::recover_at_startup();
}

/// 끝난 프리셋·플러그인 파일 작업을 거두고, 그 가운데 끝난 설정 가져오기를 엔진에 적용한다.
#[cfg(not(feature = "gui"))]
pub(super) fn finish_file_work(
    app: &mut crate::app::App,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) {
    app.finish_preset_files();
    app.finish_plugin_files();
    crate::intent::headless::settle_settings_import(app, engine);
}

/// 중단된 가져오기를 처리한 결과를 헤드리스 루프의 이벤트로 보내는 상태.
#[cfg(not(feature = "gui"))]
pub(super) fn announcing(
    waker: &crate::adapters::production::headless_waker::HeadlessWaker,
) -> crate::app::settings::settings_import::Imports {
    let send = waker.event_sender();
    crate::app::settings::settings_import::Imports::announcing(std::sync::Arc::new(
        move |recovery| send(crate::AppEvent::SettingsImportRecovered(recovery)),
    ))
}
