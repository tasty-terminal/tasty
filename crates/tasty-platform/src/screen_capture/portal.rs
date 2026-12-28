//! Ask for an area explicitly. Older portals can ignore "interactive" and return the
//! entire desktop without waiting for input. Repeating such a request would capture forever.
use super::CaptureError;
use anyhow::{Context as _, ensure};
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, Variant};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";
const AREA: u32 = 4;

pub(super) fn capture(path: &Path) -> Result<(), CaptureError> {
    let context = glib::MainContext::new();
    let response = context
        .with_thread_default(|| request(&context))
        .map_err(|e| CaptureError::Tool(e.into()))?
        .map_err(CaptureError::Tool)?;
    let Some(uri) = response else {
        return Err(CaptureError::Cancelled);
    };
    let (source, host) = glib::filename_from_uri(&uri).map_err(|e| CaptureError::Tool(e.into()))?;
    if host.as_deref().is_some_and(|host| host != "localhost") {
        return Err(CaptureError::Tool(anyhow::anyhow!(
            "Expected a local screenshot URI"
        )));
    }
    super::validate_png(&source).map_err(CaptureError::Tool)?;
    // The portal owns the source. Never move or unlink a file named by another process.
    std::fs::copy(source, path).map_err(|e| {
        super::discard_partial(path);
        CaptureError::Storage(e.into())
    })?;
    Ok(())
}

fn request(context: &glib::MainContext) -> anyhow::Result<Option<String>> {
    let proxy = gio::DBusProxy::for_bus_sync(
        gio::BusType::Session,
        gio::DBusProxyFlags::NONE,
        None,
        SERVICE,
        DESKTOP,
        "org.freedesktop.portal.Screenshot",
        gio::Cancellable::NONE,
    )?;
    let targets = proxy
        .cached_property("AvailableTargets")
        .and_then(|v| v.get::<u32>())
        .unwrap_or_default();
    ensure!(
        targets & AREA != 0,
        "Screenshot portal does not offer area selection"
    );
    let bus = proxy.connection();
    let token = format!("tasty_{}", glib::uuid_string_random().replace('-', "_"));
    let sender = bus.unique_name().context("Missing session bus name")?;
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let handle = format!("{DESKTOP}/request/{sender}/{token}");
    let options = HashMap::from([
        ("interactive", true.to_variant()),
        ("target", AREA.to_variant()),
        ("handle_token", token.to_variant()),
    ]);
    // Subscribe before Screenshot so a fast cancellation cannot race the reply.
    let result = Rc::new(RefCell::new(None));
    let slot = result.clone();
    let id = bus.signal_subscribe(
        Some(SERVICE),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&handle),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, body| {
            slot.replace(Some(body.clone()));
        },
    );
    let wait = || -> anyhow::Result<Option<String>> {
        let owner = proxy
            .name_owner()
            .context("Screenshot portal unavailable")?;
        let reply = proxy.call_sync(
            "Screenshot",
            Some(&("", options).to_variant()),
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
        )?;
        ensure!(
            reply.child_value(0).str() == Some(&handle),
            "Unexpected screenshot request path"
        );
        loop {
            if let Some(body) = result.take() {
                return decode(&body);
            }
            ensure!(
                proxy.name_owner().as_ref() == Some(&owner) && !bus.is_closed(),
                "Screenshot portal disconnected"
            );
            context.iteration(true);
        }
    };
    let response = wait();
    bus.signal_unsubscribe(id);
    response
}

fn decode(body: &Variant) -> anyhow::Result<Option<String>> {
    let (status, values) = body
        .get::<(u32, HashMap<String, Variant>)>()
        .context("Invalid screenshot response")?;
    match status {
        0 => Ok(Some(
            values
                .get("uri")
                .and_then(|v| v.get::<String>())
                .context("Missing screenshot URI")?,
        )),
        1 => Ok(None),
        other => anyhow::bail!("Screenshot portal returned status {other}"),
    }
}

#[test]
fn cancellation_never_admits_a_portal_image() {
    let uri = "file:///screenshot.png";
    let reply = |code: u32| (code, HashMap::from([("uri", uri.to_variant())])).to_variant();
    assert_eq!(decode(&reply(0)).unwrap().as_deref(), Some(uri));
    assert_eq!(decode(&reply(1)).unwrap(), None);
    assert!(decode(&reply(2)).is_err());
    assert!(decode(&false.to_variant()).is_err());
}
