//! 저널이 남기는 오류 로그를 재는 시험 도우미.
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `run`이 이 스레드에 남긴 오류 로그. 로그 호출 지점의 활성 여부가 프로세스 전역이라 `rerun_alone` 안에서만 쓴다.
pub(crate) fn captured_errors(run: impl FnOnce()) -> String {
    assert!(
        crate::test_support::is_rerun_alone(),
        "log checks must run through rerun_alone"
    );
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let sink = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .without_time()
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        tracing::callsite::rebuild_interest_cache();
        run();
    });
    let bytes = buffer.0.lock().expect("log buffer").clone();
    String::from_utf8(bytes).expect("UTF-8 logs")
}
