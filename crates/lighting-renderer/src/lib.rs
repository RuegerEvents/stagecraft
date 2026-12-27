//! Native preview shared by the fixture bench and rig experiments.
//! All world coordinates are millimetres. Meshes stay on the GPU between poses.

mod bounce;
mod deck;
mod emission;
mod material;
pub use material::{Paint, TEXTURE_SIDE};
mod post;
mod projection;
mod shadow;

use bytemuck::{Pod, Zeroable};
use fixture_runtime::{MASK_SIZE, Mask, State};
use glam::{FloatExt, Mat4, Vec3, Vec4};
use stagecraft_gdtf::FixtureMesh;
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Focus,
    Live,
    Studio,
}

/// Local viewing options. Continuous controls except exposure range from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    pub ambient: f32,
    pub fill: f32,
    pub flare: f32,
    pub haze: f32,
    pub wisps: f32,
    pub turbulence: f32,
    pub speed: f32,
    pub glare: f32,
    /// Exposure compensation for emitted light, in stops. Does not change DMX.
    pub exposure_ev: f32,
    pub shadows: bool,
    pub reflections: f32,
    pub roughness: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Studio,
            ambient: 0.32,
            fill: 0.08,
            flare: 0.04,
            haze: 0.22,
            wisps: 0.12,
            turbulence: 0.20,
            speed: 0.12,
            glare: 0.55,
            exposure_ev: 0.,
            shadows: true,
            reflections: 0.48,
            roughness: 0.42,
        }
    }
}

const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SAMPLES: u32 = 4;
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub struct Instance<'a> {
    pub placement: Mat4,
    pub state: &'a State,
}

pub struct Batch<'a> {
    pub model: &'a Model,
    pub instances: &'a [Instance<'a>],
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub floor: f32,
    /// Vertical field of view in degrees.
    pub fov: f32,
}

impl Camera {
    /// World to clip space for both rendering and pointer interaction.
    pub fn projection(self, aspect: f32) -> Mat4 {
        // Right-handed Z-up view and infinite reversed depth.
        let back = (self.eye - self.target).normalize();
        let right = Vec3::Z.cross(back).try_normalize().unwrap_or(Vec3::X);
        let up = back.cross(right);
        let world_to_view = Mat4::from_rows(
            right.extend(-right.dot(self.eye)),
            up.extend(-up.dot(self.eye)),
            back.extend(-back.dot(self.eye)),
            Vec4::W,
        );
        let f = 1. / (self.fov * 0.5).to_radians().tan();
        Mat4::from_cols(Vec4::X * (f / aspect), Vec4::Y * f, -Vec4::W, Vec4::Z * 5.) * world_to_view
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    projection: [[f32; 4]; 4],
    eye_floor: [f32; 4],
    forward_mode: [f32; 4],
    atmosphere: [f32; 4],
    effect: [f32; 4],
    mirror: [f32; 4],
    room: [f32; 4],
    bounces: [bounce::Bounce; bounce::COUNT],
    effects: Effects,
    footprint: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Light {
    origin_radius: [f32; 4],
    direction_slope: [f32; 4],
    intensity: f32,
    face_mm: f32,
    color_mask: [f32; 4],
    right_iris: [f32; 4],
    optics: [f32; 4],
    aperture: [f32; 4],
    rotations: [f32; 4],
    /// Frost, second gobo layer, the reciprocal of the sharp distance in mm and the
    /// spread of an oblong front ([`emission::Aperture::start`]).
    diffusion: [f32; 4],
    wheel: [f32; 4],
}

/// World coordinates in mm, projector frame and fog history in seconds.
#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Effects {
    pub projectors: [[[f32; 4]; 4]; 4],
    pub plumes: [[[f32; 4]; 4]; 8],
    pub counts: [f32; 4],
    pub drift: [f32; 4],
}

struct Part {
    index: usize,
    bounds: (Vec3, f32),
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

/// Per-model preview changes. None retains the original vertex value.
#[derive(Clone, Copy, Debug, Default)]
pub struct Finish {
    pub color: Option<Vec3>,
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    pub hide_texture: bool,
}
impl Finish {
    fn packed(self) -> [f32; 8] {
        let color = self.color.unwrap_or(Vec3::NEG_ONE);
        [
            color.x,
            color.y,
            color.z,
            self.roughness.unwrap_or(-1.),
            self.metallic.unwrap_or(-1.),
            f32::from(self.hide_texture),
            0.,
            0.,
        ]
    }
}

pub struct Model {
    pub finish: Finish,
    /// Triangles of each part by its transform index, for pointer rays and the bounce.
    surfaces: Vec<(usize, bounce::SurfaceIndex)>,
    /// Static scenery takes part in the diffuse bounce, fixtures do not.
    scenery: bool,
    parts: Vec<Part>,
    faces: Vec<emission::Aperture>,
}

impl Part {
    fn upload(device: &wgpu::Device, index: usize, m: &stagecraft_gdtf::Mesh, paint: &[Paint]) -> Self {
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Vertex {
            position: [f32; 3],
            normal: [f32; 3],
            paint: Paint,
        }
        let vertices: Vec<_> = m
            .positions
            .iter()
            .zip(&m.normals)
            .enumerate()
            .map(|(i, (p, n))| Vertex { position: *p, normal: *n, paint: paint.get(i).copied().unwrap_or_default() })
            .collect();
        let upload = |usage, contents| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fixture part"),
                usage,
                contents,
            })
        };
        let (lo, hi) = m.bounds().unwrap_or_default();
        Self {
            index,
            bounds: ((lo + hi) * 0.5, (hi - lo).length() * 0.5),
            vertices: upload(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&vertices)),
            indices: upload(wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&m.indices)),
            count: m.indices.len() as u32,
        }
    }
}
impl Model {
    /// First hit on the model as this instance is posed, by every part of it.
    pub fn hit_distance(&self, instance: &Instance<'_>, eye: Vec3, direction: Vec3) -> Option<f32> {
        self.surfaces
            .iter()
            .filter_map(|(part, s)| {
                let world = instance.placement * *instance.state.transforms.get(*part)?;
                s.distance(world.inverse(), eye, direction)
            })
            .min_by(f32::total_cmp)
    }

    pub fn scenery(device: &wgpu::Device, m: &stagecraft_gdtf::Mesh) -> Self {
        Self::painted(device, m, &[])
    }
    pub fn painted(device: &wgpu::Device, m: &stagecraft_gdtf::Mesh, paint: &[Paint]) -> Self {
        Self {
            finish: Finish::default(),
            surfaces: vec![(0, bounce::SurfaceIndex::new(m, paint))],
            scenery: true,
            parts: vec![Part::upload(device, 0, m, paint)],
            faces: vec![],
        }
    }
    pub fn new(device: &wgpu::Device, mesh: &FixtureMesh) -> Self {
        let mut parts = Vec::new();
        let mut surfaces = Vec::new();
        for (index, part) in mesh.parts.iter().enumerate() {
            let Some(m) = part.mesh.as_ref().filter(|m| !m.is_empty()) else { continue };
            parts.push(Part::upload(device, index, m, &[]));
            surfaces.push((index, bounce::SurfaceIndex::new(m, &[])));
        }
        let faces = mesh.parts.iter().map(emission::Aperture::from_part).collect();
        Self { finish: Finish::default(), parts, faces, surfaces, scenery: false }
    }
}

pub struct Target {
    pub color: wgpu::Texture,
    pub view: wgpu::TextureView,
    depth: wgpu::TextureView,
    scene: wgpu::TextureView,
    post: post::Pyramid,
    msaa: wgpu::TextureView,
    material: wgpu::TextureView,
    normals: wgpu::TextureView,
    reflected: wgpu::TextureView,
    wash: wgpu::TextureView,
    mirror_depth: wgpu::TextureView,
}

impl Target {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let make = |format, usage, sample_count| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lighting preview"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
            })
        };
        let color = make(COLOR, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC, 1);
        let view = color.create_view(&Default::default());
        let scene = make(HDR, wgpu::TextureUsages::TEXTURE_BINDING, 1).create_view(&Default::default());
        let msaa = make(HDR, wgpu::TextureUsages::empty(), SAMPLES).create_view(&Default::default());
        let depth = make(DEPTH, wgpu::TextureUsages::TEXTURE_BINDING, SAMPLES).create_view(&Default::default());
        let half_size = |format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("half-resolution surface"),
                    size: wgpu::Extent3d {
                        width: (width / 2).max(1),
                        height: (height / 2).max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let reflected = half_size(HDR, wgpu::TextureUsages::TEXTURE_BINDING);
        let mirror_depth = half_size(DEPTH, wgpu::TextureUsages::empty());
        Self {
            color,
            view,
            depth,
            msaa,
            material: make(COLOR, wgpu::TextureUsages::TEXTURE_BINDING, SAMPLES).create_view(&Default::default()),
            normals: make(COLOR, wgpu::TextureUsages::TEXTURE_BINDING, SAMPLES).create_view(&Default::default()),
            scene,
            reflected,
            wash: half_size(HDR, wgpu::TextureUsages::TEXTURE_BINDING),
            mirror_depth,
            post: post::Pyramid::new(device, width, height),
        }
    }
}

#[derive(Default)]
struct Stream(Option<wgpu::Buffer>);

impl Stream {
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if self.0.as_ref().is_none_or(|b| b.size() < data.len() as u64) {
            self.0 = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lighting instances"),
                size: data.len().next_power_of_two() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        queue.write_buffer(self.0.as_ref().unwrap(), 0, data);
    }
}

fn mesh_layout() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    use wgpu::*;
    const V: [VertexAttribute; 5] =
        vertex_attr_array![0=>Float32x3,1=>Float32x3,6=>Float32x4,7=>Float32x3,8=>Float32x2];
    const M: [VertexAttribute; 4] = vertex_attr_array![2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4];
    [
        Some(VertexBufferLayout { array_stride: 60, step_mode: VertexStepMode::Vertex, attributes: &V }),
        Some(VertexBufferLayout { array_stride: 64, step_mode: VertexStepMode::Instance, attributes: &M }),
    ]
}

pub struct Renderer {
    /// Optional highlighted subtree of a single fixture, in mesh part order.
    pub highlight: Option<std::ops::Range<usize>>,
    /// Height in mm of the horizontal stage surface. Defaults to the grid floor.
    pub deck: Option<f32>,
    shadows: shadow::Maps,
    footprint: deck::Deck,
    mirror_view: wgpu::Buffer,
    mirror_group: wgpu::BindGroup,
    mirror_mesh: wgpu::RenderPipeline,
    mirror_light: wgpu::RenderPipeline,
    reflection: wgpu::RenderPipeline,
    mist: wgpu::RenderPipeline,
    contact: wgpu::RenderPipeline,
    pub settings: Settings,
    /// Integrated drift time in seconds. A paused preview keeps the current phase.
    pub phase: f32,
    pub seconds: f64,
    atlas: wgpu::Texture,
    masks: Vec<Mask>,
    motion: Vec<projection::Motion>,
    post: post::Pass,
    volume: wgpu::RenderPipeline,
    surfaces: wgpu::RenderPipeline,
    resolve_wash: wgpu::RenderPipeline,
    depth_layout: wgpu::BindGroupLayout,
    picture_layout: wgpu::BindGroupLayout,
    pictures: wgpu::BindGroup,
    picture_array: wgpu::Texture,
    pub effects: Effects,
    pub jitter: glam::Vec2,
    surface_colors: Vec<Vec3>,
    mesh: wgpu::RenderPipeline,
    floor: wgpu::RenderPipeline,
    light: wgpu::RenderPipeline,
    view: wgpu::Buffer,
    group: wgpu::BindGroup,
    finishes: Stream,
    transforms: Stream,
    lights: Stream,
}

impl Renderer {
    pub fn video_frame(&self, queue: &wgpu::Queue, layer: u32, pixels: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                ..self.picture_array.as_image_copy()
            },
            pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TEXTURE_SIDE * 4), rows_per_image: None },
            wgpu::Extent3d { width: TEXTURE_SIDE, height: TEXTURE_SIDE, depth_or_array_layers: 1 },
        );
    }

    pub fn set_pictures(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pixels: &[Vec<u8>]) {
        self.surface_colors = pixels.iter().map(|pixels| bounce::mean_color(pixels)).collect();
        (self.pictures, self.picture_array) = material::upload(device, queue, &self.picture_layout, pixels);
    }

    pub fn set_deck(&mut self, queue: &wgpu::Queue, z: Option<f32>, triangles: impl Iterator<Item = [Vec3; 3]>) {
        self.deck = z;
        self.footprint.update(queue, triangles, z);
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self::with_shadows(device, queue, 24, 512)
    }

    /// For a whole rig. Enough shadow maps that most lights keep their own,
    /// so walls stay opaque without drawing the maps in turns every frame.
    pub fn rig(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self::with_shadows(device, queue, 128, 512)
    }

    pub fn offline(device: &wgpu::Device, queue: &wgpu::Queue, maximum: bool) -> Self {
        Self::with_shadows(device, queue, 64, if maximum { 1024 } else { 512 })
    }

    fn with_shadows(device: &wgpu::Device, queue: &wgpu::Queue, layers: usize, resolution: u32) -> Self {
        use wgpu::*;
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("lighting"),
            source: ShaderSource::Wgsl(include_str!("light.wgsl").into()),
        });
        let make_view = || {
            device.create_buffer(&BufferDescriptor {
                label: Some("camera"),
                size: size_of::<View>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let view = make_view();
        let mirror_view = make_view();
        let shadows = shadow::Maps::new(device, layers, resolution);
        let footprint = deck::Deck::new(device);
        let atlas = device.create_texture(&TextureDescriptor {
            label: Some("gobo masks"),
            size: Extent3d { width: MASK_SIZE, height: MASK_SIZE, depth_or_array_layers: 256 },
            mip_level_count: MASK_SIZE.ilog2() + 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let binding = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 6,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 5,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let noise = post::noise(device, queue);
        let filter = device.create_sampler(&SamplerDescriptor {
            mipmap_filter: MipmapFilterMode::Linear,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            ..Default::default()
        });
        let make_group = |view: &Buffer| {
            device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &binding,
                entries: &[
                    BindGroupEntry { binding: 0, resource: view.as_entire_binding() },
                    BindGroupEntry { binding: 1, resource: BindingResource::TextureView(&noise) },
                    BindGroupEntry { binding: 2, resource: BindingResource::Sampler(&filter) },
                    BindGroupEntry {
                        binding: 3,
                        resource: BindingResource::TextureView(&atlas.create_view(&Default::default())),
                    },
                    BindGroupEntry { binding: 4, resource: BindingResource::TextureView(&shadows.view) },
                    BindGroupEntry { binding: 5, resource: BindingResource::Sampler(&shadows.sampler) },
                    BindGroupEntry {
                        binding: 6,
                        resource: BindingResource::TextureView(&footprint.texture.create_view(&Default::default())),
                    },
                ],
            })
        };
        let group = make_group(&view);
        let mirror_group = make_group(&mirror_view);
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&binding)],
            immediate_size: 0,
        });
        let picture_layout = material::layout(device);
        let (pictures, picture_array) = material::upload(device, queue, &picture_layout, &[]);
        let surface_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("room surfaces"),
            bind_group_layouts: &[Some(&binding), Some(&picture_layout)],
            immediate_size: 0,
        });
        let depth_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("scene depth"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let volume_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&binding), Some(&depth_layout)],
            immediate_size: 0,
        });
        let additive = BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        };
        let pipeline = |vs, fs, buffers: &[Option<VertexBufferLayout>], light: bool, mirror: bool| {
            let volume = matches!(fs, "volume" | "surfaces");
            let composite = volume || matches!(fs, "reflection" | "resolve_wash" | "contact" | "mist");
            let mut targets = vec![Some(ColorTargetState {
                format: HDR,
                blend: light.then_some(BlendState { color: additive, alpha: BlendComponent::REPLACE }),
                write_mask: ColorWrites::ALL,
            })];
            if fs == "contact" {
                targets[0].as_mut().unwrap().blend = Some(BlendState::ALPHA_BLENDING);
            }
            if !mirror && !composite {
                targets.extend(std::iter::repeat_n(
                    Some(ColorTargetState {
                        format: COLOR,
                        blend: None,
                        write_mask: if light { ColorWrites::empty() } else { ColorWrites::ALL },
                    }),
                    2,
                ));
            }
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(if composite {
                    &volume_layout
                } else if vs == "mesh" {
                    &surface_layout
                } else {
                    &layout
                }),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers,
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &targets,
                    compilation_options: Default::default(),
                }),
                primitive: PrimitiveState {
                    // A reflected camera reverses winding. Draw one shell per light.
                    cull_mode: match (fs, mirror) {
                        ("volume" | "surfaces", _) | ("haze", true) => Some(Face::Front),
                        ("haze", false) => Some(Face::Back),
                        _ => None,
                    },
                    ..Default::default()
                },
                multisample: MultisampleState {
                    count: if composite || mirror { 1 } else { SAMPLES },
                    ..Default::default()
                },
                depth_stencil: (!composite).then_some(DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!light),
                    depth_compare: Some(CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let [vertices, poses] = mesh_layout();
        let painted_layout = [
            vertices,
            poses,
            Some(VertexBufferLayout {
                array_stride: 32,
                step_mode: VertexStepMode::Instance,
                attributes: &vertex_attr_array![9=>Float32x4,10=>Float32x4],
            }),
        ];
        let mesh = pipeline("mesh", "solid", &painted_layout, false, false);
        let mirror_mesh = pipeline("mesh", "mirror_solid", &painted_layout, false, true);
        let floor = pipeline("floor_vertex", "grid", &[], false, false);
        let mist = pipeline("screen", "mist", &[], true, false);
        let contact = pipeline("screen", "contact", &[], false, false);
        let reflection = pipeline("screen", "reflection", &[], true, false);
        let light_layout = [Some(VertexBufferLayout {
            array_stride: size_of::<Light>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32,3=>Float32,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4,8=>Float32x4,9=>Float32x4,10=>Float32x4],
        })];
        let light = pipeline("cone", "haze", &light_layout, true, false);
        let mirror_light = pipeline("cone", "haze", &light_layout, true, true);
        let volume = pipeline("cone", "volume", &light_layout, true, false);
        let surfaces = pipeline("cone", "surfaces", &light_layout, true, false);
        let resolve_wash = pipeline("screen", "resolve_wash", &[], true, false);
        Self {
            highlight: None,
            deck: None,
            shadows,
            footprint,
            mirror_view,
            mirror_group,
            mirror_mesh,
            mirror_light,
            reflection,
            contact,
            mist,
            settings: Settings::default(),
            phase: 0.,
            seconds: 0.,
            atlas,
            masks: vec![],
            motion: vec![],
            post: post::Pass::new(device, &binding),
            volume,
            surfaces,
            resolve_wash,
            depth_layout,
            picture_layout,
            pictures,
            picture_array,
            effects: Effects::default(),
            jitter: glam::Vec2::ZERO,
            surface_colors: vec![],
            mesh,
            floor,
            light,
            view,
            group,
            lights: Stream::default(),
            finishes: Stream::default(),
            transforms: Stream::default(),
        }
    }

    /// All instances in a batch use this model. Draw each articulated part once.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &Target,
        camera: Camera,
        model: &Model,
        instances: &[Instance<'_>],
    ) {
        self.draw_scene(device, queue, target, camera, &[Batch { model, instances }]);
    }

    pub fn draw_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &Target,
        camera: Camera,
        batches: &[Batch<'_>],
    ) {
        let local_fog = self.effects.counts[1] > 0. && self.settings.mode != Mode::Focus;
        let hazy = self.settings.haze > 0. || local_fog;
        let project = batches.iter().any(|b| b.model.faces.is_empty());
        let aspect = target.color.width() as f32 / target.color.height() as f32;
        let mut shift = Mat4::IDENTITY;
        shift.w_axis.x = 2. * self.jitter.x / target.color.width() as f32;
        shift.w_axis.y = 2. * self.jitter.y / target.color.height() as f32;
        let vp = shift * camera.projection(aspect);
        let back = (camera.eye - camera.target).normalize();
        // Mesh draw indices skip nodes with no model. Map a fixture subtree
        // to an instance interval only for the single-fixture editor.
        let mut highlight = [0.; 2];
        if let Some(range) = &self.highlight
            && let [batch] = batches
            && batch.instances.len() == 1
        {
            highlight = [range.start, range.end].map(|i| batch.model.parts.partition_point(|p| p.index < i) as f32);
        }
        let settings = self.settings;
        let plane = self.deck.unwrap_or(camera.floor);
        let reflect = settings.mode != Mode::Focus && settings.reflections > 0. && camera.eye.z > plane + 1.;
        let mut view = View {
            projection: vp.to_cols_array_2d(),
            eye_floor: camera.eye.extend(camera.floor).to_array(),
            forward_mode: (-back).extend(settings.mode as u8 as f32).to_array(),
            atmosphere: [
                if settings.mode == Mode::Focus { 0. } else { settings.haze },
                settings.wisps,
                settings.turbulence,
                self.phase,
            ],
            effect: [settings.glare, if project { 1. } else { 0. }, settings.reflections, settings.roughness],
            mirror: [plane, 0., highlight[0], highlight[1]],
            room: [settings.ambient.clamp(0., 1.), settings.fill, settings.flare, 0.],
            bounces: [bounce::Bounce::zeroed(); bounce::COUNT],
            effects: self.effects,
            footprint: self.footprint.uv,
        };
        let mut poses = Vec::new();
        let mut finishes = Vec::new();
        let mut owners = Vec::new();
        let mut base = 0;
        let exposure = settings.exposure_ev.clamp(-4., 4.).exp2();
        let mut lights: Vec<Light> = Vec::new();
        let mut apertures = Vec::new();
        let mut masks: Vec<Mask> = vec![];
        let mut beam_index = 0;
        for Batch { model, instances } in batches {
            for p in &model.parts {
                finishes.extend(std::iter::repeat_n(model.finish.packed(), instances.len()));
                poses.extend(instances.iter().map(|i| (i.placement * i.state.transforms[p.index]).to_cols_array()));
            }
            for (j, i) in instances.iter().enumerate() {
                // Random strobes differ per fixture and repeat in every render.
                let seed =
                    i.placement.w_axis.to_array().iter().fold(0u64, |h, v| h.rotate_left(17) ^ u64::from(v.to_bits()));
                let start = lights.len();
                for b in &i.state.beams {
                    if beam_index == self.motion.len() {
                        self.motion.push(projection::Motion::default());
                    }
                    let angles = self.motion[beam_index].angles(b.rotation, self.seconds);
                    let travel = self.motion[beam_index].travel(&b.wheels, self.seconds);
                    let flash = self.motion[beam_index].strobe(b.strobe, self.seconds, seed);
                    beam_index += 1;
                    let intensity = b.steady_level() * flash * exposure;
                    if intensity <= 0. || b.color.max_element() <= 0. {
                        continue;
                    }
                    let origin = i.placement.transform_point3(b.origin);
                    let dir = i.placement.transform_vector3(b.direction).normalize_or_zero();
                    let right =
                        (i.placement * i.state.transforms[b.part]).transform_vector3(Vec3::X).normalize_or_zero();
                    let mut wheel = [-1.; 4];
                    let mut layers = [-1.; 2];
                    let mut upload =
                        |m: Option<&Mask>| projection::layer(m, &mut masks, &self.masks, queue, &self.atlas);
                    for (n, mask) in [b.gobo.as_ref(), b.gobo2.as_ref()].into_iter().enumerate() {
                        if let Some(w) = &b.wheels[n] {
                            let slot = travel[n] as usize % w.masks.len();
                            wheel[n] = travel[n].fract();
                            layers[n] = upload(w.masks[slot].as_ref());
                            wheel[n + 2] = upload(w.masks[(slot + 1) % w.masks.len()].as_ref());
                        } else {
                            layers[n] = upload(mask);
                        }
                    }
                    let [layer, second] = layers;
                    let nominal = (b.angle_deg.clamp(0.1, 150.).to_radians() * 0.5).tan();
                    let slope = nominal.hypot(b.frost * 0.19);
                    let edge = if settings.mode == Mode::Focus {
                        1.
                    } else {
                        ((b.field_deg.clamp(0.1, 160.).to_radians() * 0.5).tan() / nominal)
                            .clamp(1.08, 1.9)
                            .lerp(1.82, b.frost)
                    };
                    let lens = model.faces[b.part];
                    let diffuse = lens.diffuse(b.angle_deg)
                        && b.wheels.iter().all(Option::is_none)
                        && layer < 0.
                        && second < 0.
                        && b.prism.is_none()
                        && b.iris == 1.;
                    // A diffuse front shines as a whole already.
                    let (radius, spread) =
                        if diffuse { (b.radius_mm.clamp(1., 500.), 0.) } else { lens.start(b.radius_mm) };
                    let flux = (b.flux_lm / 12000.).clamp(0., 100.);
                    let mut light = Light {
                        aperture: [lens.half[0], lens.half[1], f32::from(diffuse), 0.],
                        optics: [flux, edge, -1., (std::f32::consts::LOG2_10.ln() / edge.ln()).clamp(1.5, 12.)],
                        origin_radius: origin.extend(radius).to_array(),
                        direction_slope: dir.extend(slope * edge).to_array(),
                        intensity,
                        face_mm: lens.face,
                        color_mask: b.color.extend(layer).to_array(),
                        right_iris: right.extend(b.iris).to_array(),
                        rotations: [angles[0].cos(), angles[0].sin(), angles[1].cos(), angles[1].sin()],
                        // Focus mode is for aiming and keeps its outlines crisp.
                        diffusion: [
                            b.frost,
                            second,
                            b.focus_mm.filter(|_| settings.mode != Mode::Focus).map_or(0., |d| 1. / d.max(100.)),
                            spread,
                        ],
                        wheel,
                    };
                    if flux > 0. || lens.glow {
                        apertures.push(light);
                    }
                    if lens.glow || flux <= 0. {
                        continue;
                    }
                    if let Some(facets) = &b.prism {
                        for f in facets.iter() {
                            owners.push(base + j);
                            lights.push(light.facet(f, angles[2], facets.len()));
                        }
                        continue;
                    }
                    if diffuse {
                        light.optics[1] = 1.;
                        light.direction_slope[3] = slope;
                        // Smooth wide emission has no visible cone wall. Only
                        // spill and a short-range glow need a projection proxy.
                        if self.effects.counts[2] < 2.
                            && lights[start..].iter_mut().rev().any(|l| l.merge_flood(&light))
                        {
                            continue;
                        }
                    }
                    owners.push(base + j);
                    lights.push(light);
                }
                if settings.mode != Mode::Focus
                    && self.effects.counts[2] < 2.
                    && let Some(wash) = Light::compact_wash(&lights[start..])
                {
                    lights[start] = wash;
                    lights.truncate(start + 1);
                    owners.truncate(start + 1);
                }
            }
            base += instances.len();
        }
        if settings.fill > 0. && settings.mode != Mode::Focus && !lights.is_empty() {
            let limit = if settings.mode == Mode::Live { 6 } else { bounce::COUNT };
            view.room[3] = bounce::estimate(
                &lights,
                batches,
                camera.floor,
                &self.surface_colors,
                &masks,
                limit,
                &mut view.bounces,
            ) as f32;
        }
        self.motion.truncate(beam_index);
        self.masks = masks;
        self.finishes.upload(device, queue, bytemuck::cast_slice(&finishes));
        self.transforms.upload(device, queue, bytemuck::cast_slice(&poses));
        let mut encoder = device.create_command_encoder(&Default::default());
        // Projectors share the spotlight depth atlas, but contribute no
        // additional light cone. Reserve a square frustum enclosing the image.
        let projectors = view.effects.counts[0] as usize;
        // Offline renders reuse a bounded depth array in successive additive
        // passes. Keep projectors in the first batch for the material pass.
        let capacity = self.shadows.capacity();
        let physical = if self.effects.counts[2] > 0. && settings.shadows && project && !poses.is_empty() {
            lights.len().min(capacity - projectors)
        } else {
            lights.len()
        };
        let mut overflow = lights.split_off(physical);
        let overflow_owners = owners.split_off(physical);
        for projector in view.effects.projectors.iter_mut().take(projectors) {
            projector[2][3] = -1.;
            let right = Vec4::from_array(projector[1]).truncate();
            let up = Vec4::from_array(projector[2]).truncate();
            let slope = 0.5 / right.length().min(up.length());
            lights.push(Light {
                origin_radius: Vec4::from_array(projector[0]).truncate().extend(0.).to_array(),
                direction_slope: Vec4::from_array(projector[3]).truncate().extend(slope).to_array(),
                right_iris: right.normalize().extend(1.).to_array(),
                face_mm: 10.,
                optics: [1., 1., -1., 1.],
                intensity: 1.,
                color_mask: [1.; 4],
                ..Light::zeroed()
            });
            owners.push(usize::MAX);
        }
        if settings.shadows && !owners.is_empty() && !poses.is_empty() && (base > 1 || projectors > 0) {
            self.shadows.render(
                &mut encoder,
                queue,
                settings.mode,
                shadow::ShadowDraw {
                    batches,
                    poses: &poses,
                    transforms: self.transforms.0.as_ref().unwrap(),
                    lights: &mut lights,
                    owners: &owners,
                },
            );
        }
        for (p, l) in view.effects.projectors.iter_mut().zip(lights.drain(physical..)) {
            p[2][3] = l.optics[2];
        }
        queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
        if reflect {
            let flip = Mat4::from_translation(Vec3::Z * (2. * plane)) * Mat4::from_scale(Vec3::new(1., 1., -1.));
            let mirror = View {
                projection: (vp * flip).to_cols_array_2d(),
                eye_floor: flip.transform_point3(camera.eye).extend(plane).to_array(),
                mirror: [plane, 1., 0., 0.],
                ..view
            };
            queue.write_buffer(&self.mirror_view, 0, bytemuck::bytes_of(&mirror));
        }
        let projected = lights.len() as u32;
        // Preserve fine optics and all physical apertures at native resolution.
        // Only soft, overlapping volumes in dense Studio scenes use the small pass.
        let mut full = projected;
        if settings.mode == Mode::Studio && hazy && projected > 64 && self.effects.counts[2] == 0. {
            for l in &mut lights {
                let soft = l.wheel[0] < 0.
                    && l.wheel[1] < 0.
                    && l.color_mask[3] < 0.
                    && l.diffusion[1] < 0.
                    && l.right_iris[3] == 1.
                    && l.direction_slope[3] / l.optics[1] >= 0.14;
                if soft {
                    l.aperture[3] = 1.;
                    full -= 1;
                }
            }
            lights.sort_by_key(|l| l.aperture[3] as u8);
        }
        lights.extend(apertures);
        self.lights.upload(device, queue, bytemuck::cast_slice(&lights));
        for mirror in [true, false] {
            if mirror && !reflect {
                continue;
            }
            use wgpu::*;
            let attachments = [
                Some(RenderPassColorAttachment {
                    view: if mirror { &target.reflected } else { &target.msaa },
                    resolve_target: (!mirror).then_some(&target.scene),
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color { r: 0.002, g: 0.003, b: 0.006, a: 1. }),
                        store: if mirror { StoreOp::Store } else { StoreOp::Discard },
                    },
                }),
                Some(RenderPassColorAttachment {
                    view: &target.material,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations { load: LoadOp::Clear(Color::BLACK), store: StoreOp::Store },
                }),
                Some(RenderPassColorAttachment {
                    view: &target.normals,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations { load: LoadOp::Clear(Color::BLACK), store: StoreOp::Store },
                }),
            ];
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("fixture preview"),
                color_attachments: if mirror { &attachments[..1] } else { &attachments },
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: if mirror { &target.mirror_depth } else { &target.depth },
                    depth_ops: Some(Operations { load: LoadOp::Clear(0.), store: StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, if mirror { &self.mirror_group } else { &self.group }, &[]);
            if !mirror && camera.eye.z > camera.floor {
                pass.set_pipeline(&self.floor);
                pass.draw(0..6, 0..1);
            }
            if !poses.is_empty()
                && let Some(buf) = &self.transforms.0
            {
                pass.set_pipeline(if mirror { &self.mirror_mesh } else { &self.mesh });
                pass.set_bind_group(1, &self.pictures, &[]);
                pass.set_vertex_buffer(1, buf.slice(..));
                pass.set_vertex_buffer(2, self.finishes.0.as_ref().unwrap().slice(..));
                let mut start = 0;
                for batch in batches {
                    let n = batch.instances.len() as u32;
                    if n == 0 {
                        continue;
                    }
                    for p in &batch.model.parts {
                        pass.set_vertex_buffer(0, p.vertices.slice(..));
                        pass.set_index_buffer(p.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..p.count, 0, start..start + n);
                        start += n;
                    }
                }
            }
            if !lights.is_empty() {
                pass.set_pipeline(if mirror { &self.mirror_light } else { &self.light });
                pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
                // Side wall (40 quads), floor footprint and luminous aperture.
                if settings.mode == Mode::Focus || ((mirror || settings.mode == Mode::Live) && hazy) {
                    pass.draw(0..240, 0..projected);
                }
                if !project && !mirror {
                    pass.draw(240..246, 0..projected);
                }
                pass.draw(246..252, projected..lights.len() as u32);
            }
        }
        let scatter = (project || (settings.mode == Mode::Studio && hazy)) && projected > 0;
        let contact = project && settings.mode == Mode::Studio && settings.shadows && settings.ambient > 0.;
        let inputs = |secondary: &wgpu::TextureView| {
            use wgpu::*;
            device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.depth_layout,
                entries: &[
                    BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&target.depth) },
                    BindGroupEntry { binding: 1, resource: BindingResource::TextureView(secondary) },
                    BindGroupEntry { binding: 2, resource: BindingResource::TextureView(&target.material) },
                    BindGroupEntry { binding: 4, resource: BindingResource::TextureView(&target.normals) },
                ],
            })
        };
        if scatter || reflect || contact || local_fog {
            use wgpu::*;
            let depth = inputs(&target.reflected);
            let wash = full < projected;
            let resolved = wash.then(|| inputs(&target.wash));
            if wash {
                let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("soft wash scattering"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &target.wash,
                        resolve_target: None,
                        depth_slice: None,
                        ops: Operations { load: LoadOp::Clear(Color::TRANSPARENT), store: StoreOp::Store },
                    })],
                    ..Default::default()
                });
                pass.set_bind_group(0, &self.group, &[]);
                pass.set_bind_group(1, &depth, &[]);
                pass.set_pipeline(&self.volume);
                pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
                pass.draw(0..240, full..projected);
                pass.draw(252..492, full..projected);
            }
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("beam scattering"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &target.scene,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
                })],
                ..Default::default()
            });

            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(1, &depth, &[]);
            if contact {
                pass.set_pipeline(&self.contact);
                pass.draw(0..3, 0..1);
            }
            if local_fog {
                pass.set_pipeline(&self.mist);
                pass.draw(0..3, 0..1);
            }
            if reflect && overflow.is_empty() {
                pass.set_pipeline(&self.reflection);
                pass.draw(0..3, 0..1);
            }
            if scatter && full > 0 {
                pass.set_pipeline(&self.volume);
                pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
                // Exit faces of the closed volume, including cameras inside the cone.
                pass.draw(0..240, 0..full);
                pass.draw(252..492, 0..full);
            }
            if wash && project {
                pass.set_pipeline(&self.surfaces);
                pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
                pass.draw(0..240, full..projected);
                pass.draw(252..492, full..projected);
            }
            if let Some(composite) = &resolved {
                pass.set_pipeline(&self.resolve_wash);
                pass.set_bind_group(1, composite, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        // A submission boundary makes the previous draws consume their
        // matrices before queue.write_buffer reuses the same layer uniforms.
        let chunks = overflow.chunks_mut(capacity).zip(overflow_owners.chunks(capacity));
        let count = chunks.len();
        for (index, (chunk, ids)) in chunks.enumerate() {
            use wgpu::*;
            queue.submit([encoder.finish()]);
            encoder = device.create_command_encoder(&Default::default());
            self.shadows.render(
                &mut encoder,
                queue,
                settings.mode,
                shadow::ShadowDraw {
                    batches,
                    poses: &poses,
                    transforms: self.transforms.0.as_ref().unwrap(),
                    lights: chunk,
                    owners: ids,
                },
            );
            self.lights.upload(device, queue, bytemuck::cast_slice(chunk));
            if reflect && hazy {
                let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("additional reflected lights"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &target.reflected,
                        resolve_target: None,
                        depth_slice: None,
                        ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                        view: &target.mirror_depth,
                        depth_ops: Some(Operations { load: LoadOp::Load, store: StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_bind_group(0, &self.mirror_group, &[]);
                pass.set_pipeline(&self.mirror_light);
                pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
                pass.draw(0..240, 0..chunk.len() as u32);
            }
            let depth = inputs(&target.reflected);
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("additional offline lights"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &target.scene,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(1, &depth, &[]);
            pass.set_pipeline(&self.volume);
            pass.set_vertex_buffer(0, self.lights.0.as_ref().unwrap().slice(..));
            pass.draw(0..240, 0..chunk.len() as u32);
            pass.draw(252..492, 0..chunk.len() as u32);
            if reflect && index + 1 == count {
                pass.set_pipeline(&self.reflection);
                pass.draw(0..3, 0..1);
            }
        }
        self.post.encode(
            device,
            &mut encoder,
            &self.group,
            target,
            settings.mode != Mode::Focus && settings.glare > 0. && !lights.is_empty(),
            settings.mode != Mode::Focus && settings.flare > 0. && !lights.is_empty(),
        );
        queue.submit([encoder.finish()]);
    }
}
