//! Linear HDR bloom. Only highlights feed the downsampled levels, so glare
//! follows the visible part of an aperture, including partial occlusion.
use super::{COLOR, HDR, Target};
use wgpu::*;

pub fn noise(device: &Device, queue: &Queue) -> TextureView {
    // A repeatable lattice of random values. Trilinear filtering interpolates
    // adjacent cells in hardware, including across the periodic boundary.
    const N: u32 = 64;
    let size = Extent3d { width: N, height: N, depth_or_array_layers: N };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("haze noise"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D3,
        format: TextureFormat::R8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut seed = 0x9e3779b9u32;
    let data: Vec<_> = (0..N * N * N)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    queue.write_texture(
        texture.as_image_copy(),
        &data,
        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(N), rows_per_image: Some(N) },
        size,
    );
    texture.create_view(&Default::default())
}

pub struct Pyramid {
    levels: Vec<TextureView>,
    flare: TextureView,
}

impl Pyramid {
    pub fn new(device: &Device, w: u32, h: u32) -> Self {
        let width = (w / 2).max(1);
        let height = (h / 2).max(1);
        let count = (width.max(height).ilog2() + 1).min(7);
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("glare pyramid"),
            size: Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: count,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: HDR,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let levels = (0..count)
            .map(|base_mip_level| {
                texture.create_view(&TextureViewDescriptor {
                    base_mip_level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let flare = device
            .create_texture(&TextureDescriptor {
                label: Some("aperture streaks"),
                size: Extent3d { width: (w / 4).max(1), height: (h / 4).max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Self { levels, flare }
    }
}

pub struct Pass {
    layout: BindGroupLayout,
    sampler: Sampler,
    extract: RenderPipeline,
    flare: RenderPipeline,
    shrink: RenderPipeline,
    display: RenderPipeline,
    expand: RenderPipeline,
}

impl Pass {
    pub fn new(device: &Device, view: &BindGroupLayout) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("glare"),
            source: ShaderSource::Wgsl(include_str!("post.wgsl").into()),
        });
        let input = |binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                input(0),
                input(1),
                input(3),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(view), Some(&layout)],
            immediate_size: 0,
        });
        let create = |fs, format: TextureFormat| {
            let mut color: ColorTargetState = format.into();
            if fs == "expand" {
                color.blend = Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::One,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                    alpha: BlendComponent::REPLACE,
                });
            }
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some("fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &[Some(color)],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                multisample: Default::default(),
                depth_stencil: None,
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            layout,
            sampler,
            extract: create("extract", HDR),
            flare: create("streaks", HDR),
            shrink: create("shrink", HDR),
            expand: create("expand", HDR),
            display: create("display", COLOR),
        }
    }

    pub fn encode(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        view: &BindGroup,
        target: &Target,
        bloom: bool,
        flare: bool,
    ) {
        let mut draw = |pipeline: &RenderPipeline,
                        src: &TextureView,
                        glow: &TextureView,
                        streaks: &TextureView,
                        dest: &TextureView,
                        load| {
            let textures = device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    BindGroupEntry { binding: 0, resource: BindingResource::TextureView(src) },
                    BindGroupEntry { binding: 1, resource: BindingResource::TextureView(glow) },
                    BindGroupEntry { binding: 2, resource: BindingResource::Sampler(&self.sampler) },
                    BindGroupEntry { binding: 3, resource: BindingResource::TextureView(streaks) },
                ],
            });
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("glare and display"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: dest,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations { load, store: StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, view, &[]);
            pass.set_bind_group(1, &textures, &[]);
            pass.draw(0..3, 0..1);
        };
        let clear = LoadOp::Clear(Color::BLACK);
        if bloom || flare {
            let mut prev = &target.scene;
            for (i, dest) in target.post.levels.iter().enumerate() {
                draw(if i == 0 { &self.extract } else { &self.shrink }, prev, prev, prev, dest, clear);
                if !bloom && i == 1 {
                    break;
                }
                prev = dest;
            }
            if flare {
                let src = &target.post.levels[1.min(target.post.levels.len() - 1)];
                draw(&self.flare, src, src, src, &target.post.flare, clear);
            }
        }
        if bloom {
            // Reconstruct from coarse to fine, filtering each level before adding
            // it to the next. Direct mip sampling gives small lights square halos.
            for pair in target.post.levels.windows(2).rev() {
                draw(&self.expand, &pair[1], &pair[1], &pair[1], &pair[0], LoadOp::Load);
            }
        }
        draw(
            &self.display,
            &target.scene,
            if bloom || flare { &target.post.levels[0] } else { &target.scene },
            if flare { &target.post.flare } else { &target.scene },
            &target.view,
            clear,
        );
    }
}
