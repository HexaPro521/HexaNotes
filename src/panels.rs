//! The sidebar, note list, editor, preview and status bar.

use crate::anim;
use crate::app::{Action, App, FIND_ID, Format, Mode, Pane, SEARCH_ID, TITLE_ID, body_id};
use crate::dialogs::Dialog;
use crate::edit::{self, Line};
use crate::markdown;
use crate::platform::is_touch;
use crate::store::{Notebook, Sort, Summary, View, tag_within};
use crate::theme::{bold, shortcut};
use chrono::{Datelike, Local, TimeZone};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Frame, Id, Key, Label, Layout, Margin, Popup, Response,
    RichText, Role, ScrollArea, Sense, Sides, TextEdit, TextStyle, ThemePreference, Ui, WidgetInfo,
    text::{CCursor, LayoutJob, TextFormat, TextWrapping},
    vec2,
};
use egui_commonmark::CommonMarkViewer;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

const STATUS_TIME: Duration = Duration::from_secs(5);
const ROW_HEIGHT: f32 = 66.0;

pub fn display_title(title: &str) -> &str {
    if title.trim().is_empty() { "Untitled" } else { title }
}

fn format_date(ms: i64) -> String {
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else if t.year() == now.year() {
        t.format("%b %-d").to_string()
    } else {
        t.format("%b %-d, %Y").to_string()
    }
}

/// Notes with this tag can be copied as a start for new ones.
const TEMPLATE: &str = "template";

impl App {
    // ---- sidebar ----

    pub fn sidebar_ui(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
            hexagon(ui, rect);
            let strong = ui.visuals().strong_text_color();
            ui.label(RichText::new("HexaNotes").font(bold(16.0)).color(strong));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.app_menu(ui));
        });
        ui.add_space(8.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (view, name, count) in [
                (View::All, "All notes", self.sidebar.all),
                (View::Pinned, "Pinned", self.sidebar.pinned),
                (View::Trash, "Trash", self.sidebar.trash),
            ] {
                if nav_row(ui, self.view == view, name, count).clicked() {
                    self.actions.push(Action::Show(view));
                }
            }

            let today = nav_row(ui, false, "Today's note", 0);
            if today.on_hover_text(shortcut("A note for this day (Ctrl+D)")).clicked() {
                self.actions.push(Action::Today);
            }

            section(ui, "Notebooks", |ui| {
                let add = ui.add(Button::new("+").frame_when_inactive(false));
                if add.on_hover_text(shortcut("New notebook (Ctrl+Shift+N)")).clicked() {
                    self.actions.push(Action::Ask(Dialog::new_notebook(None)));
                }
            });
            if self.sidebar.notebooks.is_empty() {
                hint(ui, "Group notes with notebooks");
            }
            for nb in &self.sidebar.notebooks {
                let view = View::Notebook(nb.id);
                let row = nav_row(ui, self.view == view, &nb.name, nb.count);
                if row.clicked() {
                    self.actions.push(Action::Show(view));
                }
                row.context_menu(|ui| {
                    let (id, name) = (nb.id, nb.name.clone());
                    if ui.button("Rename…").clicked() {
                        self.actions.push(Action::Ask(Dialog::RenameNotebook { id, name }));
                    } else if ui.button("Delete…").clicked() {
                        self.actions.push(Action::Ask(Dialog::DeleteNotebook { id, name }));
                    }
                });
            }

            section(ui, "Tags", |_| {});
            if self.sidebar.tags.is_empty() {
                hint(ui, "Add tags at the top of a note");
            }
            for (i, (tag, count)) in self.sidebar.tags.iter().enumerate() {
                let inside = |outer: &str| tag.len() > outer.len() && tag_within(tag, outer);
                if self.folded.iter().any(|f| inside(f)) {
                    continue;
                }
                let holds = self.sidebar.tags.get(i + 1).is_some_and(|next| tag_within(&next.0, tag));
                let folded = holds && self.folded.iter().any(|f| f.eq_ignore_ascii_case(tag));
                let view = View::Tag(tag.clone());
                let (deep, name) = (tag.matches('/').count(), tag.rsplit('/').next().unwrap_or(tag));
                let row = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(deep.min(5) as f32 * 14.0);
                    let row = nav_row(ui, matches!(&self.view, View::Tag(t) if t.eq_ignore_ascii_case(tag)), &format!("# {name}"), *count);
                    if holds && fold_button(ui, &row, folded, name).clicked() {
                        self.actions.push(Action::FoldTag(tag.clone()));
                    }
                    row
                }).inner;
                if row.clicked() {
                    self.actions.push(Action::Show(view));
                }
                row.context_menu(|ui| {
                    let tag = tag.clone();
                    if ui.button("Rename…").clicked() {
                        self.actions.push(Action::Ask(Dialog::RenameTag { name: tag.clone(), tag }));
                    } else if ui.button("Remove from all notes…").clicked() {
                        self.actions.push(Action::Ask(Dialog::DropTag { tag }));
                    }
                });
            }
        });
    }

    fn app_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("Menu", |ui| {
            ui.set_min_width(200.0);
            ui.menu_button("New from template", |ui| {
                let all = self.store.list(&View::Tag(TEMPLATE.into()), "", Sort::Title).unwrap_or_default();
                for t in &all {
                    if ui.button(if t.title.is_empty() { "Untitled" } else { &t.title }).clicked() {
                        self.actions.push(Action::NewFrom(t.id));
                    }
                }
                if all.is_empty() {
                    ui.set_max_width(230.0);
                    ui.weak("Give any note the tag “template”, and it is offered here. {{date}} and {{time}} in it are filled in.");
                }
            });
            ui.separator();
            for (label, action) in [
                ("Open tasks…", Action::Ask(Dialog::Tasks(None))),
                ("Find and replace in all notes…", Action::Ask(Dialog::ReplaceAll(Default::default()))),
                ("Import notes…", Action::Import),
                ("Export all as .hexanotes…", Action::ExportZip),
                #[cfg(not(target_arch = "wasm32"))]
                ("Export all to a folder…", Action::ExportFolder),
                #[cfg(not(target_arch = "wasm32"))]
                ("Open data folder", Action::OpenDataFolder),
            ] {
                if ui.button(label).clicked() {
                    self.actions.push(action);
                }
            }
            ui.separator();
            ui.menu_button("Theme", |ui| {
                let current = ui.ctx().options(|o| o.theme_preference);
                for (theme, name) in [
                    (ThemePreference::System, "Match system"),
                    (ThemePreference::Light, "Light"),
                    (ThemePreference::Dark, "Dark"),
                ] {
                    if ui.radio(current == theme, name).clicked() {
                        self.actions.push(Action::Theme(theme));
                    }
                }
            });
            ui.menu_button("Text size", |ui| {
                for size in [13.0, 15.0, 17.0, 20.0, 24.0] {
                    if ui.radio(self.font_size == size, format!("{size}")).clicked() {
                        self.actions.push(Action::FontSize(size));
                    }
                }
            });
            let mut animations = anim::enabled(ui.ctx());
            if ui.checkbox(&mut animations, "Animations").clicked() {
                self.actions.push(Action::Animations(animations));
            }
            if !is_touch() {
                ui.separator();
                let help = Button::new("Keyboard shortcuts").shortcut_text("F1");
                if ui.add(help).clicked() {
                    self.actions.push(Action::Ask(Dialog::Help));
                }
            }
        });
    }

    // ---- note list ----

    pub fn list_ui(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        let heading = match &self.view {
            View::All => "All notes".to_owned(),
            View::Pinned => "Pinned".to_owned(),
            View::Trash => "Trash".to_owned(),
            View::Tag(tag) => format!("# {tag}"),
            View::Notebook(id) => {
                let found = self.sidebar.notebooks.iter().find(|n| n.id == *id);
                found.map_or_else(String::new, |n| n.name.clone())
            }
        };
        let (folders, ()) = Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                let folders = self.compact && ui.button("Folders").clicked();
                let strong = ui.visuals().strong_text_color();
                ui.label(RichText::new(&heading).font(bold(17.0)).color(strong));
                folders
            },
            |ui| {
                if self.view == View::Trash {
                    let button = Button::new("Empty Trash");
                    if ui.add_enabled(self.sidebar.trash > 0, button).clicked() {
                        self.actions.push(Action::Ask(Dialog::EmptyTrash));
                    }
                } else if ui.button("New").on_hover_text(shortcut("New note (Ctrl+N)")).clicked() {
                    self.actions.push(Action::New);
                }
                ui.menu_button("Sort", |ui| {
                    for (sort, name) in [
                        (Sort::Updated, "Last edited"),
                        (Sort::Created, "Date created"),
                        (Sort::Title, "Title"),
                    ] {
                        if ui.radio(self.sort == sort, name).clicked() {
                            self.actions.push(Action::Sort(sort));
                        }
                    }
                });
            },
        );
        if folders {
            self.actions.push(Action::Pane(Pane::Folders));
        }
        ui.add_space(2.0);
        self.search_ui(ui, &heading);
        ui.add_space(4.0);
        let t = anim::since_change(ui.ctx(), "view", &self.view);
        anim::enter(ui, t, vec2(0.0, 10.0), |ui| self.rows_ui(ui));
    }

    fn rows_ui(&mut self, ui: &mut Ui) {
        let fresh = anim::since_change(ui.ctx(), "fresh", self.fresh);
        if self.list.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.weak(if !self.search.trim().is_empty() {
                    "No matching notes"
                } else if self.view == View::Trash {
                    "Trash is empty"
                } else {
                    "No notes here yet"
                });
            });
            return;
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        // On one pane, the list is all there is, so nothing in it is "open".
        let open = self.note.as_ref().map(|n| n.id).filter(|_| !self.compact);
        let mut chosen = None;
        let area = ScrollArea::vertical().auto_shrink(false);
        area.show_rows(ui, ROW_HEIGHT, self.list.len(), |ui, rows| {
            let time = ui.style().animation_time;
            for (i, item) in rows.clone().zip(&self.list[rows]) {
                // Rows glide to their new place when the order changes.
                let id = Id::unique(("note-row", &self.view, item.id));
                let place = i as f32 * (ROW_HEIGHT + ui.spacing().item_spacing.y);
                let from = ui.ctx().animate_value_with_time(id, place, time) - place;
                let shift = from.clamp(-2.0 * ROW_HEIGHT, 2.0 * ROW_HEIGHT);
                let opacity = ui.opacity();
                if self.fresh == Some(item.id) {
                    ui.multiply_opacity(fresh);
                }
                let row = note_row(ui, item, open == Some(item.id), id, shift);
                ui.set_opacity(opacity);
                if row.clicked() {
                    chosen = Some(Action::Open(item.id));
                }
                row.context_menu(|ui| {
                    if let Some(action) = self.note_menu(ui, item) {
                        chosen = Some(action);
                    }
                });
            }
        });
        self.actions.extend(chosen);
    }

    fn search_ui(&mut self, ui: &mut Ui, heading: &str) {
        let search = ui.add(
            TextEdit::singleline(&mut self.search)
                .align(Align2::LEFT_CENTER)
                .id(Id::unique(SEARCH_ID))
                .hint_text(format!("Search {heading}"))
                .margin(Margin::symmetric(10, 6))
                .desired_width(f32::INFINITY),
        );
        let (escape, enter) =
            ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if escape && (search.has_focus() || search.lost_focus()) {
            self.search.clear();
            self.refresh();
        }
        if search.changed() {
            // Make sure what was just typed in the note can be found.
            let _ = self.save();
            self.refresh();
        }
        if enter
            && search.lost_focus()
            && let Some(first) = self.list.first()
        {
            self.actions.push(Action::Open(first.id));
        }
    }

    fn note_menu(&self, ui: &mut Ui, item: &Summary) -> Option<Action> {
        let mut chosen = None;
        if self.view == View::Trash {
            if ui.button("Restore").clicked() {
                chosen = Some(Action::Restore(item.id));
            }
            if ui.button("Delete forever…").clicked() {
                let title = item.title.clone();
                chosen = Some(Action::Ask(Dialog::DeleteNote { id: item.id, title }));
            }
        } else {
            if ui.button(if item.pinned { "Unpin" } else { "Pin" }).clicked() {
                chosen = Some(Action::TogglePin(item.id));
            }
            let notebook = item.notebook.as_deref();
            let moved = ui.menu_button("Move to", |ui| {
                notebook_menu(ui, &self.sidebar.notebooks, item.id, notebook)
            });
            chosen = chosen.or(moved.inner.flatten());
            ui.separator();
            if ui.button("Move to Trash").clicked() {
                chosen = Some(Action::Trash(item.id));
            }
        }
        chosen
    }

    // ---- editor ----

    pub fn editor_ui(&mut self, ui: &mut Ui) {
        let Some(note) = &self.note else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                let (rect, _) = ui.allocate_exact_size(vec2(56.0, 62.0), Sense::hover());
                hexagon(ui, rect);
                ui.add_space(8.0);
                ui.weak("Select a note, or create a new one");
                ui.add_space(8.0);
                if self.view != View::Trash && ui.button("New note").clicked() {
                    self.actions.push(Action::New);
                }
            });
            return;
        };
        if note.trashed {
            self.trashed_ui(ui);
            return;
        }
        if self.compact {
            self.compact_header_ui(ui);
        } else {
            self.header_ui(ui);
        }
        self.details_ui(ui);
        if self.mode != Mode::Read {
            self.toolbar_ui(ui);
            let t = anim::since_change(ui.ctx(), "find", self.find.open);
            if self.find.open {
                anim::enter(ui, t, vec2(0.0, -8.0), |ui| self.find_ui(ui));
            }
        }
        ui.separator();
        let t = anim::since_change(ui.ctx(), "mode", self.mode as u8);
        anim::enter(ui, t, vec2(0.0, 8.0), |ui| match self.mode {
            Mode::Split if self.compact => self.source_ui(ui),
            Mode::Edit => self.source_ui(ui),
            Mode::Read => self.preview_ui(ui, true),
            Mode::Split => ui.columns_const(|[left, right]| {
                self.source_ui(left);
                self.preview_ui(right, true);
            }),
        });
    }

    fn trashed_ui(&mut self, ui: &mut Ui) {
        let Some(note) = &self.note else { return };
        let (id, title) = (note.id, note.title.clone());
        if self.compact && ui.button("Back").clicked() {
            self.actions.push(Action::Pane(Pane::List));
        }
        ui.label(RichText::new(display_title(&title)).font(bold(26.0)));
        ui.horizontal(|ui| {
            ui.weak("This note is in the Trash.");
            if ui.button("Restore").clicked() {
                self.actions.push(Action::Restore(id));
            }
            if ui.button("Delete forever…").clicked() {
                self.actions.push(Action::Ask(Dialog::DeleteNote { id, title }));
            }
        });
        ui.separator();
        self.preview_ui(ui, false);
    }

    /// Title, view mode, pin and the "More" menu.
    fn header_ui(&mut self, ui: &mut Ui) {
        let Some(note) = &mut self.note else { return };
        let (id, pinned) = (note.id, note.pinned);
        let mode = self.mode;
        let actions = &mut self.actions;
        let ((changed, entered), ()) = Sides::new().shrink_left().show(
            ui,
            |ui| {
                let title = ui.add(
                    TextEdit::singleline(&mut note.title)
                        .align(Align2::LEFT_CENTER)
                        .id(Id::unique(TITLE_ID))
                        .font(bold(26.0))
                        .text_color(ui.visuals().strong_text_color())
                        .hint_text("Untitled")
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width()),
                );
                let entered = title.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                (title.changed(), entered)
            },
            |ui| {
                ui.menu_button("More", |ui| {
                    if ui.button("Export as Markdown…").clicked() {
                        actions.push(Action::Export);
                    }
                    if ui.button("Move to Trash").clicked() {
                        actions.push(Action::Trash(id));
                    }
                });
                if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
                    actions.push(Action::TogglePin(id));
                }
                ui.spacing_mut().item_spacing.x = 2.0;
                for (m, name) in
                    [(Mode::Read, "Read"), (Mode::Split, "Split"), (Mode::Edit, "Edit")]
                {
                    let button = ui.selectable_label(mode == m, name);
                    if button.on_hover_text(shortcut("Ctrl+M switches between these")).clicked() {
                        actions.push(Action::Mode(m));
                    }
                }
            },
        );
        if entered {
            self.actions.push(Action::FocusBody);
        }
        if changed {
            self.touched();
        }
    }

    /// The header for narrow windows, where the title gets a line of its own.
    fn compact_header_ui(&mut self, ui: &mut Ui) {
        let Some(note) = &mut self.note else { return };
        let (id, pinned, reading) = (note.id, note.pinned, self.mode == Mode::Read);
        let (back, ()) = Sides::new().show(
            ui,
            |ui| ui.button("Back").clicked(),
            |ui| {
                ui.menu_button("More", |ui| {
                    if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
                        self.actions.push(Action::TogglePin(id));
                    }
                    if ui.button("Find in note").clicked() {
                        self.actions.push(Action::Find);
                    }
                    if ui.button("Export as Markdown…").clicked() {
                        self.actions.push(Action::Export);
                    }
                    if ui.button("Move to Trash").clicked() {
                        self.actions.push(Action::Trash(id));
                    }
                });
                if ui.selectable_label(reading, "Read").clicked() {
                    self.actions.push(Action::Mode(Mode::Read));
                }
                if ui.selectable_label(!reading, "Edit").clicked() {
                    self.actions.push(Action::Mode(Mode::Edit));
                }
            },
        );
        if back {
            self.actions.push(Action::Pane(Pane::List));
        }
        let title = ui.add(
            TextEdit::singleline(&mut note.title)
                .align(Align2::LEFT_CENTER)
                .id(Id::unique(TITLE_ID))
                .font(bold(22.0))
                .text_color(ui.visuals().strong_text_color())
                .hint_text("Untitled")
                .frame(Frame::NONE)
                .desired_width(f32::INFINITY),
        );
        if title.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.actions.push(Action::FocusBody);
        }
        if title.changed() {
            self.touched();
        }
    }

    /// Notebook and tags.
    fn details_ui(&mut self, ui: &mut Ui) {
        let Some(note) = &self.note else { return };
        let notebooks = &self.sidebar.notebooks;
        let tag_input = &mut self.tag_input;
        let actions = &mut self.actions;
        ui.horizontal_wrapped(|ui| {
            let name = note
                .notebook_id
                .and_then(|id| notebooks.iter().find(|n| n.id == id))
                .map(|n| n.name.as_str());
            let label = RichText::new(name.unwrap_or("No notebook")).small();
            let menu = ui.menu_button(label, |ui| notebook_menu(ui, notebooks, note.id, name));
            actions.extend(menu.inner.flatten());
            menu.response.on_hover_text("Move to another notebook");
            for tag in &note.tags {
                let chip = Button::new(RichText::new(format!("# {tag}  ×")).small());
                if ui.add(chip).on_hover_text("Remove tag").clicked() {
                    actions.push(Action::RemoveTag(tag.clone()));
                }
            }
            let input = ui.add(
                TextEdit::singleline(tag_input)
                    .align(Align2::LEFT_CENTER)
                    .id(Id::unique("tag-input"))
                    .hint_text("Add tag")
                    .font(TextStyle::Small)
                    .desired_width(90.0),
            );
            let entered = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if entered || tag_input.ends_with(',') {
                actions.push(Action::AddTag(std::mem::take(tag_input)));
                input.request_focus();
            }
        });
    }

    fn toolbar_ui(&mut self, ui: &mut Ui) {
        const TABLE: &str = "| Column | Column |\n| --- | --- |\n|  |  |";
        let line = Format::Line;
        let mut chosen = Vec::new();
        let text = |s: &str| RichText::new(s);
        let groups = [
            vec![
                (text("H1"), "Heading 1 (Ctrl+1)", line(Line::Heading(1))),
                (text("H2"), "Heading 2 (Ctrl+2)", line(Line::Heading(2))),
                (text("H3"), "Heading 3 (Ctrl+3)", line(Line::Heading(3))),
            ],
            vec![
                (text("B").font(bold(14.0)), "Bold (Ctrl+B)", Format::Wrap("**")),
                (text("I").italics(), "Italic (Ctrl+I)", Format::Wrap("*")),
                (text("S").strikethrough(), "Strikethrough (Ctrl+Shift+X)", Format::Wrap("~~")),
                (text("<>").monospace(), "Inline code (Ctrl+E)", Format::Wrap("`")),
            ],
            vec![
                (text("• List"), "Bulleted list (Ctrl+Shift+8)", line(Line::Bullet)),
                (text("1. List"), "Numbered list (Ctrl+Shift+7)", line(Line::Numbered)),
                (text("Task"), "Task list (Ctrl+Shift+9)", line(Line::Task)),
                (text("Quote"), "Quote", line(Line::Quote)),
            ],
            vec![
                (text("Link"), "Link (Ctrl+K)", Format::Link),
                (text("Code"), "Code block (Ctrl+Shift+K)", Format::CodeBlock),
                (text("Table"), "Table", Format::Block(TABLE)),
                (text("Rule"), "Horizontal rule", Format::Block("---")),
                (text("Date"), "Current date and time", Format::Date),
            ],
        ];
        // On a narrow window this is a single line that can be swiped.
        let compact = self.compact;
        let layout = |ui: &mut Ui, content: &mut dyn FnMut(&mut Ui)| {
            if compact {
                ScrollArea::horizontal().id_salt("toolbar").show(ui, |ui| ui.horizontal(content));
            } else {
                ui.horizontal_wrapped(content);
            }
        };
        let mut groups = Some(groups);
        layout(ui, &mut |ui| {
            let Some(groups) = groups.take() else { return };
            ui.spacing_mut().item_spacing.x = 1.0;
            ui.spacing_mut().button_padding.x = 6.0;
            for group in groups {
                for (label, tip, format) in group {
                    let button = Button::new(label).frame_when_inactive(false);
                    if ui.add(button).on_hover_text(shortcut(tip)).clicked() {
                        chosen.push(Action::Format(format));
                    }
                }
                ui.add_space(8.0);
            }
            let image = ui.add(Button::new("Image").frame_when_inactive(false));
            if image.on_hover_text("Insert an image, or drop one here").clicked() {
                chosen.push(Action::InsertImage);
            }
            self.drawing_menu(ui, true);
        });
        self.actions.extend(chosen);
    }

    fn find_ui(&mut self, ui: &mut Ui) {
        let matches = self.matches();
        let count = matches.len();
        self.find.current = self.find.current.min(count.saturating_sub(1));
        let (mut step, mut close, mut replace, mut replace_all) = (0, false, false, false);
        ui.horizontal_wrapped(|ui| {
            let input = ui.add(
                TextEdit::singleline(&mut self.find.query)
                    .align(Align2::LEFT_CENTER)
                    .id(Id::unique(FIND_ID))
                    .hint_text("Find in note")
                    .desired_width(130.0),
            );
            if input.changed() {
                self.find.current = 0;
                self.find.scroll = true;
            }
            if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 };
                input.request_focus();
            }
            ui.weak(match count {
                0 => "No results".to_owned(),
                n => format!("{} of {n}", self.find.current + 1),
            });
            ui.add_enabled_ui(count > 0, |ui| {
                if ui.button("Previous").clicked() {
                    step = -1;
                }
                if ui.button("Next").clicked() {
                    step = 1;
                }
            });
            ui.add(
                TextEdit::singleline(&mut self.find.replacement)
                    .align(Align2::LEFT_CENTER)
                    .id(Id::unique("replace-box"))
                    .hint_text("Replace with")
                    .desired_width(110.0),
            );
            ui.add_enabled_ui(count > 0, |ui| {
                replace = ui.button("Replace").clicked();
                replace_all = ui.button("Replace all").clicked();
            });
            close = ui.button("Close").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
        });
        if step != 0 && count > 0 {
            self.find.current =
                (self.find.current as i64 + step).rem_euclid(count as i64) as usize;
            self.find.scroll = true;
            self.select(ui.ctx(), matches[self.find.current].clone());
        }
        if (replace || replace_all)
            && let Some(note) = &mut self.note
        {
            let targets = if replace { &matches[self.find.current..][..1] } else { &matches[..] };
            for range in targets.iter().rev() {
                note.body.replace_range(range.clone(), &self.find.replacement);
            }
            self.find.scroll = true;
            self.touched();
            if replace_all {
                self.info(format!("Replaced {count}"));
            }
        }
        if close {
            self.find.open = false;
            self.actions.push(Action::FocusBody);
        }
    }

    /// The Markdown source editor.
    fn source_ui(&mut self, ui: &mut Ui) {
        let matches = self.matches();
        let last = matches.len().checked_sub(1);
        let current = last.map(|last| self.find.current.min(last));
        let scroll = std::mem::take(&mut self.find.scroll);
        let size = self.font_size;
        let ctx = ui.ctx().clone();
        // The separate text field sits on top of everything, so it has to make way.
        let covered = self.find.open || self.dialog.is_some() || Popup::is_any_open(&ctx);
        if let Some(note) = &self.note
            && !covered
            && self.platform.editor_show(
                &ctx,
                ui.available_rect_before_wrap(),
                note.id,
                &note.body,
                size,
            )
        {
            return;
        }
        let cache = &mut self.layout_cache;
        let Some(note) = &mut self.note else { return };

        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            let mut hasher = DefaultHasher::new();
            (text.as_str(), size.to_bits(), ui.visuals().dark_mode, &matches, current)
                .hash(&mut hasher);
            let key = hasher.finish();
            if cache.as_ref().is_none_or(|(k, _)| *k != key) {
                let job =
                    markdown::layout_job(text.as_str(), size, ui.visuals(), &matches, current);
                *cache = Some((key, job));
            }
            let mut job = cache.as_ref().map(|(_, job)| job.clone()).unwrap_or_default();
            job.wrap.max_width = width;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let area = ScrollArea::vertical().id_salt(("source", note.id)).auto_shrink(false);
        let changed = area
            .show(ui, |ui| {
                let output = TextEdit::multiline(&mut note.body)
                    .id(body_id(note.id))
                    .hint_text("Start writing…")
                    .frame(Frame::NONE)
                    .margin(Margin { left: 4, right: 12, top: 4, bottom: 40 })
                    .desired_width(f32::INFINITY)
                    .min_size(vec2(0.0, ui.available_height()))
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                if scroll && let Some(range) = current.and_then(|i| matches.get(i)) {
                    let at = edit::byte_to_char(&note.body, range.start);
                    let rect = output.galley.pos_from_cursor(CCursor::new(at));
                    let rect = rect.translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(rect, Some(Align::Center));
                }
                output.response.changed()
            })
            .inner;
        if changed {
            self.touched();
        }
    }

    /// The rendered note. Tasks can be ticked when `editable`.
    fn preview_ui(&mut self, ui: &mut Ui, editable: bool) {
        if editable && self.mode == Mode::Read && self.note.as_ref().is_some_and(|n| !crate::draw::links(&n.body).is_empty()) {
            self.drawing_menu(ui, false);
        }
        let Some(note) = &self.note else { return };
        let linked = markdown::resolve_wiki_links(&note.body);
        self.preview_cache.link_hooks_clear();
        for (dest, _) in &linked.links {
            self.preview_cache.add_link_hook(dest.clone());
        }
        let base = self.platform.image_base(ui.ctx(), &note.body);
        let mut text = linked.text.clone();
        let size = self.font_size;
        let area = ScrollArea::vertical().id_salt(("preview", note.id)).auto_shrink(false);
        area.show(ui, |ui| {
            // Checkboxes need an outline to stand out from the page.
            let outline = ui.visuals().weak_text_color();
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, outline);
            let styles = &mut ui.style_mut().text_styles;
            styles.insert(TextStyle::Body, FontId::proportional(size));
            styles.insert(TextStyle::Heading, bold(size * 1.8));
            styles.insert(TextStyle::Monospace, FontId::monospace(size * 0.93));
            let margin = Margin { left: 4, right: 12, top: 4, bottom: 40 };
            Frame::NONE.inner_margin(margin).show(ui, |ui| {
                if text.trim().is_empty() {
                    ui.weak("Nothing to show yet");
                    return;
                }
                let viewer = CommonMarkViewer::new()
                    .default_implicit_uri_scheme(base)
                    .max_image_width(Some(ui.available_width() as usize));
                if editable {
                    viewer.show_mut(ui, &mut self.preview_cache, &mut text);
                } else {
                    viewer.show(ui, &mut self.preview_cache, &text);
                }
            });
        });
        self.apply_toggled_task(&linked, &text);
        let clicked = linked
            .links
            .into_iter()
            .find(|(dest, _)| self.preview_cache.get_link_hook(dest) == Some(true));
        self.actions.extend(clicked.map(|(_, title)| Action::OpenTitle(title)));
    }

    // ---- status bar ----

    pub fn status_ui(&mut self, ui: &mut Ui) {
        if self.status.as_ref().is_some_and(|s| !s.error && s.since.elapsed() > STATUS_TIME) {
            self.status = None;
        }
        let mut dismissed = false;
        let shown = anim::since_change(ui.ctx(), "status", self.status.as_ref().map(|s| &s.text));
        Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                ui.multiply_opacity(shown);
                if let Some(status) = &self.status {
                    if !status.error {
                        let left = STATUS_TIME.saturating_sub(status.since.elapsed());
                        let fade = Duration::from_secs_f32(ui.style().animation_time);
                        if left < fade {
                            ui.multiply_opacity(left.as_secs_f32() / fade.as_secs_f32());
                        }
                        ui.ctx().request_repaint_after(left.saturating_sub(fade));
                    }
                    let v = ui.visuals();
                    let color = if status.error { v.error_fg_color } else { v.text_color() };
                    let text = RichText::new(&status.text).small().color(color);
                    let label = ui.add(Label::new(text).sense(Sense::click()));
                    dismissed = label.on_hover_text("Click to dismiss").clicked();
                } else if let Some(note) = &self.note
                    && let Some(created) = Local.timestamp_millis_opt(note.created).single()
                {
                    let text = created.format("Created %b %-d, %Y %H:%M").to_string();
                    ui.label(RichText::new(text).small().weak());
                }
            },
            |ui| {
                if let Some(note) = &self.note {
                    let state = if self.unsaved_since.is_some() { "Saving…" } else { "Saved" };
                    ui.label(RichText::new(state).small().weak());
                    let words = note.body.split_whitespace().count();
                    let chars = note.body.chars().count();
                    let counts = format!("{words} words  ·  {chars} characters");
                    ui.label(RichText::new(counts).small().weak());
                    let n = self.backlinks.len();
                    if n > 0 && !note.trashed {
                        let text = if n == 1 { "1 note links here".into() } else { format!("{n} notes link here") };
                        ui.menu_button(RichText::new(text).small(), |ui| {
                            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for (id, title) in &self.backlinks {
                                    let title = if title.is_empty() { "Untitled" } else { title };
                                    if ui.button(title).clicked() {
                                        self.actions.push(Action::Open(*id));
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                }
            },
        );
        if dismissed {
            self.status = None;
        }
    }
}

// ---- small widgets ----

fn hexagon(ui: &Ui, rect: egui::Rect) {
    let r = rect.height() / 2.0;
    let points = (0..6)
        .map(|i| rect.center() + egui::Vec2::angled((i as f32 * 60.0 - 90.0).to_radians()) * r)
        .collect();
    let color = ui.visuals().hyperlink_color;
    ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
}

/// One line of text, cut off with an ellipsis.
fn one_line(text: &str, font_id: FontId, color: Color32, width: f32) -> LayoutJob {
    let format = TextFormat { font_id, color, ..Default::default() };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(width);
    job
}

/// An arrow at the end of a row, before its number, that shows or hides what is inside.
fn fold_button(ui: &mut Ui, row: &Response, folded: bool, name: &str) -> Response {
    let r = egui::Rect::from_center_size(row.rect.right_center() - vec2(44.0, 0.0), vec2(28.0, row.rect.height()));
    let resp = ui.interact(r, row.id.with("fold"), Sense::click());
    let what = if folded { "Show the tags inside" } else { "Hide the tags inside" };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{what} {name}")));
    let v = ui.visuals();
    let c = if resp.hovered() || resp.has_focus() { v.strong_text_color() } else { v.weak_text_color() };
    let (m, s) = (r.center(), 3.5);
    let line = if folded { [vec2(-s / 2.0, -s), vec2(s / 2.0, 0.0), vec2(-s / 2.0, s)] } else { [vec2(-s, -s / 2.0), vec2(0.0, s / 2.0), vec2(s, -s / 2.0)] };
    ui.painter().add(egui::Shape::line(line.map(|d| m + d).to_vec(), egui::Stroke::new(1.5, c)));
    resp.on_hover_text(what)
}

fn nav_row(ui: &mut Ui, selected: bool, name: &str, count: i64) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), if is_touch() { 44.0 } else { 28.0 }), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
    let v = ui.visuals();
    highlight(ui, rect, 6, response.id, selected, &response, v.widgets.hovered.bg_fill);
    let color = if selected { v.strong_text_color() } else { v.text_color() };
    let job = one_line(name, FontId::proportional(14.0), color, rect.width() - 72.0);
    let galley = ui.painter().layout_job(job);
    let pos = rect.left_center() + vec2(10.0, -galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    if count > 0 {
        let color = if selected { v.text_color() } else { v.weak_text_color() };
        let at = rect.right_center() - vec2(10.0, 0.0);
        ui.painter().text(at, Align2::RIGHT_CENTER, count, FontId::proportional(12.0), color);
    }
    response
}

/// The background of a row, which fades between its states.
fn highlight(
    ui: &Ui,
    rect: egui::Rect,
    radius: u8,
    id: Id,
    selected: bool,
    response: &Response,
    hover: Color32,
) {
    let over = response.hovered() || response.has_focus();
    let selected = ui.ctx().animate_bool_responsive(id.with("selected"), selected);
    let over = ui.ctx().animate_bool_responsive(id.with("over"), over);
    let color = hover.gamma_multiply(over).lerp_to_gamma(ui.visuals().selection.bg_fill, selected);
    ui.painter().rect_filled(rect, radius, color);
}

/// `id` belongs to the note, and `shift` is how far from its place the row is drawn.
fn note_row(ui: &mut Ui, item: &Summary, selected: bool, id: Id, shift: f32) -> Response {
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let title = display_title(&item.title);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, title));
    let v = ui.visuals();
    let rect = rect.translate(vec2(0.0, shift));
    if shift != 0.0 {
        // Rows that pass each other shouldn't show through.
        ui.painter().rect_filled(rect, 8, v.panel_fill);
    }
    highlight(ui, rect, 8, id, selected, &response, v.faint_bg_color);
    let inner = rect.shrink2(vec2(10.0, 6.0));
    let weak = if selected { v.text_color() } else { v.weak_text_color() };
    let line = |y: f32, text: &str, font: FontId, color: Color32| {
        let galley = ui.painter().layout_job(one_line(text, font, color, inner.width()));
        ui.painter().galley(inner.left_top() + vec2(0.0, y), galley, color);
    };
    let snippet = if item.snippet.is_empty() { "No text" } else { &item.snippet };
    let mut meta = format_date(item.updated);
    if item.pinned {
        meta = format!("Pinned  ·  {meta}");
    }
    if let Some(notebook) = &item.notebook {
        meta = format!("{meta}  ·  {notebook}");
    }
    line(0.0, title, bold(14.0), v.strong_text_color());
    line(19.0, snippet, FontId::proportional(12.5), weak);
    line(37.0, &meta, FontId::proportional(11.5), weak);
    response
}

fn section(ui: &mut Ui, name: &str, extra: impl FnOnce(&mut Ui)) {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(name).small().weak());
        ui.with_layout(Layout::right_to_left(Align::Center), extra);
    });
}

fn hint(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.add(Label::new(RichText::new(text).small().weak()).wrap());
    });
}

/// Choices for moving a note; returns the one that was clicked.
fn notebook_menu(
    ui: &mut Ui,
    notebooks: &[Notebook],
    note: i64,
    current: Option<&str>,
) -> Option<Action> {
    let mut chosen = None;
    if ui.radio(current.is_none(), "No notebook").clicked() {
        chosen = Some(Action::Move(note, None));
    }
    for nb in notebooks {
        if ui.radio(current == Some(&nb.name), &nb.name).clicked() {
            chosen = Some(Action::Move(note, Some(nb.id)));
        }
    }
    ui.separator();
    if ui.button("New notebook…").clicked() {
        chosen = Some(Action::Ask(Dialog::new_notebook(Some(note))));
    }
    chosen
}
