//! Offscreen rendering with a frozen scene clock. No egui paint or window capture.
use super::*;
use image::ImageEncoder;
use serde_json::{Value, json};
use std::path::Path;
use wgpu::*;

pub fn pixels(s: &Session, w: u32, h: u32, offline: bool) -> Result<Vec<u8>, String> {
    if !(64..=4096).contains(&w) || !(64..=4096).contains(&h) || w * h > 4096 * 2304 {
        return Err("Choose dimensions from 64 to 4096 and at most 4096 × 2304 pixels".into());
    }
    let setup = egui_wgpu::WgpuSetup::CreateNew(egui_wgpu::WgpuSetupCreateNew::without_display_handle());
    let instance = pollster::block_on(setup.new_instance());
    let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
    let rs = pollster::block_on(RenderState::create(&config, &instance, None, egui_wgpu::RendererOptions::default()))
        .map_err(|e| e.to_string())?;
    let (device, queue) = (&rs.device, &rs.queue);
    if w.max(h) > device.limits().max_texture_dimension_2d {
        return Err("Image exceeds GPU limits".into());
    }
    let mut scene = Scene::upload(device, s);
    let mut renderer = Renderer::new(device, queue);
    Scene::textures(&mut renderer, device, queue, s);
    let target = Target::new(device, w, h);
    renderer.settings = s.preview;
    renderer.phase = s.show.phase;
    renderer.seconds = s.show.time;
    renderer.deck = s.deck;
    let camera = crate::link::orbit(s.camera(), s.floor).camera();
    let row = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&BufferDescriptor {
        label: Some("PNG readback"),
        size: (row * h) as u64,
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let samples = if offline {
        renderer.settings.mode = Mode::Studio;
        renderer.effects.counts[2] = 1.;
        4
    } else {
        1
    };
    let mut sum = vec![0u32; (w * h * 4) as usize];
    for i in 0..samples {
        if offline {
            renderer.jitter = glam::Vec2::new((i % 2) as f32 * 0.5 - 0.25, (i / 2) as f32 * 0.5 - 0.25);
            renderer.effects.counts[3] = 0.2 + 0.2 * i as f32;
        }
        scene.render(&mut renderer, device, queue, &target, camera, s);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.color.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &buf,
                layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        let slice = buf.slice(..);
        slice.map_async(MapMode::Read, |_| {});
        device.poll(PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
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
pub fn png(s: &Session, path: &Path, args: &Value, overwrite: bool) -> Result<Value, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err("Choose a .png filename".into());
    }
    let dimension = |name: &str, default| {
        args.get(name)
            .map_or(Some(default), Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("Invalid dimensions")
    };
    let (w, h) = (dimension("width", 1920)?, dimension("height", 1080)?);
    let offline = args["offline"].as_bool().unwrap_or(true);
    let rgba = pixels(s, w, h, offline)?;
    let mut output = vec![];
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    crate::show::write(path, &output, overwrite)?;
    Ok(json!({"path":path,"width":w,"height":h,"samples":if offline{4}else{1}}))
}
