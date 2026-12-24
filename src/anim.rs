//! Small animations. They all take `Style::animation_time`, which is zero when turned off.

use eframe::egui::{
    Context, Id, Ui, Vec2,
    emath::{TSTransform, easing::cubic_out},
    style::ScrollAnimation,
};
use std::fmt::Debug;
use std::hash::Hash;

const SECONDS: f32 = 0.18;

pub fn set_enabled(ctx: &Context, on: bool) {
    ctx.all_styles_mut(|style| {
        style.animation_time = if on { SECONDS } else { 0.0 };
        style.scroll_animation = if on { ScrollAnimation::default() } else { ScrollAnimation::none() };
    });
}

pub fn enabled(ctx: &Context) -> bool {
    ctx.global_style().animation_time > 0.0
}

/// Goes from 0 to 1 whenever `key` changes. Nothing moves the first time it is seen.
pub fn since_change(ctx: &Context, name: &str, key: impl Hash + Debug) -> f32 {
    let key = Id::unique(&key);
    let (now, ahead) = ctx.input(|i| (i.time, i.predicted_dt * 0.5));
    let start = ctx.data_mut(|data| {
        let known: &mut (Id, f64) =
            data.get_temp_mut_or_insert_with(Id::unique(("anim", name)), || (key, f64::MIN));
        if known.0 != key {
            *known = (key, now);
        }
        known.1
    });
    if !enabled(ctx) {
        return 1.0;
    }
    let t = ((now - start) as f32 + ahead) / ctx.global_style().animation_time;
    if t < 1.0 {
        ctx.request_repaint();
    }
    cubic_out(t.clamp(0.0, 1.0))
}

/// Draws contents that fade in while moving into place from `offset`. Clicks aren't affected.
pub fn enter<R>(ui: &mut Ui, t: f32, offset: Vec2, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let transform = TSTransform::from_translation(offset * (1.0 - t));
    ui.with_visual_transform(transform, |ui| {
        ui.multiply_opacity(t);
        add_contents(ui)
    })
    .inner
}
