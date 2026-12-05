# Feature: batch-and-cli-ergonomics

Priority: P1
Status: done (committed)

## Purpose
- Problem it solves: Makes `vasplit` flexible for real-world workflows—single file, multiple files, or an entire folder of videos—with clean CLI parsing (`--help`, `--version`, `--probe-only`, `-o` output file or directory) and clear summary/error reporting.

## Architecture
- Components:
  - `src/cli.rs` (or `src/main.rs` if small): Pure-`std` CLI parser (`parse_args`) and input path expander (`collect_inputs`).
- Data model:
  - `CliArgs { inputs: Vec<PathBuf>, output: Option<PathBuf>, format: OutputFormat, track: TrackSelection, split_video: bool, overwrite: bool, probe_only: bool, bitrate: Option<String>, quiet: bool }`
- Interfaces (APIs, functions, events):
  - `pub fn parse_args<I: Iterator<Item = OsString>>(args: I) -> Result<CliAction, CliError>`
  - `pub fn collect_inputs(paths: &[PathBuf]) -> Result<Vec<PathBuf>, CliError>`
- Data flow:
  - Parse flags & positional inputs -> expand directory inputs to known video extensions (`mp4`, `mkv`, `mov`, `webm`, `avi`, `flv`, `wmv`, `m4v`, `ts`) -> if `--probe-only`, print stream table and exit -> otherwise iterate inputs sequentially, calling `probe::inspect` + `extract::extract_file`, reporting per-file results and non-zero exit if any file fails.

## Impact map
| Touches | Type (module/file/API/table/feature) | What could break |
| --- | --- | --- |
| `src/main.rs` | Entry point | Breaking flag compatibility or exit codes |
| `src/extract.rs` | `ExtractOptions` | Passing `-o <file>` when multiple inputs are provided (must error or require directory `-o`) |

## Edge cases and failure modes
- Bad input: Passing `-o file.mp3` with multiple input videos -> reject with error explaining `-o` must be a directory for multi-file/batch runs.
- Empty state: Directory contains no video files -> clear message and non-zero exit.
- Concurrency: Sequential file processing avoids saturating disk I/O on 5 GB files.
- Network failure: N/A.
- Security-sensitive paths: Only inspect top-level entries of a passed directory (no surprising deep recursion or symlink loops).

## Acceptance criteria
- AC1: `--help` and `--version` print concise usage and exit 0; unknown flags return non-zero exit with usage hint.
- AC2: `--probe-only` prints audio streams, codecs, channels, sample rate, and file size/duration without writing files.
- AC3: Multiple input files or a directory of videos extracts all valid videos into `--output <dir>` (or alongside each source file), rejecting file-style `-o` on multi-input runs.
- AC4: In batch mode, one failing file (e.g., no audio track) reports the error and continues remaining files, returning non-zero exit at the end.
