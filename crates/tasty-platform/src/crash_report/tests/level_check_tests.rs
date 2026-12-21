//! 수준만 묻는 `tracing::enabled!`가 같은 스레드의 다음 로그를 빠뜨리지 않는지 잰다.

use std::io;
use std::sync::{Arc, Mutex};

use tracing_subscriber::EnvFilter;

use super::log_subscriber;

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("log buffer").clone()).expect("utf-8 log")
    }
}

impl io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("log buffer").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// stderr는 warn, 파일은 debug 이상을 받는 debug 빌드의 구성으로 `body`를 돌리고 (stderr, 파일) 출력을 돌려준다.
fn logged(body: impl FnOnce()) -> (String, String) {
    let (stderr, file) = (Captured::default(), Captured::default());
    let (to_stderr, to_file) = (stderr.clone(), file.clone());
    let subscriber = log_subscriber(
        move || to_stderr.clone(),
        EnvFilter::new("warn"),
        move || to_file.clone(),
        EnvFilter::new("debug"),
    );
    tracing::subscriber::with_default(subscriber, body);
    (stderr.text(), file.text())
}

#[test]
fn a_level_check_keeps_the_next_warning_on_stderr() {
    let (stderr, file) = logged(|| {
        assert!(tracing::enabled!(tracing::Level::DEBUG));
        tracing::warn!("first line after the check");
        tracing::warn!("second line after the check");
    });
    for line in ["first line", "second line"] {
        assert!(file.contains(line), "file: {file}");
        assert!(stderr.contains(line), "stderr: {stderr}");
    }
}

/// 수준 확인의 답과 레이어별 필터 결과는 그대로다.
#[test]
fn a_level_check_still_answers_for_every_layer() {
    let (stderr, file) = logged(|| {
        assert!(tracing::enabled!(tracing::Level::WARN));
        assert!(tracing::enabled!(tracing::Level::DEBUG));
        assert!(!tracing::enabled!(tracing::Level::TRACE));
        tracing::debug!("only for the file");
        tracing::trace!("for nobody");
    });
    assert!(file.contains("only for the file"), "{file}");
    assert!(!file.contains("for nobody"), "{file}");
    assert!(stderr.is_empty(), "{stderr}");
}
