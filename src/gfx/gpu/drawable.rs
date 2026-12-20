//! wgpu-hal 24 resets allowsNextDrawableTimeout on every Metal configure.
//! Its NSView target uses either a CAMetalLayer root or a WgpuObserverLayer child.
use crate::webview::overlay_host::OverlayNativeHost;
use objc2::{
    MainThreadMarker, class, msg_send,
    runtime::{AnyObject, NSObjectProtocol},
};
use objc2_app_kit::NSView;
use objc2_foundation::NSArray;
use objc2_quartz_core::CALayer;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(super) fn main(window: &winit::window::Window) {
    if let Ok(handle) = window.window_handle() {
        // SAFETY: the borrowed window keeps its view alive for this call.
        unsafe { enable(handle.as_raw()) }
    }
}

pub(super) fn overlay(host: &dyn OverlayNativeHost) {
    // SAFETY: the host owns the NSView throughout this call. No surface escapes.
    let target = unsafe { host.surface_target() };
    if let wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_window_handle, ..
    } = target
    {
        // SAFETY: the handle belongs to the borrowed overlay host.
        unsafe { enable(raw_window_handle) }
    }
}

unsafe fn enable(handle: RawWindowHandle) {
    let RawWindowHandle::AppKit(handle) = handle else {
        return;
    };
    let Some(_main) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: caller keeps the AppKit NSView alive, on its main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    // SAFETY: NSView.layer returns a nullable CALayer owned by the view.
    let Some(root): Option<&CALayer> = (unsafe { msg_send![view, layer] }) else {
        return;
    };
    if root.isKindOfClass(class!(CAMetalLayer)) {
        set_timeout(root);
        return;
    }
    // SAFETY: CALayer.sublayers is an NSArray of CALayer instances.
    let layers: Option<&NSArray<CALayer>> = unsafe { msg_send![root, sublayers] };
    if let Some(layers) = layers {
        for i in (0..layers.count()).rev() {
            let layer = layers.objectAtIndex(i);
            let obj: &AnyObject = layer.as_ref();
            if obj
                .class()
                .name()
                .to_bytes()
                .starts_with(b"WgpuObserverLayer@")
                && layer.isKindOfClass(class!(CAMetalLayer))
            {
                set_timeout(&layer);
                return;
            }
        }
    }
    tracing::warn!("wgpu Metal layer missing after configure");
}

fn set_timeout(layer: &CALayer) {
    if !layer.respondsToSelector(objc2::sel!(setAllowsNextDrawableTimeout:)) {
        tracing::warn!("Metal drawable timeout selector unavailable");
        return;
    }
    // SAFETY: both callers checked CAMetalLayer on the main thread. The property
    // takes a BOOL, and is available from macOS 10.13.
    let _: () = unsafe { msg_send![layer, setAllowsNextDrawableTimeout: true] };
    // SAFETY: same layer and thread as above. The property returns a BOOL.
    let enabled: bool = unsafe { msg_send![layer, allowsNextDrawableTimeout] };
    if !enabled {
        tracing::warn!("Metal drawable timeout remained disabled after configure");
    }
    tracing::debug!(target: "tasty::gpu::surface", enabled, "Metal drawable timeout");
}
