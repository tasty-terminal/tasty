//! 공통 새로고침으로 문서를 하나씩 확인한다. 설치와 순서는 docs/dev-guide/plugin-development.md를 따른다.
use serde_json::json;
use std::collections::HashMap;
use tasty_plugin_sdk::{
    BusHandle, EventDispatchCtx, HostHandle, Plugin, SurfaceCreateCtx, SurfaceRestoreCtx,
    SurfaceResult,
};

const NAME: &str = "marker.js";
const MARKER: &str = r#"
(() => {
    const n = Number(document.body.dataset.runs || 0) + 1;
    document.body.dataset.runs = n;
    document.title = 'page ' + document.body.id + ' runs ' + n;
    document.getElementById('marker').textContent = document.title;
})();
"#;

struct Page {
    url: Option<String>,
    step: u8,
}

impl Page {
    fn show(&self, host: &HostHandle, sid: u32) -> tasty_plugin_sdk::Result<()> {
        let script = match &self.url {
            Some(url) => format!(
                r#"<script src="{url}" onerror="document.title=document.getElementById('marker').textContent='blocked'"></script>"#
            ),
            None => format!("<script>{MARKER}</script>"),
        };
        let large = matches!(self.step, 3 | 4);
        let number = if large { 3 } else { self.step };
        let padding = if large {
            " ".repeat(1_100_000)
        } else {
            String::new()
        };
        let html = format!(
            "<!doctype html><title>waiting</title><body id='{number}'><p id='marker'>waiting</p>{script}<!--{padding}-->"
        );
        host.call(
            "webview.set_url",
            json!({
                "surface_id":sid, "url":html, "explicit_reload": self.step == 4
            }),
        )?;
        Ok(())
    }
}

#[derive(Default)]
struct Example {
    host: Option<HostHandle>,
    pages: HashMap<u32, Page>,
}

impl Example {
    fn open(&mut self, sid: u32) -> SurfaceResult {
        let host = self
            .host
            .as_ref()
            .expect("on_start precedes surface creation");
        let url = match host.set_webview_script(sid, NAME, Some(MARKER)) {
            Ok(Some(entry)) => {
                tracing::info!("surface {sid} registration #1 OK ({} bytes)", entry.bytes);
                Some(entry.url)
            }
            Err(e) => {
                tracing::warn!("surface {sid} registration #1 failed ({e}), using inline");
                None
            }
            Ok(None) => unreachable!("registration returns a URL"),
        };
        let page = Page { url, step: 1 };
        if let Err(e) = page.show(host, sid) {
            tracing::warn!("surface {sid} load failed ({e})");
        }
        self.pages.insert(sid, page);
        SurfaceResult::default()
    }
}

impl Plugin for Example {
    fn id(&self) -> &str {
        "org.example.webview-script"
    }
    fn version(&self) -> &str {
        "0.1.0"
    }

    fn on_start(&mut self, host: HostHandle, bus: BusHandle) {
        self.host = Some(host);
        if let Err(e) = bus.subscribe("surface.refresh_requested") {
            tracing::warn!("refresh subscription failed ({e})");
        }
    }

    fn create_surface(&mut self, ctx: SurfaceCreateCtx) -> SurfaceResult {
        self.open(ctx.surface_id)
    }
    fn restore_surface(&mut self, ctx: SurfaceRestoreCtx) -> SurfaceResult {
        self.open(ctx.surface_id)
    }
    fn destroy_surface(&mut self, sid: u32) {
        self.pages.remove(&sid);
    }

    fn on_event(&mut self, ctx: EventDispatchCtx) {
        if ctx.envelope.key != "surface.refresh_requested" {
            return;
        }
        let Some(sid) = ctx.envelope.payload["surface_id"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
        else {
            return;
        };
        let (Some(host), Some(page)) = (&self.host, self.pages.get_mut(&sid)) else {
            return;
        };
        if page.step >= 5 {
            return;
        }
        page.step += 1;
        if page.step == 5 && page.url.is_some() {
            match host.set_webview_script(sid, NAME, None) {
                Ok(_) => tracing::info!("surface {sid} unregistered"),
                Err(e) => {
                    tracing::warn!("surface {sid} removal failed ({e})");
                    return;
                }
            }
        }
        if let Err(e) = page.show(host, sid) {
            tracing::warn!("surface {sid} load failed ({e})");
        }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_ansi(false).init();
    tasty_plugin_sdk::run(Example::default())
}
