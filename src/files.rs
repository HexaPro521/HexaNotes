//! Import, export, attachments and backups.

use crate::platform::{self, Platform};
use crate::store::{Note, Sort, Store, View, clean_tag};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::io::{Cursor, Read, Write};
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::{fs, path::PathBuf};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub const ATTACHMENTS: &str = "attachments";
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];
pub const NOTE_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];

/// All notes in one file: a zip of Markdown files and their images, under the app's own file type.
pub const ARCHIVE_EXTENSIONS: &[&str] = &[hexa_ui::NOTES.ext, "zip"];

/// Stops a malicious archive from filling the memory.
const MAX_UNZIPPED: u64 = 500 << 20;
#[cfg(not(target_arch = "wasm32"))]
const BACKUPS_KEPT: usize = 7;

pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Makes a string safe to use as a Windows file name (without extension).
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '-' } else { c })
        .take(100)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    if cleaned.is_empty() {
        return "Untitled".into();
    }
    let stem = cleaned.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    let reserved =
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT");
    if reserved { format!("_{cleaned}") } else { cleaned.to_owned() }
}

/// Serialises a note as Markdown, with its title as the first heading.
pub fn to_markdown(note: &Note) -> String {
    let mut out = String::new();
    if !note.tags.is_empty() {
        out += &format!("---\ntags: [{}]\n---\n", note.tags.join(", "));
    }
    if !note.title.is_empty() {
        out += &format!("# {}\n\n", note.title);
    }
    out + &note.body
}

/// The reverse of [`to_markdown`]: returns title, body and tags.
pub fn from_markdown(text: &str, fallback_title: &str) -> (String, String, Vec<String>) {
    let mut rest = text;
    let mut tags = Vec::new();
    // Only consume front matter we fully understand; otherwise leave it in the note.
    if let Some(after) = text.strip_prefix("---\ntags: [")
        && let Some((list, tail)) = after.split_once("]\n---\n")
        && !list.contains('\n')
    {
        tags = list.split(',').filter_map(clean_tag).collect();
        rest = tail;
    }
    if let Some(after) = rest.trim_start_matches('\n').strip_prefix("# ") {
        let (title, body) = after.split_once('\n').unwrap_or((after, ""));
        if !title.trim().is_empty() {
            let body = body.strip_prefix('\n').unwrap_or(body);
            return (title.trim().to_owned(), body.to_owned(), tags);
        }
    }
    (fallback_title.to_owned(), rest.to_owned(), tags)
}

fn decode(bytes: &[u8]) -> Result<String> {
    let utf16 = |to_u16: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| to_u16([c[0], c[1]])).collect();
        String::from_utf16(&units)
    };
    let text = match bytes {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes)?,
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes)?,
        [0xEF, 0xBB, 0xBF, rest @ ..] => std::str::from_utf8(rest)?.to_owned(),
        _ => std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text")?.to_owned(),
    };
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// A file the user picked or dropped.
#[derive(Default)]
pub struct Incoming {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Images found next to a note, by file name.
    pub attachments: HashMap<String, Vec<u8>>,
}

#[derive(Default)]
pub struct Imported {
    pub ids: Vec<i64>,
    pub failed: Vec<String>,
}

/// Imports a note, or every note in a `.hexanotes` file or `.zip`.
pub fn import(
    store: &Store,
    platform: &mut Platform,
    file: &Incoming,
    notebook: Option<i64>,
) -> Imported {
    let mut done = Imported::default();
    let mut one = |name: &str, result: Result<i64>| match result {
        Ok(id) => done.ids.push(id),
        Err(e) => done.failed.push(format!("{name} ({e})")),
    };
    if has_extension(Path::new(&file.name), ARCHIVE_EXTENSIONS) {
        match unzip(&file.bytes) {
            Ok((notes, attachments)) => {
                if notes.is_empty() {
                    one(&file.name, Err("it contains no notes".into()));
                }
                for (folder, name, bytes) in notes {
                    let result = match folder {
                        Some(folder) => store.notebook_named(&folder).map(Some),
                        None => Ok(notebook),
                    };
                    let result = result.map_err(Into::into);
                    one(&name, result.and_then(|nb| {
                        import_note(store, platform, &name, &bytes, &attachments, nb)
                    }));
                }
            }
            Err(e) => one(&file.name, Err(e)),
        }
    } else {
        let result =
            import_note(store, platform, &file.name, &file.bytes, &file.attachments, notebook);
        one(&file.name, result);
    }
    done
}

fn import_note(
    store: &Store,
    platform: &mut Platform,
    name: &str,
    bytes: &[u8],
    attachments: &HashMap<String, Vec<u8>>,
    notebook: Option<i64>,
) -> Result<i64> {
    let stem = Path::new(name).file_stem().unwrap_or_default().to_string_lossy();
    let (title, body, tags) = from_markdown(&decode(bytes)?, &stem);
    let mut body = body.replace("](../attachments/", "](attachments/");
    for name in attachment_names(&body) {
        if let Some(bytes) = attachments.get(&name) {
            let link = store_attachment(platform, &name, bytes)?;
            body = body.replace(&format!("](attachments/{name})"), &format!("]({link})"));
        }
    }
    let id = store.create_note(notebook, &title, &body)?;
    for tag in tags {
        store.add_tag(id, &tag)?;
    }
    Ok(id)
}

type Unzipped = (Vec<(Option<String>, String, Vec<u8>)>, HashMap<String, Vec<u8>>);

/// Reads the notes (with the folder each was in) and attachments from an archive.
fn unzip(bytes: &[u8]) -> Result<Unzipped> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let (mut notes, mut attachments) = (Vec::new(), HashMap::new());
    let mut total = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let path = entry.name()?.replace('\\', "/");
        let parts: Vec<&str> = path.split('/').collect();
        let (Some(&name), false) = (parts.last(), entry.is_dir()) else { continue };
        let folder = parts.len().checked_sub(2).map(|i| parts[i]);
        let is_note = has_extension(Path::new(name), NOTE_EXTENSIONS);
        if !is_note && folder != Some(ATTACHMENTS) {
            continue;
        }
        let mut content = Vec::new();
        entry.take(MAX_UNZIPPED + 1 - total).read_to_end(&mut content)?;
        total += content.len() as u64;
        if total > MAX_UNZIPPED {
            return Err("it is too large".into());
        }
        if folder == Some(ATTACHMENTS) {
            attachments.insert(name.to_owned(), content);
        } else {
            notes.push((parts.len(), folder.map(str::to_owned), name.to_owned(), content));
        }
    }
    // Zipping an exported folder puts everything inside one more folder. That one
    // isn't a notebook.
    let wrapped = notes.iter().any(|(depth, ..)| *depth > 2);
    let notes = notes
        .into_iter()
        .map(|(depth, folder, name, content)| {
            let is_root = wrapped && depth == 2;
            (folder.filter(|_| !is_root), name, content)
        })
        .collect();
    Ok((notes, attachments))
}

/// Prepares an image for display: upright, and small enough for the graphics card.
fn fit_image(bytes: &[u8], max: u32) -> Result<Option<Vec<u8>>> {
    use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation()?;
    let (w, h) = decoder.dimensions();
    if orientation == Orientation::NoTransforms && w.max(h) <= max {
        return Ok(None);
    }
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if w.max(h) > max {
        image = image.resize(max, max, image::imageops::FilterType::Triangle);
    }
    let mut out = Cursor::new(Vec::new());
    if image.color().has_alpha() {
        image.write_to(&mut out, image::ImageFormat::Png)?;
    } else {
        image.write_to(&mut out, image::ImageFormat::Jpeg)?;
    }
    Ok(Some(out.into_inner()))
}

/// Adds an image and returns the link to use for it.
pub fn add_image(platform: &mut Platform, name: &str, bytes: &[u8]) -> Result<String> {
    let fitted = fit_image(bytes, platform::MAX_IMAGE).map_err(|e| format!("{name}: {e}"))?;
    store_attachment(platform, name, fitted.as_deref().unwrap_or(bytes))
}

/// Stores a file with the attachments and returns the link to use for it.
pub fn store_attachment(platform: &mut Platform, name: &str, bytes: &[u8]) -> Result<String> {
    let path = Path::new(name);
    // Keep names plain, so they need no escaping inside Markdown links.
    let stem: String = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(60)
        .collect();
    let ext: String = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    for n in 0.. {
        let name = if n == 0 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
        match platform.attachment(&name) {
            // The same image again, for example when importing twice.
            Some(existing) if existing == bytes => {}
            Some(_) => continue,
            None => platform.write_attachment(&name, bytes)?,
        }
        return Ok(format!("{ATTACHMENTS}/{name}"));
    }
    unreachable!()
}

/// File names of the attachments a note links to.
pub fn attachment_names(body: &str) -> Vec<String> {
    body.split("](attachments/")
        .skip(1)
        .filter_map(|s| s.split_once(')'))
        .map(|(name, _)| name.to_owned())
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':', '\n']) && n != "..")
        .collect()
}

/// Files to be written somewhere, by relative path.
pub type Files = Vec<(String, Vec<u8>)>;

fn collect_attachments(body: &str, platform: &Platform, files: &mut Files) {
    for name in attachment_names(body) {
        let path = format!("{ATTACHMENTS}/{name}");
        if !files.iter().any(|(p, _)| *p == path)
            && let Some(bytes) = platform.attachment(&name)
        {
            files.push((path, bytes));
        }
    }
}

/// A note as a Markdown file, followed by its attachments.
pub fn export_note(note: &Note, platform: &Platform) -> Files {
    let name = format!("{}.md", safe_name(&note.title));
    let mut files = vec![(name, to_markdown(note).into_bytes())];
    collect_attachments(&note.body, platform, &mut files);
    files
}

/// Every note outside the trash, in one folder per notebook, and how many there are.
pub fn export_all(store: &Store, platform: &Platform) -> Result<(Files, usize)> {
    let mut files = Files::new();
    let mut used = HashSet::new();
    let list = store.list(&View::All, "", Sort::Created)?;
    for item in &list {
        let Some(mut note) = store.note(item.id)? else { continue };
        collect_attachments(&note.body, platform, &mut files);
        let mut folder = String::new();
        if let Some(name) = &item.notebook {
            folder = safe_name(name);
            // Keep this apart from the folder that holds the images.
            if folder.eq_ignore_ascii_case(ATTACHMENTS) {
                folder.insert(0, '_');
            }
            folder.push('/');
            note.body = note.body.replace("](attachments/", "](../attachments/");
        }
        let base = safe_name(&note.title);
        let path = (1..)
            .map(|n| match n {
                1 => format!("{folder}{base}.md"),
                n => format!("{folder}{base} ({n}).md"),
            })
            .find(|p| used.insert(p.to_lowercase()))
            .expect("unbounded range");
        files.push((path, to_markdown(&note).into_bytes()));
    }
    Ok((files, list.len()))
}

pub fn export_name() -> String {
    chrono::Local::now().format("HexaNotes export %Y-%m-%d %H%M%S").to_string()
}

pub fn zip(files: &Files) -> Result<Vec<u8>> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        out.start_file(path.as_str(), zip::write::SimpleFileOptions::default())?;
        out.write_all(bytes)?;
    }
    Ok(out.finish()?.into_inner())
}

/// Keeps one backup per day of use, for the last few days.
#[cfg(not(target_arch = "wasm32"))]
pub fn daily_backup(store: &Store, data: &Path) -> Result<()> {
    let dir = data.join("backups");
    let today = dir.join(format!("notes-{}.db", chrono::Local::now().format("%Y-%m-%d")));
    if today.exists() {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    // Write under a temporary name, so an interrupted backup never looks complete.
    let partial = dir.join("partial.tmp");
    if partial.exists() {
        fs::remove_file(&partial)?;
    }
    store.backup_to(&partial)?;
    fs::rename(&partial, &today)?;
    let mut old: Vec<PathBuf> = fs::read_dir(&dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("notes-") && name.ends_with(".db")
        })
        .collect();
    old.sort();
    for path in old.iter().rev().skip(BACKUPS_KEPT) {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hexanotes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_are_safe_on_windows() {
        assert_eq!(safe_name("a/b: c?"), "a-b- c-");
        assert_eq!(safe_name("con"), "_con");
        assert_eq!(safe_name("COM1.txt"), "_COM1.txt");
        assert_eq!(safe_name("end. . "), "end");
        assert_eq!(safe_name(" "), "Untitled");
    }

    #[test]
    fn unknown_front_matter_is_kept() {
        let text = "---\ntags: [a]\nauthor: x\n---\nhi";
        assert_eq!(from_markdown(text, "f"), ("f".into(), text.into(), vec![]));
    }

    #[test]
    fn decodes_common_encodings() {
        assert_eq!(decode(b"\xEF\xBB\xBFa\r\nb").unwrap(), "a\nb");
        assert_eq!(decode(b"\xFF\xFEa\0\xE9\0").unwrap(), "aé");
        assert!(decode(b"\xE9").is_err());
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn export_then_import_round_trips() {
        let dirs = [temp_dir("data"), temp_dir("data2")];
        let mut here = Platform::new(dirs[0].clone());
        let mut there = Platform::new(dirs[1].clone());
        let picture = png(4, 4);
        let link = add_image(&mut here, "my pic.PNG", &picture).unwrap();
        assert_eq!(link, "attachments/my-pic.png");
        assert_eq!(add_image(&mut here, "my pic.PNG", &picture).unwrap(), link);
        assert_eq!(add_image(&mut here, "my-pic.png", &png(5, 5)).unwrap(), "attachments/my-pic-1.png");

        let s = Store::in_memory();
        let nb = s.create_notebook("Work").unwrap();
        let body = format!("text é\n![p]({link})\n");
        for _ in 0..2 {
            let id = s.create_note(Some(nb), "Same", &body).unwrap();
            s.add_tag(id, "x y").unwrap();
        }
        s.create_note(None, "Loose", "no notebook").unwrap();
        let (files, count) = export_all(&s, &here).unwrap();
        assert_eq!(count, 3);
        assert!(files.iter().any(|(p, _)| p == "Work/Same (2).md"));

        // Both our own archive and a zipped copy of an exported folder work.
        let wrapped = files.iter().map(|(p, b)| (format!("Export/{p}"), b.clone())).collect();
        for (name, files) in [("x.hexanotes", files), ("x.zip", wrapped)] {
            let s2 = Store::in_memory();
            let file =
                Incoming { name: name.into(), bytes: zip(&files).unwrap(), ..Default::default() };
            let done = import(&s2, &mut there, &file, None);
            assert!(done.failed.is_empty(), "{:?}", done.failed);
            assert_eq!(done.ids.len(), 3);
            let list = s2.list(&View::All, "", Sort::Title).unwrap();
            let shown: Vec<_> =
                list.iter().map(|n| (n.title.as_str(), n.notebook.as_deref())).collect();
            assert_eq!(shown, [("Loose", None), ("Same", Some("Work")), ("Same", Some("Work"))]);
            let note = s2.note(list[1].id).unwrap().unwrap();
            assert_eq!((note.body, note.tags), (body.clone(), vec!["x y".to_owned()]));
            assert_eq!(there.attachment("my-pic.png").unwrap(), picture);
        }
        for d in dirs {
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn bad_files_are_reported() {
        let dir = temp_dir("bad");
        let mut platform = Platform::new(dir.clone());
        let s = Store::in_memory();
        for (name, bytes) in [("a.zip", &b"nope"[..]), ("a.txt", &b"\xE9"[..])] {
            let file = Incoming { name: name.into(), bytes: bytes.into(), ..Default::default() };
            let done = import(&s, &mut platform, &file, None);
            assert!(done.ids.is_empty() && done.failed.len() == 1);
        }
        assert!(add_image(&mut platform, "a.png", b"nope").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn large_images_are_shrunk() {
        assert!(fit_image(&png(100, 50), 100).unwrap().is_none());
        let small = fit_image(&png(100, 50), 40).unwrap().unwrap();
        let image = image::load_from_memory(&small).unwrap();
        assert_eq!((image.width(), image.height()), (40, 20));
    }

    #[test]
    fn backups_are_pruned_and_readable() {
        let data = temp_dir("backup");
        let dir = data.join("backups");
        fs::create_dir_all(&dir).unwrap();
        for d in 1..=9 {
            fs::write(dir.join(format!("notes-2020-01-0{d}.db")), "").unwrap();
        }
        let s = Store::in_memory();
        s.create_note(None, "kept", "").unwrap();
        daily_backup(&s, &data).unwrap();
        let mut names: Vec<_> =
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        names.sort();
        assert_eq!(names.len(), BACKUPS_KEPT);
        let copy = Store::open(names.last().unwrap()).unwrap();
        assert_eq!(copy.sidebar().unwrap().all, 1);
        drop(copy);
        fs::remove_dir_all(data).unwrap();
    }
}
