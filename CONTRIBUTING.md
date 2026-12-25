# Contributing

Bug reports, translations and pull requests are welcome.

## Building

You need [Rust](https://rustup.rs), CMake and a C++ compiler (on Windows: Visual Studio Build Tools).
On Debian and Ubuntu install the packages listed in `packaging/linux/build-packages.txt`.

    cargo run --release
    cargo test

- If the Windows linker reports `LNK1104`, the path of the project is too long. Move it closer to the
  drive or set a short `CARGO_TARGET_DIR`.
- `cargo run --features demo` shows the interface with sample data, without a server. The variable
  `TALKWISP_DEMO_VIEW` opens a dialog straight away, e.g. `settings`, `profile`, `channel`, `server` or `bans`.
- `TALKWISP_DATA` points to another data folder, so that you do not touch your own settings.
- `cargo test real_ -- --ignored --test-threads=1` tests real speakers and a microphone.

## Translations

The English texts in the code are the keys of `locales/*.json`. To improve a language, edit its file.
To add one, copy a file, translate the values and add a line to `LANGUAGES` in `src/i18n.rs`.
Leave names in braces, such as `{name}`, unchanged. `cargo test` finds missing and unused texts.

## Code

| File | Contents |
|---|---|
| `src/session.rs` | server connection and its event loop |
| `src/audio.rs`, `src/sounds.rs` | microphone, speakers, Opus, voice activation, event sounds |
| `src/core.rs`, `src/settings.rs`, `src/secret/` | what joins the interface with the rest, settings, passwords |
| `src/hotkeys/`, `src/tray/`, `src/taskbar.rs` | parts that differ between systems |
| `src/admin.rs`, `src/perms.rs`, `src/bans.rs` | administration |
| `src/ui.rs`, `src/ui/` | interface, themes, menus and dialogs |
| `src/update.rs`, `src/i18n.rs` | updates and languages |
| `vendor/tsproto-structs` | part of tsclientlib with one change: bans without an IP address can be read |
| `vendor/tsproto-types` | the same, with one change: identities whose key starts with a zero can be read |

## Releasing

Change the version in `Cargo.toml`, describe it in `CHANGELOG.md`, commit, and push a tag such as `v1.2.3`.
GitHub Actions builds, tests and publishes the packages, then opens a pull request with the new version of
`packaging/aur`. Its checks wait for you:
choose "Approve workflows to run" there, then merge it. For an older release, start the AUR workflow by hand.

By contributing you agree that your work is licensed under MIT and Apache-2.0, like the rest of the project.
