# Feature: audio-extraction-streaming

Priority: P0
Status: done (committed)

## Purpose
- Problem it solves: Extracts audio from any video (25 MB or 5 GB+) in constant memory using fast lossless stream copy by default (`-c:a copy`), with optional transcoding (`mp3`, `wav`, `flac`, `aac`, `opus`), multi-track selection, optional muted-video splitting (`--split`), and live progress reporting.

## Architecture
- Components:
  - `src/extract.rs`: Output path/extension resolver, FFmpeg argument builder, overwrite guard, and `-progress pipe:1` streaming progress reader.
- Data model:
  - `OutputFormat` enum: `AutoCopy`, `Mp3`, `Wav`, `Flac`, `Aac`, `Opus`.
  - `TrackSelection` enum: `DefaultFirst`, `Index(usize)`, `All`.
  - `ExtractOptions { output: Option<PathBuf>, format: OutputFormat, track: TrackSelection, split_video: bool, overwrite: bool, bitrate: Option<String> }`
  - `ExtractResult { audio_outputs: Vec<PathBuf>, video_output: Option<PathBuf> }`
- Interfaces (APIs, functions, events):
  - `pub fn default_extension_for_codec(codec: &str) -> &'static str` (e.g., `aac`->`m4a`, `mp3`->`mp3`, `opus`->`opus`, `flac`->`flac`, `pcm_*`->`wav`, `ac3`->`ac3`, `vorbis`->`ogg`, fallback `mka`).
  - `pub fn build_ffmpeg_args(...) -> Vec<OsString>`
  - `pub fn extract_file(input: &Path, info: &MediaInfo, opts: &ExtractOptions) -> Result<ExtractResult, ExtractError>`
- Data flow:
  - Determine target audio track(s) -> resolve output path(s) -> verify overwrite safety (fail cleanly unless `--overwrite`) -> spawn `ffmpeg -hide_banner -loglevel error -progress pipe:1 -nostats -i <input> -map 0:a:<n> -vn -c:a copy <out>` (or codec flags when transcoding) -> read `out_time_us=` lines from stdout to render progress `%` against `duration_us` -> optionally run `-an -c:v copy` for `--split`.

## Impact map
| Touches | Type (module/file/API/table/feature) | What could break |
| --- | --- | --- |
| `src/extract.rs` | Core extraction module | Wrong codec-to-container mapping (e.g., `opus` in `.m4a` fails without `.opus`/`.ogg`/`.mka`) |
| `src/probe.rs` | Dependency (`MediaInfo`) | Missing `duration_us` disables `%` progress (must fall back to elapsed time / `out_time`) |
| `src/main.rs` | CLI caller | Flag mapping errors or unhandled exit status |

## Edge cases and failure modes
- Bad input: `--track 5` when video only has 1 audio stream -> fail before spawning `ffmpeg` with available track list.
- Empty state: Video has 0 audio streams -> return clear `NoAudioStreams` error instead of letting `ffmpeg` fail cryptically.
- Concurrency: `--all-tracks` or `--split` generating multiple output files -> suffix track index (`_track0.m4a`, `_track1.opus`) and video (`_muted.<ext>`) so outputs never collide.
- Network failure: N/A.
- Security-sensitive paths: Never overwrite existing output files unless `--overwrite` (`-y`) is explicitly passed; pass `-n` or pre-check existence. Clean up partial output file on failed `ffmpeg` exit if created by current run.

## Acceptance criteria
- AC1: Default extraction uses `-vn -c:a copy` (zero re-encoding, O(1) RAM) and automatically picks a compatible container extension for the detected codec.
- AC2: Explicit format transcoding (`--format mp3|wav|flac|aac|opus`) produces valid playable audio in the requested format.
- AC3: Multi-track videos support `--track <index>` and `--all-tracks`, and out-of-range track indices return a clear error.
- AC4: `--split` writes both the extracted audio and a muted video (`-an -c:v copy`) without modifying the original input file.
- AC5: Existing output files are protected by default (non-zero error unless `--overwrite`), and partial outputs from failed runs are cleaned up.
- AC6: Progress output updates cleanly from `ffmpeg -progress pipe:1`, falling back gracefully if container duration is unknown.
