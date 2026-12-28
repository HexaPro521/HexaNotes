# HexaNotes

HexaNotes is a Markdown note-taking app for Windows, Linux, macOS, Android and the web, written in Rust with egui/eframe.
It is one of the Hexa apps, which look and work alike. `README.md` says what it can do.

## Code
- `app.rs`: state, actions, shortcuts. `panels.rs`, `dialogs.rs`: interface. `edit.rs`, `markdown.rs`: text.
- `store.rs`: the SQLite database. `files.rs`: import, export, attachments, backups.
- `src/platform/` with `web/host.js`: what differs on the web. `android/`: the Android app around the website.

## Checks
- Run `cargo test` before every commit and, after touching `#[cfg]` lines or web code, build the website.
- `node tools/test_web.mjs` tests the built website in Chrome.
- Website: `tools/build_web.ps1`. Android: `tools/build_android.ps1`.

## Rules
- Notes never leave the device: no accounts, no requests to servers.
- Databases of older versions must keep opening without losing notes.
- Its files end in `.hexanotes`. Older `.zip` files must keep opening.
- The look comes from `vendor/hexa-ui`, a copy of the shared `Software\Shared\hexa-ui`. Never edit the copy: change the
  shared one and run `Software\Shared\sync.ps1`. Without that folder, leave the shared look as it is and say so.
- For colours use `hexa_ui::Palette` or this app's own theme constants. Dark is the default and greys stay neutral.
- Releases and the website are made only with `Software\release.ps1`. Raise the version in `Cargo.toml` first.
- Commit every finished change once its tests pass. Push and publish only when asked.
- The `target` folder holds only build output.
- The code is public, under 0BSD (`LICENSE`): commit no private data, addresses or keys. After changing a library or font, run
  `python -X utf8 Shared/licence/make.py <App>` in the `Software` folder, which renews `THIRD-PARTY.txt`.
