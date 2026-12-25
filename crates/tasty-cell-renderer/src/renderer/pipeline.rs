use super::CellRenderer;
use super::shaders::{BG_SHADER, GLYPH_SHADER, LINE_SHADER};
use super::types::{BgInstance, GlyphInstance, LineInstance, Uniforms, ViewportSize};
use tasty_font::{FontConfig, FontRequest, GlyphAtlas};
use tasty_type_geometry::length::PhysicalPx;

/// device 하나에 묶인 자원. 처음 만들 때와 새 device로 옮길 때([`CellRenderer::move_to_device`]) 함께 만든다.
struct DeviceParts {
    bg_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bg_bind_group_layout: wgpu::BindGroupLayout,
    glyph_bind_group_layout: wgpu::BindGroupLayout,
    bg_bind_group: wgpu::BindGroup,
    glyph_bind_group: wgpu::BindGroup,
    bg_instance_buffer: wgpu::Buffer,
    glyph_instance_buffer: wgpu::Buffer,
    max_instances: usize,
    atlas: GlyphAtlas,
}

impl DeviceParts {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        cell_size: [f32; 2],
        viewport: ViewportSize,
    ) -> Self {
        let atlas = GlyphAtlas::new(device);

        // 큰 화면을 위한 초기 용량. 필요하면 업로드 때 늘린다.
        let max_instances = 500 * 250;

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cell_uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bg_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bg_instances"),
            size: (max_instances * std::mem::size_of::<BgInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let glyph_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glyph_instances"),
            size: (max_instances * std::mem::size_of::<GlyphInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bg_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("bg_bind_group_layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let glyph_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glyph_bind_group_layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let bg_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg_bind_group"),
            layout: &bg_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let glyph_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glyph_bind_group"),
            layout: &glyph_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas.sampler),
                },
            ],
        });

        let bg_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bg_pipeline_layout"),
            bind_group_layouts: &[Some(&bg_bind_group_layout)],
            immediate_size: 0,
        });

        let quad_pipeline = |label: &'static str,
                             source: &'static str,
                             array_stride,
                             attributes: &[wgpu::VertexAttribute]| {
            let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&bg_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &quad_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes,
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &quad_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: surface_format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let bg_pipeline = quad_pipeline(
            "bg_pipeline",
            BG_SHADER,
            size_of::<BgInstance>() as u64,
            &wgpu::vertex_attr_array![0=> Float32x2,1=>Float32x2,2=>Float32x4],
        );
        let line_pipeline = quad_pipeline(
            "line_pipeline",
            LINE_SHADER,
            size_of::<LineInstance>() as u64,
            &wgpu::vertex_attr_array![0=> Float32x2,1=>Float32x2,2=>Float32x4,3=>Float32x3],
        );

        let glyph_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glyph_shader"),
            source: wgpu::ShaderSource::Wgsl(GLYPH_SHADER.into()),
        });

        let glyph_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("glyph_pipeline_layout"),
                bind_group_layouts: &[Some(&glyph_bind_group_layout)],
                immediate_size: 0,
            });

        let glyph_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glyph_pipeline"),
            layout: Some(&glyph_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &glyph_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GlyphInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            offset: 0,
                            shader_location: 0,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 8,
                            shader_location: 1,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 16,
                            shader_location: 2,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 24,
                            shader_location: 3,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 32,
                            shader_location: 4,
                            format: wgpu::VertexFormat::Float32x4,
                        },
                        wgpu::VertexAttribute {
                            offset: 48,
                            shader_location: 5,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 56,
                            shader_location: 6,
                            format: wgpu::VertexFormat::Float32x2,
                        },
                        wgpu::VertexAttribute {
                            offset: 64,
                            shader_location: 7,
                            format: wgpu::VertexFormat::Uint32,
                        },
                    ],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &glyph_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let uniforms = viewport.uniforms(cell_size);
        queue.write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        Self {
            bg_pipeline,
            line_pipeline,
            glyph_pipeline,
            uniform_buffer,
            bg_bind_group_layout,
            glyph_bind_group_layout,
            bg_bind_group,
            glyph_bind_group,
            bg_instance_buffer,
            glyph_instance_buffer,
            max_instances,
            atlas,
        }
    }
}

impl CellRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        font_config: FontConfig,
        viewport: ViewportSize,
    ) -> Self {
        let cell_size = [
            font_config.metrics.cell_width,
            font_config.metrics.cell_height,
        ];
        let parts = DeviceParts::new(device, queue, surface_format, cell_size, viewport);
        let (cell_height, baseline) = (
            font_config.metrics.cell_height,
            font_config.metrics.baseline,
        );
        Self {
            bg_pipeline: parts.bg_pipeline,
            line_pipeline: parts.line_pipeline,
            decorations: Default::default(),
            last_frame_line_draws: Default::default(),
            glyph_pipeline: parts.glyph_pipeline,
            uniform_buffer: parts.uniform_buffer,
            _bg_bind_group_layout: parts.bg_bind_group_layout,
            _glyph_bind_group_layout: parts.glyph_bind_group_layout,
            bg_bind_group: parts.bg_bind_group,
            glyph_bind_group: parts.glyph_bind_group,
            bg_instance_buffer: parts.bg_instance_buffer,
            glyph_instance_buffer: parts.glyph_instance_buffer,
            max_instances: parts.max_instances,
            font_config,
            atlas: parts.atlas,
            bg_instances: Vec::with_capacity(300 * 100),
            glyph_instances: Vec::with_capacity(300 * 100),
            surface_ranges: Vec::with_capacity(8),
            current_viewport_offset: [0.0, 0.0],
            current_line_geometry: super::cell_decor::LineGeometry::new(
                PhysicalPx(cell_height),
                PhysicalPx(baseline),
                None,
            ),
            last_frame_bg_draws: std::cell::Cell::new(0),
            last_frame_glyph_draws: std::cell::Cell::new(0),
            changes: Default::default(),
            tracked_surface: None,
            reuse: Default::default(),
            #[cfg(debug_assertions)]
            font_updates: 0,
        }
    }

    /// 옛 device를 잃어 `device`에서 GPU 자원을 다시 만든다. 글꼴과 셀 크기는 그대로다. 쌓아 둔
    /// 인스턴스는 옛 아틀라스의 좌표라 버리므로, 다음 프레임은 `begin_frame`부터 다시 쌓아야 한다.
    pub fn move_to_device(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        viewport: ViewportSize,
    ) {
        let cell_size = [
            self.font_config.metrics.cell_width,
            self.font_config.metrics.cell_height,
        ];
        let parts = DeviceParts::new(device, queue, surface_format, cell_size, viewport);
        self.bg_pipeline = parts.bg_pipeline;
        self.line_pipeline = parts.line_pipeline;
        self.glyph_pipeline = parts.glyph_pipeline;
        self.uniform_buffer = parts.uniform_buffer;
        self._bg_bind_group_layout = parts.bg_bind_group_layout;
        self._glyph_bind_group_layout = parts.glyph_bind_group_layout;
        self.bg_bind_group = parts.bg_bind_group;
        self.glyph_bind_group = parts.glyph_bind_group;
        self.bg_instance_buffer = parts.bg_instance_buffer;
        self.glyph_instance_buffer = parts.glyph_instance_buffer;
        self.max_instances = parts.max_instances;
        self.atlas = parts.atlas;
        self.decorations = Default::default();
        self.reuse = Default::default();
        self.bg_instances.clear();
        self.glyph_instances.clear();
        self.surface_ranges.clear();
    }

    /// Update font configuration (font size and/or family changed).
    /// Resets the glyph atlas and re-measures cell metrics.
    pub fn update_font(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, font: &FontRequest) {
        self.font_config.reconfigure(font);
        #[cfg(debug_assertions)]
        {
            self.font_updates += 1;
        }
        self.atlas = GlyphAtlas::new(device);
        self.reuse = Default::default();

        let glyph_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glyph_bind_group_layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        self.glyph_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glyph_bind_group"),
            layout: &glyph_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.atlas.sampler),
                },
            ],
        });

        let uniforms = Uniforms {
            cell_size: [
                self.font_config.metrics.cell_width,
                self.font_config.metrics.cell_height,
            ],
            viewport_size: [0.0, 0.0], // will be updated on next resize
        };
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
    }
}
