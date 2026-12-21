//! XDND 동안 다른 앱이 포인터를 잡는다. 창 이벤트 대신 별도 연결에서 위치를 읽는다.
use std::sync::{Arc, Mutex};
use std::time::Duration;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::protocol::xproto::ConnectionExt;

#[derive(Default)]
pub(in super::super) struct Pointer(Mutex<Option<(i16, i16)>>);

impl Pointer {
    pub(in super::super) fn watch(window: &Arc<Window>) -> Option<Arc<Self>> {
        let xid = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(w) => u32::try_from(w.window).ok()?,
            RawWindowHandle::Xcb(w) => w.window.get(),
            _ => return None,
        };
        let latest = Arc::new(Self::default());
        let sink = Arc::downgrade(&latest);
        let view = Arc::downgrade(window);
        std::thread::Builder::new()
            .name("xdnd-hover".into())
            .spawn(move || {
                let Ok((conn, _)) = x11rb::connect(None) else {
                    return;
                };
                while sink.strong_count() > 0 {
                    let Ok(cookie) = conn.query_pointer(xid) else {
                        break;
                    };
                    let Ok(reply) = cookie.reply() else { break };
                    let next = reply.same_screen.then_some((reply.win_x, reply.win_y));
                    {
                        let Some(pointer) = sink.upgrade() else { break };
                        let mut pos = pointer.0.lock().expect("xdnd pointer");
                        if *pos != next {
                            *pos = next;
                            drop(pos);
                            let Some(window) = view.upgrade() else { break };
                            window.request_redraw();
                        }
                    }
                    tasty_utils::time::sleep(Duration::from_millis(16));
                }
            })
            .ok()?;
        Some(latest)
    }

    pub(in super::super) fn position(&self) -> Option<(f32, f32)> {
        self.0
            .lock()
            .expect("xdnd pointer")
            .map(|(x, y)| (f32::from(x), f32::from(y)))
    }
}
