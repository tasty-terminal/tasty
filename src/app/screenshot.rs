//! 화면 캡처와 대기열.

#[cfg(feature = "gui")]
#[derive(Debug)]
pub(crate) enum ScreenshotCommand {
    Copy,
    StartQueue,
    StartFrozenQueue,
    Paste(
        screenshot_queue::run::PasteMode,
        crate::runtime::surfaces::surface_binding::SurfaceBinding,
    ),
}

#[cfg(feature = "gui")]
pub(crate) mod screenshot_capture;
#[cfg(feature = "gui")]
pub(crate) mod screenshot_queue;
