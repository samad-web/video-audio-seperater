# Testing

## Strategy
- Framework/runner: Rust built-in test runner (`cargo test`)
- How to run all tests: `cargo test`
- Naming: `test_<feature>_AC<n>_<behaviour>`, `test_<feature>_edge_<case>`
- Synthetic media fixtures: Integration tests generate tiny (~50 KB, 1-second) MP4/MKV files with 0, 1, or 2 audio tracks in `std::env::temp_dir()` using `ffmpeg -f lavfi` and clean them up after each test.

## Results by feature
### audio-extraction-streaming (2026-12-05)
- Tests: 6/6 passed (`cargo test`, total 12/12)
- Regression run: `project-scaffold-and-probe` (6/6) -> pass
- Failures found and fixes: None.
- Tests changed (and why): None.

### project-scaffold-and-probe (2026-12-05)
- Tests: 6/6 passed (`cargo test`)
- Regression run: N/A (first feature)
- Failures found and fixes: `ffprobe` `-of default=noprint_wrappers=1` omitted `[STREAM]`/`[FORMAT]` headers; switched to `noprint_wrappers=0` during design check.
- Tests changed (and why): None.
