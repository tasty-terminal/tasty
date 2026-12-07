//! winit may wait inside the platform event dispatcher between callbacks. The
//! published domain must remain serviceable until a callback actually needs it.
use crate::{App, AppEvent};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

struct WindowLoop<'a> {
    app: &'a mut App,
    published: bool,
}
impl WindowLoop<'_> {
    fn app(&mut self) -> &mut App {
        if self.published {
            self.app.reclaim_domain();
            self.published = false;
        }
        self.app
    }
}
impl Drop for WindowLoop<'_> {
    fn drop(&mut self) {
        self.app();
    }
}
impl ApplicationHandler<AppEvent> for WindowLoop<'_> {
    fn new_events(&mut self, active: &ActiveEventLoop, cause: StartCause) {
        self.app().new_events(active, cause);
    }
    fn resumed(&mut self, active: &ActiveEventLoop) {
        self.app().resumed(active);
    }
    fn user_event(&mut self, active: &ActiveEventLoop, event: AppEvent) {
        self.app().user_event(active, event);
    }
    fn window_event(&mut self, active: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.app().window_event(active, id, event);
    }
    fn device_event(&mut self, active: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.app().device_event(active, id, event);
    }
    fn about_to_wait(&mut self, active: &ActiveEventLoop) {
        let app = self.app();
        app.about_to_wait(active);
        if (app.hub.ipc_server.is_some() || app.state.boot.is_some())
            && app.state.shutdown.is_none()
            && !active.exiting()
        {
            app.publish_domain();
            self.published = true;
            crate::stall_watchdog::StallSite::WindowWait.take();
        }
    }
}
impl App {
    pub(crate) fn run_window_loop(
        &mut self,
        events: EventLoop<AppEvent>,
    ) -> Result<(), winit::error::EventLoopError> {
        events.run_app(&mut WindowLoop {
            app: self,
            published: false,
        })
    }
}
