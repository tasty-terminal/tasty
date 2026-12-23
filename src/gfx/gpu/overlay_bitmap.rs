//! Windows does not expose a composited alpha swapchain for the WebView overlay.
//! Reuse the render target and staging buffer until the client area changes.
use super::GpuState;
use crate::webview::overlay_host::OverlayNativeHost;
use std::time::{Duration, Instant};

pub(crate) struct OverlayBitmap {
    pub(super) texture: wgpu::Texture,
    buffer: wgpu::Buffer,
    pitch: u32,
}

fn layout(width: u32, height: u32, limit: u64) -> Option<(u32, u64)> {
    if width == 0 || height == 0 {
        return None;
    }
    let pitch = width
        .checked_mul(4)?
        .checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)?;
    let bytes = u64::from(pitch) * u64::from(height);
    (bytes <= limit).then_some((pitch, bytes))
}

impl OverlayBitmap {
    pub(super) fn new(
        device: &wgpu::Device,
        config: &wgpu::SurfaceConfiguration,
    ) -> Result<Self, String> {
        let (pitch, bytes) = layout(config.width, config.height, device.limits().max_buffer_size)
            .ok_or("layered overlay dimensions exceed the GPU buffer limit")?;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("webview overlay bitmap"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("webview overlay readback"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            texture,
            buffer,
            pitch,
        })
    }

    pub(super) fn present(
        &self,
        gpu: &GpuState,
        host: &dyn OverlayNativeHost,
    ) -> Result<(), String> {
        let size = self.texture.size();
        let mut commands = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("webview overlay copy"),
            });
        commands.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.pitch),
                    rows_per_image: None,
                },
            },
            size,
        );
        gpu.submit_commands([commands.finish()]);
        let slice = self.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |res| {
            drop(tx.send(res));
        });
        // The visibility gate requires this frame, never the previous popup. Stop waiting on a stalled GPU.
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            #[allow(clippy::disallowed_methods)]
            // reason: 읽기 매핑이 끝났는지 상한 안에서 확인한다
            if let Err(e) = gpu.device.poll(wgpu::PollType::Poll) {
                return Err(format!("overlay readback poll failed: {e}"));
            }
            match rx.try_recv() {
                Ok(Ok(())) => break,
                Ok(Err(e)) => return Err(format!("overlay readback failed: {e}")),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err("overlay readback cancelled".into());
                }
                Err(_) if Instant::now() >= deadline => {
                    return Err("overlay readback timed out".into());
                }
                Err(_) => std::thread::yield_now(),
            }
        }
        let result = match slice.get_mapped_range() {
            Ok(pixels) => host.present_bitmap(
                [size.width, size.height],
                self.pitch,
                &pixels,
                self.texture.format() == wgpu::TextureFormat::Rgba8Unorm,
            ),
            Err(e) => Err(format!("overlay readback mapping failed: {e}")),
        };
        self.buffer.unmap();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_alignment_and_device_limit_include_padding() {
        assert_eq!(layout(64, 2, 512), Some((256, 512)));
        assert_eq!(layout(65, 2, 1024), Some((512, 1024)));
        assert_eq!(layout(65, 2, 1023), None);
        assert_eq!(layout(u32::MAX, 1, u64::MAX), None);
        assert_eq!(layout(0, 1, u64::MAX), None);
    }
}
