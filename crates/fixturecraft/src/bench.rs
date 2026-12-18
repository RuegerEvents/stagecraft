//! Offscreen throughput experiment. Includes submission and a wait for GPU completion,
//! excludes window compositing, network input and fixture evaluation.
use std::time::Instant;

use glam::{Mat4, Vec3};
use lighting_renderer::{Camera, Instance, Model, Renderer, Target};

pub fn run(surfaces: bool) -> Result<(), String> {
    let setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    let setup = egui_wgpu::WgpuSetup::CreateNew(setup);
    let instance = pollster::block_on(setup.new_instance());
    let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
    let rs = pollster::block_on(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        egui_wgpu::RendererOptions::default(),
    ))
    .map_err(|e| e.to_string())?;
    let (device, queue) = (&rs.device, &rs.queue);
    let mut renderer = Renderer::new(device, queue);
    renderer.settings.mode = lighting_renderer::Mode::Live;
    let target = Target::new(device, 1920, 1080);
    let fixture = super::Session::demo();
    let model = Model::new(device, &fixture.runtime.mesh);
    let state = fixture.state();
    let camera =
        Camera { fov: 38., eye: Vec3::new(0., -38000., 4000.), target: Vec3::new(0., 0., -4100.), floor: -8500. };
    println!("{} · 1920×1080 · Live · submit to completion (ms)", rs.adapter.get_info().name);
    let block = stagecraft_gdtf::models::primitives::primitive(
        &stagecraft_gdtf::PrimitiveType::Cube,
        Vec3::new(9000., 470., 300.),
    );
    let blocker = Model::scenery(device, &block);
    let rigid = fixture_runtime::State { channels: vec![], transforms: vec![Mat4::IDENTITY], beams: vec![] };
    for n in [32, 128, 512] {
        let cols = (2. * n as f32).sqrt() as usize;
        for variant in [false, true] {
            let overlap = surfaces || variant;
            renderer.settings.shadows = !surfaces || variant;
            renderer.settings.reflections =
                if surfaces && !variant { 0. } else { lighting_renderer::Settings::default().reflections };
            let mut instances: Vec<_> = (0..n)
                .map(|i| {
                    let p = Vec3::new(
                        (i % cols) as f32 + 0.5 - cols as f32 / 2.,
                        (i / cols) as f32 + 0.5 - (n / cols) as f32 / 2.,
                        0.,
                    ) * 950.;
                    let rotation = if overlap {
                        glam::Quat::from_rotation_arc(Vec3::NEG_Z, (camera.target - p).normalize())
                    } else {
                        glam::Quat::IDENTITY
                    };
                    Instance { state: &state, placement: Mat4::from_rotation_translation(rotation, p) }
                })
                .collect();
            let mut times = Vec::new();
            for frame in 0..65 {
                let angle = frame as f32 * 0.05;
                if surfaces {
                    for i in &mut instances {
                        let p = i.placement.w_axis.truncate();
                        let aim = camera.target + Vec3::X * angle.sin() * 900.;
                        let rot = glam::Quat::from_rotation_arc(Vec3::NEG_Z, (aim - p).normalize());
                        i.placement = Mat4::from_rotation_translation(rot, p);
                    }
                }
                let start = Instant::now();
                if surfaces {
                    renderer.phase = angle;
                    let scenery =
                        Instance { placement: Mat4::from_translation(Vec3::new(0., 0., -3800.)), state: &rigid };
                    renderer.draw_scene(
                        device,
                        queue,
                        &target,
                        camera,
                        &[
                            lighting_renderer::Batch { model: &model, instances: &instances },
                            lighting_renderer::Batch { model: &blocker, instances: &[scenery] },
                        ],
                    );
                } else {
                    renderer.draw(device, queue, &target, camera, &model, &instances);
                }
                device.poll(egui_wgpu::wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
                if frame >= 5 {
                    times.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{n:3} {:9} median {:6.2}   p95 {:6.2}",
                match (surfaces, variant) {
                    (true, true) => "effects",
                    (true, false) => "baseline",
                    (false, true) => "crossing",
                    (false, false) => "parallel",
                },
                times[30],
                times[56]
            );
        }
    }
    Ok(())
}
