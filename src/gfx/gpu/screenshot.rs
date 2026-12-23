use tasty_model::{PhysicalPx, PhysicalRect};

use super::GpuState;

/// Convert a padded BGRA readback buffer into a tightly-packed RGB pixel
/// buffer suitable for PNG encoding.
fn bgra_to_rgb(data: &[u8], width: u32, height: u32, padded_bytes_per_row: u32) -> Vec<u8> {
    let bytes_per_pixel = 4u32;
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    for row in 0..height {
        let offset = (row * padded_bytes_per_row) as usize;
        for col in 0..width {
            let px = offset + (col * bytes_per_pixel) as usize;
            // BGRA → RGB
            pixels.push(data[px + 2]); // R
            pixels.push(data[px + 1]); // G
            pixels.push(data[px]); // B
        }
    }
    pixels
}

/// Write `pixels` (tightly-packed RGB) to `path` as a PNG. Failures are
/// logged, not propagated — screenshot capture is best-effort.
fn write_png(pixels: &[u8], width: u32, height: u32, path: &std::path::Path) {
    if let Ok(file) = std::fs::File::create(path) {
        let writer = std::io::BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            if let Err(e) = writer.write_image_data(pixels) {
                tracing::warn!("screenshot write_image_data failed: {e}");
            } else {
                tracing::info!("screenshot saved to {}", path.display());
            }
        }
    }
}

type Save = Box<dyn FnOnce() + Send>;

/// Writes the captures of every window on one thread, in the order they were taken. Two captures
/// may name the same file: the later one must end up in it, and two writers would mix their bytes.
struct Saves(std::sync::Mutex<Option<std::sync::mpsc::Sender<Save>>>);

static SAVES: Saves = Saves::new();
static SAVES_POISONED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Saves {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    /// Queues `save` without waiting. The thread starts with the first capture.
    fn push(&self, save: Save) -> std::io::Result<()> {
        let mut queue = tasty_utils::poison::recover_mutex(
            self.0.lock(),
            "the screenshot save queue",
            &SAVES_POISONED,
        );
        let save = match queue.as_ref() {
            Some(saves) => match saves.send(save) {
                Ok(()) => return Ok(()),
                // The thread ended with a panic, which the panic hook logged.
                Err(unsent) => unsent.0,
            },
            None => save,
        };
        let (saves, jobs) = std::sync::mpsc::channel::<Save>();
        std::thread::Builder::new()
            .name("screenshot".into())
            .spawn(move || {
                for save in jobs {
                    save();
                }
            })?;
        saves
            .send(save)
            .map_err(|_| std::io::Error::other("the screenshot thread ended"))?;
        *queue = Some(saves);
        Ok(())
    }
}

/// Longest wait for the GPU to finish the copy. A lost device may never report it.
const MAP_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Map `buffer` for CPU read, wait until the map completes, and copy the mapped bytes out (so the
/// buffer can be unmapped before returning). Returns `None` if the map failed or never completed.
fn map_and_read(queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Option<Vec<u8>> {
    let buffer_slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
        if let Err(e) = tx.send(result) {
            tracing::warn!("screenshot map_async result send failed: {e}");
        }
    });
    crate::stall_watchdog::StallSite::Readback.take();
    let deadline = std::time::Instant::now() + MAP_LIMIT;
    // An empty submission collects finished work without waiting. A blocking poll would keep device
    // locks that the window thread needs while it draws, and it panics on a lost device.
    let mapped = loop {
        queue.submit([]);
        match rx.recv_timeout(std::time::Duration::from_millis(2)) {
            Ok(result) => break result.is_ok(),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if std::time::Instant::now() < deadline => {}
            Err(_) => break false,
        }
    };
    if !mapped {
        return None;
    }
    let data = buffer_slice.get_mapped_range().ok()?;
    let owned = data.to_vec();
    drop(data);
    buffer.unmap();
    Some(owned)
}

impl GpuState {
    /// Capture a texture of the given pixel dimensions to a PNG file.
    ///
    /// The texture must be a non-sRGB BGRA target (swapchain frame or offscreen
    /// surface texture) with `COPY_SRC` usage. `width`/`height` are the texture's
    /// pixel size — for the swapchain pass this is `self.size`, for an offscreen
    /// surface capture it is the surface's own pixel size.
    ///
    /// Only the copy is submitted here. The [`Saves`] thread waits for the GPU, converts the pixels
    /// and writes the file, so neither the readback nor a slow target disk holds the window.
    pub(super) fn capture_frame_to_png(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
        path: &std::path::Path,
    ) {
        let (buffer, padded_bytes_per_row) =
            self.copy_texture_to_readback_buffer(texture, width, height);
        let queue = self.queue.clone();
        let path = path.to_path_buf();
        let finish = move || {
            let Some(data) = map_and_read(&queue, &buffer) else {
                tracing::warn!("failed to capture screenshot");
                return;
            };
            let pixels = bgra_to_rgb(&data, width, height, padded_bytes_per_row);
            write_png(&pixels, width, height, &path);
        };
        // Tests read the file right after this call.
        if cfg!(test) {
            return finish();
        }
        if let Err(e) = SAVES.push(Box::new(finish)) {
            tracing::warn!("cannot start the screenshot thread: {e}");
        }
    }

    /// Copy `texture` into a freshly allocated readback buffer (rows padded to
    /// wgpu's 256-byte row alignment) and submit the copy. Returns the buffer
    /// and its per-row stride (needed to de-pad during [`bgra_to_rgb`]).
    fn copy_texture_to_readback_buffer(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> (wgpu::Buffer, u32) {
        let bytes_per_pixel = 4u32;
        let unpadded_bytes_per_row = width * bytes_per_pixel;
        let padded_bytes_per_row = (unpadded_bytes_per_row + 255) & !255;

        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screenshot_buffer"),
            size: (padded_bytes_per_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("screenshot_encoder"),
            });

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.submit_commands(std::iter::once(encoder.finish()));
        (buffer, padded_bytes_per_row)
    }

    /// Capture a single terminal surface to PNG via an offscreen render pass.
    ///
    /// The surface is drawn to a dedicated texture sized to its own terminal grid
    /// (`cols × rows` cells), independent of the swapchain, the visible tab, and
    /// focus — nothing about the on-screen frame or user state changes. This is
    /// the focus-independent primitive behind the agent `ui.screenshot`
    /// `{surface_id}` path.
    ///
    /// The shared renderer's projection uniform is briefly retargeted to the
    /// offscreen size and restored to `self.size` before returning, so the next
    /// visible frame renders unchanged.
    pub(super) fn capture_surface_to_png(
        &mut self,
        display: crate::state::terminal_view::TerminalDisplay,
        reverse_screen_enabled: bool,
        path: &std::path::Path,
    ) {
        let content = display.frame;
        let (texture, view, width, height, clear) = {
            let (cols, rows) = content.dimensions();
            let cw = self.renderer.cell_width();
            let ch = self.renderer.cell_height();
            let max_dim = self.device.limits().max_texture_dimension_2d;
            let width = ((cols as f32 * cw).ceil() as u32).clamp(1, max_dim);
            let height = ((rows as f32 * ch).ceil() as u32).clamp(1, max_dim);

            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("surface_screenshot_target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // Same format as the swapchain so the terminal pipelines and the
                // BGRA→RGB readback in `capture_frame_to_png` stay valid.
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

            // Retarget the projection uniform to the offscreen size (rect placed at
            // origin below). Restored to `self.size` at the end of this method.
            self.renderer.resize(&self.queue, width, height);

            let theme = crate::theme::theme();
            let term_surface = theme.surface("terminal");
            let ansi = theme.ansi_palette();
            let bg = term_surface.unfocused_bg.to_gpu_rgba();
            let fg = term_surface.unfocused_fg.to_gpu_rgba();
            let clear = theme.bg_panel().to_gpu_rgba();

            self.renderer.begin_frame();
            let rect = PhysicalRect {
                x: PhysicalPx(0.0),
                y: PhysicalPx(0.0),
                width: PhysicalPx(width as f32),
                height: PhysicalPx(height as f32),
            };
            self.renderer.append_terminal_viewport(
                &content,
                &self.queue,
                &rect,
                &ansi,
                bg,
                fg,
                false, // no cursor overlay in a static capture
                None,  // selection
                None,  // vi cursor
                None,  // preedit
                None,  // link hover
                None,  // search highlights
                reverse_screen_enabled,
            );
            (texture, view, width, height, clear)
        };
        self.renderer.flush_buffers(&self.device, &self.queue);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("surface_screenshot_pass"),
            });
        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("surface_screenshot_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear.r() as f64,
                            g: clear.g() as f64,
                            b: clear.b() as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.renderer.render_all(&mut render_pass, width, height);
        }
        self.submit_commands(std::iter::once(encoder.finish()));

        self.capture_frame_to_png(&texture, width, height, path);

        // Restore the projection uniform for the visible frame.
        self.renderer
            .resize(&self.queue, self.size.width, self.size.height);
    }
}

#[cfg(test)]
mod tests {
    use super::Saves;
    use std::sync::mpsc::channel;
    use std::time::Duration;
    use tasty_utils::local_path::LocalPathExt as _;

    /// A later capture of the same file waits for a slow earlier one and is what the file keeps.
    #[test]
    fn captures_of_one_file_are_written_in_the_order_they_were_taken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("same.png");
        let saves = Saves::new();
        let (release, held) = channel::<()>();
        let (done, writes) = channel();
        for (value, wait) in [("first", Some(held)), ("second", None)] {
            let (path, done) = (path.clone(), done.clone());
            saves
                .push(Box::new(move || {
                    if let Some(held) = wait {
                        held.recv().ok();
                    }
                    std::fs::write(&path, value).unwrap();
                    done.send(value).unwrap();
                }))
                .unwrap();
        }
        // The first save cannot finish before this release, whatever the second one does.
        let early = writes.recv_timeout(Duration::from_millis(200));
        assert!(
            early.is_err(),
            "{early:?} was written past the held capture"
        );
        drop(release);
        let limit = Duration::from_secs(10);
        let order = [(); 2].map(|()| writes.recv_timeout(limit).unwrap());
        assert_eq!(order, ["first", "second"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
    }
}
