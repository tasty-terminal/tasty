//! Receive browser links on winit's existing application delegate before
//! AppKit finishes launching, including the URL which opened the process.
use crate::AppEvent;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSURL};
use std::sync::OnceLock;
use winit::event_loop::EventLoopProxy;

static PROXY: OnceLock<EventLoopProxy<AppEvent>> = OnceLock::new();

unsafe extern "C-unwind" fn open_urls(
    _receiver: *mut AnyObject,
    _selector: Sel,
    _application: *mut AnyObject,
    urls: &NSArray<NSURL>,
) {
    for url in urls {
        if let Some(text) = url.absoluteString()
            && super::enqueue(&text.to_string()).is_ok()
            && let Some(proxy) = PROXY.get()
        {
            crate::shortcuts::send_app_event(proxy, AppEvent::IpcReady);
            break;
        }
    }
}

pub(crate) fn register(proxy: EventLoopProxy<AppEvent>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        return;
    };
    if PROXY.set(proxy).is_err() {
        return;
    }
    // SAFETY: winit has already installed its delegate on the main thread.
    // AppKit supplies a non-null NSArray of NSURL for the duration of this
    // callback. The static function matches the v@:@@ Objective-C signature.
    #[allow(clippy::multiple_unsafe_ops_per_block)]
    unsafe {
        let class: *mut AnyClass = msg_send![&*delegate, class];
        objc2::ffi::class_addMethod(
            class,
            sel!(application:openURLs:),
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, &NSArray<NSURL>),
                Imp,
            >(open_urls),
            c"v@:@@".as_ptr(),
        );
    }
}
