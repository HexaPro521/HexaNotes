//! SQLite-backed storage for notes, notebooks, tags and settings.

use rusqlite::{Connection, OptionalExtension, Result, Row, ToSql, params, params_from_iter};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE notebooks (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE
);
CREATE TABLE notes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    notebook_id INTEGER REFERENCES notebooks(id) ON DELETE SET NULL,
    title       TEXT NOT NULL DEFAULT '',
    body        TEXT NOT NULL DEFAULT '',
    pinned      INTEGER NOT NULL DEFAULT 0,
    trashed     INTEGER NOT NULL DEFAULT 0,
    created     INTEGER NOT NULL,
    updated     INTEGER NOT NULL
);
CREATE INDEX notes_notebook ON notes(notebook_id);
CREATE TABLE note_tags (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    tag     TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (note_id, tag)
) WITHOUT ROWID;
CREATE INDEX note_tags_tag ON note_tags(tag);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE VIRTUAL TABLE notes_fts USING fts5(
    title, body, content='notes', content_rowid='id',
    tokenize='unicode61 remove_diacritics 2', prefix='2 3'
);
CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;
CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, body)
    VALUES ('delete', old.id, old.title, old.body);
END;
CREATE TRIGGER notes_au AFTER UPDATE OF title, body ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, body)
    VALUES ('delete', old.id, old.title, old.body);
    INSERT INTO notes_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;
";

/// A text replaced in many notes: title and text of each, before and after.
#[derive(Clone, Debug, Default)]
pub struct Replaced {
    pub places: usize,
    pub notes: Vec<Change>,
}
#[derive(Clone, Debug)]
pub struct Change {
    id: i64,
    pub before: (String, String),
    after: (String, String),
    updated: i64,
}

/// The open tasks of a note.
#[derive(Clone, Debug, PartialEq)]
pub struct Tasks {
    pub id: i64,
    pub title: String,
    /// Where the sign between the brackets is, what the task says, and whether it was ticked here.
    pub tasks: Vec<(usize, String, bool)>,
}

/// Where the open tasks of a text are, and what they say. Examples in code are left out.
fn open_tasks(body: &str) -> Vec<(usize, String, bool)> {
    let (mut out, mut at, mut code) = (vec![], 0, None);
    for line in body.split_inclusive('\n') {
        let t = line.trim_start();
        match code {
            Some(f) if t.starts_with(f) => code = None,
            Some(_) => {}
            None => {
                if let Some(f) = ["```", "~~~"].into_iter().find(|f| t.starts_with(f)) {
                    code = Some(f);
                } else {
                    let (ws, marker, text) = crate::edit::split_marker(line);
                    if marker.len() == 6 && marker.ends_with("[ ] ") && !text.trim().is_empty() {
                        out.push((at + ws.len() + 3, plain_snippet(text), false));
                    }
                }
            }
        }
        at += line.len();
    }
    out
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub enum View {
    All,
    Pinned,
    Notebook(i64),
    Tag(String),
    Trash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Updated,
    Created,
    Title,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub id: i64,
    pub title: String,
    pub snippet: String,
    pub updated: i64,
    pub pinned: bool,
    pub notebook: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: i64,
    pub notebook_id: Option<i64>,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub trashed: bool,
    pub created: i64,
    pub updated: i64,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Notebook {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

#[derive(Default)]
pub struct Sidebar {
    pub all: i64,
    pub pinned: i64,
    pub trash: i64,
    pub notebooks: Vec<Notebook>,
    /// As a tree: `work` before `work/plans`. Notes with a tag inside another one count for both.
    pub tags: Vec<(String, i64)>,
}

pub struct Store {
    conn: Connection,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Turns what the user typed into an FTS5 query where every word must match,
/// as a prefix. Returns `None` when there is nothing searchable in it.
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// Trims a tag, drops leading `#`s and commas, and collapses whitespace. `/` puts a tag inside another one.
pub fn clean_tag(raw: &str) -> Option<String> {
    let tag = raw.trim().trim_start_matches('#').replace([',', '[', ']'], " ");
    let parts = tag.split('/').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "));
    let tag = parts.filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
    (!tag.is_empty()).then_some(tag)
}

/// Whether a tag is another one or lies inside it.
pub fn tag_within(tag: &str, outer: &str) -> bool {
    tag.get(..outer.len()).is_some_and(|t| t.eq_ignore_ascii_case(outer)) && matches!(tag.as_bytes().get(outer.len()), None | Some(b'/'))
}
/// The same for the database.
const WITHIN: &str = "(tag = ?1 OR substr(tag, 1, length(?1) + 1) = ?1 || '/' COLLATE NOCASE)";

/// All tags as a tree, with those that only hold others, and how many notes each has.
fn tag_tree(all: Vec<(i64, String)>) -> Vec<(String, i64)> {
    use std::collections::{BTreeMap, HashSet};
    let mut tree: BTreeMap<Vec<String>, (String, HashSet<i64>)> = BTreeMap::new();
    for (note, tag) in all {
        let ends = tag.match_indices('/').map(|(i, _)| i).chain([tag.len()]);
        for path in ends.map(|i| &tag[..i]) {
            let key = path.split('/').map(str::to_ascii_lowercase).collect();
            tree.entry(key).or_insert_with(|| (path.to_owned(), HashSet::new())).1.insert(note);
        }
    }
    tree.into_values().map(|(tag, notes)| (tag, notes.len() as i64)).collect()
}

impl Store {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    /// Opens a database that lives in memory, starting from a saved copy if there is one.
    #[cfg(target_arch = "wasm32")]
    pub fn from_bytes(saved: Option<&[u8]>) -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        if let Some(bytes) = saved {
            conn.deserialize_read_exact("main", bytes, bytes.len(), false)?;
        }
        Self::init(conn)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        Ok(self.conn.serialize("main")?.to_vec())
    }

    /// Grows with every change made to the database.
    #[cfg(target_arch = "wasm32")]
    pub fn changes(&self) -> u64 {
        self.conn.total_changes()
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "this database was created by a newer version of HexaNotes".into(),
            ));
        }
        if version == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    /// Writes a consistent copy of the whole database to `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn backup_to(&self, path: &Path) -> Result<()> {
        self.conn.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    // ---- notes ----

    pub fn create_note(&self, notebook: Option<i64>, title: &str, body: &str) -> Result<i64> {
        let now = now_ms();
        self.conn.execute(
            "INSERT INTO notes (notebook_id, title, body, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            params![notebook, title, body, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn note(&self, id: i64) -> Result<Option<Note>> {
        let note = self
            .conn
            .query_row(
                "SELECT id, notebook_id, title, body, pinned, trashed, created, updated
                 FROM notes WHERE id = ?1",
                [id],
                |r| {
                    Ok(Note {
                        id: r.get(0)?,
                        notebook_id: r.get(1)?,
                        title: r.get(2)?,
                        body: r.get(3)?,
                        pinned: r.get(4)?,
                        trashed: r.get(5)?,
                        created: r.get(6)?,
                        updated: r.get(7)?,
                        tags: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut note) = note else { return Ok(None) };
        let mut stmt =
            self.conn.prepare_cached("SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY tag")?;
        note.tags = stmt.query_map([id], |r| r.get(0))?.collect::<Result<_>>()?;
        Ok(Some(note))
    }

    /// Saves title and body, returning the new modification time.
    pub fn save_note(&self, id: i64, title: &str, body: &str) -> Result<i64> {
        let now = now_ms();
        let changed = self.conn.execute(
            "UPDATE notes SET title = ?2, body = ?3, updated = ?4 WHERE id = ?1",
            params![id, title, body, now],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(now)
    }

    pub fn set_pinned(&self, id: i64, pinned: bool) -> Result<()> {
        self.conn.execute("UPDATE notes SET pinned = ?2 WHERE id = ?1", params![id, pinned])?;
        Ok(())
    }

    pub fn set_trashed(&self, id: i64, trashed: bool) -> Result<()> {
        self.conn.execute("UPDATE notes SET trashed = ?2 WHERE id = ?1", params![id, trashed])?;
        Ok(())
    }

    pub fn move_note(&self, id: i64, notebook: Option<i64>) -> Result<()> {
        self.conn
            .execute("UPDATE notes SET notebook_id = ?2 WHERE id = ?1", params![id, notebook])?;
        Ok(())
    }

    pub fn delete_note(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn empty_trash(&self) -> Result<usize> {
        self.conn.execute("DELETE FROM notes WHERE trashed = 1", [])
    }

    pub fn add_tag(&self, id: i64, tag: &str) -> Result<()> {
        // Reuse the spelling of an existing tag, so "Work" and "work" stay one tag.
        let existing: Option<String> = self
            .conn
            .query_row("SELECT tag FROM note_tags WHERE tag = ?1 LIMIT 1", [tag], |r| r.get(0))
            .optional()?;
        self.conn.execute(
            "INSERT OR IGNORE INTO note_tags (note_id, tag) VALUES (?1, ?2)",
            params![id, existing.as_deref().unwrap_or(tag)],
        )?;
        Ok(())
    }

    pub fn remove_tag(&self, id: i64, tag: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM note_tags WHERE note_id = ?1 AND tag = ?2", params![id, tag])?;
        Ok(())
    }

    /// Renames a tag in all notes, also in the Trash, along with the tags inside it. If the new name is a tag
    /// already, the two become one.
    pub fn rename_tag(&self, old: &str, new: &str) -> Result<()> {
        let all = self.conn.unchecked_transaction()?;
        let mut tags: Vec<String> = all.prepare(&format!("SELECT DISTINCT tag FROM note_tags WHERE {WITHIN}"))?.query_map([old], |r| r.get(0))?.collect::<Result<_>>()?;
        // None may land on one that is still to be renamed.
        tags.sort_by_key(String::len);
        if new.len() > old.len() {
            tags.reverse();
        }
        for tag in tags {
            Self::rename_one(&all, &tag, &format!("{new}{}", &tag[old.len()..]))?;
        }
        all.commit()
    }
    fn rename_one(all: &Connection, old: &str, new: &str) -> Result<()> {
        if old.eq_ignore_ascii_case(new) {
            all.execute("UPDATE note_tags SET tag = ?2 WHERE tag = ?1", params![old, new])?;
        } else {
            let known: Option<String> = all.query_row("SELECT tag FROM note_tags WHERE tag = ?1 LIMIT 1", [new], |r| r.get(0)).optional()?;
            all.execute("UPDATE OR IGNORE note_tags SET tag = ?2 WHERE tag = ?1", params![old, known.as_deref().unwrap_or(new)])?;
            // Notes that had both.
            all.execute("DELETE FROM note_tags WHERE tag = ?1", [old])?;
        }
        Ok(())
    }

    /// Takes a tag and those inside it off all notes. The notes stay.
    pub fn drop_tag(&self, tag: &str) -> Result<()> {
        self.conn.execute(&format!("DELETE FROM note_tags WHERE {WITHIN}"), [tag])?;
        Ok(())
    }

    /// Open tasks of all notes, those of the newest note first.
    pub fn tasks(&self) -> Result<Vec<Tasks>> {
        let mut stmt = self.conn.prepare("SELECT id, title, body FROM notes WHERE trashed = 0 AND body LIKE '%[ ] %' ORDER BY updated DESC")?;
        let all = stmt.query_map([], |r| Ok(Tasks { id: r.get(0)?, title: r.get(1)?, tasks: open_tasks(&r.get::<_, String>(2)?) }))?;
        all.filter(|t| t.as_ref().map_or(true, |t| !t.tasks.is_empty())).collect()
    }

    /// Ticks a task, or takes that back. False if the note was changed in between.
    pub fn tick(&self, id: i64, at: usize, on: bool) -> Result<bool> {
        let body: Option<String> = self.conn.query_row("SELECT body FROM notes WHERE id = ?1 AND trashed = 0", [id], |r| r.get(0)).optional()?;
        let Some(mut body) = body else { return Ok(false) };
        let (from, to) = if on { ("[ ] ", "x") } else { ("[x] ", " ") };
        if at == 0 || body.get(at - 1..at + 3) != Some(from) {
            return Ok(false);
        }
        body.replace_range(at..at + 1, to);
        self.conn.execute("UPDATE notes SET body = ?2, updated = ?3 WHERE id = ?1", params![id, body, now_ms()])?;
        Ok(true)
    }

    /// What replacing a text everywhere would change. The Trash is left out.
    pub fn plan_replace(&self, find: &str, with: &str, exact: bool) -> Result<Replaced> {
        let mut out = Replaced::default();
        if find.is_empty() {
            return Ok(out);
        }
        let mut stmt = self.conn.prepare("SELECT id, title, body, updated FROM notes WHERE trashed = 0")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (title, body): (String, String) = (r.get(1)?, r.get(2)?);
            let (t, n) = crate::edit::replace_all(&title, find, with, exact);
            let (b, m) = crate::edit::replace_all(&body, find, with, exact);
            if n + m > 0 {
                out.places += n + m;
                out.notes.push(Change { id: r.get(0)?, before: (title, body), after: (t.replace(['\n', '\r'], " "), b), updated: r.get(3)? });
            }
        }
        Ok(out)
    }

    /// Carries a plan out, or takes it back. Notes that were changed in between are left alone. Returns how many were changed.
    pub fn replace(&self, plan: &Replaced, back: bool) -> Result<usize> {
        let all = self.conn.unchecked_transaction()?;
        let mut done = 0;
        for c in &plan.notes {
            let (from, to, at) = if back { (&c.after, &c.before, c.updated) } else { (&c.before, &c.after, now_ms()) };
            done += all.execute("UPDATE notes SET title = ?2, body = ?3, updated = ?4 WHERE id = ?1 AND title = ?5 AND body = ?6", params![c.id, to.0, to.1, at, from.0, from.1])?;
        }
        all.commit()?;
        Ok(done)
    }

    pub fn list(&self, view: &View, search: &str, sort: Sort) -> Result<Vec<Summary>> {
        let query = fts_query(search);
        if query.is_none() && !search.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<Box<dyn ToSql>> = Vec::new();
        let mut sql = String::from("SELECT n.id, n.title, ");
        sql += if query.is_some() {
            "snippet(notes_fts, 1, '', '', '…', 16)"
        } else {
            "substr(n.body, 1, 240)"
        };
        sql += ", n.updated, n.pinned, b.name
                FROM notes n LEFT JOIN notebooks b ON b.id = n.notebook_id";
        if query.is_some() {
            sql += " JOIN notes_fts ON notes_fts.rowid = n.id";
        }
        sql += if *view == View::Trash { " WHERE n.trashed = 1" } else { " WHERE n.trashed = 0" };
        match view {
            View::All | View::Trash => {}
            View::Pinned => sql += " AND n.pinned = 1",
            View::Notebook(id) => {
                sql += " AND n.notebook_id = ?";
                args.push(Box::new(*id));
            }
            View::Tag(tag) => {
                sql += " AND n.id IN (SELECT note_id FROM note_tags WHERE tag = ? OR substr(tag, 1, length(?) + 1) = ? || '/' COLLATE NOCASE)";
                (0..3).for_each(|_| args.push(Box::new(tag.clone())));
            }
        }
        if let Some(q) = query {
            sql += " AND notes_fts MATCH ? ORDER BY bm25(notes_fts, 10.0, 1.0)";
            args.push(Box::new(q));
        } else {
            sql += match sort {
                Sort::Updated => " ORDER BY n.pinned DESC, n.updated DESC, n.id DESC",
                Sort::Created => " ORDER BY n.pinned DESC, n.created DESC, n.id DESC",
                Sort::Title => " ORDER BY n.pinned DESC, n.title COLLATE NOCASE, n.id",
            };
        }
        let mut stmt = self.conn.prepare_cached(&sql)?;
        stmt.query_map(params_from_iter(args), summary)?.collect()
    }

    /// Notes whose title contains `needle`, most recently edited first.
    pub fn find_titles(&self, needle: &str, limit: usize) -> Result<Vec<(i64, String)>> {
        let escaped = needle.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, title FROM notes WHERE trashed = 0 AND title LIKE ?1 ESCAPE '\\'
             ORDER BY updated DESC LIMIT ?2",
        )?;
        stmt.query_map(params![format!("%{escaped}%"), limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect()
    }

    pub fn id_by_title(&self, title: &str) -> Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT id FROM notes WHERE trashed = 0 AND title = ?1 COLLATE NOCASE
                 ORDER BY updated DESC LIMIT 1",
                [title.trim()],
                |r| r.get(0),
            )
            .optional()
    }

    /// The notes that link to this title, most recently edited first.
    pub fn linking_to(&self, title: &str) -> Result<Vec<(i64, String)>> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(vec![]);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, title, body FROM notes WHERE trashed = 0 AND instr(body, '[[') > 0 ORDER BY updated DESC",
        )?;
        let all = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)))?;
        let mut found = vec![];
        for note in all {
            let (id, name, body) = note?;
            let links = crate::markdown::resolve_wiki_links(&body).links;
            // The same comparison as `id_by_title`.
            if links.iter().any(|(_, t)| t.eq_ignore_ascii_case(title)) {
                found.push((id, name));
            }
        }
        Ok(found)
    }

    // ---- notebooks and sidebar ----

    pub fn create_notebook(&self, name: &str) -> Result<i64> {
        self.conn.execute("INSERT INTO notebooks (name) VALUES (?1)", [name])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Finds a notebook by name, creating it if needed.
    pub fn notebook_named(&self, name: &str) -> Result<i64> {
        let found = self
            .conn
            .query_row("SELECT id FROM notebooks WHERE name = ?1", [name], |r| r.get(0))
            .optional()?;
        found.map_or_else(|| self.create_notebook(name), Ok)
    }

    pub fn rename_notebook(&self, id: i64, name: &str) -> Result<()> {
        self.conn.execute("UPDATE notebooks SET name = ?2 WHERE id = ?1", params![id, name])?;
        Ok(())
    }

    /// Deletes a notebook. Its notes are kept, without a notebook.
    pub fn delete_notebook(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM notebooks WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn sidebar(&self) -> Result<Sidebar> {
        let (all, pinned, trash) = self.conn.query_row(
            "SELECT count(*) FILTER (WHERE trashed = 0),
                    count(*) FILTER (WHERE trashed = 0 AND pinned = 1),
                    count(*) FILTER (WHERE trashed = 1) FROM notes",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT b.id, b.name, count(n.id) FROM notebooks b
             LEFT JOIN notes n ON n.notebook_id = b.id AND n.trashed = 0
             GROUP BY b.id ORDER BY b.name",
        )?;
        let notebooks = stmt
            .query_map([], |r| Ok(Notebook { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))?
            .collect::<Result<_>>()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.note_id, t.tag FROM note_tags t JOIN notes n ON n.id = t.note_id
             WHERE n.trashed = 0 ORDER BY t.tag",
        )?;
        let tags = tag_tree(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_>>()?);
        Ok(Sidebar { all, pinned, trash, notebooks, tags })
    }

    // ---- settings ----

    pub fn setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }
}

/// Puts a snippet on one line, without the most distracting Markdown syntax.
fn plain_snippet(text: &str) -> String {
    let text = ["**", "~~", "`", "[[", "]]", "- [ ] ", "- [x] "]
        .iter()
        .fold(text.to_owned(), |text, mark| text.replace(mark, ""));
    text.split_whitespace()
        .filter(|word| *word != ">" && !word.bytes().all(|b| b == b'#'))
        .collect::<Vec<_>>()
        .join(" ")
}

fn summary(r: &Row) -> Result<Summary> {
    let snippet: String = r.get(2)?;
    Ok(Summary {
        id: r.get(0)?,
        title: r.get(1)?,
        snippet: plain_snippet(&snippet),
        updated: r.get(3)?,
        pinned: r.get(4)?,
        notebook: r.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_inside_tags() {
        assert_eq!(clean_tag(" #work / big  plans//x/ ").as_deref(), Some("work/big plans/x"));
        assert!(clean_tag("/ /").is_none());
        assert!(tag_within("Work/a", "work") && tag_within("work", "work") && !tag_within("workshop", "work") && !tag_within("wor", "work") && !tag_within("é", "a"));
        let s = Store::in_memory();
        let ids: Vec<i64> = ["work", "Work/plans", "work/plans/2027", "workshop", "home"].iter().map(|t| {
            let id = s.create_note(None, t, "").unwrap();
            s.add_tag(id, t).unwrap();
            id
        }).collect();
        s.add_tag(ids[2], "work/plans").unwrap();
        let tags = |s: &Store| s.sidebar().unwrap().tags.iter().map(|t| format!("{} {}", t.0.to_lowercase(), t.1)).collect::<Vec<_>>().join(", ");
        assert_eq!(tags(&s), "home 1, work 3, work/plans 2, work/plans/2027 1, workshop 1");
        let count = |tag: &str| s.list(&View::Tag(tag.into()), "", Sort::Title).unwrap().len();
        assert_eq!((count("WORK"), count("work/plans"), count("work/plans/2027"), count("w_rk"), count("%")), (3, 2, 1, 0, 0));
        // What is inside moves along, also deeper into the same tag and out again.
        s.rename_tag("work", "work/plans").unwrap();
        assert_eq!(tags(&s), "home 1, work 3, work/plans 3, work/plans/plans 2, work/plans/plans/2027 1, workshop 1");
        s.rename_tag("work/plans", "work").unwrap();
        assert_eq!(tags(&s), "home 1, work 3, work/plans 2, work/plans/2027 1, workshop 1");
        // One that only holds others appears too, and two can become one.
        s.rename_tag("home", "life/home").unwrap();
        s.rename_tag("work/plans", "life").unwrap();
        assert_eq!(tags(&s), "life 3, life/2027 1, life/home 1, work 1, workshop 1");
        s.drop_tag("life").unwrap();
        assert_eq!((tags(&s).as_str(), s.sidebar().unwrap().all), ("work 1, workshop 1", 5));
    }

    fn ids(s: &Store, view: View, q: &str) -> Vec<i64> {
        s.list(&view, q, Sort::Title).unwrap().iter().map(|n| n.id).collect()
    }

    #[test]
    fn search_follows_edits_and_deletes() {
        let s = Store::in_memory();
        let a = s.create_note(None, "Groceries", "milk and café beans").unwrap();
        let b = s.create_note(None, "Work", "quarterly report").unwrap();
        assert_eq!(ids(&s, View::All, "caf"), [a]);
        assert_eq!(ids(&s, View::All, "report quart"), [b]);
        s.save_note(a, "Groceries", "eggs").unwrap();
        assert!(ids(&s, View::All, "milk").is_empty());
        assert_eq!(ids(&s, View::All, "eggs"), [a]);
        s.delete_note(a).unwrap();
        assert!(ids(&s, View::All, "eggs").is_empty());
    }

    #[test]
    fn search_accepts_any_punctuation() {
        let s = Store::in_memory();
        let a = s.create_note(None, "C++ \"quoted\"", "foo-bar AND (baz)").unwrap();
        for q in ["\"", "*", "foo-bar", "(baz", "\"quoted", "AND", "NOT", "title:x", "^"] {
            s.list(&View::All, q, Sort::Updated).unwrap();
        }
        assert_eq!(ids(&s, View::All, "foo-bar (baz)"), [a]);
    }

    #[test]
    fn views_and_trash() {
        let s = Store::in_memory();
        let nb = s.create_notebook("Home").unwrap();
        let a = s.create_note(Some(nb), "a", "").unwrap();
        let b = s.create_note(None, "b", "").unwrap();
        s.add_tag(b, "Idea").unwrap();
        s.add_tag(a, "idea").unwrap();
        assert_eq!(s.sidebar().unwrap().tags, [("Idea".to_owned(), 2)]);
        assert_eq!(ids(&s, View::Notebook(nb), ""), [a]);
        assert_eq!(ids(&s, View::Tag("IDEA".into()), ""), [a, b]);
        s.set_trashed(a, true).unwrap();
        assert_eq!(ids(&s, View::All, ""), [b]);
        assert_eq!(ids(&s, View::Trash, ""), [a]);
        s.set_trashed(a, false).unwrap();
        s.delete_notebook(nb).unwrap();
        assert_eq!(s.note(a).unwrap().unwrap().notebook_id, None);
        s.set_trashed(b, true).unwrap();
        assert_eq!(s.empty_trash().unwrap(), 1);
        assert_eq!(s.sidebar().unwrap().tags, [("Idea".to_owned(), 1)]);
    }

    #[test]
    fn title_lookup() {
        let s = Store::in_memory();
        let a = s.create_note(None, "100% done", "").unwrap();
        s.create_note(None, "1000 things", "").unwrap();
        assert_eq!(s.find_titles("100%", 9).unwrap().len(), 1);
        assert_eq!(s.id_by_title("100% DONE").unwrap(), Some(a));
    }

    #[test]
    fn snippets_are_plain() {
        assert_eq!(plain_snippet("## Hi\n- [ ] **do** `C#` [[x]]\n> 2 * 3"), "Hi do C# x 2 * 3");
    }

    #[test]
    fn tags_are_renamed_everywhere() {
        let s = Store::in_memory();
        let n: Vec<i64> = (0..3).map(|i| s.create_note(None, &i.to_string(), "").unwrap()).collect();
        for (id, tag) in [(n[0], "Work"), (n[1], "work"), (n[1], "Job"), (n[2], "job")] {
            s.add_tag(id, tag).unwrap();
        }
        // Only the spelling: nothing may get lost.
        s.rename_tag("work", "WORK").unwrap();
        assert_eq!(s.sidebar().unwrap().tags, [("Job".to_owned(), 2), ("WORK".to_owned(), 2)]);
        // Into one that is there: the second note had both.
        s.rename_tag("Work", "job").unwrap();
        assert_eq!(s.sidebar().unwrap().tags, [("Job".to_owned(), 3)]);
        s.drop_tag("JOB").unwrap();
        assert!(s.sidebar().unwrap().tags.is_empty());
        assert_eq!(s.sidebar().unwrap().all, 3);
    }

    #[test]
    fn text_is_replaced_everywhere_and_back() {
        let s = Store::in_memory();
        let a = s.create_note(None, "Old plan", "The old one, OLD.\n![](attachments/old.png) [old](https://old.org) [[Old plan]]").unwrap();
        let b = s.create_note(None, "b", "nothing").unwrap();
        let c = s.create_note(None, "c", "old").unwrap();
        s.set_trashed(c, true).unwrap();
        let p = s.plan_replace("old", "new", false).unwrap();
        assert_eq!((p.places, p.notes.len()), (5, 1));
        assert_eq!(s.note(a).unwrap().unwrap().title, "Old plan", "a plan changes nothing");
        assert_eq!(s.replace(&p, false).unwrap(), 1);
        let n = s.note(a).unwrap().unwrap();
        // Addresses and names of files stay, or they would lead nowhere.
        assert_eq!((n.title.as_str(), n.body.as_str()), ("new plan", "The new one, new.\n![](attachments/old.png) [new](https://old.org) [[new plan]]"));
        assert_eq!(s.list(&View::All, "new", Sort::Title).unwrap().len(), 1, "the search knows it");
        assert_eq!(s.note(b).unwrap().unwrap().body, "nothing");
        assert_eq!(s.replace(&p, true).unwrap(), 1);
        assert!(s.note(a).unwrap().unwrap().body.starts_with("The old one, OLD."));
        // Written in after replacing: that is not thrown away.
        s.replace(&p, false).unwrap();
        s.save_note(a, "x", "mine").unwrap();
        assert_eq!(s.replace(&p, true).unwrap(), 0);
        assert_eq!(s.note(a).unwrap().unwrap().body, "mine");
        assert_eq!(s.plan_replace("Nothing", "x", true).unwrap().places, 0);
        assert_eq!(s.plan_replace("Nothing", "x", false).unwrap().places, 1);
    }

    #[test]
    fn tags_are_cleaned() {
        assert_eq!(clean_tag(" #to,  do "), Some("to do".into()));
        assert_eq!(clean_tag("# "), None);
    }
}
