use super::Pick;
use crate::files::{self, Files, Incoming, Result};
use crate::store::Store;
use eframe::egui::{Context, Rect};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Largest image side that is kept as it is.
pub const MAX_IMAGE: u32 = 8192;

/// Whether the app is mainly used with fingers.
pub fn is_touch() -> bool {
    false
}

/// Whether the system is set to avoid animations. Only Windows is asked.
pub fn reduced_motion() -> bool {
    #[cfg(windows)]
    {
        const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SystemParametersInfoW(what: u32, unused: u32, out: *mut i32, flags: u32) -> i32;
        }
        let mut on = 1;
        // SAFETY: this query writes one 32-bit BOOL, which `on` has room for.
        let ok = unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, &mut on, 0) };
        ok != 0 && on == 0
    }
    #[cfg(not(windows))]
    false
}

pub struct Platform {
    data: PathBuf,
    incoming: Vec<Incoming>,
    errors: Vec<String>,
}

impl Platform {
    pub fn new(data: PathBuf) -> Self {
        Self { data, incoming: Vec::new(), errors: Vec::new() }
    }

    // ---- storage ----

    /// The database writes itself to disk.
    pub fn persist(&mut self, _store: &mut Store) -> Result<()> {
        Ok(())
    }

    pub fn attachment(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.data.join(files::ATTACHMENTS).join(name)).ok()
    }

    pub fn write_attachment(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let dir = self.data.join(files::ATTACHMENTS);
        std::fs::create_dir_all(&dir)?;
        Ok(std::fs::write(dir.join(name), bytes)?)
    }

    /// Makes the images in a note available, returning the prefix for their links.
    pub fn image_base(&mut self, _ctx: &Context, _body: &str) -> String {
        let path = self.data.display().to_string();
        let path = if cfg!(windows) { path.replace('\\', "/") } else { path };
        format!("file:///{}/", path.trim_start_matches('/'))
    }

    // ---- files ----

    pub fn pick(&mut self, frame: &eframe::Frame, what: Pick) {
        let dialog = rfd::FileDialog::new().set_parent(frame);
        let picked = match what {
            Pick::Image => dialog
                .set_title("Insert image")
                .add_filter("Images", files::IMAGE_EXTENSIONS)
                .pick_files(),
            Pick::Notes => {
                let extensions = [files::ARCHIVE_EXTENSIONS, files::NOTE_EXTENSIONS].concat();
                dialog
                    .set_title("Import notes")
                    .add_filter("Text, Markdown and exported notes", &extensions)
                    .pick_files()
            }
        };
        for path in picked.unwrap_or_default() {
            self.receive(&path);
        }
    }

    pub fn receive_dropped(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in dropped {
            self.receive(&path);
        }
    }

    pub fn receive(&mut self, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => return self.errors.push(format!("Could not read {name}: {e}")),
        };
        let mut file = Incoming { name, bytes, ..Default::default() };
        if files::has_extension(path, files::NOTE_EXTENSIONS) {
            // Bring along images that were exported next to the note, or one folder up.
            let folder = path.parent().unwrap_or(Path::new("."));
            let text = String::from_utf8_lossy(&file.bytes).replace("](../", "](");
            for name in files::attachment_names(&text) {
                let found = [folder.to_path_buf(), folder.join("..")]
                    .iter()
                    .find_map(|d| std::fs::read(d.join(files::ATTACHMENTS).join(&name)).ok());
                if let Some(bytes) = found {
                    file.attachments.insert(name, bytes);
                }
            }
        }
        self.incoming.push(file);
    }

    /// Files that were picked or dropped since the last call.
    pub fn take_incoming(&mut self) -> Vec<Incoming> {
        std::mem::take(&mut self.incoming)
    }

    /// Errors that happened in the background since the last call.
    pub fn take_error(&mut self) -> Option<String> {
        self.errors.pop()
    }

    /// Asks where to save an exported note. Returns a message once done.
    pub fn save_note(&mut self, frame: &eframe::Frame, files: Files) -> Result<Option<String>> {
        let picked = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Export note")
            .add_filter("Markdown", &["md"])
            .set_file_name(&files[0].0)
            .save_file();
        let Some(path) = picked else { return Ok(None) };
        std::fs::write(&path, &files[0].1)?;
        write_files(path.parent().unwrap_or(Path::new(".")), &files[1..])?;
        Ok(Some(format!("Exported to {}", path.display())))
    }

    /// Asks where to save an archive. Returns a message once done.
    pub fn save_zip(&mut self, frame: &eframe::Frame, name: &str, bytes: &[u8]) -> Result<Option<String>> {
        let picked = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Export all notes")
            .add_filter("HexaNotes archive", &[hexa_ui::NOTES.ext])
            .add_filter("Zip archive", &["zip"])
            .set_file_name(format!("{name}.{}", hexa_ui::NOTES.ext))
            .save_file();
        let Some(path) = picked else { return Ok(None) };
        std::fs::write(&path, bytes)?;
        Ok(Some(format!("Exported to {}", path.display())))
    }

    /// Asks for a folder to put a folder of exported notes in.
    pub fn save_folder(&mut self, frame: &eframe::Frame, files: &Files) -> Result<Option<String>> {
        let picked = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Choose where to put the exported notes")
            .pick_folder();
        let Some(folder) = picked else { return Ok(None) };
        let root = folder.join(files::export_name());
        std::fs::create_dir(&root)?;
        write_files(&root, files)?;
        Ok(Some(format!("Exported to {}", root.display())))
    }

    pub fn open_data_folder(&self) -> Result<()> {
        let opener = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener).arg(&self.data).spawn()?;
        Ok(())
    }

    // ---- text input: only the web needs a separate editor ----

    pub fn editor_show(&mut self, _ctx: &Context, _rect: Rect, _note: i64, _text: &str, _size: f32) -> bool {
        false
    }

    pub fn editor_end_frame(&mut self) {}

    pub fn editor_pull(&mut self, _note: i64, _text: &mut String) -> bool {
        false
    }

    pub fn editor_selection(&self, _note: i64, _text: &str) -> Option<Range<usize>> {
        None
    }

    pub fn editor_select(&mut self, _text: &str, _sel: Range<usize>) {}

    pub fn editor_focus(&mut self) {}
}

/// Writes files below a folder, leaving any that already exist alone.
fn write_files(root: &Path, files: &[(String, Vec<u8>)]) -> Result<()> {
    for (name, bytes) in files {
        let path = root.join(name);
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap_or(root))?;
            std::fs::write(path, bytes)?;
        }
    }
    Ok(())
}
