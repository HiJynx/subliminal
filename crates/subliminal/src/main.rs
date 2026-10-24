// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod editor_view;
mod paths;
mod project;
mod ui;

use eframe::egui;

const USAGE: &str = "Subliminal — a fast, free text editor

Usage: subliminal [OPTIONS] [PATH[:LINE]]...

Arguments:
  PATH        Files to open, or a folder to open in the sidebar
  PATH:LINE   Open a file at a line

Options:
  -h, --help     Print this help
  -V, --version  Print the version

Environment:
  SUBLIMINAL_CONFIG_DIR  Use this folder for settings and packages
  SUBLIMINAL_RENDERER    \"wgpu\" (default) or \"glow\" (OpenGL)";

struct Subliminal {
    app: app::App,
    #[cfg(debug_assertions)]
    capture: Option<devtools::Capture>,
}

impl eframe::App for Subliminal {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        if let Some(capture) = &mut self.capture {
            capture.tick(&ctx, &mut self.app);
        }
        let app = &mut self.app;
        app.apply_style(&ctx);
        app.poll_background(&ctx);
        app.handle_close_request(&ctx);
        app.handle_keyboard(&ctx);
        app.chrome_ui(ui);
        app.notify_modifications();
        app.finish_frame(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.app.settings.hot_exit {
            self.app.save_session();
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("subliminal {}", subliminal_core::VERSION);
        return Ok(());
    }

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icons/subliminal-256.png"))
        .expect("bundled icon is a valid PNG");
    let renderer = match std::env::var("SUBLIMINAL_RENDERER").as_deref() {
        Ok("glow") | Ok("gl") | Ok("opengl") => eframe::Renderer::Glow,
        _ => eframe::Renderer::Wgpu,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Subliminal")
            .with_app_id("subliminal")
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([480.0, 320.0])
            .with_drag_and_drop(true)
            .with_icon(icon),
        renderer,
        ..Default::default()
    };
    eframe::run_native(
        "Subliminal",
        options,
        Box::new(move |cc| {
            Ok(Box::new(Subliminal {
                app: app::App::new(cc, args),
                #[cfg(debug_assertions)]
                capture: devtools::Capture::from_env(),
            }))
        }),
    )
}

/// Debug-build helpers for checking the UI without a screenshot tool:
/// `SUBLIMINAL_COMMANDS='[["cmd", {"arg": 1}], ...]'` runs commands after startup, then
/// `SUBLIMINAL_SCREENSHOT=out.png` saves the window to a PNG and exits.
#[cfg(debug_assertions)]
mod devtools {
    use eframe::egui;
    use eframe::icon_data::IconDataExt;
    use serde_json::Value;

    pub struct Capture {
        path: Option<String>,
        commands: Vec<(String, Value)>,
        frame: u32,
    }

    impl Capture {
        pub fn from_env() -> Option<Self> {
            let path = std::env::var("SUBLIMINAL_SCREENSHOT").ok();
            let commands: Vec<(String, Value)> = std::env::var("SUBLIMINAL_COMMANDS")
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            (path.is_some() || !commands.is_empty()).then_some(Self { path, commands, frame: 0 })
        }

        pub fn tick(&mut self, ctx: &egui::Context, app: &mut crate::app::App) {
            self.frame += 1;
            if self.frame == 3 {
                for (cmd, args) in std::mem::take(&mut self.commands) {
                    app.run_command(ctx, &cmd, &args);
                }
            }
            if self.frame == 20 {
                if let Some(path) = self.path.take() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                        move |image| {
                            let icon = egui::IconData {
                                rgba: image.pixels.iter().flat_map(|c| c.to_array()).collect(),
                                width: image.width() as u32,
                                height: image.height() as u32,
                            };
                            match icon.to_png_bytes() {
                                Ok(png) => {
                                    let _ = std::fs::write(&path, png);
                                    eprintln!("screenshot saved to {path}");
                                }
                                Err(e) => eprintln!("screenshot failed: {e}"),
                            }
                            std::process::exit(0);
                        },
                    )));
                }
            }
            ctx.request_repaint();
        }
    }
}
