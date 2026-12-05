# Architecture

## System overview
- Single-binary Rust CLI (`vasplit`) that inspects video files with `ffprobe` and extracts audio (and optionally muted video) by streaming through `ffmpeg` subprocesses with constant O(1) RAM regardless of whether the file is 25 MB or 5 GB+.

## Components and module boundaries
- `src/main.rs`: Entry point connecting `cli::parse_args` and `cli::run_cli` to stdio and exit codes.
- `src/cli.rs`: Pure-`std` CLI parser (`parse_args`), top-level directory scanner (`collect_inputs`), `--probe-only` formatting, and sequential batch runner (`run_cli`).
- `src/probe.rs`: Preflight check (`ffmpeg`/`ffprobe` on `PATH`) and `ffprobe` stream/duration probing (`MediaInfo`, `AudioStream`).
- `src/extract.rs`: Builds and executes `ffmpeg` commands for audio extraction (`-vn -c:a copy` or transcode), optional muted video (`--split`), overwrite guards, and live progress parsing (`-progress pipe:1`).
- `src/env.rs`: Loads `.env` key-value pairs safely (without overriding existing OS env vars) to resolve `SARVAM_API_KEY` and optional model/language defaults.
- `src/json.rs`: Minimal pure-`std` JSON parser/serializer (`JsonValue`) for Sarvam REST API payloads and transcript parsing.
- `src/sarvam.rs`: Sarvam AI Batch STT (`saaras:v4` with diarization) and Chat Completions (`sarvam-105b` summary/details) client over `curl.exe -K -`.

## Data flow
1. `main` parses CLI args (`input`, optional `output`, `--format`, `--track`, `--split`, `--overwrite`, `--all-tracks`).
2. `probe::check_tools()` verifies `ffmpeg` and `ffprobe` are runnable.
3. `probe::inspect(input)` runs `ffprobe` to read container duration and audio stream metadata (`index`, `codec_name`, `channels`, `sample_rate`).
4. `extract::run(args, info)` resolves output extension/path (e.g., `aac`->`.m4a`, `opus`->`.opus`, `mp3`->`.mp3`, or `--format`), checks overwrite safety, spawns `ffmpeg -progress pipe:1 -nostats`, and streams progress `%` + speed to stderr while `ffmpeg` streams bytes directly from disk to disk.

## Data model
- `MediaInfo`: `{ duration_us: Option<u64>, size_bytes: u64, audio_streams: Vec<AudioStream> }`
- `AudioStream`: `{ stream_index: usize, audio_index: usize, codec: String, channels: Option<u32>, sample_rate: Option<u32> }`
- `ExtractConfig`: `{ input: PathBuf, output_dir_or_file: Option<PathBuf>, format: OutputFormat, track: TrackSelection, split_video: bool, overwrite: bool }`

## External services and secrets (names only, never values)
- Local system binaries (`ffmpeg`, `ffprobe`, `curl`).
- Sarvam AI REST API (`https://api.sarvam.ai`): authenticated via `SARVAM_API_KEY` (loaded from OS env or `.env`, never logged or passed on command line).
