//! Modal dialogs and the quick switcher.

use crate::anim;
use crate::app::{Action, App};
use crate::panels::display_title;
use crate::store::{Replaced, Tasks, View, clean_tag, tag_within};
use crate::theme::bold;
use eframe::egui::{
    self, Align, Align2, Button, Context, Frame, Id, Key, Layout, Margin, Modal, Modifiers, RichText, TextEdit,
    Ui, ViewportCommand,
    emath::TSTransform,
};

#[derive(Clone, Debug)]
pub enum Dialog {
    NewNotebook { name: String, move_note: Option<i64> },
    RenameNotebook { id: i64, name: String },
    DeleteNotebook { id: i64, name: String },
    DeleteNote { id: i64, title: String },
    EmptyTrash,
    Switcher { query: String, selected: usize },
    Help,
    SaveFailed { error: String },
    DropDrawing,
    RenameTag { tag: String, name: String },
    DropTag { tag: String },
    ReplaceAll(Box<ReplaceAll>),
    /// Open tasks of all notes. None: not looked for yet.
    Tasks(Option<Vec<Tasks>>),
}

/// Find and replace in all notes.
#[derive(Clone, Debug, Default)]
pub struct ReplaceAll {
    pub find: String,
    pub with: String,
    exact: bool,
    /// What it would do, counted again when a field changes.
    plan: Option<Replaced>,
    done: bool,
    said: String,
}

impl Dialog {
    pub fn new_notebook(move_note: Option<i64>) -> Self {
        Self::NewNotebook { name: String::new(), move_note }
    }

    pub fn switcher() -> Self {
        Self::Switcher { query: String::new(), selected: 0 }
    }
}

impl App {
    pub fn dialog_ui(&mut self, ctx: &Context) {
        let t = anim::since_change(ctx, "dialog", self.dialog.is_some());
        let Some(mut dialog) = self.dialog.take() else { return };
        let opened = std::mem::take(&mut self.dialog_opened);
        let mut done = false;
        let frame = Frame::popup(&ctx.global_style()).inner_margin(16);
        // The dialog grows into place, around the middle of the window.
        let scale = 0.95 + 0.05 * t;
        let middle = ctx.content_rect().center().to_vec2();
        let grow = TSTransform::new(middle * (1.0 - scale), scale);
        let modal = Modal::new(Id::unique("dialog")).frame(Frame::NONE).show(ctx, |ui| {
            ui.with_visual_transform(grow, |ui| {
                frame.show(ui, |ui| {
                    let wide = matches!(dialog, Dialog::Switcher { .. });
                    let width: f32 = if wide { 460.0 } else { 400.0 };
                    ui.set_width(width.min(ctx.content_rect().width() - 64.0));
                    done = self.dialog_body(ui, &mut dialog, opened);
                });
            });
        });
        if !done && !modal.should_close() {
            self.dialog = Some(dialog);
        }
    }

    /// Draws a dialog. Returns true when it is finished.
    fn dialog_body(&mut self, ui: &mut Ui, dialog: &mut Dialog, opened: bool) -> bool {
        let answer = match dialog {
            Dialog::NewNotebook { name, .. } => {
                name_form(ui, "New notebook", "Create", name, "Notebook name", opened)
            }
            Dialog::RenameNotebook { name, .. } => {
                name_form(ui, "Rename notebook", "Rename", name, "Notebook name", opened)
            }
            Dialog::DeleteNotebook { name, .. } => {
                let text = format!("“{name}” will be deleted. Its notes are kept in All notes.");
                confirm(ui, "Delete notebook?", &text, "Delete notebook")
            }
            Dialog::DeleteNote { title, .. } => {
                let text = format!("“{}” can’t be recovered afterwards.", display_title(title));
                confirm(ui, "Delete this note forever?", &text, "Delete forever")
            }
            Dialog::EmptyTrash => {
                let n = self.sidebar.trash;
                let text = format!("{n} note(s) will be deleted for good. This can’t be undone.");
                confirm(ui, "Empty the Trash?", &text, "Delete all")
            }
            Dialog::SaveFailed { error } => {
                let text = format!(
                    "The latest changes to this note could not be saved:\n{error}\n\n\
                     If you quit now, those changes are lost."
                );
                confirm(ui, "Quit without saving?", &text, "Quit anyway")
            }
            Dialog::DropDrawing => {
                confirm(ui, "Close without saving?", "What you drew since you opened this drawing is lost.", "Close without saving")
            }
            Dialog::RenameTag { name, .. } => name_form(ui, "Rename tag in all notes", "Rename", name, "Tag", opened),
            Dialog::DropTag { tag } => {
                let inner = self.sidebar.tags.iter().any(|t| t.0.len() > tag.len() && tag_within(&t.0, tag));
                let text = format!("“{tag}”{} taken off all notes. The notes themselves stay.", if inner { " and the tags inside it are" } else { " is" });
                confirm(ui, "Remove this tag?", &text, "Remove tag")
            }
            Dialog::ReplaceAll(r) => return self.replace_all(ui, r, opened),
            Dialog::Tasks(t) => return self.tasks(ui, t),
            Dialog::Switcher { query, selected } => {
                return self.switcher(ui, query, selected, opened);
            }
            Dialog::Help => return help(ui, &self.graphics),
        };
        match answer {
            Some(true) => self.confirmed(ui.ctx(), dialog),
            Some(false) => true,
            None => false,
        }
    }

    /// Carries out a confirmed dialog. Returns false if it should stay open.
    fn confirmed(&mut self, ctx: &Context, dialog: &Dialog) -> bool {
        match dialog {
            Dialog::NewNotebook { name, move_note } => {
                match self.store.create_notebook(name.trim()) {
                    Ok(id) => self.actions.push(match move_note {
                        Some(note) => Action::Move(*note, Some(id)),
                        None => Action::Show(View::Notebook(id)),
                    }),
                    Err(e) => return self.notebook_error(&e),
                }
            }
            Dialog::RenameNotebook { id, name } => {
                if let Err(e) = self.store.rename_notebook(*id, name.trim()) {
                    return self.notebook_error(&e);
                }
                self.refresh();
            }
            Dialog::DeleteNotebook { id, .. } => {
                let result = self.store.delete_notebook(*id);
                self.check(result);
                self.reload_note();
                if self.view == View::Notebook(*id) {
                    self.view = View::All;
                }
                self.refresh();
            }
            Dialog::DeleteNote { id, .. } => {
                let result = self.store.delete_note(*id);
                if self.check(result).is_some() {
                    self.leave_note(*id);
                }
            }
            Dialog::EmptyTrash => {
                let result = self.store.empty_trash();
                if self.check(result).is_some() {
                    if self.note.as_ref().is_some_and(|n| n.trashed) {
                        self.note = None;
                    }
                    self.refresh();
                }
            }
            Dialog::SaveFailed { .. } => {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Dialog::DropDrawing => self.close_drawing(ctx, false),
            Dialog::RenameTag { tag, name } => {
                let Some(name) = clean_tag(name) else {
                    self.error("A tag needs at least one letter or number");
                    return false;
                };
                let result = self.store.rename_tag(tag, &name);
                if self.check(result).is_some() {
                    self.tag_changed(tag, View::Tag(name));
                }
            }
            Dialog::DropTag { tag } => {
                let result = self.store.drop_tag(tag);
                if self.check(result).is_some() {
                    self.tag_changed(tag, View::All);
                }
            }
            Dialog::Switcher { .. } | Dialog::Help | Dialog::ReplaceAll(_) | Dialog::Tasks(_) => {}
        }
        true
    }

    fn tag_changed(&mut self, old: &str, now: View) {
        self.reload_note();
        let moved = match &self.view {
            View::Tag(t) if tag_within(t, old) => Some(match &now {
                View::Tag(new) => View::Tag(format!("{new}{}", &t[old.len()..])),
                _ => now.clone(),
            }),
            _ => None,
        };
        if let Some(view) = moved {
            self.view = view;
        }
        self.refresh();
    }

    fn replace_all(&mut self, ui: &mut Ui, r: &mut ReplaceAll, opened: bool) -> bool {
        dialog_title(ui, "Find and replace in all notes");
        let field = |ui: &mut Ui, name: &str, text: &mut String| {
            let r = ui.add(TextEdit::singleline(text).align(Align2::LEFT_CENTER).hint_text(name).margin(Margin::symmetric(10, 6)).desired_width(f32::INFINITY));
            r.ctx.accesskit_node_builder(r.id, |a| a.set_label(name));
            r
        };
        let find = field(ui, "Find", &mut r.find);
        if opened {
            find.request_focus();
        }
        let mut changed = find.changed() | field(ui, "Replace with", &mut r.with).changed();
        changed |= ui.checkbox(&mut r.exact, "Same capitals only").changed();
        if changed {
            (r.plan, r.done) = (None, false);
            r.said.clear();
        }
        if r.plan.is_none() {
            // What is being written counts too.
            if self.save().is_err() {
                return true;
            }
            let plan = self.store.plan_replace(&r.find, &r.with, r.exact);
            r.plan = Some(self.check(plan).unwrap_or_default());
        }
        let plan = r.plan.as_ref().unwrap();
        let many = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        ui.add_space(4.0);
        if !r.said.is_empty() {
            ui.label(&r.said);
        } else if r.find.is_empty() {
            ui.weak("Looks in titles and texts. Addresses, names of files and the Trash are left alone.");
        } else {
            ui.label(if plan.places == 0 { "Found nowhere".into() } else { format!("Found in {}, in {}", many(plan.places, "place"), many(plan.notes.len(), "note")) });
            let mut names: Vec<&str> = plan.notes.iter().take(5).map(|n| display_title(&n.before.0)).collect();
            if plan.notes.len() > names.len() {
                names.push("…");
            }
            ui.weak(names.join(", "));
        }
        ui.add_space(8.0);
        let (mut go, mut close) = (false, false);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let word = if r.done { "Undo" } else { "Replace all" };
                go = ui.add_enabled(plan.places > 0 && r.said != UNDONE, Button::new(word)).clicked();
                close = ui.button("Close").clicked();
            });
        });
        if go {
            let result = self.store.replace(plan, r.done);
            if let Some(n) = self.check(result) {
                r.done = !r.done;
                r.said = if r.done { format!("Replaced in {}", many(n, "note")) } else { UNDONE.into() };
                self.reload_note();
                self.refresh();
            }
        }
        close
    }

    fn tasks(&mut self, ui: &mut Ui, all: &mut Option<Vec<Tasks>>) -> bool {
        dialog_title(ui, "Open tasks");
        if all.is_none() {
            // What is being written counts too.
            if self.save().is_err() {
                return true;
            }
            let found = self.store.tasks();
            *all = Some(self.check(found).unwrap_or_default());
        }
        let all = all.as_mut().unwrap();
        if all.is_empty() {
            ui.weak("No open tasks. Lines that start with - [ ] in a note are tasks.");
        }
        let (mut go, mut ticked) = (None, None);
        egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (i, n) in all.iter().enumerate() {
                if i > 0 {
                    ui.add_space(10.0);
                }
                if ui.add(Button::new(RichText::new(display_title(&n.title)).font(bold(14.0))).frame(false)).on_hover_text("Open this note").clicked() {
                    go = Some(n.id);
                }
                for (k, (_, text, done)) in n.tasks.iter().enumerate() {
                    let mut on = *done;
                    let text = if on { RichText::new(text).strikethrough().weak() } else { RichText::new(text) };
                    let shown = ui.horizontal_top(|ui| {
                        let r = ui.checkbox(&mut on, "");
                        let l = ui.add(egui::Label::new(text).wrap().sense(egui::Sense::click()));
                        l.clicked() || r.changed()
                    });
                    if shown.inner {
                        ticked = Some((i, k, !*done));
                    }
                }
            }
        });
        if let Some((i, k, on)) = ticked {
            let n = &mut all[i];
            let result = self.store.tick(n.id, n.tasks[k].0, on);
            if self.check(result) == Some(true) {
                n.tasks[k].2 = on;
                if self.note.as_ref().is_some_and(|open| open.id == n.id) {
                    self.reload_note();
                }
                self.refresh();
            }
        }
        ui.add_space(8.0);
        let mut close = false;
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| close = ui.button("Close").clicked());
        if let Some(id) = go {
            self.open(id);
            self.pane = crate::app::Pane::Note;
            return true;
        }
        close
    }

    fn notebook_error(&mut self, e: &rusqlite::Error) -> bool {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
            self.error("A notebook with that name already exists");
        } else {
            self.error(format!("The notebook could not be saved: {e}"));
        }
        false
    }

    fn switcher(
        &mut self,
        ui: &mut Ui,
        query: &mut String,
        selected: &mut usize,
        opened: bool,
    ) -> bool {
        // Take the arrow keys before the text field sees them.
        let (up, down) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        let input = ui.add(
            TextEdit::singleline(query)
                .align(Align2::LEFT_CENTER)
                .id(Id::unique("switcher-box"))
                .hint_text("Go to note…")
                .margin(Margin::symmetric(10, 8))
                .desired_width(f32::INFINITY),
        );
        if opened {
            input.request_focus();
        }
        if input.changed() {
            *selected = 0;
        }
        let found = self.store.find_titles(query, 8);
        let found = self.check(found).unwrap_or_default();
        let title = query.trim().to_owned();
        let exists = found.iter().any(|(_, t)| t.to_lowercase() == title.to_lowercase());
        let mut rows: Vec<(String, Action)> = found
            .into_iter()
            .map(|(id, name)| (display_title(&name).to_owned(), Action::Open(id)))
            .collect();
        if !title.is_empty() && !exists {
            rows.push((format!("Create “{title}”"), Action::OpenTitle(title)));
        }
        if down {
            *selected += 1;
        }
        if up {
            *selected = selected.saturating_sub(1);
        }
        *selected = (*selected).min(rows.len().saturating_sub(1));
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let mut chosen = None;
        ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
            for (i, (label, action)) in rows.into_iter().enumerate() {
                let clicked = ui.add(Button::selectable(i == *selected, label).truncate()).clicked();
                if clicked || (enter && i == *selected) {
                    chosen = Some(action);
                }
            }
        });
        let Some(action) = chosen else { return false };
        if let Action::Open(id) = action {
            self.reveal(id);
        }
        self.actions.push(action);
        true
    }
}

/// Said after everything was taken back.
const UNDONE: &str = "Everything is as it was before";

fn dialog_title(ui: &mut Ui, title: &str) {
    let strong = ui.visuals().strong_text_color();
    ui.label(RichText::new(title).font(bold(17.0)).color(strong));
    ui.add_space(4.0);
}

/// Cancel and confirm buttons; `Some(true)` means confirmed.
fn answer(ui: &mut Ui, yes: Button<'_>, enabled: bool) -> Option<bool> {
    ui.add_space(8.0);
    let buttons = ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let yes = ui.add_enabled(enabled, yes).clicked();
            let no = ui.button("Cancel").clicked();
            if yes { Some(true) } else { no.then_some(false) }
        })
        .inner
    });
    buttons.inner
}

fn confirm(ui: &mut Ui, title: &str, text: &str, yes: &str) -> Option<bool> {
    dialog_title(ui, title);
    ui.label(text);
    let color = ui.visuals().error_fg_color;
    answer(ui, Button::new(RichText::new(yes).color(color)), true)
}

fn name_form(ui: &mut Ui, title: &str, yes: &str, name: &mut String, hint: &str, opened: bool) -> Option<bool> {
    dialog_title(ui, title);
    let input = ui.add(
        TextEdit::singleline(name)
            .align(Align2::LEFT_CENTER)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 6))
            .desired_width(f32::INFINITY),
    );
    if opened {
        input.request_focus();
    }
    let valid = !name.trim().is_empty();
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let answer = answer(ui, Button::new(yes), valid);
    if enter && valid { Some(true) } else { answer }
}

fn help(ui: &mut Ui, graphics: &str) -> bool {
    const WEB: bool = cfg!(target_arch = "wasm32");
    dialog_title(ui, "Keyboard shortcuts");
    egui::Grid::new("shortcuts").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
        for (keys, what) in [
            (if WEB { "Alt+N" } else { "Ctrl+N" }, "New note"),
            (if WEB { "Alt+Shift+N" } else { "Ctrl+Shift+N" }, "New notebook"),
            ("Ctrl+D", "Today's note"),
            ("Ctrl+P", "Go to note"),
            ("Ctrl+Shift+F", "Search notes"),
            ("Ctrl+F", "Find and replace in note"),
            ("Ctrl+H", "Find and replace in all notes"),
            ("Alt+Up / Alt+Down", "Previous / next note"),
            ("Ctrl+M", "Switch Edit, Split and Read"),
            ("Ctrl+\\", "Show or hide the sidebar"),
            ("Ctrl+B / I / E", "Bold / italic / code"),
            ("Ctrl+Shift+X", "Strikethrough"),
            (if WEB { "Alt+1 / 2 / 3" } else { "Ctrl+1 / 2 / 3" }, "Headings"),
            ("Ctrl+Shift+7 / 8 / 9", "Numbered / bulleted / task list"),
            ("Ctrl+J", "Open tasks of all notes"),
            ("Ctrl+K", "Link"),
            ("Ctrl+Shift+K", "Code block"),
            ("Tab / Shift+Tab", "Indent / outdent list items"),
            ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
        ] {
            ui.label(RichText::new(crate::theme::shortcut(keys)).monospace().size(12.5));
            ui.label(what);
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    if !graphics.is_empty() {
        ui.label(RichText::new(format!("Graphics: {graphics}")).weak().size(12.0));
        ui.add_space(6.0);
    }
    ui.button("Close").clicked()
}
