//! Surface data stays on the GPU across DMX frames and camera moves.
use bytemuck::{Pod, Zeroable};
use wgpu::*;

pub const TEXTURE_SIDE: u32 = 512;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Paint {
    pub color: [f32; 3],
    pub roughness: f32,
    pub metal: f32,
    pub grain: f32,
    pub layer: f32,
    pub uv: [f32; 2],
}

impl Default for Paint {
    fn default() -> Self {
        Self { color: [0.105, 0.12, 0.15], roughness: 0.43, metal: 0.55, grain: 0., layer: -1., uv: [0.; 2] }
    }
}

pub(super) fn layout(device: &Device) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("scenery textures"),
        entries: &[BindGroupLayoutEntry {
            binding: 3,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        }],
    })
}

pub(super) fn upload(
    device: &Device,
    queue: &Queue,
    layout: &BindGroupLayout,
    pictures: &[Vec<u8>],
) -> (BindGroup, Texture) {
    let side = if pictures.is_empty() { 1 } else { TEXTURE_SIDE };
    let atlas = device.create_texture(&TextureDescriptor {
        label: Some("scenery base colours"),
        size: Extent3d { width: side, height: side, depth_or_array_layers: pictures.len().max(1) as u32 },
        mip_level_count: side.ilog2() + 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8UnormSrgb,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, pixels) in pictures.iter().enumerate() {
        let mut bytes = std::borrow::Cow::Borrowed(pixels.as_slice());
        for level in 0..=side.ilog2() {
            let width = side >> level;
            queue.write_texture(
                TexelCopyTextureInfo {
                    origin: Origin3d { x: 0, y: 0, z: layer as u32 },
                    mip_level: level,
                    ..atlas.as_image_copy()
                },
                &bytes,
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
                Extent3d { width, height: width, depth_or_array_layers: 1 },
            );
            if width > 1 {
                let stride = width as usize * 4;
                let mut next = Vec::with_capacity(bytes.len() / 4);
                for rows in bytes.chunks_exact(stride * 2) {
                    for x in (0..stride).step_by(8) {
                        for i in x..x + 4 {
                            next.push(
                                ((rows[i] as u16
                                    + rows[i + 4] as u16
                                    + rows[i + stride] as u16
                                    + rows[i + stride + 4] as u16
                                    + 2)
                                    / 4) as u8,
                            );
                        }
                    }
                }
                bytes = std::borrow::Cow::Owned(next);
            }
        }
    }
    let view = atlas
        .create_view(&TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..Default::default() });
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: Some("room"),
        layout,
        entries: &[BindGroupEntry { binding: 3, resource: BindingResource::TextureView(&view) }],
    });
    (group, atlas)
}
