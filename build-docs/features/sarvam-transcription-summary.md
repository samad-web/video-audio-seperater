# Feature: sarvam-transcription-summary

Priority: P1
Status: done (committed)

## Purpose
- Problem it solves: Adds `.env` support for `SARVAM_API_KEY` so users can automatically transcribe extracted audio with speaker diarization via Sarvam AI (`saaras:v4`) and extract structured details and a summary (`sarvam-105b`) from small or multi-GB videos.

## Architecture
- Components:
  - `.env.example` (committed template) + `.env` (gitignored user secret file).
  - `src/env.rs`: Minimal `.env` parser (`parse_dotenv`, `load_config`) checking OS environment first, then `./.env`, then `<exe_dir>/.env`.
  - `src/json.rs`: Pure-`std` RFC-8259 JSON parser/serializer (`JsonValue`).
  - `src/sarvam.rs`: HTTP client over `curl.exe -K -` (passing headers via stdin pipe), 5-step Batch STT workflow (`POST /speech-to-text/job/v1` -> `POST .../upload-files` -> `PUT` SAS URL with `x-ms-blob-type: BlockBlob` -> `POST .../{job_id}/start` -> poll `GET .../{job_id}/status` -> `POST .../download-files` -> `GET` JSON), transcript formatter (`<stem>_transcript.txt` + `<stem>_transcript.json`), and Chat Completions summarizer (`POST /v1/chat/completions`, `<stem>_summary.md`).
  - `src/cli.rs`: Flags `--transcribe`, `--summarize` (implies `--transcribe`), `--lang <BCP-47|unknown>`, `--speakers <n>`.
- Data model:
  - `SarvamConfig { api_key: String, stt_model: String, llm_model: String, language_code: String }`
  - `DiarizedEntry { speaker_id: String, start_time_seconds: f64, end_time_seconds: f64, transcript: String }`
  - `TranscriptResult { request_id: String, language_code: Option<String>, transcript: String, entries: Vec<DiarizedEntry>, raw_json: String }`
- Interfaces (APIs, functions, events):
  - `env::load_sarvam_config() -> Result<SarvamConfig, EnvError>`
  - `sarvam::prepare_upload_audio(source_audio: &Path, temp_dir: &Path) -> Result<PreparedAudio, SarvamError>` (transcodes to compact mono 16kHz MP3 if needed so even multi-hour audio from a 5 GB video uploads quickly).
  - `sarvam::transcribe_diarized(cfg: &SarvamConfig, audio: &Path, num_speakers: Option<u32>) -> Result<TranscriptResult, SarvamError>`
  - `sarvam::summarize_transcript(cfg: &SarvamConfig, transcript: &TranscriptResult) -> Result<String, SarvamError>`
- Data flow:
  - Extract audio as usual -> if `--transcribe` or `--summarize`: load `SARVAM_API_KEY` -> verify duration <= 7200s (2h Sarvam batch cap) -> prepare compact mono 16kHz MP3 upload artifact (cleaned up after upload) -> run 5-step Batch STT with `with_diarization: true` -> write `<stem>_transcript.json` & `<stem>_transcript.txt` -> if `--summarize`, call `/v1/chat/completions` (`sarvam-105b`) with diarized transcript -> write `<stem>_summary.md`.

## Impact map
| Touches | Type (module/file/API/table/feature) | What could break |
| --- | --- | --- |
| `.gitignore` | Git ignore rules | Must remain covering `.env` and `.env.*` so keys are never committed |
| `src/cli.rs` | CLI flags & runner | Existing audio-only workflows must stay unchanged when neither `--transcribe` nor `--summarize` is set |
| `src/probe.rs` | `check_tools()` / `MediaInfo` | Must check `curl` when Sarvam features are used; duration check relies on `duration_us` |
| `src/extract.rs` | Output path naming | Transcript/summary output paths must respect `-o <dir>` and `--overwrite` |

## Edge cases and failure modes
- Bad input: Missing `.env` or empty `SARVAM_API_KEY` when `--transcribe`/`--summarize` is passed -> fail fast before uploading with clear `.env` setup instructions. Duration > 2 hours (7200s) -> fail clearly before upload.
- Empty state: Empty transcript (silent/music-only speech) -> skip/warn clearly instead of sending empty text to `/v1/chat/completions`.
- Concurrency: Poll job status with bounded backoff (e.g., 2s–5s) and clear timeout (e.g., 30 min) so hung jobs do not spin forever.
- Network failure: HTTP 4xx/5xx, DNS/TLS error, or batch job `Failed` status -> surface Sarvam error message without leaking `SARVAM_API_KEY`.
- Security-sensitive paths: NEVER pass `api-subscription-key` on `curl.exe` command-line arguments (process list exposure); ALWAYS pipe header config via `curl.exe -K -` stdin and never print the key in error messages or logs. Keep `.env` gitignored.

## Acceptance criteria
- AC1: `.env.example` exists (without secrets) and `.env` is ignored by git; `env::load_sarvam_config()` loads `SARVAM_API_KEY` (with OS env precedence, quoted values, and comments `#` handled) and errors clearly when missing/empty.
- AC2: JSON parser/serializer round-trips nested objects, arrays, numbers, booleans, nulls, and escaped/Unicode strings cleanly.
- AC3: Batch STT request/response builders and diarized transcript formatter produce valid Sarvam `/speech-to-text/job/v1` payloads (`with_diarization: true`, `saaras:v4`), format `[HH:MM:SS - HH:MM:SS] SPEAKER_XX: ...` text, and respect `-o` and `--overwrite`.
- AC4: Summarizer builds valid `/v1/chat/completions` (`sarvam-105b`) requests requesting structured overview, key details, speaker breakdown, and action items, and writes `<stem>_summary.md`.
- AC5: Secret hygiene & guards: `SARVAM_API_KEY` is never placed in CLI argv (`curl -K -` stdin config only), missing `curl` or duration > 2h or empty transcript fails cleanly without leaking secrets.
