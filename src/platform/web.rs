//! The browser side. `web/host.js` does the parts that are easier in JavaScript,
//! and hides whether notes are kept by a browser or by the Android app.

use super::Pick;
use crate::app::App;
use crate::edit;
use crate::files::{self, Files, Incoming, Result};
use crate::store::Store;
use eframe::egui::{self, Context, Rect};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use wasm_bindgen::prelude::*;

/// Largest image side; phones can't show much larger textures.
pub const MAX_IMAGE: u32 = 2048;

mod host {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/web/host.js")]
    extern "C" {
        #[wasm_bindgen(catch)]
        pub async fn init() -> Result<JsValue, JsValue>;
        pub fn ready();
        pub fn failed(message: &str);
        pub fn is_touch() -> bool;
        pub fn reduced_motion() -> bool;
        pub fn listen(
            wake: &Closure<dyn FnMut()>,
            flush: &Closure<dyn FnMut()>,
            back: &Closure<dyn FnMut() -> bool>,
        );
        pub fn set_page_color(color: &str, dark: bool);

        pub fn read_db() -> Option<Vec<u8>>;
        pub fn write_db(bytes: &[u8]);
        pub fn read_file(name: &str) -> Option<Vec<u8>>;
        pub fn write_file(name: &str, bytes: &[u8]);
        pub fn take_error() -> Option<String>;

        pub fn pick(accept: &str);
        pub fn next_incoming() -> bool;
        pub fn incoming_name() -> String;
        pub fn incoming_bytes() -> Vec<u8>;
        pub fn save_file(name: &str, mime: &str, bytes: &[u8]);

        #[allow(clippy::too_many_arguments)]
        pub fn editor_place(x: f32, y: f32, w: f32, h: f32, size: f32, color: &str, caret: &str);
        pub fn editor_hide();
        pub fn editor_set(text: &str);
        pub fn editor_changed() -> bool;
        pub fn editor_fade(ms: f32);
        pub fn editor_text() -> String;
        pub fn editor_start() -> usize;
        pub fn editor_end() -> usize;
        pub fn editor_select(start: usize, end: usize);
        pub fn editor_focus();
    }
}

/// Whether the app is mainly used with fingers.
pub fn is_touch() -> bool {
    host::is_touch()
}

/// Whether the system is set to avoid animations.
pub fn reduced_motion() -> bool {
    host::reduced_motion()
}

/// The text field laid over the editor on touch screens. Unlike the one drawn by
/// egui, it has the system's selection handles, autocorrect and suggestions.
#[derive(Default)]
struct Editor {
    note: Option<i64>,
    /// What the field contains, as far as we know.
    text: String,
    select: Option<Range<usize>>,
    focus: bool,
    placed: bool,
    /// Whether it was there in the previous frame.
    visible: bool,
}

#[derive(Default)]
pub struct Platform {
    /// State of the database when it was last stored.
    stored: Option<u64>,
    shown_images: HashSet<String>,
    dropped: Rc<RefCell<Vec<Incoming>>>,
    page_color: Option<egui::Color32>,
    editor: Editor,
}

fn css(color: egui::Color32) -> String {
    let [r, g, b, _] = color.to_array();
    format!("rgb({r},{g},{b})")
}

impl Platform {
    // ---- storage ----

    /// Stores the database if anything changed since the last call.
    pub fn persist(&mut self, store: &mut Store) -> Result<()> {
        let changes = store.changes();
        if self.stored != Some(changes) {
            host::write_db(&store.to_bytes()?);
            self.stored = Some(changes);
        }
        Ok(())
    }

    pub fn attachment(&self, name: &str) -> Option<Vec<u8>> {
        host::read_file(name)
    }

    pub fn write_attachment(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        host::write_file(name, bytes);
        Ok(())
    }

    /// Makes the images in a note available, returning the prefix for their links.
    pub fn image_base(&mut self, ctx: &Context, body: &str) -> String {
        for name in files::attachment_names(body) {
            if !self.shown_images.contains(&name)
                && let Some(bytes) = host::read_file(&name)
            {
                ctx.include_bytes(format!("bytes://{}/{name}", files::ATTACHMENTS), bytes);
                self.shown_images.insert(name);
            }
        }
        "bytes://".to_owned()
    }

    // ---- files ----

    pub fn pick(&mut self, _frame: &eframe::Frame, what: Pick) {
        host::pick(match what {
            Pick::Image => "image/*",
            Pick::Notes => ".hexanotes,.md,.markdown,.txt,.zip,text/plain,text/markdown,application/zip",
        });
    }

    pub fn receive_dropped(&mut self, ctx: &Context) {
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            let (dropped, ctx) = (self.dropped.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let name = file.path().to_string_lossy().into_owned();
                if let Ok(bytes) = file.bytes_async().await {
                    dropped.borrow_mut().push(Incoming { name, bytes, ..Default::default() });
                    ctx.request_repaint();
                }
            });
        }
    }

    /// Files that were picked or dropped since the last call.
    pub fn take_incoming(&mut self) -> Vec<Incoming> {
        let mut out = std::mem::take(&mut *self.dropped.borrow_mut());
        while host::next_incoming() {
            let (name, bytes) = (host::incoming_name(), host::incoming_bytes());
            out.push(Incoming { name, bytes, ..Default::default() });
        }
        out
    }

    /// Errors that happened in the background since the last call.
    pub fn take_error(&mut self) -> Option<String> {
        let error = host::take_error()?;
        // Whatever failed to be stored needs another attempt.
        self.stored = None;
        Some(error)
    }

    pub fn save_note(&mut self, _frame: &eframe::Frame, files: Files) -> Result<Option<String>> {
        let name = &files[0].0;
        if files.len() == 1 {
            host::save_file(name, "text/markdown", &files[0].1);
        } else {
            let name = name.trim_end_matches(".md");
            host::save_file(&format!("{name}.zip"), "application/zip", &files::zip(&files)?);
        }
        Ok(None)
    }

    pub fn save_zip(&mut self, _frame: &eframe::Frame, name: &str, bytes: &[u8]) -> Result<Option<String>> {
        host::save_file(&format!("{name}.{}", hexa_ui::NOTES.ext), "application/octet-stream", bytes);
        Ok(None)
    }

    // ---- text input ----

    /// Puts the text field over `rect`. Returns false if egui should draw the editor.
    pub fn editor_show(&mut self, ctx: &Context, rect: Rect, note: i64, text: &str, size: f32) -> bool {
        if !host::is_touch() {
            return false;
        }
        let editor = &mut self.editor;
        editor.placed = true;
        let zoom = ctx.zoom_factor();
        let v = ctx.global_style().visuals.clone();
        host::editor_place(
            rect.left() * zoom,
            rect.top() * zoom,
            rect.width() * zoom,
            rect.height() * zoom,
            size * zoom,
            &css(v.text_color()),
            &css(v.hyperlink_color),
        );
        let animation = ctx.global_style().animation_time;
        if animation > 0.0 && (!editor.visible || editor.note != Some(note)) {
            host::editor_fade(animation * 1000.0);
        }
        editor.visible = true;
        if editor.note != Some(note) || editor.text != text {
            // Setting the text moves the cursor, so put it back where it was.
            let same = editor.note == Some(note);
            let keep = same.then(|| (host::editor_start(), host::editor_end()));
            host::editor_set(text);
            let (start, end) = keep.unwrap_or_default();
            host::editor_select(start, end);
            editor.note = Some(note);
            text.clone_into(&mut editor.text);
        }
        if let Some(sel) = editor.select.take() {
            host::editor_select(sel.start, sel.end);
        }
        if std::mem::take(&mut editor.focus) {
            host::editor_focus();
        }
        true
    }

    pub fn editor_end_frame(&mut self) {
        if !std::mem::take(&mut self.editor.placed) {
            self.editor.visible = false;
            host::editor_hide();
        }
    }

    /// Brings what was typed in the text field into the note. Returns true if it changed.
    pub fn editor_pull(&mut self, note: i64, text: &mut String) -> bool {
        if self.editor.note != Some(note) || !host::editor_changed() {
            return false;
        }
        let typed = host::editor_text();
        let old = std::mem::replace(&mut self.editor.text, typed.clone());
        *text = typed;
        // A lone new line at the cursor means Enter was pressed: continue lists.
        let cursor = edit::utf16_to_byte(text, host::editor_start());
        if cursor > 0
            && text.len() == old.len() + 1
            && text[..cursor].ends_with('\n')
            && old.starts_with(&text[..cursor - 1])
            && old.ends_with(&text[cursor..])
        {
            let mut continued = old;
            if let Some(sel) = edit::continue_list(&mut continued, cursor - 1) {
                *text = continued;
                self.editor_select(text, sel);
            }
        }
        true
    }

    pub fn editor_selection(&self, note: i64, text: &str) -> Option<Range<usize>> {
        (self.editor.note == Some(note)).then(|| {
            edit::utf16_to_byte(text, host::editor_start())
                ..edit::utf16_to_byte(text, host::editor_end())
        })
    }

    /// Selects text and goes back to typing, the next time the field is shown.
    pub fn editor_select(&mut self, text: &str, sel: Range<usize>) {
        self.editor.select =
            Some(edit::byte_to_utf16(text, sel.start)..edit::byte_to_utf16(text, sel.end));
        self.editor.focus = true;
    }

    pub fn editor_focus(&mut self) {
        self.editor.focus = true;
    }

    /// Colours the parts of the screen around the app, such as Android's status bar.
    pub fn set_page_color(&mut self, color: egui::Color32, dark: bool) {
        if self.page_color.replace(color) != Some(color) {
            host::set_page_color(&css(color), dark);
        }
    }
}

async fn run() -> std::result::Result<(), String> {
    let text = |e: JsValue| {
        let message = js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string());
        message.or(e.as_string()).unwrap_or_else(|| format!("{e:?}"))
    };
    host::init().await.map_err(text)?;
    let saved = host::read_db();
    let store = Store::from_bytes(saved.as_deref())
        .map_err(|e| format!("Your notes could not be opened: {e}"))?;
    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("app"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .ok_or("The page is incomplete.")?;
    let runner = eframe::WebRunner::new();
    let context = Rc::new(RefCell::new(None));
    let created = context.clone();
    let start = runner.start(
        canvas,
        eframe::WebOptions::default(),
        Box::new(move |cc| {
            *created.borrow_mut() = Some(cc.egui_ctx.clone());
            Ok(Box::new(App::new(&cc.egui_ctx, store, Platform::default())))
        }),
    );
    start.await.map_err(text)?;
    let Some(ctx) = context.borrow_mut().take() else { return Err("The app did not start.".into()) };

    let (r1, r2, wake_ctx) = (runner.clone(), runner, ctx.clone());
    let wake = Closure::new(move || wake_ctx.request_repaint());
    let flush = Closure::new(move || {
        if let Some(mut app) = r1.app_mut::<App>() {
            app.flush();
        }
    });
    let back = Closure::new(move || {
        let handled = r2.app_mut::<App>().is_some_and(|mut app| app.go_back());
        ctx.request_repaint();
        handled
    });
    host::listen(&wake, &flush, &back);
    // These stay in use for as long as the page is open.
    wake.forget();
    flush.forget();
    back.forget();
    host::ready();
    Ok(())
}

pub fn start() {
    wasm_bindgen_futures::spawn_local(async {
        if let Err(e) = run().await {
            host::failed(&e);
        }
    });
}
