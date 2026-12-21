use super::super::MainView;
use crate::adapters::ui::input::edit_key::{EditKey, EditKeyHold, Outcome, Release};
use crate::app::command::{DomainIntent, SendPayload};
use crate::runtime::engine::engine_read::EngineRead;
use std::time::Instant;
use tasty_utils::local_path::LocalPathExt as _;
use winit::event::WindowEvent;

/// bracketed paste 시작·본문·끝을 같은 큐 순서로 보낸다.
/// mirror 입력도 원격 PTY로 전달하므로 이미지 업로드 뒤 원격 경로 삽입에 재사용한다.
pub(crate) fn dispatch_paste(w: &mut MainView, surface_id: u32, bracketed: bool, text: String) {
    if text.is_empty() {
        return;
    }
    if bracketed {
        w.state.dispatch_intent(
            DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Bytes(b"\x1b[200~".to_vec()),
            }
            .from_user_shortcut("paste"),
        );
        w.state.dispatch_intent(
            DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Text(text),
            }
            .from_user_shortcut("paste"),
        );
        w.state.dispatch_intent(
            DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Bytes(b"\x1b[201~".to_vec()),
            }
            .from_user_shortcut("paste"),
        );
    } else {
        w.state.dispatch_intent(
            DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Text(text),
            }
            .from_user_shortcut("paste"),
        );
    }
}

/// The complete paste shares one queued generation check, including both bracket markers.
pub(crate) fn dispatch_bound_paste(
    view: &mut MainView,
    surface_id: u32,
    generation: tasty_terminal::ResourceGeneration,
    bracketed: bool,
    text: String,
) {
    let mut bytes = Vec::new();
    if bracketed {
        bytes.extend_from_slice(b"\x1b[200~");
    }
    bytes.extend_from_slice(text.as_bytes());
    if bracketed {
        bytes.extend_from_slice(b"\x1b[201~");
    }
    view.state.dispatch_intent(
        DomainIntent::SendToSurface {
            surface_id,
            payload: SendPayload::Bound { generation, bytes },
        }
        .from_user_shortcut("paste"),
    );
}

/// A terminal paste whose content is still being read. It is delivered only while the surface
/// that was focused at the key press is still focused and still the same surface.
pub(crate) struct PendingPaste {
    id: u64,
    started: Instant,
    cancelled: bool,
    target: Option<crate::runtime::surfaces::surface_binding::SurfaceBinding>,
    scope: crate::adapters::ui::ToastScope,
}

pub(in super::super) struct PasteKey {
    id: u64,
    hold: EditKeyHold<WindowEvent>,
}

/// An absent result only means "still reading" while this request owns the transfer.
fn paste_outcome<T>(
    current: bool,
    result: Option<T>,
    waiting: bool,
    expired: bool,
    deliver: impl FnOnce(T) -> bool,
) -> Option<Outcome> {
    if !current {
        return Some(Outcome::TargetGone);
    }
    match result {
        Some(value) => Some(if deliver(value) {
            Outcome::Acted
        } else {
            Outcome::NotActed
        }),
        None if !waiting => Some(Outcome::TargetGone),
        None if expired => Some(Outcome::TimedOut),
        None => None,
    }
}

/// What a terminal paste did by the time it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalPaste {
    /// Text went to the terminal, or an image paste request was queued for it.
    Delivered,
    /// Nothing went: the clipboard was empty or unreadable, or there was no terminal to take it.
    NotDelivered,
    /// The clipboard is read in the background (X11 or native Wayland); the result is delivered later.
    #[cfg(target_os = "linux")]
    Pending,
}

impl MainView {
    /// 클립보드를 `sid` 터미널에 붙여 넣는다. 포커스를 다시 읽지 않는다.
    pub fn paste_to_terminal_on(
        &mut self,
        engine: &EngineRead<'_>,
        sid: Option<u32>,
    ) -> TerminalPaste {
        let scope = sid
            .map(crate::adapters::ui::ToastScope::Surface)
            .unwrap_or(crate::adapters::ui::ToastScope::Window);
        self.pending_terminal_paste = None;
        let mirror = sid.is_some_and(|id| engine.mirror_workspace_of(id).is_some());
        match self.clipboard.start_paste(mirror) {
            crate::clipboard::terminal::PasteStart::Now(result) => {
                if self.deliver_paste(engine, result, scope, sid) {
                    TerminalPaste::Delivered
                } else {
                    TerminalPaste::NotDelivered
                }
            }
            #[cfg(target_os = "linux")]
            crate::clipboard::terminal::PasteStart::Pending => {
                let target = sid.and_then(|sid| {
                    crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, sid)
                });
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(1);
                self.pending_terminal_paste = Some(PendingPaste {
                    id: NEXT.fetch_add(1, Ordering::Relaxed),
                    started: Instant::now(),
                    cancelled: false,
                    target,
                    scope,
                });
                TerminalPaste::Pending
            }
        }
    }

    pub(in super::super) fn terminal_paste_id(&self) -> Option<u64> {
        self.pending_terminal_paste.as_ref().map(|p| p.id)
    }

    pub(in super::super) fn hold_terminal_paste(
        &mut self,
        before: Option<u64>,
        event: &WindowEvent,
    ) {
        if let Some(id) = self.terminal_paste_id()
            && before != Some(id)
            && self.terminal_paste_key.is_none()
        {
            self.terminal_paste_key = Some(PasteKey {
                id,
                hold: EditKeyHold::new(event.clone(), EditKey::Paste, true),
            });
        }
    }

    pub(in super::super) fn cancel_terminal_paste_target(&mut self) {
        if let Some(p) = self.pending_terminal_paste.as_mut() {
            p.cancelled = true;
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn oldest_terminal_paste_input(&self) -> Option<Instant> {
        self.terminal_paste_key.as_ref()?.hold.oldest_queued_at()
    }

    pub(crate) fn queue_behind_terminal_paste(
        &mut self,
        event: &impl crate::gfx::gpu::edit_keys::LineEntry<WindowEvent>,
        at: Instant,
    ) -> bool {
        let Some(key) = self.terminal_paste_key.as_mut() else {
            return false;
        };
        if !event.queues_behind_hold() && !event.is_pointer() {
            return false;
        }
        key.hold.queue_item(event.line_item(at));
        true
    }

    pub(crate) fn poll_terminal_paste(
        &mut self,
        engine: &EngineRead<'_>,
    ) -> Option<Release<WindowEvent>> {
        let outcome = if self
            .terminal_paste_key
            .as_ref()
            .is_some_and(|key| Some(key.id) != self.terminal_paste_id())
        {
            Outcome::TargetGone
        } else {
            self.poll_terminal_delivery(engine)?
        };
        self.terminal_paste_key
            .take()
            .map(|key| key.hold.resolve(outcome))
    }

    fn poll_terminal_delivery(&mut self, engine: &EngineRead<'_>) -> Option<Outcome> {
        let pending = self.pending_terminal_paste.as_ref()?;
        let current = !pending.cancelled
            && pending_target_is_current(
                pending,
                engine,
                self.base.state.focused,
                self.state.focused_surface_id(engine),
            )
            && (self.terminal_paste_key.is_none() || !self.state.window_keys_to_overlay());
        let result = self.clipboard.poll_paste();
        let waiting = result.is_none() && self.clipboard.paste_pending();
        let expired = pending.started.elapsed() >= crate::file::drag::PASTE_LIMIT;
        let sid = pending.target.as_ref().map(|t| t.surface_id());
        let scope = pending.scope.clone();
        let outcome = paste_outcome(current, result, waiting, expired, |result| {
            self.deliver_paste(engine, result, scope.clone(), sid)
        })?;
        self.pending_terminal_paste = None;
        if outcome == Outcome::Acted {
            self.record_paste_typing(engine, sid, Instant::now());
        } else if outcome == Outcome::TimedOut {
            self.state.clipboard_error_toast(
                &crate::clipboard::error::ClipboardError::TransferFailed(
                    "terminal clipboard timed out".into(),
                ),
                scope,
            );
        }
        #[cfg(target_os = "linux")]
        self.clipboard.discard_paste_image();
        Some(outcome)
    }

    /// A terminal paste is being read; the event loop keeps polling.
    pub(crate) fn terminal_paste_pending(&self) -> bool {
        self.pending_terminal_paste.is_some() || self.terminal_paste_key.is_some()
    }

    fn deliver_paste(
        &mut self,
        engine: &EngineRead<'_>,
        result: Result<
            Option<crate::clipboard::context::PasteContent>,
            crate::clipboard::error::ClipboardError,
        >,
        scope: crate::adapters::ui::ToastScope,
        sid: Option<u32>,
    ) -> bool {
        let content = match result {
            Ok(content) => content,
            Err(error) => {
                self.state.clipboard_error_toast(&error, scope);
                return false;
            }
        };
        let mirror = sid.and_then(|surface| engine.mirror_workspace_of(surface));
        if let Some(path) = mirror.and_then(|workspace| {
            let paste = engine.mirror_capture_paste(workspace)?;
            let now = crate::clipboard::context::paste_fingerprint(content.as_ref());
            paste.path_for(now).map(str::to_string)
        }) {
            return self.paste_text_to(engine, sid, path);
        }
        let Some(content) = content else {
            return false;
        };
        let content = if mirror.is_some() {
            self.replace_local_capture_path(content)
        } else {
            content
        };
        let image = match content {
            crate::clipboard::context::PasteContent::Text(text) => {
                return self.paste_text_to(engine, sid, text);
            }
            crate::clipboard::context::PasteContent::Image(image) => image,
        };
        let Some(sid) = sid else {
            return false;
        };
        let Some(bracketed) = engine.terminals.get(sid).map(|t| t.bracketed_paste()) else {
            return false;
        };

        let Some(target) =
            crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, sid)
        else {
            return false;
        };
        match encode_clipboard_image_as_png(&image) {
            Ok(png_bytes) => {
                self.state.dispatch_intent(
                    crate::intent::Intent::Engine(
                        crate::app::engine_action::EngineAction::PasteImage {
                            target,
                            view: self.base.state.identity(),
                            bracketed,
                            file_name: clipboard_image_file_name(),
                            png_bytes,
                            queue_ticket: None,
                        },
                    )
                    .from_user_shortcut("paste"),
                );
                self.last_terminal_paste_at = Some(std::time::Instant::now());
                true
            }
            Err(error) => {
                self.state.clipboard_error_toast(
                    &crate::clipboard::error::ClipboardError::TransferFailed(error.to_string()),
                    scope,
                );
                false
            }
        }
    }
}

impl MainView {
    /// Sends `text` to the `sid` terminal. False when there is no text or no terminal.
    fn paste_text_to(&mut self, engine: &EngineRead<'_>, sid: Option<u32>, text: String) -> bool {
        let bracketed = sid
            .and_then(|sid| engine.terminals.get(sid))
            .map(|t| t.bracketed_paste());
        let (Some(sid), Some(bracketed)) = (sid, bracketed) else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        dispatch_paste(self, sid, bracketed, text);
        self.last_terminal_paste_at = Some(std::time::Instant::now());
        true
    }

    /// 로컬 캡처는 이 머신의 저장 경로와 이미지를 함께 올린다. 원격은 그 경로를 읽지 못하므로
    /// mirror에는 텍스트 대신 이미지를 보낸다. 이미지를 읽지 못하면 원래 텍스트를 쓴다.
    fn replace_local_capture_path(
        &mut self,
        content: crate::clipboard::context::PasteContent,
    ) -> crate::clipboard::context::PasteContent {
        use crate::clipboard::context::PasteContent;
        let PasteContent::Text(text) = &content else {
            return content;
        };
        let captures = tasty_utils::path::tasty_home().map(|home| home.join_local("screenshots"));
        if !captures.is_some_and(|dir| is_capture_path(text, &dir)) {
            return content;
        }
        match self.clipboard.get_image() {
            Ok(Some(image)) => PasteContent::Image(image),
            Ok(None) => content,
            Err(error) => {
                tracing::warn!("mirror paste: capture image read failed: {error}");
                content
            }
        }
    }
}

/// The paste's window still has keyboard focus, and its surface is still the focused one and the
/// same surface generation. A paste starts only from a key press, so its window had focus then. A
/// paste asked with no focused surface stays undeliverable.
fn pending_target_is_current(
    pending: &PendingPaste,
    engine: &EngineRead<'_>,
    window_focused: bool,
    focused: Option<u32>,
) -> bool {
    let target = pending.target.as_ref();
    still_targeted(
        target.map(|t| t.surface_id()),
        window_focused,
        focused,
        || {
            target.is_some_and(|t| {
                t.current_in(engine) && !engine.live.suppresses_body_input(t.surface_id())
            })
        },
    )
}

fn still_targeted(
    asked: Option<u32>,
    window_focused: bool,
    focused: Option<u32>,
    same: impl FnOnce() -> bool,
) -> bool {
    window_focused && asked.is_some() && asked == focused && same()
}

/// 캡처 저장 폴더 바로 아래의 파일 경로인가.
fn is_capture_path(text: &str, captures: &std::path::Path) -> bool {
    std::path::Path::new(text).parent() == Some(captures)
}

/// `paste-<ms>.png` 파일명 규약 — 로컬 temp 파일명과 원격 저장 basename 이 공유.
fn clipboard_image_file_name() -> String {
    let timestamp = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .unwrap_or_default()
        .as_millis();
    format!("paste-{}.png", timestamp)
}

/// Encode clipboard image data (RGBA) as PNG into an in-memory byte buffer.
/// mirror 업로드는 파일을 거치지 않고 이 바이트를 bulk 파일 전송 채널로 바로 올린다.
fn encode_clipboard_image_as_png(image: &arboard::ImageData<'_>) -> anyhow::Result<Vec<u8>> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, image.width as u32, image.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image.bytes)?;
        writer.finish()?;
    }
    Ok(buf)
}

impl MainView {
    /// Returns write success, independently of whether the input action was handled.
    pub(crate) fn copy_text(
        &mut self,
        text: &str,
        primary: bool,
        toast: crate::clipboard::copy::CopyToast,
        hint: Vec<String>,
        scope: crate::adapters::ui::ToastScope,
    ) -> bool {
        crate::clipboard::copy::copy_text(
            &mut self.clipboard,
            &mut self.state.toasts,
            text,
            primary,
            toast,
            hint,
            scope,
        )
    }

    /// Writes what a plugin popup text field of this window copied or cut through the copy door.
    /// A popup belongs to no surface, so the toast is window wide.
    pub(crate) fn copy_plugin_popup_text(&mut self, text: &str) {
        self.copy_text(
            text,
            false,
            crate::clipboard::copy::CopyToast::Copied,
            Vec::new(),
            crate::adapters::ui::ToastScope::Window,
        );
        self.base.mark_dirty();
    }

    /// Writes what an egui widget of this window copied through the copy door. Runs after both
    /// render outcomes, because egui ran before presenting.
    pub(in super::super) fn copy_egui_text(&mut self) {
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.state.toasts,
        ) {
            self.base.mark_dirty();
        }
    }
}

impl crate::state::MainViewState {
    pub(crate) fn clipboard_error_toast(
        &mut self,
        error: &crate::clipboard::error::ClipboardError,
        scope: crate::adapters::ui::ToastScope,
    ) {
        crate::clipboard::copy::error_toast(&mut self.toasts, error, scope);
    }

    pub(crate) fn clipboard_copy_feedback(
        &mut self,
        result: Result<(), crate::clipboard::error::ClipboardError>,
        toast: crate::clipboard::copy::CopyToast,
        hint: Vec<String>,
        scope: crate::adapters::ui::ToastScope,
    ) -> bool {
        crate::clipboard::copy::copy_feedback(&mut self.toasts, result, toast, hint, scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_paste_releases_the_key_once_and_preserves_following_input() {
        use crate::adapters::ui::input::edit_key::LineItem;
        let decide = |current, result, waiting, expired| {
            paste_outcome(
                current,
                result,
                waiting,
                expired,
                |read: Result<&str, ()>| {
                    assert!(current);
                    read.is_ok_and(|s| !s.is_empty())
                },
            )
        };
        assert_eq!(decide(true, None, true, false), None);
        for (state, replay) in [
            (decide(true, Some(Ok("")), false, false), true),
            (decide(true, Some(Err(())), false, false), true),
            (decide(true, None, true, true), true),
            (decide(true, Some(Ok("abc")), false, false), false),
            (decide(true, None, false, true), false),
            (decide(false, Some(Ok("")), false, false), false),
            (decide(false, None, true, true), false),
        ] {
            let mut key = EditKeyHold::new(1, EditKey::Paste, true);
            let at = Instant::now();
            key.queue_item(LineItem::Event(2, at));
            let (original, rest) = key.resolve(state.unwrap()).split();
            assert_eq!(original, replay.then_some((1, EditKey::Paste)));
            assert!(matches!(rest.as_slice(), [LineItem::Event(2,t)] if *t == at));
        }
    }

    /// Given 붙여넣기를 읽는 중, When 포커스가 바뀌거나 surface가 바뀌었다, Then 늦은 결과는 버린다.
    #[test]
    fn a_late_paste_reaches_only_the_surface_still_focused() {
        assert!(still_targeted(Some(3), true, Some(3), || true));
        assert!(!still_targeted(Some(3), true, Some(4), || true));
        assert!(!still_targeted(Some(3), true, None, || true));
        assert!(!still_targeted(Some(3), true, Some(3), || false));
        assert!(!still_targeted(None, true, None, || true));
    }

    /// Given 붙여넣기를 읽는 중, When 대상 surface 를 최소화했다, Then 늦은 결과는 그 본문에 넣지 않는다.
    #[test]
    fn a_late_paste_is_dropped_once_its_surface_is_minimized() {
        use crate::core::display_mode::SurfaceDisplayMode;
        let (_state, mut session) = crate::state::tests::test_state();
        let sid = session
            .read()
            .workspace_at(0)
            .expect("workspace")
            .all_surface_ids()[0];
        let pending = PendingPaste {
            id: 1,
            started: Instant::now(),
            cancelled: false,
            target: crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(
                &session.read(),
                sid,
            ),
            scope: crate::adapters::ui::ToastScope::Window,
        };
        assert!(pending_target_is_current(
            &pending,
            &session.read(),
            true,
            Some(sid)
        ));
        session
            .borrow_mut()
            .live
            .display_modes
            .set(sid, SurfaceDisplayMode::Minimized);
        assert!(!pending_target_is_current(
            &pending,
            &session.read(),
            true,
            Some(sid)
        ));
    }

    /// Given 창 A에서 붙여넣기를 읽는 중, When 키보드 포커스가 다른 창이나 앱으로 갔다(A 안의
    /// surface 선택은 그대로), Then 늦은 결과와 실패 토스트를 A에 전달하지 않는다.
    #[test]
    fn a_late_paste_is_dropped_once_its_window_loses_focus() {
        assert!(!still_targeted(Some(3), false, Some(3), || true));
    }

    #[test]
    fn only_a_file_directly_in_the_capture_folder_is_a_capture_path() {
        let captures = std::path::Path::new("fixture-home").join_local("screenshots");
        let shot = captures.join_local("screenshot-1.png");
        assert!(is_capture_path(&shot.to_string_lossy(), &captures));
        assert!(!is_capture_path("screenshot-1.png", &captures));
        assert!(!is_capture_path(
            &captures
                .join_local("nested")
                .join_local("a.png")
                .to_string_lossy(),
            &captures
        ));
        assert!(!is_capture_path("some copied text", &captures));
    }

    /// PNG로 인코딩한 크기·RGBA 픽셀이 원본과 같은지 확인한다.
    #[test]
    fn encode_clipboard_image_as_png_roundtrips_rgba() {
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, // (0,0) red
            0, 255, 0, 255, // (1,0) green
            0, 0, 255, 255, // (0,1) blue
            0, 0, 0, 0, // (1,1) transparent
        ];
        let image = arboard::ImageData {
            width: 2,
            height: 2,
            bytes: std::borrow::Cow::Owned(rgba.clone()),
        };

        let png_bytes = encode_clipboard_image_as_png(&image).expect("encode");

        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG 시그니처");

        let decoder = png::Decoder::new(std::io::Cursor::new(&png_bytes));
        let mut reader = decoder.read_info().expect("read_info");
        let mut out = vec![0u8; rgba.len()];
        let info = reader.next_frame(&mut out).expect("next_frame");
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 2);
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(out, rgba, "RGBA 픽셀 동일");
    }

    /// 파일명 규약이 `paste-` 접두 + `.png` 확장자를 유지하는지(원격 저장 basename 공유).
    #[test]
    fn clipboard_image_file_name_convention() {
        let name = clipboard_image_file_name();
        assert!(name.starts_with("paste-"), "paste- 접두: {name}");
        assert!(name.ends_with(".png"), ".png 확장자: {name}");
    }
}
