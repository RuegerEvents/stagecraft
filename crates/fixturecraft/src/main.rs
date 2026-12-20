//! FixtureCraft — native single-device GDTF bench.
mod bench;
mod mcp;
use fixturecraft::{Session, ui};
use std::path::Path;
use std::sync::{Arc, Mutex};

fn main() -> Result<(), String> {
    let mut session = Session::demo();
    let mut edit = false;
    let mut window_mcp = false;
    let mut project = None;
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|v| v == "--stagecraft-link") {
        if args.len() != 1 {
            return Err("StageCraft link requires exclusive stdin".into());
        }
        let (file, connection) = fixturecraft::project::open()?;
        session = file;
        project = Some(connection);
        edit = true;
        args.next();
    }
    for arg in args {
        match arg.to_str() {
            Some("mcp") => {
                return mcp::serve(&mut session, std::io::stdin().lock(), std::io::stdout().lock())
                    .map_err(|e| e.to_string());
            }
            Some("--edit") => edit = true,
            Some("--mcp-window") => window_mcp = true,
            Some("--benchmark") => return bench::run(false),
            Some("--benchmark-surfaces") => return bench::run(true),
            Some("--help" | "-h") => {
                println!("fixturecraft [--edit] [file.gdtf] [mcp | --mcp-window | --benchmark | --benchmark-surfaces]");
                return Ok(());
            }
            _ => session.open(Path::new(&arg))?,
        }
    }
    let session = Arc::new(Mutex::new(session));
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/app-icon/fixturecraft-256.png"))
        .map_err(|e| e.to_string())?;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1320., 820.])
            .with_min_inner_size([980., 580.]),
        ..Default::default()
    };
    craft_desktop::run_native(
        "FixtureCraft",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            craft_desktop::set_wake(&ctx);
            ui::setup(&ctx);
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
            Ok(Box::new(
                ui::App::new(ctx, cc.wgpu_render_state.clone().ok_or("GPU unavailable")?, session)
                    .with_editor(edit)
                    .with_project(project),
            ))
        }),
    )
}
