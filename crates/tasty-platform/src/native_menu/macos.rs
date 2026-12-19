//! macOS native context menu using NSMenu.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{NSImage, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSData, NSObject, NSObjectProtocol, NSSize, NSString};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{MenuItem, MenuOutcome};

define_class!(
    // SAFETY:
    // - NSObject는 서브클래싱 제약이 없고 지정 초기화자 `init`을 `MenuTarget::new`가 호출한다.
    // - 메뉴 action은 AppKit이 main thread에서만 보낸다.
    // - `Drop`을 구현하지 않는다.
    /// 실행된 항목의 id를 받는다. `popUpMenuPositioningItem…`은 선택 여부만 돌려주고 최상위 메뉴의
    /// `highlightedItem`은 하위 메뉴에서 고른 항목을 알려 주지 않는다.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TastyContextMenuTarget"]
    #[ivars = Cell<Option<u32>>]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(tastyMenuItemPicked:))]
        fn picked(&self, item: &NSMenuItem) {
            self.ivars().set(Some(item.tag() as u32));
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(None));
        // SAFETY: NSObject의 지정 초기화자를 한 번 호출한다.
        unsafe { msg_send![super(this), init] }
    }
}

/// Show a native context menu at the given position (logical coordinates, top-left origin).
///
/// Always resolves to `MenuOutcome::Ready` — NSMenu tracks the popup inside
/// the run loop the window already owns, so `popUpMenuPositioningItem…`
/// returns only once the user has selected or dismissed. The `Pending` arm of
/// the shared contract exists for the Linux/GTK backend and is never taken
/// here (`docs/dev-guide/context-menu.md#네이티브-메뉴-api-cratestasty-platformsrcnative_menu`).
pub fn show_context_menu(
    window: &impl HasWindowHandle,
    x: f64,
    y: f64,
    items: &[MenuItem],
) -> MenuOutcome {
    MenuOutcome::Ready(show_context_menu_sync(window, x, y, items))
}

fn show_context_menu_sync(
    window: &impl HasWindowHandle,
    x: f64,
    y: f64,
    items: &[MenuItem],
) -> Option<u32> {
    let mtm = MainThreadMarker::new()?;

    let ns_view_ptr = match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(w) => w.ns_view.as_ptr(),
        _ => return None,
    };
    // SAFETY: ns_view_ptr는 winit의 활성 윈도우 RawWindowHandle에서 얻은 NSView 포인터.
    // 본 함수는 mtm 검증 통과 후 main thread에서만 실행되고, 호출 동안 윈도우(따라서 ns_view)는
    // valid 상태로 유지된다 (winit의 event loop가 호출 끝까지 윈도우를 살려둠).
    let ns_view: &NSView = unsafe { &*(ns_view_ptr as *const NSView) };

    let scale = ns_view.window().map_or(1.0, |w| w.backingScaleFactor()) as f32;
    // 항목은 target을 약하게 참조한다. 메뉴가 닫힐 때까지 이 변수가 소유한다.
    let target = MenuTarget::new(mtm);
    let menu = build_menu(mtm, items, &target, scale);

    // Convert from top-left logical coordinates to NSView coordinates.
    let is_flipped = ns_view.isFlipped();
    let view_h = ns_view.frame().size.height;
    let ns_y = if is_flipped { y } else { view_h - y };
    let location = objc2_foundation::NSPoint::new(x, ns_y);

    // popUpMenuPositioningItem:atLocation:inView: is synchronous.
    let selected = menu.popUpMenuPositioningItem_atLocation_inView(None, location, Some(ns_view));
    let picked = target.ivars().get();
    if selected && picked.is_none() {
        tracing::warn!("native context menu closed with a selection but no item action");
    }
    picked
}

/// `items`로 메뉴 하나를 만든다. 하위 메뉴는 부모 항목이 retain한다.
fn build_menu(
    mtm: MainThreadMarker,
    items: &[MenuItem],
    target: &MenuTarget,
    scale: f32,
) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    // 메뉴마다 따로 설정하는 값이다. 켜져 있으면 AppKit이 `setEnabled`를 덮어쓴다.
    menu.setAutoenablesItems(false);
    for item in items {
        if item.is_separator() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let ns_item = NSMenuItem::new(mtm);
        ns_item.setTitle(&NSString::from_str(&item.label));
        ns_item.setEnabled(item.is_active());
        if let Some(tooltip) = &item.tooltip {
            ns_item.setToolTip(Some(&NSString::from_str(tooltip)));
        }
        if let Some(icon) = item.icon {
            match menu_image(icon, scale) {
                Ok(image) => ns_item.setImage(Some(&image)),
                Err(e) => tracing::warn!("native menu icon: {e}"),
            }
        }
        if let Some(children) = &item.submenu {
            ns_item.setSubmenu(Some(&build_menu(mtm, children, target, scale)));
        } else {
            make_selectable(&ns_item, item, target);
        }
        menu.addItem(&ns_item);
    }
    menu
}

/// 말단 항목이 실행되면 `target`이 id를 받게 한다. 부모 항목에는 단축키와 action을 달지 않는다.
fn make_selectable(ns_item: &NSMenuItem, item: &MenuItem, target: &MenuTarget) {
    ns_item.setTag(item.id as isize);
    // SAFETY: selector는 MenuTarget이 구현하고, target은 호출자가 메뉴보다 오래 소유한다.
    #[allow(clippy::multiple_unsafe_ops_per_block)]
    unsafe {
        ns_item.setTarget(Some(target));
        ns_item.setAction(Some(sel!(tastyMenuItemPicked:)));
    }
    if let Some(shortcut) = &item.shortcut {
        let (key, mods) = crate::macos_delegate::binding_to_nsmenu_key(&shortcut.binding);
        ns_item.setKeyEquivalent(&key);
        ns_item.setKeyEquivalentModifierMask(mods);
    }
}

// NSMenuItem은 이미지를 retain한다. PNG 데이터는 initWithData에서 읽고 소유한다.
fn menu_image(icon: super::MenuIcon, scale: f32) -> anyhow::Result<Retained<NSImage>> {
    let raster = icon.rasterize(scale)?;
    let side = raster.physical.value() as u32;
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let rgba: Vec<u8> = raster
            .alpha
            .iter()
            .flat_map(|a| [255, 255, 255, *a])
            .collect();
        writer.write_image_data(&rgba)?;
    }
    let data = NSData::from_vec(bytes);
    let image = NSImage::initWithData(NSImage::alloc(), &data)
        .ok_or_else(|| anyhow::anyhow!("NSImage rejected menu icon PNG"))?;
    image.setSize(NSSize::new(
        f64::from(icon.size.value()),
        f64::from(icon.size.value()),
    ));
    // template은 AppKit의 밝기·선택·disabled 상태 잉크를 따른다.
    image.setTemplate(true);
    Ok(image)
}
