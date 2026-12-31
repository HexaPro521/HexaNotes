//! The application window: state, actions and the main layout.
//! The individual panels are drawn in `panels.rs` and the dialogs in `dialogs.rs`.

use crate::anim;
use crate::dialogs::Dialog;
use crate::edit::{self, Line};
use crate::files;
use crate::markdown;
use crate::platform::{Pick, Platform};
use crate::store::{Note, Sidebar, Sort, Store, Summary, View, clean_tag};
use chrono::Local;
use eframe::egui::{
    self, Context, Event, Frame, Id, Key, KeyboardShortcut, Margin, Modifiers, Panel, TextEdit,
    ThemePreference, Ui, ViewportCommand,
    text::{CCursor, CCursorRange, LayoutJob},
    vec2,
};
use egui_commonmark::CommonMarkCache;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;
use web_time::Instant;

const AUTOSAVE: Duration = Duration::from_millis(800);
/// Below this window width the sidebar makes way for the note.
const SIDEBAR_MIN_WIDTH: f32 = 900.0;
/// Below this one, only one pane fits.
const COMPACT_WIDTH: f32 = 640.0;
pub const SEARCH_ID: &str = "search-box";
pub const TITLE_ID: &str = "note-title";
pub const FIND_ID: &str = "find-box";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Edit,
    Split,
    Read,
}

/// What a narrow window shows, as it only has room for one thing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pane {
    Folders,
    List,
    Note,
}

/// Something the user asked for. Collected while drawing, carried out afterwards.
#[derive(Clone, Debug)]
pub enum Action {
    Show(View),
    Open(i64),
    /// Opens the note with this title, creating it if needed.
    OpenTitle(String),
    New,
    /// A copy of a note that is tagged as a template.
    NewFrom(i64),
    /// Opens the note of this day, creating it if needed.
    Today,
    TogglePin(i64),
    Trash(i64),
    Restore(i64),
    Move(i64, Option<i64>),
    AddTag(String),
    RemoveTag(String),
    /// Shows or hides the tags inside one.
    FoldTag(String),
    Sort(Sort),
    Mode(Mode),
    Theme(ThemePreference),
    FontSize(f32),
    ToggleSidebar,
    Animations(bool),
    /// Moves the cursor to the note text, once this frame's keys are dealt with.
    FocusBody,
    Ask(Dialog),
    Find,
    Format(Format),
    InsertImage,
    /// Opens a drawing of this note, or empty paper.
    Draw(Option<String>),
    CancelDrawing,
    Import,
    Export,
    ExportZip,
    #[cfg(not(target_arch = "wasm32"))]
    ExportFolder,
    #[cfg(not(target_arch = "wasm32"))]
    OpenDataFolder,
    Pane(Pane),
}

#[derive(Clone, Copy, Debug)]
pub enum Format {
    Wrap(&'static str),
    Line(Line),
    Link,
    CodeBlock,
    Block(&'static str),
    Date,
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub replacement: String,
    pub current: usize,
    pub scroll: bool,
}

pub struct Status {
    pub text: String,
    pub error: bool,
    pub since: Instant,
}

pub struct App {
    pub store: Store,
    pub platform: Platform,
    pub view: View,
    pub search: String,
    pub sort: Sort,
    pub mode: Mode,
    pub pane: Pane,
    /// Whether only one pane is shown.
    pub compact: bool,
    pub font_size: f32,
    /// What draws the window, for the help dialog.
    pub graphics: String,
    pub show_sidebar: bool,
    /// The pane shown before, and the side from which the current one slides in.
    last_pane: Pane,
    slide: f32,
    /// The note that was created last, which fades into the list.
    pub fresh: Option<i64>,
    pub sidebar: Sidebar,
    pub list: Vec<Summary>,
    pub note: Option<Note>,
    /// Other notes that link to the open one.
    pub backlinks: Vec<(i64, String)>,
    pub unsaved_since: Option<Instant>,
    /// The open note was just created and never touched; drop it if left empty.
    untouched: bool,
    pub tag_input: String,
    /// Tags whose inner tags are hidden.
    pub folded: Vec<String>,
    pub find: Find,
    /// Covers everything else while it is open.
    pub drawing: Option<crate::draw::Drawing>,
    pub dialog: Option<Dialog>,
    pub dialog_opened: bool,
    pub status: Option<Status>,
    pub actions: Vec<Action>,
    pub preview_cache: CommonMarkCache,
    pub layout_cache: Option<(u64, LayoutJob)>,
    pub quitting: bool,
}

pub fn body_id(note: i64) -> Id {
    Id::unique(("note-body", note))
}

impl App {
    pub fn new(ctx: &Context, store: Store, platform: Platform) -> Self {
        crate::theme::install(ctx);
        ctx.set_theme(match store.setting("theme").as_deref() {
            Some("system") => ThemePreference::System,
            Some("light") => ThemePreference::Light,
            _ => ThemePreference::Dark,
        });
        let animations = match store.setting("animations") {
            Some(choice) => choice == "on",
            None => !crate::platform::reduced_motion(),
        };
        anim::set_enabled(ctx, animations);
        let mut app = Self {
            platform,
            pane: Pane::List,
            compact: false,
            view: View::All,
            search: String::new(),
            sort: match store.setting("sort").as_deref() {
                Some("created") => Sort::Created,
                Some("title") => Sort::Title,
                _ => Sort::Updated,
            },
            mode: match store.setting("mode").as_deref() {
                Some("split") => Mode::Split,
                Some("read") => Mode::Read,
                _ => Mode::Edit,
            },
            font_size: store
                .setting("font_size")
                .and_then(|s| s.parse().ok())
                .map_or(15.0, |s: f32| s.clamp(10.0, 32.0)),
            graphics: String::new(),
            show_sidebar: store.setting("sidebar").as_deref() != Some("hidden"),
            last_pane: Pane::List,
            slide: 1.0,
            fresh: None,
            sidebar: Sidebar::default(),
            list: Vec::new(),
            note: None,
            backlinks: vec![],
            unsaved_since: None,
            untouched: false,
            tag_input: String::new(),
            folded: store.setting("folded").map(|s| s.split(',').filter(|t| !t.is_empty()).map(str::to_owned).collect()).unwrap_or_default(),
            find: Find::default(),
            drawing: None,
            dialog: None,
            dialog_opened: false,
            status: None,
            actions: Vec::new(),
            preview_cache: CommonMarkCache::default(),
            layout_cache: None,
            quitting: false,
            store,
        };
        if app.store.setting("welcomed").is_none() {
            let text = if crate::platform::is_touch() {
                include_str!("welcome_touch.md").to_owned()
            } else {
                crate::theme::shortcut(include_str!("welcome.md"))
            };
            let created = app
                .store
                .create_note(None, "Welcome to HexaNotes", &text)
                .and_then(|_| app.store.set_setting("welcomed", "1"));
            app.check(created);
        }
        app.refresh();
        let last = app.store.setting("last_note").and_then(|s| s.parse().ok());
        let first = app.list.first().map(|n| n.id);
        if let Some(id) = last.filter(|id| app.list.iter().any(|n| n.id == *id)).or(first) {
            app.open(id);
        }
        app
    }

    // ---- status ----

    pub fn error(&mut self, text: impl Into<String>) {
        self.status = Some(Status { text: text.into(), error: true, since: Instant::now() });
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.status = Some(Status { text: text.into(), error: false, since: Instant::now() });
    }

    /// Reports a failure in the status bar; returns the value on success.
    pub fn check<T, E: std::fmt::Display>(&mut self, result: Result<T, E>) -> Option<T> {
        result.map_err(|e| self.error(format!("Something went wrong: {e}"))).ok()
    }

    fn remember(&mut self, key: &str, value: &str) {
        let result = self.store.set_setting(key, value);
        self.check(result);
    }

    // ---- notes ----

    pub fn refresh(&mut self) {
        let list = self.store.list(&self.view, &self.search, self.sort);
        if let Some(list) = self.check(list) {
            self.list = list;
        }
        let sidebar = self.store.sidebar();
        if let Some(sidebar) = self.check(sidebar) {
            self.sidebar = sidebar;
        }
        self.find_backlinks();
    }

    fn find_backlinks(&mut self) {
        let Some((id, title)) = self.note.as_ref().map(|n| (n.id, n.title.clone())) else {
            return self.backlinks.clear();
        };
        let found = self.store.linking_to(&title);
        if let Some(mut found) = self.check(found) {
            found.retain(|(other, _)| *other != id);
            self.backlinks = found;
        }
    }

    /// Writes pending changes to disk.
    pub fn save(&mut self) -> Result<(), String> {
        let (Some(note), Some(_)) = (&mut self.note, self.unsaved_since) else { return Ok(()) };
        match self.store.save_note(note.id, &note.title, &note.body) {
            Ok(updated) => {
                note.updated = updated;
                self.unsaved_since = None;
                self.refresh();
                Ok(())
            }
            Err(e) => {
                // Try again after another autosave interval.
                self.unsaved_since = Some(Instant::now());
                self.error(format!("Your changes could not be saved: {e}"));
                Err(e.to_string())
            }
        }
    }

    /// Marks the open note as changed.
    pub fn touched(&mut self) {
        self.untouched = false;
        self.unsaved_since.get_or_insert_with(Instant::now);
    }

    /// Saves and closes the open note. Returns false if it could not be saved.
    fn close_note(&mut self) -> bool {
        if self.save().is_err() {
            return false;
        }
        if let Some(note) = self.note.take()
            && self.untouched
            && note.tags.is_empty()
        {
            let result = self.store.delete_note(note.id);
            self.check(result);
            self.refresh();
        }
        self.untouched = false;
        self.tag_input.clear();
        self.find.current = 0;
        true
    }

    pub fn open(&mut self, id: i64) {
        if self.note.as_ref().is_some_and(|n| n.id == id) || !self.close_note() {
            return;
        }
        let note = self.store.note(id);
        self.note = self.check(note).flatten();
        if self.note.is_some() {
            self.remember("last_note", &id.to_string());
        }
        self.find_backlinks();
    }

    pub fn reload_note(&mut self) {
        let Some(id) = self.note.as_ref().map(|n| n.id) else { return };
        if self.save().is_ok() {
            let note = self.store.note(id);
            if let Some(note) = self.check(note) {
                self.note = note;
            }
        }
    }

    fn create(&mut self, title: &str) -> bool {
        self.create_with(title, "")
    }
    fn create_with(&mut self, title: &str, body: &str) -> bool {
        if !self.close_note() {
            return false;
        }
        if matches!(self.view, View::Trash | View::Pinned) {
            self.view = View::All;
        }
        self.search.clear();
        let notebook = if let View::Notebook(id) = self.view { Some(id) } else { None };
        let created = self.store.create_note(notebook, title, body);
        let Some(id) = self.check(created) else { return false };
        if let View::Tag(tag) = &self.view {
            let result = self.store.add_tag(id, tag);
            self.check(result);
        }
        self.fresh = Some(id);
        self.refresh();
        self.open(id);
        self.untouched = title.is_empty() && body.is_empty();
        if self.mode == Mode::Read {
            self.mode = Mode::Edit;
        }
        true
    }

    /// After a note left the current list, opens its neighbour instead.
    pub fn leave_note(&mut self, id: i64) {
        let index = self.list.iter().position(|n| n.id == id);
        self.refresh();
        if self.note.as_ref().is_some_and(|n| n.id == id) {
            self.pane = Pane::List;
            self.note = None;
            self.unsaved_since = None;
            self.untouched = false;
            let next = index.and_then(|i| self.list.get(i).or(self.list.last())).map(|n| n.id);
            if let Some(next) = next {
                self.open(next);
            }
        }
    }

    fn apply(&mut self, ctx: &Context, frame: &eframe::Frame, action: Action) {
        match action {
            Action::Show(view) => {
                self.pane = Pane::List;
                self.view = view;
                self.search.clear();
                self.refresh();
                let current = self.note.as_ref().map(|n| n.id);
                if !self.list.iter().any(|n| Some(n.id) == current)
                    && self.close_note()
                    && let Some(first) = self.list.first().map(|n| n.id)
                {
                    self.open(first);
                }
            }
            Action::Open(id) => {
                self.open(id);
                self.pane = Pane::Note;
            }
            Action::OpenTitle(title) => {
                self.pane = Pane::Note;
                let found = self.store.id_by_title(&title);
                match self.check(found) {
                    Some(Some(id)) => self.open(id),
                    Some(None) => {
                        if self.create(&title) {
                            self.info(format!("Created “{title}”"));
                        }
                    }
                    None => {}
                }
            }
            Action::Today => {
                let title = Local::now().format("%Y-%m-%d").to_string();
                self.actions.push(Action::OpenTitle(title));
            }
            Action::NewFrom(id) => {
                let from = self.store.note(id);
                if let Some(Some(t)) = self.check(from) {
                    let now = Local::now();
                    let fill = |s: &str| s.replace("{{date}}", &now.format("%Y-%m-%d").to_string()).replace("{{time}}", &now.format("%H:%M").to_string());
                    if self.create_with(&fill(&t.title), &fill(&t.body)) {
                        self.pane = Pane::Note;
                        ctx.memory_mut(|m| m.request_focus(Id::unique(TITLE_ID)));
                    }
                }
            }
            Action::New => {
                if self.create("") {
                    self.pane = Pane::Note;
                    ctx.memory_mut(|m| m.request_focus(Id::unique(TITLE_ID)));
                }
            }
            Action::TogglePin(id) => {
                let pinned = match &self.note {
                    Some(n) if n.id == id => n.pinned,
                    _ => self.list.iter().any(|n| n.id == id && n.pinned),
                };
                let result = self.store.set_pinned(id, !pinned);
                self.after_change(result);
            }
            Action::Trash(id) => {
                if self.save().is_ok() {
                    let result = self.store.set_trashed(id, true);
                    if self.check(result).is_some() {
                        self.leave_note(id);
                        self.info("Moved to Trash");
                    }
                }
            }
            Action::Restore(id) => {
                let result = self.store.set_trashed(id, false);
                if self.check(result).is_some() {
                    self.leave_note(id);
                    self.info("Note restored");
                }
            }
            Action::Move(id, notebook) => {
                let result = self.store.move_note(id, notebook);
                self.after_change(result);
            }
            Action::AddTag(tag) => {
                if let (Some(tag), Some(note)) = (clean_tag(&tag), &self.note) {
                    let result = self.store.add_tag(note.id, &tag);
                    self.after_change(result);
                }
            }
            Action::FoldTag(tag) => {
                let n = self.folded.len();
                self.folded.retain(|t| !t.eq_ignore_ascii_case(&tag));
                if self.folded.len() == n {
                    self.folded.push(tag);
                }
                let result = self.store.set_setting("folded", &self.folded.join(","));
                self.check(result);
            }
            Action::RemoveTag(tag) => {
                if let Some(note) = &self.note {
                    let result = self.store.remove_tag(note.id, &tag);
                    self.after_change(result);
                }
            }
            Action::Sort(sort) => {
                self.sort = sort;
                let name = match sort {
                    Sort::Updated => "updated",
                    Sort::Created => "created",
                    Sort::Title => "title",
                };
                self.remember("sort", name);
                self.refresh();
            }
            Action::Mode(mode) => {
                self.mode = mode;
                let name = match mode {
                    Mode::Edit => "edit",
                    Mode::Split => "split",
                    Mode::Read => "read",
                };
                self.remember("mode", name);
            }
            Action::Theme(theme) => {
                ctx.set_theme(theme);
                let name = match theme {
                    ThemePreference::Dark => "dark",
                    ThemePreference::Light => "light",
                    ThemePreference::System => "system",
                };
                self.remember("theme", name);
            }
            Action::FontSize(size) => {
                self.font_size = size;
                self.remember("font_size", &size.to_string());
            }
            Action::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                self.remember("sidebar", if self.show_sidebar { "shown" } else { "hidden" });
            }
            Action::Animations(on) => {
                anim::set_enabled(ctx, on);
                self.remember("animations", if on { "on" } else { "off" });
            }
            Action::FocusBody => {
                if let Some(note) = &self.note {
                    ctx.memory_mut(|m| m.request_focus(body_id(note.id)));
                    self.platform.editor_focus();
                }
            }
            Action::Ask(dialog) => {
                self.dialog = Some(dialog);
                self.dialog_opened = true;
            }
            Action::Find => {
                if self.mode == Mode::Read {
                    self.mode = Mode::Edit;
                }
                self.find.open = true;
                self.find.scroll = true;
                if let Some(selected) = self.selected_text(ctx) {
                    self.find.query = selected;
                    self.find.current = 0;
                }
                ctx.memory_mut(|m| m.request_focus(Id::unique(FIND_ID)));
            }
            Action::Format(format) => self.format(ctx, format),
            Action::InsertImage => self.platform.pick(frame, Pick::Image),
            Action::CancelDrawing => self.cancel_drawing(ctx),
            Action::Draw(name) => self.open_drawing(ctx, name),
            Action::Import => self.platform.pick(frame, Pick::Notes),
            Action::Export => {
                if self.save().is_ok()
                    && let Some(note) = &self.note
                {
                    let files = files::export_note(note, &self.platform);
                    let result = self.platform.save_note(frame, files);
                    self.exported(result);
                }
            }
            Action::ExportZip => {
                if self.save().is_ok() {
                    let result = files::export_all(&self.store, &self.platform)
                        .and_then(|(files, _)| files::zip(&files))
                        .and_then(|zip| {
                            self.platform.save_zip(frame, &files::export_name(), &zip)
                        });
                    self.exported(result);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::ExportFolder => {
                if self.save().is_ok() {
                    let result = files::export_all(&self.store, &self.platform)
                        .and_then(|(files, _)| self.platform.save_folder(frame, &files));
                    self.exported(result);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::OpenDataFolder => {
                let result = self.platform.open_data_folder();
                self.check(result);
            }
            Action::Pane(pane) => self.pane = pane,
        }
    }

    /// Reports the result of a change to a note's details and shows the new state.
    fn after_change(&mut self, result: rusqlite::Result<()>) {
        self.check(result);
        self.reload_note();
        self.refresh();
    }

    // ---- files ----

    /// Reports how an export went.
    fn exported(&mut self, result: files::Result<Option<String>>) {
        match result {
            Ok(Some(message)) => self.info(message),
            Ok(None) => {}
            Err(e) => self.error(format!("Export failed: {e}")),
        }
    }

    /// Handles files that were picked or dropped: images go into the open note,
    /// everything else becomes notes.
    fn receive(&mut self, ctx: &Context) {
        self.platform.receive_dropped(ctx);
        let files = self.platform.take_incoming();
        if files.is_empty() {
            return;
        }
        let notebook = if let View::Notebook(id) = self.view { Some(id) } else { None };
        let mut done = files::Imported::default();
        for file in files {
            let path = Path::new(&file.name);
            if files::has_extension(path, files::IMAGE_EXTENSIONS) {
                self.insert_image(ctx, &file);
            } else if files::has_extension(path, files::NOTE_EXTENSIONS)
                || files::has_extension(path, files::ARCHIVE_EXTENSIONS)
            {
                let one = files::import(&self.store, &mut self.platform, &file, notebook);
                done.ids.extend(one.ids);
                done.failed.extend(one.failed);
            } else {
                done.failed.push(format!("{} (this kind of file isn’t supported)", file.name));
            }
        }
        self.refresh();
        if let Some(&id) = done.ids.last() {
            self.reveal(id);
            self.open(id);
            self.pane = if done.ids.len() == 1 { Pane::Note } else { Pane::List };
            self.info(format!("Imported {} note(s)", done.ids.len()));
        }
        if !done.failed.is_empty() {
            self.error(format!("Could not add {}", done.failed.join(", ")));
        }
    }

    /// Switches to All notes if the current list doesn't include this note.
    pub fn reveal(&mut self, id: i64) {
        if !self.list.iter().any(|n| n.id == id) {
            self.view = View::All;
            self.search.clear();
            self.refresh();
        }
    }

    fn insert_image(&mut self, ctx: &Context, file: &files::Incoming) {
        if self.note.as_ref().is_none_or(|n| n.trashed) {
            self.error("Open a note first, then insert the image");
            return;
        }
        match files::add_image(&mut self.platform, &file.name, &file.bytes) {
            Ok(link) => {
                let block = format!("![image]({link})");
                self.edit(ctx, |text, sel| edit::insert_block(text, sel, &block));
            }
            Err(e) => self.error(format!("The image could not be added: {e}")),
        }
    }

    // ---- text editing ----

    /// The selection in the editor, as byte offsets into the note body.
    pub fn selection(&self, ctx: &Context) -> Range<usize> {
        let Some(note) = &self.note else { return 0..0 };
        if let Some(sel) = self.platform.editor_selection(note.id, &note.body) {
            return sel;
        }
        let range = TextEdit::load_state(ctx, body_id(note.id))
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.as_sorted_char_range());
        match range {
            Some(r) => {
                edit::char_to_byte(&note.body, r.start.0)..edit::char_to_byte(&note.body, r.end.0)
            }
            None => note.body.len()..note.body.len(),
        }
    }

    fn selected_text(&self, ctx: &Context) -> Option<String> {
        let text = self.note.as_ref()?.body[self.selection(ctx)].to_owned();
        (!text.is_empty() && !text.contains('\n')).then_some(text)
    }

    pub fn select(&mut self, ctx: &Context, sel: Range<usize>) {
        let Some(note) = &self.note else { return };
        self.platform.editor_select(&note.body, sel.clone());
        let id = body_id(note.id);
        let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
        let cursor = |byte| CCursor::new(edit::byte_to_char(&note.body, byte));
        state.cursor.set_char_range(Some(CCursorRange::two(cursor(sel.start), cursor(sel.end))));
        TextEdit::store_state(ctx, id, state);
    }

    /// Runs an operation on the note body and its selection, then returns to the editor.
    fn edit(&mut self, ctx: &Context, f: impl FnOnce(&mut String, Range<usize>) -> Range<usize>) {
        let sel = self.selection(ctx);
        let Some(note) = self.note.as_mut().filter(|n| !n.trashed) else { return };
        let sel = f(&mut note.body, sel);
        let id = body_id(note.id);
        self.touched();
        self.select(ctx, sel);
        ctx.memory_mut(|m| m.request_focus(id));
        ctx.request_repaint();
    }

    fn format(&mut self, ctx: &Context, format: Format) {
        if self.mode == Mode::Read {
            return;
        }
        self.edit(ctx, |text, sel| match format {
            Format::Wrap(marker) => edit::toggle_wrap(text, sel, marker),
            Format::Line(kind) => edit::toggle_line(text, sel, kind),
            Format::Link => edit::insert_link(text, sel),
            Format::CodeBlock => edit::code_block(text, sel),
            Format::Block(block) => edit::insert_block(text, sel, block),
            Format::Date => {
                edit::insert(text, sel, &Local::now().format("%Y-%m-%d %H:%M").to_string())
            }
        });
    }

    // ---- keyboard ----

    fn shortcuts(&mut self, ctx: &Context) {
        if self.dialog.is_some() {
            return;
        }
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        // Shortcuts with more modifiers come first, as matching ignores extra Shift.
        let table = [
            (ctrl_shift, Key::N, Action::Ask(Dialog::new_notebook(None))),
            (ctrl_shift, Key::X, Action::Format(Format::Wrap("~~"))),
            (ctrl_shift, Key::K, Action::Format(Format::CodeBlock)),
            (ctrl_shift, Key::Num7, Action::Format(Format::Line(Line::Numbered))),
            (ctrl_shift, Key::Num8, Action::Format(Format::Line(Line::Bullet))),
            (ctrl_shift, Key::Num9, Action::Format(Format::Line(Line::Task))),
            (ctrl, Key::N, Action::New),
            (ctrl, Key::D, Action::Today),
            (ctrl, Key::J, Action::Ask(Dialog::Tasks(None))),
            (ctrl, Key::H, Action::Ask(Dialog::ReplaceAll(Default::default()))),
            (ctrl, Key::P, Action::Ask(Dialog::switcher())),
            (ctrl, Key::B, Action::Format(Format::Wrap("**"))),
            (ctrl, Key::I, Action::Format(Format::Wrap("*"))),
            (ctrl, Key::E, Action::Format(Format::Wrap("`"))),
            (ctrl, Key::K, Action::Format(Format::Link)),
            (ctrl, Key::Num1, Action::Format(Format::Line(Line::Heading(1)))),
            (ctrl, Key::Num2, Action::Format(Format::Line(Line::Heading(2)))),
            (ctrl, Key::Num3, Action::Format(Format::Line(Line::Heading(3)))),
            (ctrl, Key::Backslash, Action::ToggleSidebar),
            (Modifiers::NONE, Key::F1, Action::Ask(Dialog::Help)),
        ];
        // Browsers keep Ctrl+N and Ctrl+1 to themselves.
        #[cfg(target_arch = "wasm32")]
        let table = table.into_iter().chain([
            (Modifiers::ALT | Modifiers::SHIFT, Key::N, Action::Ask(Dialog::new_notebook(None))),
            (Modifiers::ALT, Key::N, Action::New),
            (Modifiers::ALT, Key::Num1, Action::Format(Format::Line(Line::Heading(1)))),
            (Modifiers::ALT, Key::Num2, Action::Format(Format::Line(Line::Heading(2)))),
            (Modifiers::ALT, Key::Num3, Action::Format(Format::Line(Line::Heading(3)))),
        ]);
        let pressed = |m: Modifiers, k: Key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)))
        };
        if pressed(ctrl_shift, Key::F) {
            ctx.memory_mut(|m| m.request_focus(Id::unique(SEARCH_ID)));
        }
        if pressed(ctrl, Key::F) {
            self.actions.push(Action::Find);
        }
        for (modifiers, key, action) in table {
            if pressed(modifiers, key) {
                self.actions.push(action);
            }
        }
        if pressed(ctrl, Key::S) && self.save().is_ok() {
            self.info("Saved");
        }
        if pressed(ctrl, Key::M) {
            self.actions.push(Action::Mode(match self.mode {
                Mode::Edit => Mode::Split,
                Mode::Split => Mode::Read,
                Mode::Read => Mode::Edit,
            }));
        }
        for (key, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if pressed(Modifiers::ALT, key) {
                let current = self.note.as_ref().map(|n| n.id);
                let at = self.list.iter().position(|n| Some(n.id) == current);
                let next = at.map_or(0, |i| i as i64 + step);
                if let Some(n) = usize::try_from(next).ok().and_then(|i| self.list.get(i)) {
                    self.actions.push(Action::Open(n.id));
                }
            }
        }
        self.typing_keys(ctx);
    }

    /// Enter and Tab behave specially inside lists.
    fn typing_keys(&mut self, ctx: &Context) {
        let Some(note) = &self.note else { return };
        let focused = ctx.memory(|m| m.has_focus(body_id(note.id)));
        if note.trashed || self.mode == Mode::Read || !focused {
            return;
        }
        let key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Key { key, pressed: true, modifiers, .. }
                    if (*key == Key::Enter && modifiers.is_none())
                        || (*key == Key::Tab
                            && (modifiers.is_none() || modifiers.shift_only())) =>
                {
                    Some((*key, *modifiers))
                }
                _ => None,
            })
        });
        let Some((key, modifiers)) = key else { return };
        let sel = self.selection(ctx);
        let mut body = note.body.clone();
        let result = match key {
            Key::Enter if sel.is_empty() => edit::continue_list(&mut body, sel.start),
            Key::Tab => edit::indent(&mut body, sel, modifiers.shift),
            _ => None,
        };
        if let Some(sel) = result {
            ctx.input_mut(|i| i.consume_key(modifiers, key));
            self.edit(ctx, |text, _| {
                *text = body;
                sel
            });
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let (closing, focused) =
            ctx.input(|i| (i.viewport().close_requested(), i.viewport().focused));
        if let Some(since) = self.unsaved_since {
            // Saving at a fixed delay after the first change bounds how much can be lost.
            if since.elapsed() >= AUTOSAVE || (focused == Some(false) && cfg!(not(target_arch = "wasm32"))) {
                let _ = self.save();
            }
            if let Some(since) = self.unsaved_since {
                ctx.request_repaint_after(AUTOSAVE.saturating_sub(since.elapsed()));
            }
        }
        if closing && !self.quitting {
            self.keep_drawing();
        }
        if closing
            && !self.quitting
            && let Err(error) = self.save()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::SaveFailed { error });
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.drawing.is_some() {
            hexa_ui::strip(ui, &hexa_ui::NOTES);
            self.compact = ui.available_width() < COMPACT_WIDTH;
            self.drawing_ui(ui);
            self.finish_frame(&ctx, frame);
            return;
        }
        self.pull();
        self.shortcuts(&ctx);
        self.receive(&ctx);

        let faint = ui.visuals().faint_bg_color;
        let panel = ui.visuals().panel_fill;
        let side = |fill| Frame::NONE.fill(fill).inner_margin(Margin::symmetric(8, 0));
        #[cfg(target_arch = "wasm32")]
        self.platform.set_page_color(panel, ui.visuals().dark_mode);
        hexa_ui::strip(ui, &hexa_ui::NOTES);
        self.compact = ui.available_width() < COMPACT_WIDTH;
        if self.compact {
            self.compact_ui(ui);
            self.finish_frame(&ctx, frame);
            return;
        }
        let expanded = self.show_sidebar && ui.available_width() >= SIDEBAR_MIN_WIDTH;
        let mut keep = expanded;
        Panel::left("sidebar")
            .frame(side(faint))
            .default_size(200.0)
            .size_range(150.0..=320.0)
            .drag_to_open(false)
            .show_collapsible(ui, &mut keep, |ui| self.sidebar_ui(ui));
        if expanded && !keep {
            // Dragged shut.
            self.actions.push(Action::ToggleSidebar);
        }
        Panel::left("note-list")
            .frame(side(panel))
            .default_size(280.0)
            .size_range(220.0..=460.0)
            .show(ui, |ui| self.list_ui(ui));
        Panel::bottom("status")
            .frame(Frame::NONE.fill(panel).inner_margin(Margin::symmetric(16, 5)))
            .show(ui, |ui| self.status_ui(ui));
        let margin = Margin { left: 16, right: 12, top: 10, bottom: 0 };
        egui::CentralPanel::no_frame()
            .frame(Frame::NONE.fill(panel).inner_margin(margin))
            .show(ui, |ui| {
                let t = anim::since_change(&ctx, "note", self.note.as_ref().map(|n| n.id));
                anim::enter(ui, t, vec2(0.0, 10.0), |ui| self.editor_ui(ui));
            });
        self.finish_frame(&ctx, frame);
    }

    #[cfg(target_arch = "wasm32")]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Also drops a note that was created but never written in.
        self.close_note();
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

impl App {
    /// One pane at a time, for phones and narrow windows.
    fn compact_ui(&mut self, ui: &mut Ui) {
        let fill = ui.visuals().panel_fill;
        let frame = |x| Frame::NONE.fill(fill).inner_margin(Margin::symmetric(x, 0));
        if self.status.is_some() || self.pane == Pane::Note {
            Panel::bottom("status").frame(frame(12)).show(ui, |ui| self.status_ui(ui));
        }
        if self.pane != self.last_pane {
            self.slide = if self.pane as u8 > self.last_pane as u8 { 1.0 } else { -1.0 };
            self.last_pane = self.pane;
        }
        // Following a link to another note is a step forward as well.
        let note = self.note.as_ref().map(|n| n.id).filter(|_| self.pane == Pane::Note);
        let t = anim::since_change(ui.ctx(), "pane", (self.pane as u8, note));
        egui::CentralPanel::no_frame().frame(frame(12)).show(ui, |ui| {
            anim::enter(ui, t, vec2(56.0 * self.slide, 0.0), |ui| match self.pane {
                Pane::Folders => self.sidebar_ui(ui),
                Pane::List => self.list_ui(ui),
                Pane::Note => {
                    ui.add_space(8.0);
                    self.editor_ui(ui);
                }
            });
        });
    }

    /// Draws what goes on top, then carries out what the user asked for.
    fn finish_frame(&mut self, ctx: &Context, frame: &eframe::Frame) {
        self.dialog_ui(ctx);
        self.platform.editor_end_frame();
        for action in std::mem::take(&mut self.actions) {
            self.apply(ctx, frame, action);
            ctx.request_repaint();
        }
        self.persist();
    }

    /// Takes over what was typed in a text field outside of egui.
    fn pull(&mut self) {
        if let Some(note) = &mut self.note
            && self.platform.editor_pull(note.id, &mut note.body)
        {
            self.touched();
        }
    }

    fn persist(&mut self) {
        if let Some(e) = self.platform.take_error() {
            self.error(e);
        } else if let Err(e) = self.platform.persist(&mut self.store) {
            self.error(format!("Your changes could not be saved: {e}"));
        }
    }

    /// Stores everything right away, because the page may be about to close.
    #[cfg(target_arch = "wasm32")]
    pub fn flush(&mut self) {
        if self.drawing.is_some() {
            self.keep_drawing();
        } else {
            self.pull();
        }
        let _ = self.save();
        self.persist();
    }

    /// Handles the system's back button. Returns false when there is nowhere to go.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn go_back(&mut self) -> bool {
        if self.dialog.take().is_some() {
            return true;
        }
        if self.drawing.is_some() {
            self.actions.push(Action::CancelDrawing);
            return true;
        }
        if !self.compact {
            return false;
        }
        if self.pane == Pane::Note && self.find.open {
            self.find.open = false;
        } else if self.pane != Pane::List {
            self.pane = Pane::List;
        } else if self.view != View::All {
            self.actions.push(Action::Show(View::All));
        } else {
            return false;
        }
        true
    }

    /// Search matches in the open note, while the find bar is open.
    pub fn matches(&self) -> Vec<Range<usize>> {
        match &self.note {
            Some(note) if self.find.open => edit::find_all(&note.body, &self.find.query),
            _ => Vec::new(),
        }
    }

    /// Applies a task that was ticked in the preview to the note's source.
    pub fn apply_toggled_task(&mut self, linked: &markdown::Linked, shown: &str) {
        let Some(note) = &mut self.note else { return };
        if shown.len() != linked.text.len() {
            return;
        }
        let changed = shown.bytes().zip(linked.text.bytes()).position(|(a, b)| a != b);
        if let Some(pos) = changed {
            let at = linked.source_pos(pos);
            if note.body.get(at..at + 1).is_some_and(|c| " xX".contains(c)) {
                note.body.replace_range(at..at + 1, &shown[pos..pos + 1]);
                self.touched();
            }
        }
    }
}
