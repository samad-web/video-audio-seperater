# Testing

## Strategy
- Framework/runner: Rust built-in test runner (`cargo test`)
- How to run all tests: `cargo test`
- Naming: `test_<feature>_AC<n>_<behaviour>`, `test_<feature>_edge_<case>`
- Synthetic media fixtures: Integration tests generate tiny (~50 KB, 1-second) MP4/MKV files with 0, 1, or 2 audio tracks in `std::env::temp_dir()` using `ffmpeg -f lavfi` and clean them up after each test.

## Results by feature
### sarvam-transcription-summary (2026-12-05)
- Tests: 7/7 passed (`cargo test`, total 25/25: `env` 2, `json` 1, `sarvam` 4, plus regression 18)
- Regression run: `project-scaffold-and-probe` (6/6) + `audio-extraction-streaming` (7/7) + `batch-and-cli-ergonomics` (5/5) -> pass
- Failures found and fixes: `unquote_value` in `src/env.rs` missed inline `#` comments after quoted values; updated to parse up to the closing quote.
- Tests changed (and why): None.

### batch-and-cli-ergonomics (2026-12-05)
- Tests: 5/5 passed (`cargo test`, total 18/18)
- Regression run: `project-scaffold-and-probe` (6/6) + `audio-extraction-streaming` (7/7) -> pass
- Failures found and fixes: None.
- Tests changed (and why): None.

### audio-extraction-streaming (2026-12-05)
- Tests: 7/7 passed (`cargo test`, total 13/13)
- Regression run: `project-scaffold-and-probe` (6/6) -> pass
- Failures found and fixes: None.
- Tests changed (and why): Added `test_extract_ac6_progress_formatting` for progress output formatting.

### project-scaffold-and-probe (2026-12-05)
- Tests: 6/6 passed (`cargo test`)
- Regression run: N/A (first feature)
- Failures found and fixes: `ffprobe` `-of default=noprint_wrappers=1` omitted `[STREAM]`/`[FORMAT]` headers; switched to `noprint_wrappers=0` during design check.
- Tests changed (and why): None.
