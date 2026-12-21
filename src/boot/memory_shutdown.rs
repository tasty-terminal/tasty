/// memory.db에 쓰는 producer를 멈춘 뒤 writer의 접수를 막고 마지막 flush와 join을 기다린다.
/// 마지막 묶음의 결과를 기다리던 IPC 요청에도 응답한다.
pub(super) fn drain_headless_memory_writer(app: &mut crate::app::App) {
    let mut drain = crate::app::shutdown::writer_drain::WriterDrain::default();
    loop {
        let remaining = app.services.poll_memory_writer_shutdown();
        app.collect_plugin_file_shutdown();
        if !drain.observe_writer(
            remaining,
            app.services.memory_writer_shutdown_report(),
            "memory",
            std::time::Instant::now(),
            "headless memory writer shutdown timed out; requests it has not committed may be lost",
        ) {
            return;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
    }
}
