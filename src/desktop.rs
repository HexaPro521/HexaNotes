//! Starts the app on Windows, macOS and Linux.

use crate::{app, files, platform::Platform, store};
use eframe::egui;
use std::fs::{File, TryLockError};
use std::path::PathBuf;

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

/// Set for the second attempt when OpenGL turned out not to work.
const FALLBACK: &str = "HEXANOTES_WGPU";

fn run() -> files::Result<()> {
    let dir = data_dir()?;
    // Two windows editing the same note would overwrite each other's changes.
    let lock = File::create(dir.join("hexanotes.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err("HexaNotes is already running.".into()),
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    let store = store::Store::open(&dir.join("notes.db")).map_err(|e| {
        format!(
            "The notes database could not be opened:\n{e}\n\nDaily backups are kept in:\n{}",
            dir.join("backups").display()
        )
    })?;
    let backup = files::daily_backup(&store, &dir);

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?;
    // OpenGL starts several times faster and needs far less memory than DirectX 12 on Windows,
    // but isn't available everywhere (some virtual machines and remote sessions).
    let fallback = std::env::var_os(FALLBACK).is_some();
    let options = eframe::NativeOptions {
        renderer: if fallback { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow },
        viewport: egui::ViewportBuilder::default()
            .with_app_id("hexanotes") // Links the window to hexanotes.desktop on Linux.
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([360.0, 420.0])
            .with_icon(icon),
        persistence_path: Some(dir.join("window.ron")),
        ..Default::default()
    };
    let result = eframe::run_native(
        "HexaNotes",
        options,
        Box::new(move |cc| {
            let mut app = app::App::new(&cc.egui_ctx, store, Platform::new(dir));
            if let Err(e) = backup {
                app.error(format!("Today's backup failed: {e}"));
            }
            Ok(Box::new(app))
        }),
    );
    drop(lock);
    if result.is_err() && !fallback {
        std::process::Command::new(std::env::current_exe()?).env(FALLBACK, "1").spawn()?;
        return Ok(());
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
