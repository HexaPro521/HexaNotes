//! Fonts and colours.

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke,
    TextStyle, Theme, Visuals, vec2,
};
use std::sync::Arc;

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn install(ctx: &Context) {
    install_fonts(ctx);
    ctx.set_visuals_of(Theme::Dark, visuals(true));
    ctx.set_visuals_of(Theme::Light, visuals(false));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        if crate::platform::is_touch() {
            // Big enough to hit with a finger.
            style.spacing.interact_size.y = 38.0;
            style.spacing.button_padding = vec2(11.0, 9.0);
            style.spacing.icon_width = 20.0;
        }
        for (text_style, font) in [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, bold(20.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ] {
            style.text_styles.insert(text_style, font);
        }
    });
}

/// Embeds the text fonts, so the app looks the same everywhere. Fonts of the device fill the gaps.
#[cfg(not(windows))]
fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let bold = FontFamily::Name("bold".into());
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold.clone(), fallback);
    let regular: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
    let heavy: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
    for (name, bytes, family) in
        [("Inter", regular, FontFamily::Proportional), ("Inter Bold", heavy, bold)]
    {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        fonts.families.entry(family).or_default().insert(0, name.to_owned());
    }
    ctx.set_fonts(fonts);
}

/// Puts the Windows fonts ahead of the built-in ones, which remain as fallback.
#[cfg(windows)]
fn install_fonts(ctx: &Context) {
    let windows = std::env::var_os("WINDIR")
        .map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from);
    let mut fonts = FontDefinitions::default();
    let bold = FontFamily::Name("bold".into());
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold.clone(), fallback);
    for (file, family) in [
        ("segoeui.ttf", FontFamily::Proportional),
        ("segoeuib.ttf", bold),
        ("consola.ttf", FontFamily::Monospace),
    ] {
        if let Ok(bytes) = std::fs::read(windows.join("Fonts").join(file)) {
            fonts.font_data.insert(file.to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts.families.entry(family).or_default().insert(0, file.to_owned());
        }
    }
    // Symbols that the text fonts lack.
    let symbols = "seguisym.ttf";
    if let Ok(bytes) = std::fs::read(windows.join("Fonts").join(symbols)) {
        fonts.font_data.insert(symbols.to_owned(), Arc::new(FontData::from_owned(bytes)));
        for family in fonts.families.values_mut() {
            family.push(symbols.to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

struct Palette {
    panel: u32,
    window: u32,
    field: u32,
    faint: u32,
    line: u32,
    text: u32,
    strong: u32,
    weak: u32,
    accent: u32,
    selection: u32,
    code: u32,
    button: u32,
    hover: u32,
    error: u32,
}

const DARK: Palette = Palette {
    panel: 0x1E222A,
    window: 0x262B35,
    field: 0x181B21,
    faint: 0x242933,
    line: 0x343B48,
    text: 0xD3D7DE,
    strong: 0xF7F7F5,
    weak: 0x949CAA,
    accent: 0xEBAA3F,
    selection: 0x574525,
    code: 0x2B313C,
    button: 0x2D3440,
    hover: 0x394251,
    error: 0xFF7B72,
};

const LIGHT: Palette = Palette {
    panel: 0xFBFAF7,
    window: 0xFFFFFF,
    field: 0xFFFFFF,
    faint: 0xF2F0EA,
    line: 0xDEDAD0,
    text: 0x34383F,
    strong: 0x14161A,
    weak: 0x666C75,
    accent: 0x9A5B00,
    selection: 0xF8DDAA,
    code: 0xEFECE4,
    button: 0xE9E5DB,
    hover: 0xDDD7C9,
    error: 0xB3261E,
};

fn visuals(dark: bool) -> Visuals {
    let hex = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let (mut v, p) = if dark { (Visuals::dark(), DARK) } else { (Visuals::light(), LIGHT) };
    v.panel_fill = hex(p.panel);
    v.window_fill = hex(p.window);
    v.extreme_bg_color = hex(p.field);
    v.faint_bg_color = hex(p.faint);
    v.window_stroke = Stroke::new(1.0, hex(p.line));
    v.window_corner_radius = CornerRadius::same(10);
    v.weak_text_color = Some(hex(p.weak));
    v.hyperlink_color = hex(p.accent);
    v.code.bg_color = hex(p.code);
    v.selection.bg_fill = hex(p.selection);
    v.selection.stroke = Stroke::new(1.0, hex(p.strong));
    v.text_cursor.stroke = Stroke::new(2.0, hex(p.accent));
    v.error_fg_color = hex(p.error);
    let w = &mut v.widgets;
    for (state, fill, text) in [
        (&mut w.noninteractive, p.panel, p.text),
        (&mut w.inactive, p.button, p.text),
        (&mut w.hovered, p.hover, p.strong),
        (&mut w.active, p.hover, p.strong),
        (&mut w.open, p.hover, p.text),
    ] {
        state.corner_radius = CornerRadius::same(6);
        state.expansion = 0.0;
        state.fg_stroke = Stroke::new(1.0, hex(text));
        state.bg_stroke = Stroke::NONE;
        state.bg_fill = hex(fill);
        state.weak_bg_fill = hex(fill);
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0, hex(p.line));
    v
}

/// The name of a shortcut on this system, given its name on Windows.
pub fn shortcut(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.replace("Ctrl", "Cmd").replace("Alt", "Option")
    } else {
        keys.to_owned()
    }
}
