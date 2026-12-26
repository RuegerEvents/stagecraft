//! Offscreen rendering with a frozen scene clock. No egui paint or window capture.
use super::*;
use image::ImageEncoder;
use serde_json::{Value, json};
use std::path::Path;
use wgpu::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quality {
    Preview,
    Offline,
    Maximum,
}
impl Quality {
    pub fn parse(args: &Value, default: Self) -> Result<Self, String> {
        match args.get("quality") {
            None => match args.get("offline") {
                None => Ok(default),
                Some(Value::Bool(true)) => Ok(Self::Offline),
                Some(Value::Bool(false)) => Ok(Self::Preview),
                _ => Err("offline must be boolean".into()),
            },
            Some(v) => match v.as_str() {
                Some("preview") => Ok(Self::Preview),
                Some("offline") => Ok(Self::Offline),
                Some("maximum") => Ok(Self::Maximum),
                _ => Err("Choose preview, offline or maximum quality".into()),
            },
        }
    }
    pub const fn samples(self) -> u32 {
        match self {
            Self::Preview => 1,
            Self::Offline => 4,
            Self::Maximum => 16,
        }
    }
}
pub(super) fn sample_offset(renderer: &mut Renderer, i: u32, samples: u32) {
    let side = samples.isqrt();
    renderer.jitter = (glam::Vec2::new((i % side) as f32, (i / side) as f32) + 0.5) / side as f32 - 0.5;
    renderer.effects.counts[3] = (i as f32 + 0.5) / samples as f32;
}
pub(crate) fn dimensions(args: &Value) -> Result<(u32, u32), String> {
    let read = |k: &str, default| {
        args.get(k)
            .map_or(Some(default), Value::as_u64)
            .filter(|v| (64..=4096).contains(v))
            .map(|n| n as u32)
            .ok_or("Choose dimensions from 64 to 4096")
    };
    let (w, h) = (read("width", 1920)?, read("height", 1080)?);
    if w * h > 4096 * 2304 {
        return Err("Image exceeds 4096 × 2304 pixels".into());
    }
    Ok((w, h))
}
pub fn pixels(s: &Session, w: u32, h: u32, offline: bool) -> Result<Vec<u8>, String> {
    Capture::new(s, w, h, if offline { Quality::Offline } else { Quality::Preview })?.frame(s, || false)
}

/// Reuse the GPU context, uploaded scene and readback buffer throughout a clip.
pub(crate) struct Capture {
    rs: RenderState,
    scene: Scene,
    renderer: Renderer,
    target: Target,
    buf: Buffer,
    w: u32,
    h: u32,
    row: u32,
    quality: Quality,
}
impl Capture {
    pub fn new(s: &Session, w: u32, h: u32, quality: Quality) -> Result<Self, String> {
        let setup = egui_wgpu::WgpuSetup::CreateNew(egui_wgpu::WgpuSetupCreateNew::without_display_handle());
        let instance = pollster::block_on(setup.new_instance());
        let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
        let rs =
            pollster::block_on(RenderState::create(&config, &instance, None, egui_wgpu::RendererOptions::default()))
                .map_err(|e| e.to_string())?;
        let (device, queue) = (&rs.device, &rs.queue);
        if w.max(h) > device.limits().max_texture_dimension_2d {
            return Err("Image exceeds GPU limits".into());
        }
        let scene = Scene::upload(device, s);
        let mut renderer = if quality == Quality::Preview {
            Renderer::rig(device, queue)
        } else {
            Renderer::offline(device, queue, quality == Quality::Maximum)
        };
        Scene::textures(&mut renderer, device, queue, s);
        let target = Target::new(device, w, h);
        let row = (w * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&BufferDescriptor {
            label: Some("PNG readback"),
            size: (row * h) as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self { rs, scene, renderer, target, buf, w, h, row, quality })
    }
    pub fn frame(&mut self, s: &Session, cancelled: impl Fn() -> bool) -> Result<Vec<u8>, String> {
        let (w, h, row) = (self.w, self.h, self.row);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let (renderer, scene, target, buf) = (&mut self.renderer, &mut self.scene, &self.target, &self.buf);
        renderer.settings = s.preview;
        renderer.phase = s.show.phase;
        renderer.seconds = s.show.time;
        let camera = crate::link::orbit(s.camera(), s.floor).camera();
        let samples = self.quality.samples();
        if samples > 1 {
            renderer.settings.mode = Mode::Studio;
            if self.quality == Quality::Maximum {
                renderer.settings.shadows = true;
            }
            renderer.effects.counts[2] = if samples == 16 { 2. } else { 1. };
        }
        let mut sum = vec![0u32; if samples > 1 { (w * h * 4) as usize } else { 0 }];
        for i in 0..samples {
            if cancelled() {
                return Err("Cancelled".into());
            }
            if samples > 1 {
                sample_offset(renderer, i, samples);
            }
            scene.render(renderer, device, queue, target, camera, s);
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                target.color.as_image_copy(),
                TexelCopyBufferInfo {
                    buffer: buf,
                    layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
                },
                Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            queue.submit([encoder.finish()]);
            let slice = buf.slice(..);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            slice.map_async(MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
            device.poll(PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
            rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
            let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
            if samples == 1 {
                let mut out = Vec::with_capacity((w * h * 4) as usize);
                for line in data.chunks_exact(row as usize) {
                    out.extend_from_slice(&line[..(w * 4) as usize]);
                }
                drop(data);
                buf.unmap();
                return Ok(out);
            }
            for (src, dst) in data.chunks_exact(row as usize).zip(sum.chunks_exact_mut((w * 4) as usize)) {
                for (&v, p) in src.iter().zip(dst) {
                    *p += u32::from(v) * u32::from(v);
                }
            }
            drop(data);
            buf.unmap();
        }
        Ok(sum.into_iter().map(|n| (n as f32 / samples as f32).sqrt().round() as u8).collect())
    }
}
pub fn png(s: &Session, path: &Path, args: &Value, overwrite: bool) -> Result<Value, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err("Choose a .png filename".into());
    }
    let (w, h) = dimensions(args)?;
    let quality = Quality::parse(args, Quality::Offline)?;
    let rgba = Capture::new(s, w, h, quality)?.frame(s, || false)?;
    let mut output = vec![];
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    crate::show::write(path, &output, overwrite)?;
    Ok(json!({"path":path,"width":w,"height":h,"samples":quality.samples()}))
}

#[test]
fn png_quality_compatibility_and_limits() {
    use Quality::*;
    for (args, expected) in [
        (json!({}), Offline),
        (json!({"offline":false}), Preview),
        (json!({"offline":true}), Offline),
        (json!({"offline":false,"quality":"maximum"}), Maximum),
    ] {
        assert_eq!(Quality::parse(&args, Offline).unwrap(), expected);
    }
    assert_eq!(dimensions(&json!({})).unwrap(), (1920, 1080));
    assert!(dimensions(&json!({"width":4096,"height":4096})).is_err());
    assert!(dimensions(&json!({"width":4294967424_u64})).is_err());
}
