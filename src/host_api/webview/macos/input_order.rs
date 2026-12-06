//! AppKit can deliver the next event before winit has applied a forwarded shortcut.
//! Keep the original window events in order until the host and its native first responder agree.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSEventType, NSWindow};

use crate::host_api::webview::key_hold::HELD_EVENT_LIMIT;

#[derive(Debug, Default)]
pub(crate) struct WindowInputOrder(RefCell<Option<Pending>>);

#[derive(Debug)]
struct Pending {
    surface: u32,
    key: u64,
    settled: bool,
    window: Retained<NSWindow>,
    monitor: Retained<AnyObject>,
    events: Rc<RefCell<Option<Vec<Retained<NSEvent>>>>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // SAFETY: this token belongs to our main-thread AppKit event monitor.
        unsafe { NSEvent::removeMonitor(&self.monitor) };
    }
}

impl WindowInputOrder {
    pub(crate) fn forwarded(&self, window: Retained<NSWindow>, surface: u32, key: u64, code: u16) {
        let mut pending = self.0.borrow_mut();
        if let Some(p) = pending.as_mut() {
            p.key = key;
            p.surface = surface;
            p.settled = false;
            return;
        }

        let number = window.windowNumber();
        let events = Rc::new(RefCell::new(Some(Vec::new())));
        let held = Rc::clone(&events);
        let original_down = Cell::new(true);
        let handler = RcBlock::new(move |ptr: NonNull<NSEvent>| {
            // SAFETY: AppKit lends the monitor its event for this callback. Returning the same
            // pointer continues normal dispatch. Queued events retain their own reference.
            let event = unsafe { ptr.as_ref() };
            if event.windowNumber() != number {
                return ptr.as_ptr();
            }
            let kind = event.r#type();
            // Repeats and the release of the triggering press belong to its existing KeyHold.
            if original_down.get()
                && matches!(kind, NSEventType::KeyUp | NSEventType::KeyDown)
                && event.keyCode() == code
            {
                if kind == NSEventType::KeyUp {
                    original_down.set(false);
                    return ptr.as_ptr();
                }
                if event.isARepeat() {
                    return ptr.as_ptr();
                }
                original_down.set(false);
            }
            let mut batch = held.borrow_mut();
            if let Some(queue) = batch.as_mut() {
                if queue.len() < HELD_EVENT_LIMIT {
                    queue.push(event.retain());
                } else {
                    // Discard the whole batch so a partial press or drag cannot be delivered.
                    *batch = None;
                }
            }
            std::ptr::null_mut()
        });
        let mask = NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::FlagsChanged
            | NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDown
            | NSEventMask::RightMouseUp
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp
            | NSEventMask::OtherMouseDragged
            | NSEventMask::ScrollWheel;
        // SAFETY: the block returns its input or null. Drop removes the monitor on the GUI thread.
        let token = unsafe {
            // AppKit copies the block while the monitor is installed.
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler)
        };
        if let Some(monitor) = token {
            *pending = Some(Pending {
                surface,
                key,
                window,
                monitor,
                events,
                settled: false,
            });
        }
    }

    pub(crate) fn settled(&self, key: u64) -> bool {
        if let Some(p) = self.0.borrow_mut().as_mut().filter(|p| p.key == key) {
            p.settled = true;
            return true;
        }
        false
    }

    pub(crate) fn cancel(&self) {
        self.0.borrow_mut().take();
    }

    pub(crate) fn discard(&self, key: u64) {
        self.0.borrow_mut().take_if(|pending| pending.key == key);
    }

    pub(crate) fn retire(&self, surface: u32) {
        self.0
            .borrow_mut()
            .take_if(|pending| pending.surface == surface);
    }

    pub(crate) fn focus_synchronized(&self) {
        let Some(pending) = self.0.borrow_mut().take_if(|p| p.settled) else {
            return;
        };
        if !pending.window.isKeyWindow() {
            return;
        }
        let events = pending.events.borrow_mut().take().unwrap_or_default();
        let app = NSApplication::sharedApplication(pending.window.mtm());
        drop(pending);
        for event in events.into_iter().rev() {
            // Insert ahead of new arrivals. AppKit performs normal key equivalents, IME and
            // responder dispatch after the current host callback has returned.
            app.postEvent_atStart(&event, true);
        }
    }
}
