# HexaNotes

A fast, local-first Markdown note-taking app for Windows, macOS, Linux, Android and the
web, written in Rust ([egui](https://github.com/emilk/egui) + SQLite). No account, and notes never leave the device.

## Features

- Markdown editor with live highlighting, formatting toolbar, list continuation and undo
- Edit, Split and Read views; tick tasks directly in the preview
- Notebooks, tags, pinned notes, and a Trash with restore
- **Open tasks** (Ctrl+J) shows what is still to do in all notes. Tick it there, or click the title to open the note.
- Full-text search across all notes, find and replace within one or in all of them (Ctrl+H)
- Tags inside tags: `work/plans` lies inside `work`, and `work` shows the notes of both
- Right-click or hold a tag to rename it in all notes or to remove it
- `[[Wiki links]]` between notes, created on first click; each note lists the notes that link to it
- Templates: any note tagged `template` can be copied from **Menu > New from template**, with the date filled in
- A note for every day, one click or `Ctrl+D` away
- Drawings: write and draw with a pen, a finger or the mouse, on plain, lined or squared paper, and change them later
- Images, stored alongside your notes (drop them onto the window)
- Import `.md`, `.txt` and `.zip`; export one note as Markdown, or everything as a `.hexanotes` file
  (a zip of Markdown files and images)
- Autosave within a second, plus daily backups on desktop (the last 7 days of use are kept)
- Light and dark themes, following the system by default
- Subtle animations, which can be turned off under **Menu > Animations**

Press `F1` in the app for keyboard shortcuts.

Notes are not synced. To move them to another device, use **Menu > Export all as .hexanotes**
there and **Menu > Import notes** here.

## Windows

Needs a [Rust toolchain](https://rustup.rs) (1.95 or later) with the MSVC build tools.

```
cargo run --release
```

The result, `target\release\hexanotes.exe`, is a single file you can put anywhere.

For 32-bit Windows, run `rustup target add i686-pc-windows-msvc` once and build with
`--target i686-pc-windows-msvc`.

## Linux and macOS

`cargo run --release` works there as well. On Debian and Ubuntu, building needs
`libfontconfig1-dev libxkbcommon-dev libwayland-dev pkg-config`.

GitHub Actions builds the downloads (`.github/workflows/desktop.yml`) for each `v*` tag and
each `ci/*` branch, starts them, and keeps the result as artifacts of the run:

- **Linux** (64-bit and 32-bit Intel/AMD, and 32-bit ARMv7; Ubuntu 22.04 or equally recent): a `.deb`, or a `.tar.gz` with
  an `install.sh` for other distributions.
- **macOS** 11 or later, Intel and Apple silicon: a `.dmg`. The app isn't notarized by Apple,
  so the first start has to be allowed in **System Settings > Privacy & Security**.

## Website

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
powershell -ExecutionPolicy Bypass -File tools\build_web.ps1
node tools/serve.mjs
```

Building SQLite needs a clang that supports WebAssembly; the script finds the one in the
Android NDK, or uses LLVM's. The result in `dist\web` is a set of static files for any web
host. It has to be served over HTTPS (or from `localhost`) to work offline and to stop two
tabs from overwriting each other's notes.

The site is live at <https://hexapro521.github.io/HexaNotes/>. To update it:

```
..\release.ps1 HexaNotes -For web
..\release.ps1 HexaNotes -Site
```

Notes are kept in the browser. Clearing the site's data deletes them, so export regularly.

## Android

Build the website first. Then, with the Android SDK and Java 17 or later:

```
powershell -ExecutionPolicy Bypass -File tools\build_android.ps1
```

This makes `dist\HexaNotes.apk` for Android 8 and later. It shows the same app in a WebView,
because that gives the text field autocorrect, suggestions and native selection. It needs
no permissions. Notes are in the app's private storage, so uninstalling deletes them.

The APK is signed with the key in `%USERPROFILE%\.hexanotes-signing`, or with this computer's
debug key if there is none. Keep a backup of that folder: Android only accepts updates signed
with the same key.

## Releases

Set the version in `Cargo.toml`, commit, and run:

```
powershell -ExecutionPolicy Bypass -File tools\release.ps1
```

This puts the Windows, Android and website downloads with their checksums in `..\Releases\HexaNotes`.
Pushing the tag builds the Linux and macOS ones; get them with `gh run download`.

## Your data on desktop

Everything is in one folder:

- Windows: `%APPDATA%\HexaNotes`
- macOS: `~/Library/Application Support/HexaNotes`
- Linux: `~/.local/share/hexanotes`


| Path | Contents |
| --- | --- |
| `notes.db` | Notes, notebooks, tags and settings (SQLite) |
| `attachments\` | Images used in notes |
| `backups\` | Daily copies of `notes.db` |

To restore a backup, quit HexaNotes, delete `notes.db-wal` and `notes.db-shm` if
present, and copy the backup over `notes.db`. Backups don't include attachments.

Set `HEXANOTES_DATA_DIR` to keep the data somewhere else.

## Graphics

The app draws with DirectX 12 on Windows (Vulkan in the 32-bit version), Metal on macOS and Vulkan on Linux. Without a
suitable graphics card it falls back to OpenGL, and then to drawing in software. `F1` shows
what is in use. To choose yourself, set `HEXANOTES_GRAPHICS` to `directx`, `metal`,
`vulkan`, `opengl` or `software` (whichever exist on your system).

In browsers and on Android, drawing goes through WebGL.

## Development

```
cargo test
node tools/test_web.mjs   # the built website, in Chrome
```

UI tests drive the real interface without opening a window. To render screenshots:

```
$env:HEXANOTES_SHOTS = "some\existing\folder"
cargo test -- --ignored screenshots
```

| File | Purpose |
| --- | --- |
| `src/app.rs` | State, actions, keyboard shortcuts |
| `src/panels.rs`, `src/dialogs.rs` | Interface |
| `src/edit.rs` | Text editing operations |
| `src/markdown.rs` | Highlighting and wiki links |
| `src/store.rs` | Database |
| `src/files.rs` | Import, export, attachments, backups |
| `src/platform/` | Storage and file dialogs, on desktop and on the web |
| `src/desktop.rs` | Desktop startup |
| `packaging/` | Linux and macOS packages |
| `web/` | Web page and browser side of the platform code |
| `android/` | Android app around the website |

All versions except Windows embed the [Inter](https://rsms.me/inter/) font, see
`assets/fonts/Inter-LICENSE.txt`.

## Licence

HexaNotes is free and open source under the [BSD Zero Clause License](LICENSE): use it, change it, share it or sell it, for any
purpose. Naming the author is welcome, but not needed. Libraries and fonts by other people keep their own licences, which are
in [THIRD-PARTY.txt](THIRD-PARTY.txt); pass that file on with the app.
