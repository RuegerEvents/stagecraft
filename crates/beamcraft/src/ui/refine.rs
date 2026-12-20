//! Refine a settled Studio view one sample per repaint. The window
//! never maps a texture or waits for a complete offline export.
use super::{Session, wgpu};
use lighting_renderer::{Mode, Settings, Target};
use std::time::Duration;

const DELAY: f64 = 0.22;
const SAMPLES: u32 = super::export::Quality::Offline.samples();

#[derive(PartialEq)]
struct View {
    size: [u32; 2],
    camera: stagecraft_mvr::link::Camera,
    revision: (u64, u64),
    settings: Settings,
    frames: Vec<u8>,
    materials: Vec<crate::material::Edit>,
    stage: Vec<u8>,
}
impl View {
    fn new(s: &Session, size: [u32; 2]) -> Self {
        Self {
            size,
            camera: s.camera(),
            revision: (s.revision, s.show.generation),
            settings: s.preview,
            frames: s
                .units
                .iter()
                .filter_map(|u| u.live.as_ref().or(u.device.as_ref()))
                .flat_map(|d| d.frame.iter().flatten().copied())
                .collect(),
            materials: s.scenery.iter().map(|m| m.surface.change).collect(),
            stage: serde_json::to_vec(&(&s.show.items, &s.show.fog)).unwrap_or_default(),
        }
    }
}

#[derive(Default)]
pub(super) struct Refinement {
    view: Option<View>,
    settle: f64,
    pub(super) count: u32,
    next: u32,
    history: Option<History>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Pass {
    Interactive,
    Sample(u32),
    Cached,
}

impl Refinement {
    pub(super) fn plan(&mut self, ctx: &egui::Context, s: &Session, size: [u32; 2], moving: bool, drift: bool) -> Pass {
        if s.preview.mode != Mode::Studio {
            *self = Self::default();
            return Pass::Interactive;
        }
        let now = ctx.input(|i| i.time);
        let view = View::new(s, size);
        if moving || self.view.as_ref() != Some(&view) {
            self.view = Some(view);
            self.settle = now + DELAY;
            self.next = 0;
            self.count = 0;
        }
        if now < self.settle {
            ctx.request_repaint_after(Duration::from_secs_f64(self.settle - now));
            return Pass::Interactive;
        }
        if self.count == SAMPLES && !drift {
            return Pass::Cached;
        }
        Pass::Sample(self.next)
    }
    pub(super) fn finish(&mut self, ctx: &egui::Context, device: &wgpu::Device, queue: &wgpu::Queue, target: &Target) {
        let size = target.color.size();
        if self.history.as_ref().is_none_or(|h| h.samples.width() != size.width || h.samples.height() != size.height) {
            self.history = Some(History::new(device, target));
        }
        self.count = (self.count + 1).min(SAMPLES);
        self.history.as_ref().unwrap().resolve(device, queue, target, self.next, self.count);
        self.next = (self.next + 1) % SAMPLES;
        if self.count < SAMPLES {
            ctx.request_repaint();
        }
    }
}

// One layer per subpixel. With drifting haze replace the oldest sample,
// otherwise leave the resolved texture untouched until the scene changes.
struct History {
    samples: wgpu::Texture,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}
impl History {
    fn new(device: &wgpu::Device, target: &Target) -> Self {
        use wgpu::*;
        let samples = device.create_texture(&TextureDescriptor {
            label: Some("Studio samples"),
            size: Extent3d { depth_or_array_layers: SAMPLES, ..target.color.size() },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: target.color.format(),
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Studio resolve"),
            source: ShaderSource::Wgsl(include_str!("refine.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Studio resolve"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("resolve"),
                targets: &[Some(target.color.format().into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Studio history"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&samples.create_view(&Default::default())),
            }],
        });
        Self { samples, pipeline, group }
    }
    fn resolve(&self, device: &wgpu::Device, queue: &wgpu::Queue, target: &Target, index: u32, count: u32) {
        use wgpu::*;
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut dst = self.samples.as_image_copy();
        dst.origin.z = index;
        encoder.copy_texture_to_texture(target.color.as_image_copy(), dst, target.color.size());
        if count > 1 {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Studio sample average"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations { load: LoadOp::Clear(Color::BLACK), store: StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.draw(0..3, count..count + 1);
        }
        queue.submit([encoder.finish()]);
    }
}
