//! 단축키 캡처 결과가 어떤 안내가 되는지 확인한다.

use super::*;
use tasty_utils::local_path::LocalPathExt as _;

#[test]
fn cancel_and_missing_output_have_distinct_info_messages() {
    crate::i18n::init("en");
    let (cancelled, level) = capture_failure_toast(&CaptureError::Cancelled);
    assert_eq!(level, ToastKind::Info);
    assert_eq!(
        cancelled,
        crate::i18n::t("toast.screenshot_cancelled").to_string()
    );
    assert_ne!(
        cancelled,
        capture_failure_toast(&CaptureError::NoOutput(String::new())).0
    );
    let kind = |err| capture_failure_toast(&err).1;
    assert_eq!(
        kind(CaptureError::NoOutput("exited 0".into())),
        ToastKind::Info,
        "취소일 수도 있는 무출력은 오류로 표시하지 않는다"
    );
    assert_eq!(kind(CaptureError::PermissionDenied), ToastKind::Warning);
    for err in [
        CaptureError::Unavailable("install one of scrot".into()),
        CaptureError::Tool(anyhow::anyhow!("scrot: exit 2")),
        CaptureError::Storage(anyhow::anyhow!("disk full")),
    ] {
        let (message, kind) = capture_failure_toast(&err);
        assert_eq!(kind, ToastKind::Error, "{message}");
    }
}

#[test]
fn the_failure_reason_is_kept_within_the_toast_limit() {
    crate::i18n::init("en");
    let reason = format!("{}TAIL-OS-ERROR", "x".repeat(400));
    let (message, _) = capture_failure_toast(&CaptureError::Tool(anyhow::anyhow!(reason)));
    assert!(
        message.chars().count() <= crate::i18n::TOAST_MAX_CHARS,
        "{message}"
    );
    assert!(
        message.ends_with("TAIL-OS-ERROR"),
        "사유의 끝을 남긴다: {message}"
    );
}

#[test]
fn a_partial_copy_is_not_reported_as_success() {
    crate::i18n::init("en");
    let path = std::path::Path::new("/home/u/.tasty/screenshots/shot.png");
    assert_eq!(
        local_copy_toast(&CaptureCopy::TextAndImage, path).1,
        ToastKind::Success
    );
    let (partial, kind) = local_copy_toast(
        &CaptureCopy::TextOnly {
            image_error: "PNG decode failed".into(),
        },
        path,
    );
    assert_eq!(kind, ToastKind::Warning);
    assert!(partial.contains("PNG decode failed"), "{partial}");
    let (failed, kind) = local_copy_toast(
        &CaptureCopy::Failed {
            error: "no clipboard".into(),
        },
        path,
    );
    assert_eq!(kind, ToastKind::Error);
    assert!(
        failed.contains("shot.png"),
        "저장 경로를 알려 준다: {failed}"
    );
}

#[test]
fn admission_refusals_explain_themselves_except_at_shutdown() {
    crate::i18n::init("en");
    assert!(admission_toast(&CaptureAdmissionError::ShuttingDown).is_none());
    assert_eq!(
        admission_toast(&CaptureAdmissionError::Busy).map(|(_, kind)| kind),
        Some(ToastKind::Warning)
    );
    assert_eq!(
        admission_toast(&CaptureAdmissionError::Spawn("EAGAIN".into())).map(|(_, kind)| kind),
        Some(ToastKind::Error)
    );
}

#[test]
fn the_fifth_waiting_capture_is_refused_as_busy() {
    let mut workers = ScreenshotWorkers::default();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
    for _ in 0..4 {
        let wait = wait.clone();
        workers
            .spawn(move || {
                // 시험이 끝날 때 보낸 신호나 송신자 drop 으로 깨어난다.
                let lock = wait.lock().expect("wait lock");
                if let Err(error) = lock.recv() {
                    tracing::debug!(%error, "release sender dropped");
                }
            })
            .expect("상한 안의 캡처는 시작한다");
    }
    let refused = workers.spawn(|| {});
    assert!(
        matches!(refused, Err(CaptureAdmissionError::Busy)),
        "{refused:?}"
    );
    for _ in 0..4 {
        release.send(()).expect("worker alive");
    }
    drop(release);
    while workers.poll_shutdown() != 0 {
        std::thread::yield_now();
    }
}

/// Given 네이티브 Wayland로 시작했다, When 원격 캡처 전 지문 읽기가 실패한다, Then 예상된 분기라
/// 캡처마다 warn을 남기지 않는다. X11 시작이나 알 수 없는 시작의 실패는 그대로 warn이다.
#[test]
fn a_fingerprint_failure_is_expected_only_on_a_native_wayland_start() {
    use crate::clipboard::error::DisplayBackend;
    assert!(fingerprint_read_fails_by_design(DisplayBackend::Wayland {
        x_failed: false
    }));
    assert!(fingerprint_read_fails_by_design(DisplayBackend::Wayland {
        x_failed: true
    }));
    assert!(!fingerprint_read_fails_by_design(DisplayBackend::Unknown));
    assert!(!fingerprint_read_fails_by_design(DisplayBackend::Other));
}

fn tiny_png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([4, 5, 6, 255]));
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode");
    png
}

/// 대기열 파일은 디코드되는 PNG만 받는다. 디코드되지 않으면 그 파일을 지운다.
#[test]
fn a_queue_file_must_decode_and_a_broken_one_is_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let good = dir.path().join_local("good.png");
    std::fs::write(&good, tiny_png()).expect("written");
    let prepared = prepare_queue_file(good.clone()).expect("decodes");
    assert!(matches!(prepared.payload, CapturePayload::Queue(_)));
    assert!(good.exists(), "kept while owned");
    drop(prepared);
    assert!(!good.exists(), "dropped before admission");

    // 서명과 끝 표지만 맞는 깨진 PNG.
    let broken = dir.path().join_local("broken.png");
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(b"\0\0\0\0IEND\xaeB`\x82");
    std::fs::write(&broken, bytes).expect("written");
    let refused = prepare_queue_file(broken.clone());
    assert!(matches!(refused, Err(CaptureError::Storage(_))));
    assert!(!broken.exists());
}

fn queue_outcome(path: std::path::PathBuf) -> ScreenshotCaptureOutcome {
    let (_state, engine) = crate::state::tests::test_state();
    let mut queue = crate::app::screenshot::screenshot_queue::ScreenshotQueue::open(None, false);
    let session = queue
        .begin_capture_session(winit::window::WindowId::from(1))
        .expect("session");
    ScreenshotCaptureOutcome {
        engine: engine.id,
        destination: CaptureDestination::Queue { session },
        source_view: None,
        remote_target: None,
        source_window: None,
        result: Ok(CapturedFile {
            path: path.clone(),
            payload: CapturePayload::Queue(
                crate::app::screenshot::screenshot_queue::OwnedCaptureFile::new(path),
            ),
        }),
    }
}

/// worker의 결과를 받을 App이 이미 끝났으면 전송 실패로 버린 결과의 파일이 지워진다.
#[test]
fn a_queue_capture_that_cannot_be_sent_is_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join_local("shot.png");
    std::fs::write(&path, tiny_png()).expect("written");
    let (tx, rx) = std::sync::mpsc::channel();
    drop(rx);
    assert!(tx.send(queue_outcome(path.clone())).is_err());
    assert!(!path.exists());
}

/// 채널에 남은 채 받지 않은 결과도 수신기와 함께 버려지며 파일이 지워진다.
#[test]
fn a_queue_capture_left_in_the_channel_is_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join_local("shot.png");
    std::fs::write(&path, tiny_png()).expect("written");
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(queue_outcome(path.clone())).expect("queued");
    assert!(path.exists());
    drop(rx);
    assert!(!path.exists());
}

/// 대기열 캡처 작업자를 시작하지 못하면 단건 안내를 띄우지 않고 그 세션의 `CaptureFailed`로 알린다.
#[test]
fn a_refused_queue_capture_is_a_session_event_not_a_toast() {
    use crate::app::screenshot::screenshot_queue::{QueueEvent, ScreenshotQueue};
    crate::i18n::init("en");
    let mut queue = ScreenshotQueue::open(None, false);
    let session = queue
        .begin_capture_session(winit::window::WindowId::from(1))
        .expect("session");
    let (_, seq) = queue.events_since(0);
    let toast = admission_failure(
        &mut queue,
        CaptureDestination::Queue { session },
        &CaptureAdmissionError::Busy,
    );
    assert!(toast.is_none(), "no toast for a queue capture");
    let (events, _) = queue.events_since(seq);
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], QueueEvent::CaptureFailed(_)));
    let single = admission_failure(
        &mut queue,
        CaptureDestination::Clipboard,
        &CaptureAdmissionError::Busy,
    );
    assert!(single.is_some(), "a single capture keeps its toast");
    assert_eq!(queue.events_since(seq).0.len(), 1);
}

/// 세션이 끝난 뒤 보류 큐에 남은 대기열 캡처 요청은 작업자를 시작하지 않는다.
#[test]
fn a_pending_request_of_an_ended_session_does_not_start() {
    let mut queue = crate::app::screenshot::screenshot_queue::ScreenshotQueue::open(None, false);
    let window = winit::window::WindowId::from(1);
    let ended = queue.begin_capture_session(window).expect("session");
    assert!(pending_capture_may_start(
        &queue,
        CaptureDestination::Queue { session: ended }
    ));
    assert!(queue.end_capture_session(ended));
    assert!(!pending_capture_may_start(
        &queue,
        CaptureDestination::Queue { session: ended }
    ));
    let current = queue.begin_capture_session(window).expect("next session");
    assert!(!pending_capture_may_start(
        &queue,
        CaptureDestination::Queue { session: ended }
    ));
    assert!(pending_capture_may_start(
        &queue,
        CaptureDestination::Queue { session: current }
    ));
    assert!(pending_capture_may_start(
        &queue,
        CaptureDestination::Clipboard
    ));
}

#[test]
fn region_style_resolves_the_palette_and_scaled_drag_threshold() {
    crate::i18n::init("en");
    let style: serde_json::Value = serde_json::from_str(&region_style().unwrap()).unwrap();
    assert_eq!(style["dimensions"][3], 4.0);
    assert_eq!(style["dimensions"][6], 0.5);
    assert_eq!(style["dimensions"].as_array().unwrap().len(), 13);
    let colors = style["colors"].as_array().unwrap();
    assert_eq!(colors.len(), 12);
    assert!(
        colors
            .iter()
            .all(|v| v.as_str().is_some_and(|s| s.len() == 7))
    );
    assert_eq!(style["words"].as_array().unwrap().len(), 3);
}

#[test]
fn screenshot_crop_keeps_original_pixels_across_a_display_boundary() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "screenshot_crop_keeps_original_pixels_across_a_display_boundary",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    // An oversized desktop has a reduced preview. Its left and right displays
    // meet at 1920 in the original bitmap, even if the left display is at -1920.
    let pixels = image::RgbaImage::from_fn(4480, 64, |x, y| {
        image::Rgba([if x < 1920 { 31 } else { 212 }, x as u8, y as u8, 255])
    });
    for region in [[1900, 15, 80, 30], [0, 0, 10, 20], [4460, 44, 20, 20]] {
        let [x, y, width, height] = region;
        let file = crop_desktop(&pixels, region).expect("queue image");
        let path = file.path.clone();
        let saved = image::open(&path).expect("read cropped PNG").to_rgba8();
        assert_eq!(
            saved,
            image::imageops::crop_imm(&pixels, x, y, width, height).to_image()
        );
        drop(file);
        assert!(!path.exists());
    }
    for invalid in [[0, 0, 0, 1], [4479, 0, 2, 1], [0, u32::MAX, 1, 2]] {
        assert!(matches!(
            crop_desktop(&pixels, invalid),
            Err(CaptureError::Cancelled)
        ));
    }
}
