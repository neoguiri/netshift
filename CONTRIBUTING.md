# Contributing to NetShift

Thanks for your interest! Issues and pull requests are welcome, in **English or French**.

## Reporting bugs

Open an [issue](https://github.com/neoguiri/netshift/issues/new/choose) with:

- your Windows version and architecture (x64 or ARM64), and how you run the app (installer or portable `.exe`);
- what you did, what you expected, and what happened;
- the relevant lines from **Historique & journal → Journal** (the exact `netsh` commands are logged there).

Remove anything you consider sensitive (internal IPs, hostnames, MAC addresses) before posting.

## Development setup

Requirements: Windows 10/11, [Rust](https://rustup.rs) (MSVC toolchain) and the Visual Studio Build Tools
("Desktop development with C++").

```bat
git clone https://github.com/neoguiri/netshift.git
cd netshift
cargo run -- --no-elevate
```

`--no-elevate` skips the UAC prompt and starts in read-only mode. To test applying configurations,
run from an elevated terminal or drop the flag. **Tip:** test on a spare USB Ethernet adapter so you
never cut your own connection. Debug builds keep a console window for logs; release builds do not.

## Checks

```bat
cargo clippy -- -D warnings
cargo test
```

Both run in CI on every push and pull request (x64 and ARM64).

## Project layout

See the *Structure* table in [README.fr.md](README.fr.md). In short: `netbackend.rs` talks to Windows,
`nettools.rs` and `capture.rs` hold the network tools, `store.rs` handles persistence, `tray.rs` the
notification-area icon, and `src/ui/` the egui interface.

## Guidelines

- Keep dependencies minimal; Windows APIs go through `windows-sys`.
- Never block the UI thread: run system calls with `App::bg(...)`, or a thread plus `Bus::ui(...)`.
- Anything that modifies the system must ask for confirmation and appear in the log.
- Add or update tests for pure logic (validation, command building, parsing).
- Data files (`presets.json`, `history.json`, `settings.json`) must stay readable by older versions.

## Translations

French is the source language: UI strings are written in French and wrapped with `tr!()` from `src/i18n.rs`
(`tr!("Prêt")`, `tr!("{0} carte(s) réseau détectée(s)", n)`, Python-style placeholders such as `{1:.0f}`).
Each other language is a JSON catalog `locales/<code>.json` mapping every French string to its translation.

To add a language: copy `locales/en.json`, translate the values (keep placeholders, leading/trailing spaces
and line breaks), add the code to `LANGUAGES` and to `init()` in `src/i18n.rs`, then run `cargo test`
(`catalog_placeholders_match` checks the placeholders).

## Releasing

1. Update `version` in `Cargo.toml` and `CHANGELOG.md`.
2. Tag and push: `git tag v2.0.0 && git push origin v2.0.0`.
3. The *Release* workflow builds `NetShift-x64.exe`, `NetShift-arm64.exe` and the installer, tests the
   installer, and publishes the GitHub release.
