//! BeamCraft native MVR viewer.
mod demo;
mod encoder;
mod input;
mod link;
mod looks;
mod material;
mod mcp;
mod media;
mod person;
mod rig;
mod show;
mod show_tools;
mod stage;
mod take;
mod ui;
mod video;
use fixturecraft::ui::setup;
use rig::Session;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--sheet") {
        args.next();
        let file = args.next().ok_or("Expected a .beamcraft project")?;
        let mut scene = Session::load_project(Path::new(&file))?;
        let Some(request) = args.next() else {
            println!(
                "{}",
                serde_json::json!({"looks":scene.show.looks.names(),"cameras":scene.show.cameras.keys().collect::<Vec<_>>()})
            );
            return Ok(());
        };
        let request: serde_json::Value =
            serde_json::from_str(request.to_str().ok_or("Expected JSON")?).map_err(|e| e.to_string())?;
        for (field, cmd) in [("look", "look_recall"), ("camera", "camera_recall")] {
            if let Some(name) = request[field].as_str() {
                scene.show_command(cmd, &serde_json::json!({"name":name,"seconds":0}))?;
            }
        }
        let result = scene.show_command("render_png", &request)?;
        println!("{result}");
        return Ok(());
    }
    let linked = args.peek().is_some_and(|s| s == "--stagecraft-link");
    let mut session = if linked {
        args.next();
        if args.peek().is_some() {
            return Err("StageCraft link requires exclusive stdin".into());
        }
        let Some(scene) = link::first()? else { return Ok(()) };
        scene
    } else if args.peek().is_some_and(|s| s == "--optics") {
        args.next();
        Session::optics_demo()
    } else {
        Session::demo()
    };
    let mut window_mcp = false;
    for arg in args {
        match arg.to_str() {
            Some("mcp") => {
                return mcp::serve(&mut session, std::io::stdin().lock(), std::io::stdout().lock())
                    .map_err(|e| e.to_string());
            }
            Some("--mcp-window") => window_mcp = true,

            Some("--help" | "-h") => {
                println!("beamcraft [--optics | file.mvr | file.beamcraft] [mcp | --mcp-window]");
                println!("beamcraft --sheet file.beamcraft [JSON render_png request with optional look and camera]");
                return Ok(());
            }
            _ => session.open(Path::new(&arg))?,
        }
    }
    let session = Arc::new(Mutex::new(session));
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/app-icon/beamcraft-256.png"))
        .map_err(|e| e.to_string())?;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1380., 850.])
            .with_min_inner_size([920., 560.]),
        ..Default::default()
    };
    craft_desktop::run_native(
        "BeamCraft",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            craft_desktop::set_wake(&ctx);
            setup(&ctx);
            if linked {
                link::follow(session.clone(), ctx.clone());
            }
            if window_mcp {
                let shared = session.clone();
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let result = mcp::serve_with(
                        |name, args| {
                            let result = shared.lock().unwrap().execute(name, args);
                            wake.request_repaint();
                            result
                        },
                        std::io::stdin().lock(),
                        std::io::stdout().lock(),
                    );
                    if let Err(e) = result {
                        eprintln!("MCP: {e}");
                    }
                    wake.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            }
            Ok(Box::new(ui::App::new(ctx, cc.wgpu_render_state.clone().ok_or("GPU unavailable")?, session)))
        }),
    )
}
