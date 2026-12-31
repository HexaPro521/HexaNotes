//! Drives the real interface headlessly, with keys and clicks.

use crate::app::{Action, App, Mode, Pane, body_id};
use crate::dialogs::Dialog;
use crate::platform::Platform;
use crate::store::{Store, View};
use eframe::egui::{Event, Key, Modifiers, Theme};
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;

type Ui = Harness<'static, App>;

fn data_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("hexanotes-ui-{name}-{}", std::process::id()))
}

fn start_with(name: &str, wgpu: bool, fill: impl FnOnce(&Store)) -> Ui {
    let store = Store::in_memory();
    store.set_setting("welcomed", "1").unwrap();
    fill(&store);
    let data = data_dir(name);
    let mut builder = Harness::builder().with_size([1200.0, 760.0]).with_step_dt(1.0 / 60.0).with_max_steps(30);
    if wgpu {
        builder = builder.wgpu();
    }
    let mut ui = builder.build_eframe(|cc| App::new(&cc.egui_ctx, store, Platform::new(data)));
    ui.run_steps(3);
    ui
}

fn start(name: &str, fill: impl FnOnce(&Store)) -> Ui {
    start_with(name, false, fill)
}

fn keys(ui: &mut Ui, modifiers: Modifiers, key: Key) {
    ui.key_press_modifiers(modifiers, key);
    ui.run_steps(3);
}

fn write(ui: &mut Ui, text: &str) {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            keys(ui, Modifiers::NONE, Key::Enter);
        }
        if !line.is_empty() {
            ui.event(Event::Text(line.to_owned()));
            ui.run_steps(2);
        }
    }
}

fn click(ui: &mut Ui, label: &str) {
    ui.get_by_label(label).click();
    ui.run_steps(4);
}

fn body(ui: &Ui) -> &str {
    &ui.state().note.as_ref().expect("no open note").body
}

fn focus_body(ui: &mut Ui) {
    let id = body_id(ui.state().note.as_ref().unwrap().id);
    ui.ctx.memory_mut(|m| m.request_focus(id));
    ui.run_steps(2);
}

#[test]
fn write_a_note_from_scratch() {
    let mut ui = start("write", |_| {});
    keys(&mut ui, Modifiers::COMMAND, Key::N);
    write(&mut ui, "Shopping\n- milk\neggs\n\nDone");
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Shopping");
    assert_eq!(body(&ui), "- milk\n- eggs\nDone");
    // Autosave happens without any further input.
    std::thread::sleep(std::time::Duration::from_millis(850));
    ui.run_steps(2);
    let state = ui.state();
    assert!(state.unsaved_since.is_none());
    let id = state.note.as_ref().unwrap().id;
    assert_eq!(state.store.note(id).unwrap().unwrap().body, "- milk\n- eggs\nDone");
    assert_eq!(state.list[0].title, "Shopping");
}

#[test]
fn formatting_and_undo() {
    let mut ui = start("format", |s| {
        s.create_note(None, "n", "hello").unwrap();
    });
    focus_body(&mut ui);
    keys(&mut ui, Modifiers::COMMAND, Key::A);
    keys(&mut ui, Modifiers::COMMAND, Key::B);
    assert_eq!(body(&ui), "**hello**");
    // The selection survives, so other formats can be stacked and removed.
    keys(&mut ui, Modifiers::COMMAND, Key::I);
    assert_eq!(body(&ui), "***hello***");
    keys(&mut ui, Modifiers::COMMAND, Key::I);
    click(&mut ui, "Quote");
    assert_eq!(body(&ui), "> **hello**");
    keys(&mut ui, Modifiers::COMMAND, Key::Z);
    assert_ne!(body(&ui), "> **hello**");
    for _ in 0..5 {
        keys(&mut ui, Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(body(&ui), "hello");
}

#[test]
fn trash_restore_and_delete() {
    let mut ui = start("trash", |s| {
        s.create_note(None, "Keep", "").unwrap();
        s.create_note(None, "Toss", "").unwrap();
    });
    click(&mut ui, "Toss");
    let id = ui.state().note.as_ref().unwrap().id;
    click(&mut ui, "More");
    click(&mut ui, "Move to Trash");
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Keep");
    ui.state_mut().actions.push(Action::Show(View::Trash));
    ui.run_steps(3);
    assert!(ui.state().note.as_ref().unwrap().trashed);
    click(&mut ui, "Restore");
    assert!(!ui.state().store.note(id).unwrap().unwrap().trashed);

    ui.state_mut().actions.push(Action::Trash(id));
    ui.run_steps(3);
    click(&mut ui, "Empty Trash");
    click(&mut ui, "Cancel");
    assert!(ui.state().store.note(id).unwrap().is_some());
    click(&mut ui, "Empty Trash");
    click(&mut ui, "Delete all");
    assert!(ui.state().store.note(id).unwrap().is_none());
}

#[test]
fn notebooks_and_tags() {
    let mut ui = start("organise", |s| {
        s.create_note(None, "n", "").unwrap();
    });
    keys(&mut ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::N);
    write(&mut ui, "Work\n");
    assert!(ui.state().dialog.is_none());
    assert!(matches!(ui.state().view, View::Notebook(_)));
    keys(&mut ui, Modifiers::COMMAND, Key::N);
    write(&mut ui, "Plan");
    assert!(ui.state().note.as_ref().unwrap().notebook_id.is_some());

    ui.ctx.memory_mut(|m| m.request_focus(eframe::egui::Id::unique("tag-input")));
    ui.run_steps(2);
    write(&mut ui, "#urgent\nsoon\n");
    assert_eq!(ui.state().note.as_ref().unwrap().tags, ["soon", "urgent"]);
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Plan");
    click(&mut ui, "# soon  ×");
    assert_eq!(ui.state().note.as_ref().unwrap().tags, ["urgent"]);

    // A duplicate name keeps the dialog open and explains why.
    keys(&mut ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::N);
    write(&mut ui, "work\n");
    assert!(ui.state().dialog.is_some());
    assert!(ui.state().status.as_ref().unwrap().error);
}

#[test]
fn preview_tasks_and_wiki_links() {
    let mut ui = start("preview", |s| {
        s.create_note(None, "n", "é [[Other|o]]\n\n- [ ] one [[Other]]\n- [ ] two").unwrap();
    });
    keys(&mut ui, Modifiers::COMMAND, Key::M);
    keys(&mut ui, Modifiers::COMMAND, Key::M);
    assert!(ui.state().mode == Mode::Read);
    let boxes: Vec<_> = ui.get_all_by_role(eframe::egui::Role::CheckBox).collect();
    assert_eq!(boxes.len(), 2);
    boxes[1].click();
    drop(boxes);
    ui.run_steps(3);
    assert_eq!(body(&ui), "é [[Other|o]]\n\n- [ ] one [[Other]]\n- [x] two");
    click(&mut ui, "o");
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Other");
    assert_eq!(ui.state().list.len(), 2);
}

#[test]
fn links_lead_back_and_each_day_has_a_note() {
    let mut ui = start("backlinks", |s| {
        s.create_note(None, "Paris", "").unwrap();
        s.create_note(None, "Code", "`[[Paris]]`").unwrap();
        s.create_note(None, "Trip", "see [[paris|the city]]").unwrap();
    });
    assert_eq!(ui.state().store.linking_to("Paris").unwrap().len(), 1);
    let paris = ui.state().store.id_by_title("Paris").unwrap().unwrap();
    ui.state_mut().open(paris);
    ui.run_steps(3);
    click(&mut ui, "1 note links here");
    // The menu lies on top of the list, which has this note too.
    ui.get_all_by_label("Trip").last().unwrap().click();
    ui.run_steps(4);
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Trip");
    assert!(ui.query_by_label("1 note links here").is_none());

    let count = ui.state().sidebar.all;
    keys(&mut ui, Modifiers::COMMAND, Key::D);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert_eq!(ui.state().note.as_ref().unwrap().title, today);
    let id = ui.state().note.as_ref().unwrap().id;
    ui.state_mut().open(paris);
    click(&mut ui, "Today's note");
    assert_eq!(ui.state().note.as_ref().unwrap().id, id);
    assert_eq!(ui.state().sidebar.all, count + 1);
}

#[test]
fn new_note_from_a_template() {
    let mut ui = start("template", |s| {
        let id = s.create_note(None, "Meeting {{date}}", "## Who\n\n## What\n").unwrap();
        s.add_tag(id, "template").unwrap();
    });
    click(&mut ui, "Menu");
    click(&mut ui, "New from template");
    // The list of notes has it too; the menu comes last.
    // The list of notes has it too, behind the menu.
    ui.get_all_by_label("Meeting {{date}}").next().unwrap().click();
    ui.run_steps(4);
    let n = ui.state().note.as_ref().unwrap();
    assert_eq!(n.title, format!("Meeting {}", chrono::Local::now().format("%Y-%m-%d")));
    assert_eq!(n.body, "## Who\n\n## What\n");
    assert_eq!(ui.state().sidebar.all, 2);
}

#[test]
fn switcher_and_search() {
    let mut ui = start("switch", |s| {
        s.create_note(None, "Alpha", "needle in here").unwrap();
        s.create_note(None, "Beta", "").unwrap();
    });
    keys(&mut ui, Modifiers::COMMAND, Key::P);
    write(&mut ui, "alp\n");
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Alpha");
    keys(&mut ui, Modifiers::COMMAND, Key::P);
    write(&mut ui, "Gamma\n");
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Gamma");
    keys(&mut ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    write(&mut ui, "need\n");
    assert_eq!(ui.state().list.len(), 1);
    assert_eq!(ui.state().note.as_ref().unwrap().title, "Alpha");
}

#[test]
fn find_and_replace() {
    let mut ui = start("find", |s| {
        s.create_note(None, "n", "Cat cat dog CAT").unwrap();
    });
    keys(&mut ui, Modifiers::COMMAND, Key::F);
    write(&mut ui, "cat");
    ui.get_by_label("1 of 3");
    keys(&mut ui, Modifiers::NONE, Key::Enter);
    ui.get_by_label("2 of 3");
    ui.state_mut().find.replacement = "ox".into();
    click(&mut ui, "Replace");
    assert_eq!(body(&ui), "Cat ox dog CAT");
    click(&mut ui, "Replace all");
    assert_eq!(body(&ui), "ox ox dog ox");
    keys(&mut ui, Modifiers::NONE, Key::Escape);
    assert!(!ui.state().find.open);
}

#[test]
fn abandoned_notes_are_dropped_but_edited_ones_kept() {
    let mut ui = start("abandon", |s| {
        s.create_note(None, "First", "").unwrap();
    });
    keys(&mut ui, Modifiers::COMMAND, Key::N);
    assert_eq!(ui.state().list.len(), 2);
    click(&mut ui, "First");
    assert_eq!(ui.state().list.len(), 1);
}

#[test]
fn failed_saves_never_discard_text() {
    let mut ui = start("fail", |s| {
        s.create_note(None, "Note A", "").unwrap();
        s.create_note(None, "Note B", "").unwrap();
    });
    click(&mut ui, "Note B");
    focus_body(&mut ui);
    write(&mut ui, "precious");
    let id = ui.state().note.as_ref().unwrap().id;
    // Pull the row out from under the editor, so that saving fails.
    ui.state().store.delete_note(id).unwrap();
    click(&mut ui, "Note A");
    assert_eq!(body(&ui), "precious");
    assert!(ui.state().unsaved_since.is_some());
    assert!(ui.state().status.as_ref().unwrap().error);
}

#[test]
fn narrow_windows_show_one_pane() {
    let mut ui = start("narrow", |s| {
        s.create_note(None, "First", "").unwrap();
        s.create_notebook("Work").unwrap();
    });
    ui.set_size([400.0, 800.0].into());
    ui.run_steps(3);
    assert!(ui.query_by_label("More").is_none());
    click(&mut ui, "First");
    assert_eq!(ui.state().pane, Pane::Note);
    click(&mut ui, "Back");
    click(&mut ui, "Folders");
    click(&mut ui, "Work");
    assert_eq!(ui.state().pane, Pane::List);
    click(&mut ui, "New");
    write(&mut ui, "Plan\nbody");
    assert_eq!(body(&ui), "body");
    // The back button retraces these steps, then leaves the app.
    assert!(ui.state_mut().go_back());
    assert_eq!(ui.state().pane, Pane::List);
    assert!(ui.state_mut().go_back());
    ui.run_steps(3);
    assert_eq!(ui.state().view, View::All);
    assert!(!ui.state_mut().go_back());
}

#[test]
fn animations_end_and_can_be_turned_off() {
    let mut ui = start("animations", |s| {
        s.create_note(None, "First", "").unwrap();
        s.create_note(None, "Second", "").unwrap();
    });
    crate::anim::set_enabled(&ui.ctx, true);
    // The window must stop redrawing once everything is in place: `run` fails otherwise.
    ui.run();
    for action in [Action::New, Action::Mode(Mode::Read), Action::ToggleSidebar] {
        ui.state_mut().actions.push(action);
        ui.step();
        assert!(ui.run() > 5, "nothing moved");
    }
    ui.state_mut().actions.push(Action::Animations(false));
    ui.run();
    assert!(!crate::anim::enabled(&ui.ctx));
    assert_eq!(ui.state().store.setting("animations").as_deref(), Some("off"));
    ui.state_mut().actions.push(Action::Mode(Mode::Edit));
    ui.step();
    assert!(ui.run() <= 5);
}

fn drag(ui: &mut Ui, points: &[(f32, f32)]) {
    let paper = ui.get_by_label(crate::draw::PAPER).rect();
    let at = |(x, y): (f32, f32)| paper.min + eframe::egui::vec2(x, y);
    let button = |pos, pressed| Event::PointerButton { pos, button: eframe::egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    ui.event(Event::PointerMoved(at(points[0])));
    ui.step();
    ui.event(button(at(points[0]), true));
    ui.step();
    for p in points {
        ui.event(Event::PointerMoved(at(*p)));
    }
    ui.step();
    ui.event(button(at(points[points.len() - 1]), false));
    ui.run_steps(2);
}

#[test]
fn draw_and_change_a_drawing() {
    let mut ui = start("draw", |s| {
        s.create_note(None, "n", "Before\n\nAfter").unwrap();
    });
    focus_body(&mut ui);
    let ctx = ui.ctx.clone();
    ui.state_mut().select(&ctx, 6..6);
    click(&mut ui, "Draw");
    assert!(ui.query_by_label("Bold").is_none());
    // Closing empty paper leaves the note alone.
    click(&mut ui, "Done");
    assert!(ui.state().drawing.is_none());
    assert_eq!(body(&ui), "Before\n\nAfter");

    let ctx = ui.ctx.clone();
    ui.state_mut().select(&ctx, 6..6);
    click(&mut ui, "Draw");
    drag(&mut ui, &[(300.0, 100.0), (340.0, 120.0), (420.0, 160.0)]);
    click(&mut ui, "Marker");
    click(&mut ui, "Red");
    drag(&mut ui, &[(300.0, 200.0), (500.0, 200.0)]);
    let strokes = |ui: &Ui| ui.state().drawing.as_ref().unwrap().page.strokes.len();
    assert_eq!(strokes(&ui), 2);
    keys(&mut ui, Modifiers::COMMAND, Key::Z);
    assert_eq!(strokes(&ui), 1);
    keys(&mut ui, Modifiers::COMMAND, Key::Y);
    assert_eq!(strokes(&ui), 2);
    click(&mut ui, "Done");
    assert_eq!(body(&ui), "Before\n\n![drawing](attachments/drawing.png)\n\n\nAfter");
    assert_eq!(ui.state().mode, Mode::Split);

    // Leaving without saving asks first, and keeps the old picture.
    let reopen = |ui: &mut Ui| {
        ui.get_by_label("Draw").click();
        ui.run_steps(4);
        click(ui, "Change drawing 1");
    };
    let before = body(&ui).to_owned();
    reopen(&mut ui);
    click(&mut ui, "Eraser");
    drag(&mut ui, &[(400.0, 190.0), (400.0, 215.0)]);
    assert_eq!(strokes(&ui), 1);
    // What was drawn is kept when the app closes or is put away, but can still be dropped.
    assert!(ui.state_mut().keep_drawing());
    assert_ne!(body(&ui), before);
    keys(&mut ui, Modifiers::NONE, Key::Escape);
    click(&mut ui, "Close without saving");
    assert!(ui.state().drawing.is_none());
    assert_eq!(body(&ui), before);

    // On a phone, the system's back button works as well.
    ui.set_size([390.0, 844.0].into());
    ui.state_mut().actions.push(Action::Draw(Some("drawing.png".into())));
    ui.run_steps(4);
    drag(&mut ui, &[(100.0, 300.0), (200.0, 300.0)]);
    assert_eq!(strokes(&ui), 3);
    assert!(ui.state_mut().go_back());
    ui.run_steps(3);
    assert!(ui.state().dialog.is_some());
    assert!(ui.state_mut().go_back());
    ui.run_steps(3);
    click(&mut ui, "Done");
    assert!(body(&ui).contains("(attachments/drawing-1.png)") || body(&ui).contains("(attachments/drawing-2.png)"));
    // Any other picture isn't a drawing.
    ui.state_mut().actions.push(Action::Draw(Some("none.png".into())));
    ui.run_steps(3);
    assert!(ui.state().drawing.is_none() && ui.state().status.as_ref().unwrap().error);
    std::fs::remove_dir_all(data_dir("draw")).unwrap();
}

/// Renders the main screens to `HEXANOTES_SHOTS`, for looking at them.
#[test]
#[ignore = "needs a GPU and HEXANOTES_SHOTS"]
fn screenshots() {
    let out = PathBuf::from(std::env::var_os("HEXANOTES_SHOTS").expect("HEXANOTES_SHOTS"));
    let mut ui = start_with("shots", true, |s| {
        let work = s.create_notebook("Work").unwrap();
        let home = s.create_notebook("Home & garden").unwrap();
        for (nb, title, text) in [
            (Some(home), "Tomato varieties", "San Marzano for sauce, Sungold for snacking."),
            (Some(work), "Quarterly planning", "Budget, hiring and the roadmap for spring."),
            (None, "A very long title that will certainly not fit in the narrow note list", ""),
            (Some(work), "Meeting notes", "## Agenda\n- budget\n- roadmap"),
        ] {
            let id = s.create_note(nb, title, text).unwrap();
            s.add_tag(id, "planning").unwrap();
            s.set_pinned(id, title.starts_with("Quart")).unwrap();
        }
        let text = include_str!("welcome.md").to_owned()
            + "\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n![pic](attachments/icon.png)\n";
        let id = s.create_note(None, "Welcome to HexaNotes", &text).unwrap();
        s.add_tag(id, "intro").unwrap();
    });
    let attachments = data_dir("shots").join("attachments");
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(attachments.join("icon.png"), include_bytes!("../assets/icon.png")).unwrap();
    click(&mut ui, "Welcome to HexaNotes");
    let shot = |ui: &mut Ui, name: &str| {
        ui.run_steps(12);
        ui.render().unwrap().save(out.join(format!("{name}.png"))).unwrap();
    };
    for theme in [Theme::Dark, Theme::Light] {
        ui.ctx.set_theme(theme);
        ui.state_mut().mode = Mode::Split;
        shot(&mut ui, &format!("{theme:?}-split"));
    }
    ui.ctx.set_theme(Theme::Dark);
    ui.state_mut().mode = Mode::Edit;
    ui.state_mut().find.open = true;
    ui.state_mut().find.query = "note".into();
    shot(&mut ui, "Dark-find");
    ui.state_mut().actions.push(Action::Ask(Dialog::switcher()));
    shot(&mut ui, "Dark-switcher");
    ui.state_mut().dialog = Some(Dialog::Help);
    shot(&mut ui, "Dark-help");
    ui.state_mut().dialog = None;
    ui.state_mut().find.open = false;
    ui.set_size([800.0, 420.0].into());
    shot(&mut ui, "Dark-small");
    ui.ctx.set_theme(Theme::Light);
    ui.state_mut().mode = Mode::Read;
    ui.set_size([1000.0, 1150.0].into());
    shot(&mut ui, "Light-read");
    ui.set_size([400.0, 800.0].into());
    for pane in [Pane::Folders, Pane::List, Pane::Note] {
        ui.state_mut().pane = pane;
        ui.state_mut().mode = Mode::Edit;
        shot(&mut ui, &format!("Phone-{pane:?}"));
    }
    ui.ctx.set_theme(Theme::Dark);
    for (name, size) in [("Draw", [1200.0, 760.0]), ("Phone-draw", [390.0, 844.0])] {
        ui.set_size(size.into());
        ui.state_mut().actions.push(Action::Draw(None));
        ui.run_steps(12);
        let wave = |y: f32| (0..60).map(|i| (60.0 + i as f32 * 4.0, y + (i as f32 / 5.0).sin() * 30.0)).collect::<Vec<_>>();
        drag(&mut ui, &wave(80.0));
        click(&mut ui, "Blue");
        click(&mut ui, "Thick");
        drag(&mut ui, &wave(180.0));
        click(&mut ui, "Marker");
        click(&mut ui, "Orange");
        drag(&mut ui, &[(60.0, 260.0), (250.0, 262.0)]);
        click(&mut ui, "Paper");
        click(&mut ui, "Lines");
        shot(&mut ui, name);
        click(&mut ui, "Done");
    }
    ui.set_size([1200.0, 760.0].into());
    ui.state_mut().mode = Mode::Read;
    let note = ui.state_mut().note.as_mut().unwrap();
    note.body = note.body.split_off(note.body.find("![drawing]").unwrap());
    ui.run_steps(2);
    std::thread::sleep(std::time::Duration::from_millis(500));
    shot(&mut ui, "Drawn-read");
    std::fs::remove_dir_all(data_dir("shots")).unwrap();
}

#[test]
fn a_tag_is_renamed_in_all_notes() {
    let mut ui = start("rename-tag", |s| {
        for t in ["a", "b"] {
            let id = s.create_note(None, t, "").unwrap();
            s.add_tag(id, "plan").unwrap();
        }
    });
    click(&mut ui, "a");
    ui.get_all_by_label_contains("# plan").next().unwrap().click_secondary();
    ui.run_steps(4);
    click(&mut ui, "Rename…");
    keys(&mut ui, Modifiers::COMMAND, Key::A);
    write(&mut ui, "#ideas\n");
    assert!(ui.state().dialog.is_none());
    assert_eq!(ui.state().sidebar.tags, [("ideas".to_owned(), 2)]);
}

#[test]
fn open_tasks_of_all_notes() {
    let mut ui = start("tasks", |s| {
        s.create_note(None, "Shop", "é\n- [ ] **milk**\n- [x] bread\n\n```\n- [ ] code\n```\n  - [ ] eggs").unwrap();
        s.create_note(None, "Empty", "nothing to do, [ ] here").unwrap();
        s.create_note(None, "Home", "- [ ] windows").unwrap();
    });
    click(&mut ui, "Shop");
    keys(&mut ui, Modifiers::COMMAND, Key::J);
    for t in ["milk", "eggs", "windows"] {
        ui.get_by_label(t);
    }
    assert!(ui.query_by_label("code").is_none() && ui.query_by_label("bread").is_none());
    click(&mut ui, "eggs");
    assert_eq!(body(&ui), "é\n- [ ] **milk**\n- [x] bread\n\n```\n- [ ] code\n```\n  - [x] eggs");
    click(&mut ui, "windows");
    // By mistake: once more takes it back.
    click(&mut ui, "eggs");
    assert!(body(&ui).ends_with("- [ ] eggs"));
    click(&mut ui, "Close");
    click(&mut ui, "Home");
    assert_eq!(body(&ui), "- [x] windows");
}

#[test]
fn text_is_replaced_in_all_notes() {
    let mut ui = start("replace-all", |s| {
        s.create_note(None, "First", "red and red").unwrap();
        s.create_note(None, "Second", "Red").unwrap();
    });
    click(&mut ui, "First");
    keys(&mut ui, Modifiers::COMMAND, Key::H);
    write(&mut ui, "red");
    ui.get_by_label("Found in 3 places, in 2 notes");
    ui.get_by_label("Replace with").focus();
    ui.run_steps(2);
    write(&mut ui, "blue");
    click(&mut ui, "Replace all");
    ui.get_by_label("Replaced in 2 notes");
    // The open note shows it at once.
    assert_eq!(body(&ui), "blue and blue");
    click(&mut ui, "Undo");
    assert_eq!(body(&ui), "red and red");
    click(&mut ui, "Same capitals only");
    ui.get_by_label("Found in 2 places, in 1 note");
    click(&mut ui, "Close");
    assert!(ui.state().dialog.is_none());
}

#[test]
fn tags_fold_and_show_what_is_inside() {
    let mut ui = start_with("tag-tree", true, |s| {
        for t in ["work", "work/plans", "work/plans/2027", "home"] {
            let id = s.create_note(None, &format!("About {t}"), "").unwrap();
            s.add_tag(id, t).unwrap();
        }
    });
    let titles = |ui: &Ui| ui.state().list.iter().map(|n| n.title.clone()).collect::<Vec<_>>();
    click(&mut ui, "# work");
    assert_eq!(titles(&ui).len(), 3);
    ui.get_by_label("# 2027");
    ui.run_steps(12);
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/ui");
    std::fs::create_dir_all(&out).unwrap();
    ui.render().unwrap().save(out.join("Tags.png")).unwrap();
    click(&mut ui, "Hide the tags inside work");
    assert!(ui.query_by_label("# plans").is_none() && ui.query_by_label("# 2027").is_none());
    ui.get_by_label("# home");
    // Folding does not change what is shown, and is remembered.
    assert_eq!(titles(&ui).len(), 3);
    assert_eq!(ui.state().store.setting("folded").as_deref(), Some("work"));
    click(&mut ui, "Show the tags inside work");
    click(&mut ui, "# plans");
    assert_eq!(titles(&ui).len(), 2);
}
