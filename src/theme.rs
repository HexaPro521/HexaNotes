//! Fonts and colours.

use eframe::egui::{Context, FontFamily, FontId};

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(hexa_ui::BOLD.into()))
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(hexa_ui::fonts());
    hexa_ui::install(ctx, &hexa_ui::NOTES);
    hexa_ui::touch(ctx, crate::platform::is_touch());
}

/// The name of a shortcut on this system, given its name on Windows.
pub fn shortcut(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.replace("Ctrl", "Cmd").replace("Alt", "Option")
    } else {
        keys.to_owned()
    }
}
