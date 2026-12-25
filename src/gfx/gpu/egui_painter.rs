//! 창 하나의 egui 렌더러와, GPU device를 잃었을 때 텍스처를 다시 올릴 원본.
//!
//! egui는 텍스처를 바뀔 때 한 번만 보내고 원본을 보관하지 않는다. 이미지 텍스처는 여기서 받은 것을
//! 쥐고 있고, 크고 자주 바뀌는 글꼴 아틀라스는 egui가 가진 것을 그때 읽는다.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use egui::epaint::{ImageData, ImageDelta};
use egui::{TextureId, TextureOptions};

use super::shared_device::SharedDevice;

/// egui가 글꼴 아틀라스에 쓰는 ID. Context가 처음 만드는 텍스처다.
const FONT_ATLAS: TextureId = TextureId::Managed(0);

/// 텍스처의 갱신과 해제는 이 타입의 메서드로만 한다. 버퍼 갱신과 그리기는 device를 잃었으면 건너뛴다.
/// 나머지는 [`egui_wgpu::Renderer`] 그대로다.
pub(in crate::gfx) struct EguiPainter {
    renderer: egui_wgpu::Renderer,
    textures: LiveTextures,
    shared: Arc<SharedDevice>,
    /// 마지막 [`Self::update_buffers`]가 버퍼를 썼다.
    buffers_ready: bool,
}

impl EguiPainter {
    pub(super) fn new(shared: &Arc<SharedDevice>, format: wgpu::TextureFormat) -> Self {
        Self {
            renderer: renderer(&shared.device, format),
            textures: LiveTextures::default(),
            shared: Arc::clone(shared),
            buffers_ready: false,
        }
    }

    /// 그릴 도형을 버퍼에 쓴다. 같은 프레임의 앞선 제출에서 device를 잃었으면 쓰지 않는다. 그때는 wgpu가
    /// 버퍼를 내주지 않아 egui 렌더러가 패닉한다.
    pub(super) fn update_buffers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        paint_jobs: &[egui::ClippedPrimitive],
        screen: &egui_wgpu::ScreenDescriptor,
    ) {
        self.buffers_ready = !self.shared.is_lost();
        if self.buffers_ready {
            self.renderer
                .update_buffers(device, queue, encoder, paint_jobs, screen);
        }
    }

    /// [`Self::update_buffers`]가 쓴 도형을 그린다. 쓰지 않았으면 그리지 않는다.
    pub(super) fn render(
        &self,
        pass: &mut wgpu::RenderPass<'static>,
        paint_jobs: &[egui::ClippedPrimitive],
        screen: &egui_wgpu::ScreenDescriptor,
    ) {
        if self.buffers_ready {
            self.renderer.render(pass, paint_jobs, screen);
        }
    }

    pub(super) fn update_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        self.textures.set(id, delta);
        self.renderer.update_texture(device, queue, id, delta);
    }

    pub(super) fn free_texture(&mut self, id: &TextureId) {
        self.textures.free(id);
        self.renderer.free_texture(id);
    }

    /// `shared`에서 렌더러를 새로 만들고 살아 있는 텍스처를 모두 올린다.
    pub(super) fn move_to_device(
        &mut self,
        shared: &Arc<SharedDevice>,
        format: wgpu::TextureFormat,
        ctx: &egui::Context,
    ) {
        let (device, queue) = (&shared.device, &shared.queue);
        self.renderer = renderer(device, format);
        self.shared = Arc::clone(shared);
        self.buffers_ready = false;
        for (id, delta) in self.textures.all(ctx) {
            self.renderer.update_texture(device, queue, id, &delta);
        }
    }
}

impl Deref for EguiPainter {
    type Target = egui_wgpu::Renderer;
    fn deref(&self) -> &Self::Target {
        &self.renderer
    }
}

impl DerefMut for EguiPainter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.renderer
    }
}

fn renderer(device: &wgpu::Device, format: wgpu::TextureFormat) -> egui_wgpu::Renderer {
    egui_wgpu::Renderer::new(
        device,
        format,
        egui_wgpu::RendererOptions {
            dithering: false,
            ..Default::default()
        },
    )
}

/// 지금 렌더러에 있는 텍스처의 원본.
#[derive(Default)]
struct LiveTextures {
    /// 글꼴 아틀라스를 뺀 텍스처. 전체 이미지는 egui가 보낸 `Arc`를 나눠 쥔다.
    images: HashMap<TextureId, (Arc<egui::ColorImage>, TextureOptions)>,
    /// 글꼴 아틀라스를 받은 적이 있다. 그 전에는 Context에 읽을 글꼴이 없다.
    fonts: bool,
}

impl LiveTextures {
    fn set(&mut self, id: TextureId, delta: &ImageDelta) {
        if id == FONT_ATLAS {
            self.fonts = true;
            return;
        }
        let ImageData::Color(image) = &delta.image;
        match delta.pos {
            None => {
                self.images.insert(id, (Arc::clone(image), delta.options));
            }
            Some(pos) => {
                if let Some((kept, options)) = self.images.get_mut(&id) {
                    copy_region(Arc::make_mut(kept), pos, image);
                    *options = delta.options;
                }
            }
        }
    }

    fn free(&mut self, id: &TextureId) {
        self.images.remove(id);
    }

    /// 살아 있는 텍스처 전체를 전체 이미지로 돌려준다.
    fn all(&self, ctx: &egui::Context) -> Vec<(TextureId, ImageDelta)> {
        let fonts = self.fonts.then(|| {
            let image = ctx.fonts(|fonts| fonts.image());
            let options = egui::epaint::TextureAtlas::texture_options();
            (FONT_ATLAS, ImageDelta::full(image, options))
        });
        let images = self.images.iter().map(|(id, (image, options))| {
            let image = ImageData::Color(Arc::clone(image));
            (*id, ImageDelta::full(image, *options))
        });
        fonts.into_iter().chain(images).collect()
    }
}

/// `part`를 `image`의 `pos`에 덮어쓴다. `image`를 넘는 부분은 버린다.
fn copy_region(image: &mut egui::ColorImage, pos: [usize; 2], part: &egui::ColorImage) {
    let [width, height] = image.size;
    let [part_width, part_height] = part.size;
    let columns = part_width.min(width.saturating_sub(pos[0]));
    let rows = part_height.min(height.saturating_sub(pos[1]));
    for row in 0..rows {
        let to = (pos[1] + row) * width + pos[0];
        let from = row * part_width;
        image.pixels[to..to + columns].copy_from_slice(&part.pixels[from..from + columns]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, ColorImage};

    fn pass(ctx: &egui::Context, textures: &mut LiveTextures, text: &str) {
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.debug_painter().text(
                egui::Pos2::ZERO,
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::default(),
                Color32::WHITE,
            );
        });
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                textures.set(*id, delta);
            }
        }
        for id in &output.textures_delta.free {
            textures.free(id);
        }
        output.textures_delta.clear();
    }

    fn color(delta: &ImageDelta) -> &ColorImage {
        let ImageData::Color(image) = &delta.image;
        image
    }

    /// 다시 올릴 텍스처는 지금의 글꼴 아틀라스와, 쥐고 있는 손잡이의 이미지 전부다. 놓은 것은 없다.
    #[test]
    fn every_live_texture_is_sent_again_whole() {
        let ctx = egui::Context::default();
        let mut textures = LiveTextures::default();
        assert!(textures.all(&ctx).is_empty());

        let red = ColorImage::filled([4, 3], Color32::RED);
        let kept = ctx.load_texture("kept", red.clone(), TextureOptions::NEAREST);
        let dropped = ctx.load_texture("dropped", red, TextureOptions::LINEAR);
        pass(&ctx, &mut textures, "a");
        drop(dropped);
        // 새 글자는 아틀라스의 일부만 보낸다. 다시 올릴 때는 전체여야 한다.
        pass(&ctx, &mut textures, "bcd");

        let all: HashMap<_, _> = textures.all(&ctx).into_iter().collect();
        assert_eq!(all.len(), 2);
        assert!(all.values().all(ImageDelta::is_whole));
        assert_eq!(*color(&all[&FONT_ATLAS]), ctx.fonts(|f| f.image()));
        assert_eq!(color(&all[&kept.id()]).size, [4, 3]);
        assert_eq!(all[&kept.id()].options, TextureOptions::NEAREST);
    }

    #[test]
    fn a_partial_change_lands_in_the_kept_image() {
        let ctx = egui::Context::default();
        let id = TextureId::Managed(7);
        let mut textures = LiveTextures::default();
        let options = TextureOptions::LINEAR;
        let base = ColorImage::filled([3, 3], Color32::BLACK);
        textures.set(id, &ImageDelta::full(base, options));
        // 오른쪽 아래로 한 칸 넘치는 2x2. 넘친 부분은 버린다.
        let part = ColorImage::filled([2, 2], Color32::RED);
        textures.set(id, &ImageDelta::partial([2, 1], part, options));

        let all = textures.all(&ctx);
        let red: Vec<usize> = color(&all[0].1)
            .pixels
            .iter()
            .enumerate()
            .filter_map(|(at, pixel)| (*pixel == Color32::RED).then_some(at))
            .collect();
        assert_eq!(red, [5, 8]);
    }
}
