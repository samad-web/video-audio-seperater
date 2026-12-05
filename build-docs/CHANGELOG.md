# Changelog

## 2026-12-05 feat(sarvam-transcription-summary)
- Built: `.env` / `.env.example` config loader (`src/env.rs`), pure-`std` JSON parser (`src/json.rs`), Sarvam Batch STT diarized transcription + `sarvam-105b` details/summary extraction over `curl -K -` (`src/sarvam.rs`), and `--transcribe`/`--summarize`/`--lang`/`--speakers` CLI flags (`src/cli.rs`).

## 2026-12-05 feat(batch-and-cli-ergonomics)
- Built: full pure-`std` CLI flag parser (`--help`, `--version`, `--probe-only`, `-o`, `-f`, `-b`, `-t`, `--all-tracks`, `--split`, `-y`, `-q`), top-level directory batch mode, and sequential error-resilient runner (`src/cli.rs`, `src/main.rs`).

## 2026-12-05 feat(audio-extraction-streaming)
- Built: Streaming O(1)-RAM audio extraction (`-c:a copy` default, `mp3`/`wav`/`flac`/`aac`/`opus` transcoding, multi-track `--track`/`--all-tracks`, `--split` muted video, overwrite guard, `-progress pipe:1` progress output) in `src/extract.rs`.

## 2026-12-05 feat(project-scaffold-and-probe)
- Built: `vasplit` pure-`std` Cargo crate, `ffmpeg`/`ffprobe` preflight check, and `ffprobe` header/stream inspector (`src/probe.rs`, `src/main.rs`).
