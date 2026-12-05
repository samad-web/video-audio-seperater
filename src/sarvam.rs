use crate::env::SarvamConfig;
use crate::json::{self, JsonValue};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SARVAM_BASE_URL: &str = "https://api.sarvam.ai";
pub const MAX_BATCH_DURATION_US: u64 = 7_200 * 1_000_000; // 2 hours
const MAX_SUMMARY_CHARS: usize = 300_000;
const POLL_TIMEOUT_SECS: u64 = 1_800;

#[derive(Debug, Clone, PartialEq)]
pub struct DiarizedEntry {
    pub speaker_id: String,
    pub start_time_seconds: f64,
    pub end_time_seconds: f64,
    pub transcript: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptResult {
    pub request_id: String,
    pub language_code: Option<String>,
    pub transcript: String,
    pub entries: Vec<DiarizedEntry>,
    pub raw_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Pending,
    Completed(String), // output json filename
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SarvamError {
    DurationTooLong(u64),
    EmptyTranscript,
    Http { status: u16, message: String },
    Io(String),
    Parse(String),
    JobFailed(String),
    Timeout,
}

impl fmt::Display for SarvamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DurationTooLong(secs) => write!(
                f,
                "Audio duration ({secs}s) exceeds Sarvam Batch STT 2-hour (7200s) limit."
            ),
            Self::EmptyTranscript => {
                write!(f, "Transcript is empty; nothing to summarize.")
            }
            Self::Http { status, message } => {
                write!(f, "Sarvam API HTTP {status}: {message}")
            }
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "Unexpected Sarvam response: {msg}"),
            Self::JobFailed(msg) => write!(f, "Sarvam transcription job failed: {msg}"),
            Self::Timeout => write!(f, "Timed out waiting for Sarvam transcription job."),
        }
    }
}

impl Error for SarvamError {}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn unique_temp_path(dir: &Path, prefix: &str, ext: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    dir.join(format!("vasplit_{prefix}_{nanos}.{ext}"))
}

fn escape_curl_cfg(val: &str) -> String {
    val.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Builds curl `-K -` stdin config so auth headers never appear on the command line.
pub fn build_curl_config(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body_file: Option<&Path>,
) -> String {
    let mut cfg = String::new();
    cfg.push_str("silent\n");
    cfg.push_str("show-error\n");
    cfg.push_str(&format!("url = \"{}\"\n", escape_curl_cfg(url)));
    cfg.push_str(&format!("request = \"{}\"\n", escape_curl_cfg(method)));
    for (k, v) in headers {
        let hdr = format!("{k}: {v}");
        cfg.push_str(&format!("header = \"{}\"\n", escape_curl_cfg(&hdr)));
    }
    if let Some(path) = body_file {
        let normalized = path.to_string_lossy().replace('\\', "/");
        cfg.push_str(&format!(
            "data-binary = \"@{}\"\n",
            escape_curl_cfg(&normalized)
        ));
    }
    cfg.push_str("write-out = \"\\n__VASPLIT_HTTP__:%{http_code}\"\n");
    cfg
}

fn run_curl(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body_bytes: Option<&[u8]>,
    body_path: Option<&Path>,
) -> Result<(u16, String), SarvamError> {
    let mut _temp_guard = None;
    let effective_file: Option<PathBuf> = if let Some(bytes) = body_bytes {
        let tmp = unique_temp_path(&std::env::temp_dir(), "req", "json");
        fs::write(&tmp, bytes).map_err(|e| SarvamError::Io(e.to_string()))?;
        _temp_guard = Some(TempFileGuard(tmp.clone()));
        Some(tmp)
    } else {
        body_path.map(Path::to_path_buf)
    };

    let cfg_text = build_curl_config(method, url, headers, effective_file.as_deref());
    let mut child = Command::new("curl")
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| SarvamError::Io(format!("failed to spawn curl: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg_text.as_bytes())
            .map_err(|e| SarvamError::Io(format!("failed to write curl config: {e}")))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| SarvamError::Io(format!("curl failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SarvamError::Io(if stderr.is_empty() {
            format!("curl exited with {}", output.status)
        } else {
            stderr
        }));
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let (body, code_str) = raw
        .rsplit_once("\n__VASPLIT_HTTP__:")
        .ok_or_else(|| SarvamError::Parse("Missing HTTP status marker from curl".to_string()))?;
    let status = code_str
        .trim()
        .parse::<u16>()
        .map_err(|_| SarvamError::Parse(format!("Invalid HTTP status '{code_str}'")))?;

    if !(200..300).contains(&status) {
        return Err(SarvamError::Http {
            status,
            message: body.trim().chars().take(400).collect(),
        });
    }

    Ok((status, body.to_string()))
}

pub fn build_batch_init_payload(cfg: &SarvamConfig, num_speakers: Option<u32>) -> JsonValue {
    let mut job_params = vec![
        ("model".into(), JsonValue::String(cfg.stt_model.clone())),
        ("mode".into(), JsonValue::String("transcribe".into())),
        (
            "language_code".into(),
            JsonValue::String(cfg.language_code.clone()),
        ),
        ("with_diarization".into(), JsonValue::Bool(true)),
    ];
    if let Some(n) = num_speakers {
        job_params.push(("num_speakers".into(), JsonValue::Number(n as f64)));
    }
    JsonValue::Object(vec![("job_parameters".into(), JsonValue::Object(job_params))])
}

pub fn build_upload_files_payload(job_id: &str, file_name: &str) -> JsonValue {
    JsonValue::Object(vec![
        ("job_id".into(), JsonValue::String(job_id.to_string())),
        (
            "files".into(),
            JsonValue::Array(vec![JsonValue::String(file_name.to_string())]),
        ),
    ])
}

pub fn build_download_files_payload(job_id: &str, file_name: &str) -> JsonValue {
    JsonValue::Object(vec![
        ("job_id".into(), JsonValue::String(job_id.to_string())),
        (
            "files".into(),
            JsonValue::Array(vec![JsonValue::String(file_name.to_string())]),
        ),
    ])
}

pub fn parse_job_init_response(raw: &str) -> Result<String, SarvamError> {
    let val = json::parse_json(raw).map_err(|e| SarvamError::Parse(e.to_string()))?;
    val.get("job_id")
        .and_then(JsonValue::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| SarvamError::Parse("Missing job_id in init response".to_string()))
}

pub fn parse_url_map_response(raw: &str, map_key: &str, file_name: &str) -> Result<String, SarvamError> {
    let val = json::parse_json(raw).map_err(|e| SarvamError::Parse(e.to_string()))?;
    val.get(map_key)
        .and_then(|m| m.get(file_name))
        .and_then(|entry| entry.get("file_url"))
        .and_then(JsonValue::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| {
            SarvamError::Parse(format!("Missing {map_key}.{file_name}.file_url in response"))
        })
}

pub fn parse_job_status_response(raw: &str) -> Result<JobState, SarvamError> {
    let val = json::parse_json(raw).map_err(|e| SarvamError::Parse(e.to_string()))?;
    let state = val
        .get("job_state")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| SarvamError::Parse("Missing job_state in status response".to_string()))?;

    match state {
        "Completed" => {
            let output_name = val
                .get("job_details")
                .and_then(JsonValue::as_array)
                .and_then(|details| details.first())
                .and_then(|d| d.get("outputs"))
                .and_then(JsonValue::as_array)
                .and_then(|outs| outs.first())
                .and_then(|o| o.get("file_name"))
                .and_then(JsonValue::as_str)
                .unwrap_or("0.json")
                .to_string();
            Ok(JobState::Completed(output_name))
        }
        "Failed" => {
            let err_msg = val
                .get("error_message")
                .and_then(JsonValue::as_str)
                .unwrap_or("Sarvam job reported Failed")
                .to_string();
            Ok(JobState::Failed(err_msg))
        }
        _ => Ok(JobState::Pending),
    }
}

pub fn parse_transcript_json(raw: &str) -> Result<TranscriptResult, SarvamError> {
    let val = json::parse_json(raw).map_err(|e| SarvamError::Parse(e.to_string()))?;
    let request_id = val
        .get("request_id")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    let language_code = val
        .get("language_code")
        .and_then(JsonValue::as_str)
        .map(ToString::to_string);
    let transcript = val
        .get("transcript")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();

    let mut entries = Vec::new();
    if let Some(arr) = val
        .get("diarized_transcript")
        .and_then(|d| d.get("entries"))
        .and_then(JsonValue::as_array)
    {
        for item in arr {
            let text = item
                .get("transcript")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            entries.push(DiarizedEntry {
                speaker_id: item
                    .get("speaker_id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("SPEAKER_UNKNOWN")
                    .to_string(),
                start_time_seconds: item
                    .get("start_time_seconds")
                    .and_then(JsonValue::as_f64)
                    .unwrap_or(0.0),
                end_time_seconds: item
                    .get("end_time_seconds")
                    .and_then(JsonValue::as_f64)
                    .unwrap_or(0.0),
                transcript: text,
            });
        }
    }

    Ok(TranscriptResult {
        request_id,
        language_code,
        transcript,
        entries,
        raw_json: raw.to_string(),
    })
}

fn format_timestamp(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_diarized_transcript(res: &TranscriptResult) -> String {
    let mut out = String::new();
    if let Some(lang) = &res.language_code {
        out.push_str(&format!("Language: {lang}\n"));
    }
    if !res.request_id.is_empty() {
        out.push_str(&format!("Request ID: {}\n", res.request_id));
    }
    if !out.is_empty() {
        out.push('\n');
    }

    if res.entries.is_empty() {
        out.push_str(res.transcript.trim());
        out.push('\n');
        return out;
    }

    for entry in &res.entries {
        out.push_str(&format!(
            "[{} - {}] {}: {}\n",
            format_timestamp(entry.start_time_seconds),
            format_timestamp(entry.end_time_seconds),
            entry.speaker_id,
            entry.transcript
        ));
    }
    out
}

pub fn build_summary_payload(cfg: &SarvamConfig, formatted_transcript: &str) -> JsonValue {
    let body_text: String = if formatted_transcript.len() > MAX_SUMMARY_CHARS {
        let truncated: String = formatted_transcript.chars().take(MAX_SUMMARY_CHARS).collect();
        format!("{truncated}\n\n[Transcript truncated due to length]")
    } else {
        formatted_transcript.to_string()
    };

    let system_prompt = "You analyze diarized audio transcripts. Extract clear, accurate structured details and a summary in Markdown with these exact sections: ## Summary, ## Key Details, ## Speaker Breakdown, and ## Action Items. Cite speaker IDs accurately and do not invent facts not present in the transcript.";
    let user_prompt = format!("Analyze this diarized transcript and extract details and summary:\n\n{body_text}");

    JsonValue::Object(vec![
        ("model".into(), JsonValue::String(cfg.llm_model.clone())),
        ("temperature".into(), JsonValue::Number(0.3)),
        ("max_tokens".into(), JsonValue::Number(2048.0)),
        (
            "messages".into(),
            JsonValue::Array(vec![
                JsonValue::Object(vec![
                    ("role".into(), JsonValue::String("system".into())),
                    ("content".into(), JsonValue::String(system_prompt.into())),
                ]),
                JsonValue::Object(vec![
                    ("role".into(), JsonValue::String("user".into())),
                    ("content".into(), JsonValue::String(user_prompt)),
                ]),
            ]),
        ),
    ])
}

pub fn parse_chat_completion_response(raw: &str) -> Result<String, SarvamError> {
    let val = json::parse_json(raw).map_err(|e| SarvamError::Parse(e.to_string()))?;
    val.get("choices")
        .and_then(JsonValue::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(JsonValue::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SarvamError::Parse("Missing choices[0].message.content".to_string()))
}

pub fn validate_sarvam_duration(duration_us: Option<u64>) -> Result<(), SarvamError> {
    if let Some(us) = duration_us {
        if us > MAX_BATCH_DURATION_US {
            return Err(SarvamError::DurationTooLong(us / 1_000_000));
        }
    }
    Ok(())
}

/// Transcodes extracted audio into compact mono 16 kHz MP3 for fast Sarvam Batch upload.
pub fn prepare_upload_audio(
    source_audio: &Path,
    duration_us: Option<u64>,
    temp_dir: &Path,
) -> Result<PathBuf, SarvamError> {
    validate_sarvam_duration(duration_us)?;
    let out = unique_temp_path(temp_dir, "sarvam_upload", "mp3");
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(source_audio)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "64k",
        ])
        .arg(&out)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| SarvamError::Io(format!("failed to run ffmpeg for upload prep: {e}")))?;

    if !status.success() || !out.exists() {
        let _ = fs::remove_file(&out);
        return Err(SarvamError::Io(
            "ffmpeg failed while preparing compact upload audio".to_string(),
        ));
    }
    Ok(out)
}

pub fn transcribe_diarized(
    cfg: &SarvamConfig,
    source_audio: &Path,
    duration_us: Option<u64>,
    num_speakers: Option<u32>,
    quiet: bool,
) -> Result<TranscriptResult, SarvamError> {
    let upload_path = prepare_upload_audio(source_audio, duration_us, &std::env::temp_dir())?;
    let _upload_guard = TempFileGuard(upload_path.clone());
    let file_name = upload_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("audio.mp3")
        .to_string();

    if !quiet {
        eprintln!("Sarvam STT: creating diarization job ({})...", cfg.stt_model);
    }
    let init_body = build_batch_init_payload(cfg, num_speakers).to_json_string();
    let (_, init_raw) = run_curl(
        "POST",
        &format!("{SARVAM_BASE_URL}/speech-to-text/job/v1"),
        &[
            ("api-subscription-key", &cfg.api_key),
            ("Content-Type", "application/json"),
        ],
        Some(init_body.as_bytes()),
        None,
    )?;
    let job_id = parse_job_init_response(&init_raw)?;

    let upload_req = build_upload_files_payload(&job_id, &file_name).to_json_string();
    let (_, upload_raw) = run_curl(
        "POST",
        &format!("{SARVAM_BASE_URL}/speech-to-text/job/v1/upload-files"),
        &[
            ("api-subscription-key", &cfg.api_key),
            ("Content-Type", "application/json"),
        ],
        Some(upload_req.as_bytes()),
        None,
    )?;
    let upload_url = parse_url_map_response(&upload_raw, "upload_urls", &file_name)?;

    if !quiet {
        eprintln!("Sarvam STT: uploading audio...");
    }
    let _ = run_curl(
        "PUT",
        &upload_url,
        &[
            ("x-ms-blob-type", "BlockBlob"),
            ("Content-Type", "audio/mpeg"),
        ],
        None,
        Some(&upload_path),
    )?;

    let _ = run_curl(
        "POST",
        &format!("{SARVAM_BASE_URL}/speech-to-text/job/v1/{job_id}/start"),
        &[
            ("api-subscription-key", &cfg.api_key),
            ("Content-Type", "application/json"),
        ],
        Some(b"{}"),
        None,
    )?;

    if !quiet {
        eprint!("Sarvam STT: processing");
        let _ = io::stderr().flush();
    }
    let mut waited = 0u64;
    let output_file = loop {
        thread::sleep(Duration::from_secs(3));
        waited += 3;
        let (_, status_raw) = run_curl(
            "GET",
            &format!("{SARVAM_BASE_URL}/speech-to-text/job/v1/{job_id}/status"),
            &[("api-subscription-key", &cfg.api_key)],
            None,
            None,
        )?;
        match parse_job_status_response(&status_raw)? {
            JobState::Completed(out_name) => {
                if !quiet {
                    eprintln!(" done.");
                }
                break out_name;
            }
            JobState::Failed(msg) => {
                if !quiet {
                    eprintln!(" failed.");
                }
                return Err(SarvamError::JobFailed(msg));
            }
            JobState::Pending => {
                if !quiet {
                    eprint!(".");
                    let _ = io::stderr().flush();
                }
                if waited >= POLL_TIMEOUT_SECS {
                    return Err(SarvamError::Timeout);
                }
            }
        }
    };

    let dl_req = build_download_files_payload(&job_id, &output_file).to_json_string();
    let (_, dl_raw) = run_curl(
        "POST",
        &format!("{SARVAM_BASE_URL}/speech-to-text/job/v1/download-files"),
        &[
            ("api-subscription-key", &cfg.api_key),
            ("Content-Type", "application/json"),
        ],
        Some(dl_req.as_bytes()),
        None,
    )?;
    let dl_url = parse_url_map_response(&dl_raw, "download_urls", &output_file)?;
    let (_, transcript_raw) = run_curl("GET", &dl_url, &[], None, None)?;
    parse_transcript_json(&transcript_raw)
}

pub fn summarize_transcript(
    cfg: &SarvamConfig,
    transcript: &TranscriptResult,
    quiet: bool,
) -> Result<String, SarvamError> {
    if transcript.transcript.trim().is_empty() && transcript.entries.is_empty() {
        return Err(SarvamError::EmptyTranscript);
    }
    if !quiet {
        eprintln!("Sarvam LLM: generating details & summary ({})...", cfg.llm_model);
    }
    let formatted = format_diarized_transcript(transcript);
    let body = build_summary_payload(cfg, &formatted).to_json_string();
    let (_, raw) = run_curl(
        "POST",
        &format!("{SARVAM_BASE_URL}/v1/chat/completions"),
        &[
            ("api-subscription-key", &cfg.api_key),
            ("Content-Type", "application/json"),
        ],
        Some(body.as_bytes()),
        None,
    )?;
    parse_chat_completion_response(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cfg() -> SarvamConfig {
        SarvamConfig {
            api_key: "SECRET_KEY_NEVER_LOGGED".into(),
            stt_model: "saaras:v4".into(),
            llm_model: "sarvam-105b".into(),
            language_code: "unknown".into(),
        }
    }

    #[test]
    fn test_sarvam_ac3_batch_payloads_and_diarized_formatting() {
        let cfg = sample_cfg();
        let payload = build_batch_init_payload(&cfg, Some(2));
        let params = payload.get("job_parameters").unwrap();
        assert_eq!(params.get("model").and_then(JsonValue::as_str), Some("saaras:v4"));
        assert_eq!(params.get("with_diarization").and_then(|v| match v {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }), Some(true));
        assert_eq!(params.get("num_speakers").and_then(JsonValue::as_f64), Some(2.0));

        assert_eq!(
            parse_job_init_response(r#"{"job_id":"job_123","job_state":"Accepted"}"#).unwrap(),
            "job_123"
        );
        assert_eq!(
            parse_url_map_response(
                r#"{"upload_urls":{"a.mp3":{"file_url":"https://blob/a.mp3?sas=1"}}}"#,
                "upload_urls",
                "a.mp3"
            )
            .unwrap(),
            "https://blob/a.mp3?sas=1"
        );
        assert_eq!(
            parse_job_status_response(
                r#"{"job_state":"Completed","job_details":[{"outputs":[{"file_name":"0.json"}]}]}"#
            )
            .unwrap(),
            JobState::Completed("0.json".into())
        );

        let raw_tx = r#"{
            "request_id":"req_99",
            "language_code":"en-IN",
            "transcript":"Hello there. Hi!",
            "diarized_transcript":{
                "entries":[
                    {"speaker_id":"SPEAKER_00","start_time_seconds":0.2,"end_time_seconds":2.8,"transcript":"Hello there."},
                    {"speaker_id":"SPEAKER_01","start_time_seconds":3605.0,"end_time_seconds":3607.0,"transcript":"Hi!"}
                ]
            }
        }"#;
        let tx = parse_transcript_json(raw_tx).unwrap();
        let formatted = format_diarized_transcript(&tx);
        assert!(formatted.contains("Language: en-IN"));
        assert!(formatted.contains("[00:00 - 00:03] SPEAKER_00: Hello there."));
        assert!(formatted.contains("[01:00:05 - 01:00:07] SPEAKER_01: Hi!"));
    }

    #[test]
    fn test_sarvam_ac4_summary_payload_and_response() {
        let cfg = sample_cfg();
        let payload = build_summary_payload(&cfg, "[00:00 - 00:05] SPEAKER_00: Project review.");
        assert_eq!(payload.get("model").and_then(JsonValue::as_str), Some("sarvam-105b"));
        let msgs = payload.get("messages").and_then(JsonValue::as_array).unwrap();
        assert_eq!(msgs.len(), 2);

        let resp = r###"{"choices":[{"message":{"content":"## Summary\nReviewed project."}}]}"###;
        assert_eq!(
            parse_chat_completion_response(resp).unwrap(),
            "## Summary\nReviewed project."
        );
    }

    #[test]
    fn test_sarvam_edge_prepare_upload_audio_from_synthetic_audio() {
        let dir = std::env::temp_dir().join(format!(
            "vasplit_prep_{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("input.m4a");
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success());

        let mp3 = prepare_upload_audio(&src, Some(1_000_000), &dir).unwrap();
        assert!(mp3.exists());
        assert!(fs::metadata(&mp3).unwrap().len() > 100);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_sarvam_ac5_secret_hygiene_and_guards() {
        let cfg_str = build_curl_config(
            "POST",
            "https://api.sarvam.ai/v1/chat/completions",
            &[("api-subscription-key", "sk_live_secret_123")],
            Some(Path::new("C:\\tmp\\body.json")),
        );
        // Secret lives only inside stdin config, never CLI args, and paths normalize slashes
        assert!(cfg_str.contains("api-subscription-key: sk_live_secret_123"));
        assert!(cfg_str.contains("data-binary = \"@C:/tmp/body.json\""));

        assert!(matches!(
            validate_sarvam_duration(Some(7_201 * 1_000_000)),
            Err(SarvamError::DurationTooLong(7201))
        ));
        assert!(validate_sarvam_duration(Some(7_200 * 1_000_000)).is_ok());

        let empty_tx = TranscriptResult {
            request_id: "r1".into(),
            language_code: None,
            transcript: "   ".into(),
            entries: vec![],
            raw_json: "{}".into(),
        };
        assert_eq!(
            summarize_transcript(&sample_cfg(), &empty_tx, true).unwrap_err(),
            SarvamError::EmptyTranscript
        );
    }
}
