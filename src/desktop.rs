//! Starts the app on Windows, macOS and Linux.

use crate::{app, files, platform::Platform, store};
use eframe::egui_wgpu::WgpuSetup;
use eframe::{egui, wgpu};
use std::fs::{File, TryLockError};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The app's folder in the usual place for app data.
const FOLDER: &str = if cfg!(target_os = "linux") { "hexanotes" } else { "HexaNotes" };

/// Where notes live, unless `HEXANOTES_DATA_DIR` is set: in `%APPDATA%` on Windows,
/// `~/Library/Application Support` on macOS and `~/.local/share` on Linux.
fn data_dir() -> files::Result<PathBuf> {
    let dir = match std::env::var_os("HEXANOTES_DATA_DIR") {
        Some(dir) => std::path::absolute(dir)?,
        None => dirs::data_dir().ok_or("the folder for app data was not found")?.join(FOLDER),
    };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}


/// Where to read which graphics system to use.
const GRAPHICS: &str = "HEXANOTES_GRAPHICS";

/// Graphics systems, in the order in which they are tried.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Graphics {
    DirectX,
    Metal,
    Vulkan,
    OpenGl,
    /// Drawing without a graphics card, as in some virtual machines.
    Software,
}

impl Graphics {
    const ORDER: &[Self] = if cfg!(all(windows, target_pointer_width = "32")) {
        // wgpu 30 can't create DirectX 12 pipelines in 32-bit programs.
        &[Self::Vulkan, Self::OpenGl]
    } else if cfg!(windows) {
        &[Self::DirectX, Self::Vulkan, Self::OpenGl, Self::Software]
    } else if cfg!(target_os = "macos") {
        &[Self::Metal, Self::OpenGl]
    } else {
        &[Self::Vulkan, Self::OpenGl, Self::Software]
    };

    fn name(self) -> &'static str {
        match self {
            Self::DirectX => "directx",
            Self::Metal => "metal",
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
            Self::Software => "software",
        }
    }

    fn chosen() -> Self {
        let name = std::env::var(GRAPHICS).unwrap_or_default().to_lowercase();
        *Self::ORDER.iter().find(|g| g.name() == name).unwrap_or(&Self::ORDER[0])
    }

    fn next(self) -> Option<Self> {
        let at = Self::ORDER.iter().position(|g| *g == self)?;
        Self::ORDER.get(at + 1).copied()
    }

    fn apply(self, options: &mut eframe::NativeOptions) {
        if self == Self::OpenGl {
            options.renderer = eframe::Renderer::Glow;
            return;
        }
        options.renderer = eframe::Renderer::Wgpu;
        // Shows what is typed one frame sooner.
        options.wgpu_options.surface = eframe::SurfaceConfig::LOW_LATENCY;
        let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup else { return };
        setup.instance_descriptor.backends = match self {
            Self::Metal => wgpu::Backends::METAL,
            Self::Vulkan => wgpu::Backends::VULKAN,
            _ if cfg!(windows) => wgpu::Backends::DX12,
            _ => wgpu::Backends::VULKAN,
        };
        let software = self == Self::Software;
        setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
            let speed = |adapter: &wgpu::Adapter| match adapter.get_info().device_type {
                wgpu::DeviceType::DiscreteGpu => 0,
                wgpu::DeviceType::IntegratedGpu => 1,
                wgpu::DeviceType::Cpu => 3,
                _ => 2,
            };
            adapters
                .iter()
                .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
                .filter(|a| software == (a.get_info().device_type == wgpu::DeviceType::Cpu))
                .min_by_key(|a| speed(a))
                .cloned()
                .ok_or_else(|| "no suitable graphics card".to_owned())
        }));
        // The default reserves memory for games: twice as much, for no gain here.
        let describe = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..describe(adapter)
        });
    }
}

fn restart_with(graphics: Graphics) -> files::Result<()> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command.args(std::env::args_os().skip(1)).env(GRAPHICS, graphics.name());
    #[cfg(unix)]
    return Err(std::os::unix::process::CommandExt::exec(&mut command).into());
    #[cfg(not(unix))]
    {
        command.spawn()?;
        Ok(())
    }
}

fn run() -> files::Result<()> {
    let dir = data_dir()?;
    // Two windows editing the same note would overwrite each other's changes.
    let lock = File::create(dir.join("hexanotes.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err("HexaNotes is already running. To add a file, drop it onto that window.".into()),
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    let store = store::Store::open(&dir.join("notes.db")).map_err(|e| {
        format!(
            "The notes database could not be opened:\n{e}\n\nDaily backups are kept in:\n{}",
            dir.join("backups").display()
        )
    })?;
    let backup = files::daily_backup(&store, &dir);

    let graphics = Graphics::chosen();
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("hexanotes") // Links the window to hexanotes.desktop on Linux.
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([360.0, 420.0])
            .with_icon(hexa_ui::window_icon(&hexa_ui::NOTES)),
        persistence_path: Some(dir.join("window.ron")),
        ..Default::default()
    };
    graphics.apply(&mut options);
    let started = Arc::new(AtomicBool::new(false));
    let starting = started.clone();
    let start = move || eframe::run_native(
        "HexaNotes",
        options,
        Box::new(move |cc| {
            starting.store(true, Ordering::Relaxed);
            let mut app = app::App::new(&cc.egui_ctx, store, Platform::new(dir));
            app.graphics = match &cc.wgpu_render_state {
                Some(state) => {
                    let info = state.adapter.get_info();
                    format!("{} on {}", info.backend, info.name)
                }
                None => "OpenGL".to_owned(),
            };
            eprintln!("Graphics: {}", app.graphics);
            // Files opened with the app, such as a .hexanotes that was double-clicked.
            for file in std::env::args_os().skip(1) {
                app.platform.receive(file.as_ref());
            }
            if let Err(e) = backup {
                app.error(format!("Today's backup failed: {e}"));
            }
            Ok(Box::new(app))
        }),
    );
    // Faulty graphics drivers can also cause a panic instead of an error.
    let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(start)) {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(panic) if started.load(Ordering::Relaxed) => std::panic::resume_unwind(panic),
        Err(_) => Err("the graphics could not be started".to_owned()),
    };
    drop(lock);
    if result.is_err()
        && !started.load(Ordering::Relaxed)
        && let Some(next) = graphics.next()
    {
        // Windows can only be opened once per process, so trying again takes a new one.
        return restart_with(next);
    }
    Ok(result?)
}

pub fn main() {
    if let Err(e) = run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("HexaNotes")
            .set_description(e.to_string())
            .show();
        std::process::exit(1);
    }
}
