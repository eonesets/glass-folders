# Contributing to Glass Folders

Thanks for taking the time to contribute! Bug reports, translations, and pull requests are welcome.

## Getting started

### Requirements

- Windows 11 (x64)
- [Rust](https://rustup.rs/) (stable toolchain; `rust-toolchain.toml` also installs `rustfmt` and `clippy`)
- Visual Studio Build Tools / Visual Studio with the **Desktop development with C++** workload
  (for the MSVC linker)
- For UI tests: Windows PowerShell 5.1 (built in)

### Build, test, run

```powershell
cd app
cargo build --release        # -> app/target/release/glass-folders.exe
cargo test --release         # Rust unit tests (layout, model, registry, markdown, widgets, ...)
```

Run the app from `app/target/release/glass-folders.exe`.

### UI scenario tests

The headless UI tests run the exe against a throwaway demo desktop and `%APPDATA%` in `%TEMP%`,
so they are safe while you keep using the PC. They need the `testing` feature (it enables the `GF_*` hooks;
normal release builds ignore those environment variables, and `run.ps1` refuses to start without the feature):

```powershell
cd app
cargo build --release --features testing
cd ..
powershell -File tests/ui/run.ps1            # all scenarios
powershell -File tests/ui/run.ps1 open-close  # one scenario
```

Results (PASS/FAIL, logs, PNGs) land in `tests/ui/out/<scenario>/` (git-ignored).

### Manual dev hooks (`--features testing`)

- `GF_SCRIPT=file.gfs` — headless scenario runner (`GF_OUT`, `GF_TIMEOUT`).
- `GF_DESKTOP=dir` — use a demo folder instead of the real Desktop.
- `GF_KEEP_ICONS=1` — do not hide the tiled folders' real icons.
- `GF_STAY=1` — keep panels open on focus loss; `GF_FAKE_GLASS=1` — old wallpaper-blur tile look.
- `GF_AUTOSTART_KEY=...` — autostart registry key override; `GF_PERF=file` — timing log.

## Code map

Start with [`CLAUDE.md`](CLAUDE.md) — it maps every file and the important functions. In short:

- `app/ui/app.slint`, `app/ui/widgets.slint` — layout/drawing only (Slint).
- `app/src/main.rs` — app glue (windows, panels, tiles, drag & drop, sync).
- `app/src/plat.rs` (+ `plat_widgets.rs`) — custom Win32 platform layer for Slint.
- `app/src/model.rs`, `widgets.rs` — data & file formats (no UI).
- `app/src/script.rs`, `script_v12.rs` — headless test runner (`GF_SCRIPT`).
- `app/src/*_tests.rs`, `tests/ui/scenarios/*.gfs` — tests.

When you add or rename files/key functions, update `CLAUDE.md` in the same PR.

## Guidelines

- Keep changes focused; one logical change per pull request.
- Add or update a test when fixing a bug or adding behaviour (`cargo test` and/or a `.gfs` scenario).
- Run `cargo test --release`, `cargo clippy --all-targets` and (if you touched code style) `cargo fmt` before opening a PR.
- Run UI scenarios with `cargo build --release --features testing` + `tests/ui/run.ps1` when behaviour or layout changes.
- Do not add runtime env hooks outside `dev::env` / `dev::flag` (`app/src/dev.rs`): release builds compile them out.
- Match the existing style: small pure functions in `model.rs`, Win32 calls kept inside `unsafe` blocks with comments,
  no new global state unless it follows the existing `g()` / thread-local pattern.
- Do not commit build output, `tests/ui/out/`, `app/target/`, or anything from `%APPDATA%`.
- UI language: user-visible strings must exist in both English and Persian (`en ? "..." : "..."` in Slint,
  or the existing `en` flag in Rust).
- Never add a dependency that phones home; the app is fully local and offline.

## Release process (maintainers)

1. Bump the version in `app/Cargo.toml` and update `CHANGELOG.md`.
2. Commit, then tag and push: `git tag v1.2.0 && git push origin v1.2.0`.
3. The **Release** workflow builds and tests the tag, creates `glass-folders.zip` + `glass-folders.zip.sha256`,
   and publishes the GitHub Release.

## Reporting bugs

Open an issue using the bug report template. Please include the Windows build number, the app version, and
whether the app was launched from the desktop, autostart, or a moved folder. Screenshots or a `.gfs` scenario that
reproduces the problem help a lot.
