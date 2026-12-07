//! Wake the native loop after a coalesced terminal output notification.
use crate::AppEvent;
use std::sync::Arc;
use winit::event_loop::EventLoopProxy;

pub(crate) fn for_window_loop(
    proxy: EventLoopProxy<AppEvent>,
    wake_owner: impl Fn(Option<u32>) -> bool + Clone + Send + Sync + 'static,
) -> crate::waker::SharedWakerFactory {
    Arc::new(crate::waker::TerminalWakes::new(move |surface| {
        if wake_owner(surface) {
            crate::shortcuts::send_app_event(&proxy, AppEvent::SessionOutputReady);
        }
    }))
}
