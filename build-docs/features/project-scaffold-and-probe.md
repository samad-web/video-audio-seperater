# Feature: project-scaffold-and-probe

Priority: P0
Status: done (committed)

## Purpose
- Problem it solves: Initializes the `vasplit` Cargo binary project, verifies that `ffmpeg` and `ffprobe` are available on `PATH`, and inspects any video file (25 MB to 5 GB+) via `ffprobe` metadata headers without loading media bytes into memory.

## Architecture
- Components:
  - `Cargo.toml`: `vasplit` package (Rust 2021 edition, zero external dependencies).
  - `src/probe.rs`: `check_tools()`, `inspect(path: &Path)`, and `parse_ffprobe_output(raw: &str)` parser.
- Data model:
  - `AudioStream { stream_index: usize, audio_index: usize, codec: String, channels: Option<u32>, sample_rate: Option<u32> }`
  - `MediaInfo { duration_us: Option<u64>, size_bytes: u64, audio_streams: Vec<AudioStream> }`
  - `ProbeError` enum (`ToolMissing`, `InputNotFound`, `NotAFile`, `ProbeFailed`, `NoAudioStreams`).
- Interfaces (APIs, functions, events):
  - `pub fn check_tools() -> Result<(), ProbeError>`
  - `pub fn inspect(path: &Path) -> Result<MediaInfo, ProbeError>`
  - `pub fn parse_ffprobe_output(raw: &str, size_bytes: u64) -> Result<MediaInfo, ProbeError>`
- Data flow:
  - Validate input exists and is a regular file -> read `fs::metadata(path).len()` -> run `ffprobe -v error -show_entries format=duration:stream=index,codec_type,codec_name,channels,sample_rate -of default=noprint_wrappers=0` -> parse `[STREAM]` / `[FORMAT]` blocks into `MediaInfo`.

## Impact map
| Touches | Type (module/file/API/table/feature) | What could break |
| --- | --- | --- |
| `Cargo.toml` | Cargo manifest | Build fails if Rust edition/toolchain incompatible |
| `src/probe.rs` | Module / API | `audio-extraction-streaming` relies on `MediaInfo` and `AudioStream` |
| `src/main.rs` | Binary entry point | Preflight failure if `check_tools` message is unclear |

## Edge cases and failure modes
- Bad input: Non-existent path, directory passed where file expected, or non-media/corrupt file -> returns typed `ProbeError` with actionable message.
- Empty state: Video with 0 audio streams (silent video) -> returns `Ok(MediaInfo { audio_streams: vec![], .. })` or explicit `NoAudioStreams` check before extraction.
- Concurrency: Read-only `ffprobe` invocations on separate files are stateless and safe.
- Network failure: N/A (local files and binaries only).
- Security-sensitive paths: Pass paths via `Command::arg(&path)` (never via `cmd /c` shell string) so spaces, quotes, `&`, or special Unicode filenames cannot trigger command injection.

## Acceptance criteria
- AC1: `cargo build` and `cargo test` succeed with zero warnings.
- AC2: `check_tools()` returns `Ok(())` when `ffmpeg` and `ffprobe` are on `PATH`, and `ProbeError::ToolMissing` with tool name when missing.
- AC3: `inspect()` on a multi-GB or small synthetic video reads metadata in O(1) memory and extracts `duration_us`, `size_bytes`, and all `AudioStream` entries (`codec`, `channels`, `sample_rate`).
- AC4: `inspect()` handles filenames containing spaces and special characters safely without shell interpolation, and handles 0-audio-track videos cleanly.
