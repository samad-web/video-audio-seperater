# Memory

Read at the start of every session. Update whenever a decision is made.

## Decisions
- 2026-12-05: Plan approved 2026-12-05 ("install all").
- 2026-12-05: Default mode extracts audio only (original video untouched); muted video (`-an -c:v copy`) is opt-in via `--split`.
- 2026-12-05: Wrap system `ffmpeg` and `ffprobe` via `std::process::Command` instead of pure-Rust demuxers or FFI bindings because `ffmpeg` 8.1 is already installed, avoids `libclang`/C-binding build issues on Windows, handles arbitrary containers/codecs, and streams 25 MB to 5 GB+ files in constant O(1) memory.
- 2026-12-05: Use Rust `std` only (zero external crates) for CLI parsing, `ffprobe` key-value output parsing, and `ffmpeg` progress streaming because it keeps build times minimal and avoids dependency bloat (Ponytail rule).

## Constraints
- Workspace: `c:\Users\mas20\Desktop\personal_projects\video audio seperater`
- Rust 1.100.1 (`Rustlang.Rust.GNU`) installed at `C:\Program Files\Rust stable GNU 1.100\bin`.
- `ffmpeg` 8.1 and `ffprobe` are installed and available on `PATH`.
- Must handle small (25 MB) and large (5 GB+) videos without loading input files into memory.

## Conventions
- Binary crate name: `vasplit` (video-audio splitter).
- Pure `std` implementation unless a clear need forces a crate.
- Integration tests generate tiny synthetic media via `ffmpeg -f lavfi` in `std::env::temp_dir()` so no binary media fixtures are committed.

## Open questions
- Should we create/push to a GitHub remote repository?

## Known issues
- Earlier failed `Rustlang.Rustup` left empty proxy exes in `%USERPROFILE%\.cargo\bin` ahead of `C:\Program Files\Rust stable GNU 1.100\bin` on User PATH; prepend `C:\Program Files\Rust stable GNU 1.100\bin` when running `cargo`/`rustc` or uninstall `Rustlang.Rustup`.
