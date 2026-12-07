//! Native main and overlay window drawing. The caller supplies the target and ordered
//! primitives, including any clipping applied around plugin popup bodies.
pub fn clear(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, opacity: f32) {
    let bg_alpha = f64::from(opacity);
    let th = tasty_themes::theme();
    let bg = th.bg_panel().to_gpu_rgba();

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("clear_pass"),
    });
    {
        let _clear_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: bg.r() as f64,
                        g: bg.g() as f64,
                        b: bg.b() as f64,
                        a: bg_alpha,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
    }
    crate::terminal_pass::submit_commands(queue, std::iter::once(encoder.finish()));
}

pub fn egui(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut egui_wgpu::Renderer,
    view: &wgpu::TextureView,
    textures_delta: &egui::TexturesDelta,
    paint_jobs: &[egui::ClippedPrimitive],
    screen_descriptor: &egui_wgpu::ScreenDescriptor,
) {
    for (id, image_delta) in &textures_delta.set {
        renderer.update_texture(device, queue, *id, image_delta);
    }

    let mut egui_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("egui_encoder"),
    });

    renderer.update_buffers(
        device,
        queue,
        &mut egui_encoder,
        paint_jobs,
        screen_descriptor,
    );

    {
        let render_pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let mut render_pass = render_pass.forget_lifetime();
        renderer.render(&mut render_pass, paint_jobs, screen_descriptor);
    }

    crate::terminal_pass::submit_commands(queue, std::iter::once(egui_encoder.finish()));
}
