//! Modal dialogs and the quick switcher.

use crate::anim;
use crate::app::{Action, App};
use crate::panels::display_title;
use crate::store::View;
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
                name_form(ui, "New notebook", "Create", name, opened)
            }
            Dialog::RenameNotebook { name, .. } => {
                name_form(ui, "Rename notebook", "Rename", name, opened)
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
            Dialog::Switcher { .. } | Dialog::Help => {}
        }
        true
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

fn name_form(ui: &mut Ui, title: &str, yes: &str, name: &mut String, opened: bool) -> Option<bool> {
    dialog_title(ui, title);
    let input = ui.add(
        TextEdit::singleline(name)
            .align(Align2::LEFT_CENTER)
            .hint_text("Notebook name")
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
            ("Alt+Up / Alt+Down", "Previous / next note"),
            ("Ctrl+M", "Switch Edit, Split and Read"),
            ("Ctrl+\\", "Show or hide the sidebar"),
            ("Ctrl+B / I / E", "Bold / italic / code"),
            ("Ctrl+Shift+X", "Strikethrough"),
            (if WEB { "Alt+1 / 2 / 3" } else { "Ctrl+1 / 2 / 3" }, "Headings"),
            ("Ctrl+Shift+7 / 8 / 9", "Numbered / bulleted / task list"),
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
