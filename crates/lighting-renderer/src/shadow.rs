//! A limited set of depth maps in light space. Cache by geometry and light
//! projection, independent of the viewing camera, haze, colour or gobo.
use super::{Batch, DEPTH, Light, Mode, mesh_layout};
use glam::{Mat4, Vec4};
use wgpu::*;

struct Layer {
    view: TextureView,
    uniform: Buffer,
    group: BindGroup,
    projection: Option<Mat4>,
    owner: usize,
    casters: Vec<usize>,
}

pub(super) struct Maps {
    pub view: TextureView,
    pub sampler: Sampler,
    pipeline: RenderPipeline,
    layers: Vec<Layer>,
    last_scene: Vec<(Buffer, usize)>,
    last_poses: Vec<[f32; 16]>,
    bounds: Vec<Vec4>,
    retained: std::collections::BTreeSet<(usize, usize)>,
}

fn projection(light: &Light) -> Mat4 {
    let origin = Vec4::from_array(light.origin_radius);
    let beam = Vec4::from_array(light.direction_slope);
    let axis = beam.truncate();
    let x = Vec4::from_array(light.right_iris).truncate();
    let y = x.cross(axis);
    // Move the virtual pinhole back so its frustum has the aperture's
    // radius at the lens, even with a very narrow zoom.
    let shift = (origin.w + light.diffusion[3].abs()) / beam.w;
    let eye = origin.truncate() - axis * shift;
    let near = shift + light.face_mm.max(1.);
    Mat4::from_rows(
        x.extend(-x.dot(eye)) / beam.w,
        y.extend(-y.dot(eye)) / beam.w,
        Vec4::W * near,
        axis.extend(-axis.dot(eye)),
    )
}

impl Maps {
    pub fn new(device: &Device, capacity: usize, size: u32) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("spotlight shadows"),
            size: Extent3d { width: size, height: size, depth_or_array_layers: capacity as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: DEPTH,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&SamplerDescriptor {
            compare: Some(CompareFunction::GreaterEqual),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("light depth"),
            source: ShaderSource::Wgsl(
                r#"
                @group(0) @binding(0) var<uniform> projection: mat4x4f;
                @vertex fn shadow(@location(0) pos:vec3f,
                    @location(2) x:vec4f, @location(3) y:vec4f,
                    @location(4) z:vec4f, @location(5) t:vec4f) -> @builtin(position) vec4f {
                    return projection * (mat4x4f(x,y,z,t)*vec4f(pos,1));
                }"#
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("shadow map"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("shadow"),
                buffers: &mesh_layout(),
                compilation_options: Default::default(),
            },
            fragment: None,
            primitive: Default::default(),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
            depth_stencil: Some(DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: DepthBiasState { constant: -2, slope_scale: -1.6, clamp: 0. },
            }),
        });
        let layout = pipeline.get_bind_group_layout(0);
        let layers = (0..capacity)
            .map(|i| {
                let view = texture.create_view(&TextureViewDescriptor {
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: i as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let uniform = device.create_buffer(&BufferDescriptor {
                    label: None,
                    size: 64,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let group = device.create_bind_group(&BindGroupDescriptor {
                    label: None,
                    layout: &layout,
                    entries: &[BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
                });
                Layer { view, uniform, group, projection: None, owner: 0, casters: vec![] }
            })
            .collect();
        Self {
            view,
            sampler,
            pipeline,
            layers,
            last_scene: vec![],
            last_poses: vec![],
            bounds: vec![],
            retained: Default::default(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.layers.len()
    }

    pub fn render(&mut self, encoder: &mut CommandEncoder, queue: &Queue, mode: Mode, draw: ShadowDraw<'_>) {
        let ShadowDraw { batches, poses, transforms, lights, owners } = draw;
        let models: Vec<_> = batches
            .iter()
            .flat_map(|b| b.model.parts.iter().map(|p| (p.vertices.clone(), b.instances.len())))
            .collect();
        let replaced = self.last_scene != models;
        let moved = replaced || self.last_poses != poses;
        if moved {
            // Transform each bounding sphere once, even when many lights move.
            self.bounds.clear();
            for batch in batches {
                for part in &batch.model.parts {
                    for _ in batch.instances {
                        let pose = Mat4::from_cols_array(&poses[self.bounds.len()]);
                        let (center, r) = part.bounds;
                        let scale = pose
                            .x_axis
                            .length_squared()
                            .max(pose.y_axis.length_squared())
                            .max(pose.z_axis.length_squared())
                            .sqrt();
                        self.bounds.push(pose.transform_point3(center).extend(r * scale));
                    }
                }
            }
        }
        if replaced {
            self.last_scene = models;
        }
        if replaced {
            self.retained.clear();
        }
        let limit = if mode == Mode::Studio { self.capacity() } else { 8 };
        let order = select(lights, owners, limit, &mut self.retained);
        // An inactive layer may miss intervening changes to the scenery.
        if moved {
            for layer in &mut self.layers[order.len()..] {
                layer.projection = None;
            }
        }
        for (index, i) in order.into_iter().enumerate() {
            let light = &mut lights[i];
            let matrix = projection(light);
            let owner = owners[i];
            let layer = &mut self.layers[index];
            let redirected = layer.projection != Some(matrix) || layer.owner != owner;
            if moved || redirected {
                layer.projection = Some(matrix);
                layer.owner = owner;
                let origin = Vec4::from_array(light.origin_radius);
                let beam = Vec4::from_array(light.direction_slope);
                let axis = beam.truncate();
                let side = (1. + beam.w * beam.w).sqrt();
                let mut first = 0;
                let mut base = 0;
                let mut casters = Vec::new();
                for batch in batches {
                    for part in &batch.model.parts {
                        for j in 0..batch.instances.len() {
                            let k = first;
                            first += 1;
                            if base + j == owner {
                                continue;
                            }
                            let sphere = self.bounds[k];
                            let radius = sphere.w;
                            let p = sphere.truncate() - origin.truncate();
                            let t = axis.dot(p);
                            if t + radius <= 0. || (p - axis * t).length() > origin.w + t * beam.w + radius * side {
                                continue;
                            }
                            casters.push((part, k));
                        }
                    }
                    base += batch.instances.len();
                }
                // Moving a head outside this light's frustum cannot alter its map.
                let redraw = redirected
                    || replaced
                    || layer.casters.len() != casters.len()
                    || casters
                        .iter()
                        .zip(&layer.casters)
                        .any(|((_, k), old)| k != old || poses[*k] != self.last_poses[*k]);
                if redraw {
                    layer.casters.clear();
                    layer.casters.extend(casters.iter().map(|(_, k)| *k));
                }
                if redraw && !casters.is_empty() {
                    queue.write_buffer(&layer.uniform, 0, bytemuck::cast_slice(&matrix.to_cols_array()));
                    let mut map = encoder.begin_render_pass(&RenderPassDescriptor {
                        label: Some("light depth"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                            view: &layer.view,
                            depth_ops: Some(Operations { load: LoadOp::Clear(0.), store: StoreOp::Store }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    map.set_pipeline(&self.pipeline);
                    map.set_bind_group(0, &layer.group, &[]);
                    map.set_vertex_buffer(1, transforms.slice(..));
                    for (part, k) in casters {
                        map.set_vertex_buffer(0, part.vertices.slice(..));
                        map.set_index_buffer(part.indices.slice(..), IndexFormat::Uint32);
                        map.draw_indexed(0..part.count, 0, k as u32..k as u32 + 1);
                    }
                }
            }
            if !layer.casters.is_empty() {
                light.optics[2] = index as f32;
            }
        }
        if moved {
            self.last_poses.clear();
            self.last_poses.extend_from_slice(poses);
        }
    }
}

pub(super) struct ShadowDraw<'a> {
    pub batches: &'a [Batch<'a>],
    pub poses: &'a [[f32; 16]],
    pub transforms: &'a Buffer,
    pub lights: &'a mut [Light],
    pub owners: &'a [usize],
}

// Keep near-tied lights on the same side of the cutoff while dimmers move.
// Owners stay stable when another fixture blacks out and its beams disappear.
fn select(
    lights: &[Light],
    owners: &[usize],
    limit: usize,
    retained: &mut std::collections::BTreeSet<(usize, usize)>,
) -> Vec<usize> {
    let mut order: Vec<_> = (0..lights.len()).collect();
    let mut start = 0;
    let ids: Vec<_> = owners
        .iter()
        .enumerate()
        .map(|(i, &owner)| {
            if i == 0 || owner != owners[i - 1] {
                start = i;
            }
            (owner, i - start)
        })
        .collect();
    if order.len() > limit {
        let rank: Vec<_> = lights
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if owners[i] == usize::MAX {
                    return f32::INFINITY;
                }
                let power = l.intensity * l.optics[0] * Vec4::from_array(l.color_mask).truncate().max_element();
                if retained.contains(&ids[i]) { power * 1.25 } else { power }
            })
            .collect();
        order.select_nth_unstable_by(limit, |&a, &b| rank[b].total_cmp(&rank[a]).then(a.cmp(&b)));
        order.truncate(limit);
        order.sort_unstable();
    }
    retained.clear();
    retained.extend(order.iter().map(|&i| ids[i]));
    order
}

#[test]
fn retain_near_ties_but_admit_stronger_lights_and_projectors() {
    use bytemuck::Zeroable;
    let mut history = Default::default();
    let lamp = |intensity| Light { intensity, optics: [1.; 4], color_mask: [1.; 4], ..Light::zeroed() };
    for (power, expected) in [(0.8, 0), (1.01, 0), (1.3, 1)] {
        assert_eq!(select(&[lamp(1.), lamp(power), lamp(0.)], &[7, 9, usize::MAX], 2, &mut history), [expected, 2]);
    }
}
