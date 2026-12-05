# Plan

Status: approved 2026-12-05

## Goal and scope
- Goal: Build a fast, flexible Rust CLI program (`vasplit`) that separates audio from video files ranging from ~25 MB to 5 GB+ in constant memory.
- Users: Local CLI user processing small and multi-gigabyte video files on Windows (and portable to Linux/macOS).
- In scope:
  - Rust CLI (`std`-only, zero heavy dependencies) driving system `ffmpeg`/`ffprobe`.
  - Lossless fast stream-copy extraction (`-c:a copy`) by default (seconds even on 5 GB files) plus optional transcoding (`mp3`, `wav`, `flac`, `aac`, `opus`).
  - Automatic output extension selection based on source audio codec, plus explicit `-o`/`--format` overrides.
  - Multi-track audio inspection and selection (`--track <n>` or `--all-tracks`).
  - Optional `--split` flag to also write a muted video-only file (`-an -c:v copy`).
  - Live progress indicator (`%`, speed, ETA) for large 5 GB+ files and safe non-destructive overwrite behavior.
  - Batch input support (multiple file paths or directory input).
  - `.env` configuration (`SARVAM_API_KEY`) for Sarvam AI diarized transcription (`--transcribe`) and structured details/summary extraction (`--summarize`).
- Out of scope:
  - GUI or web frontend.
  - AI stem/vocal separation (e.g., Demucs/Spleeter separating vocals from music).
  - Bundling/compiling FFmpeg C libraries into the binary.
  - Splitting single files longer than Sarvam Batch STT's 2-hour limit automatically (rejected cleanly with clear message).

## Project memory
- Decisions/constraints from `MEMORY.md`:
  - Wrap `ffmpeg` 8.1 and `ffprobe` (already installed) via `std::process::Command` so 5 GB+ files stream disk-to-disk in O(1) RAM.
  - Pure `std` Rust (no external crates) per Ponytail minimalism.
  - Rust toolchain (`rustc`/`cargo`) is currently missing and must be installed before building/testing.

## Features (prioritized)
| Priority | Feature | Doc | Why it matters |
| --- | --- | --- | --- |
| P0 | project-scaffold-and-probe | [project-scaffold-and-probe.md](features/project-scaffold-and-probe.md) | Sets up Cargo crate, verifies `ffmpeg`/`ffprobe`, inspects streams & duration without reading files into RAM. |
| P0 | audio-extraction-streaming | [audio-extraction-streaming.md](features/audio-extraction-streaming.md) | Core streaming audio separation (`copy` or transcode), multi-track, `--split`, and live progress for 25 MB–5 GB+ files. |
| P1 | batch-and-cli-ergonomics | [batch-and-cli-ergonomics.md](features/batch-and-cli-ergonomics.md) | Multiple files / folder batch mode, clear error diagnostics, and `--help` CLI polish. |
| P1 | sarvam-transcription-summary | [sarvam-transcription-summary.md](features/sarvam-transcription-summary.md) | Loads `.env` (`SARVAM_API_KEY`), runs Sarvam diarized transcription, and extracts structured details and summary. |

## Build order
1. `project-scaffold-and-probe` because extraction depends on Cargo project setup, tool availability checks, and knowing audio codecs/duration.
2. `audio-extraction-streaming` because it delivers the core audio (and optional muted video) separation with live progress.
3. `batch-and-cli-ergonomics` because batch processing and ergonomic CLI flags build directly on top of single-file extraction.
4. `sarvam-transcription-summary` because it runs on top of the extracted audio output and CLI pipeline.

## Open questions
- May I install Rust (`Rustlang.Rustup`) via `winget` so we can compile and run tests?
- Default behavior: extract audio file only (original video untouched) and keep muted video (`-an -c:v copy`) opt-in via `--split`?
- May I run `git init` after approval so each feature can be committed per workflow rules?
