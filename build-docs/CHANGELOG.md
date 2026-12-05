# Changelog

## 2026-12-05 feat(audio-extraction-streaming)
- Built: Streaming O(1)-RAM audio extraction (`-c:a copy` default, `mp3`/`wav`/`flac`/`aac`/`opus` transcoding, multi-track `--track`/`--all-tracks`, `--split` muted video, overwrite guard, `-progress pipe:1` progress output) in `src/extract.rs`.

## 2026-12-05 feat(project-scaffold-and-probe)
- Built: `vasplit` pure-`std` Cargo crate, `ffmpeg`/`ffprobe` preflight check, and `ffprobe` header/stream inspector (`src/probe.rs`, `src/main.rs`).
