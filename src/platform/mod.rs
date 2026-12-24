//! What differs between the desktop and the web: storage, file dialogs and text input.
//!
//! Both modules provide the same `Platform`. The Android app is the web version
//! inside a native shell, see `web/host.js` and `android/`.

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;
#[cfg(target_arch = "wasm32")]
pub use web::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    Image,
    Notes,
}
