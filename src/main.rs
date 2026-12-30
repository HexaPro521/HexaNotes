// Don't open a console window alongside the release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
mod dialogs;
mod draw;
mod edit;
mod files;
mod markdown;
mod panels;
mod platform;
mod store;
mod theme;
#[cfg(test)]
mod ui_tests;

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    desktop::main();
}

#[cfg(target_arch = "wasm32")]
fn main() {
    platform::start();
}
